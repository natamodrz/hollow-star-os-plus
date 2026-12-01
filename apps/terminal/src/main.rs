#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Graphical Terminal Emulator (`/system/apps/Terminal.hsapp/exec`).
//!
//! Uses crisp `8x14` monospace rendering, command history, and full VFS/DeltaFS inspection.
//! Clipboard: `Ctrl+V` / right-click pastes into the prompt, `Ctrl+X` cuts the prompt, and the
//! `Edit` menu copies the prompt or the last output line (`Ctrl+C` stays the shell interrupt).
//! The wheel walks command history; panels are frosted with the Settings blur strength.

use libdelta_ui::MONO_WIDTH;
use libdelta_ui::delta_abi::{
    CLIPBOARD_MAX, IpcMessage, KbdDiagPacket, KeyCode, MSG_KBD_ACK, MSG_KBD_DIAG, SVC_KBD, SVC_VFS,
    SysCaps, VfsPartitionStat, pack_msg, unpack_msg,
};
use libdelta_ui::gfx::{
    ACCENT, ACCENT_AMBER, ACCENT_YELLOW, APP_W, BAR_H, BORDER, CYAN, MUTED, OK_GREEN, PANEL,
    PANEL_ALT, TEXT, WARN_RED,
};
use libdelta_ui::{
    ArcSharpStyle, BufWriter, DesktopClient, InputEvent, Lang, OsConfig, draw_wallpaper, tr,
};

const MAX_COLS: usize = 74;
const SCROLL_LINES: usize = 48;
const HIST_LEN: usize = 8;

struct TermLine {
    text: [u8; MAX_COLS],
    len: usize,
    color: u32,
}

impl TermLine {
    const fn empty() -> Self {
        Self {
            text: [0; MAX_COLS],
            len: 0,
            color: TEXT,
        }
    }
}

struct Terminal {
    lines: [TermLine; SCROLL_LINES],
    head: usize,
    count: usize,
    input: [u8; 64],
    input_len: usize,
    history: [[u8; 64]; HIST_LEN],
    hist_lens: [usize; HIST_LEN],
    hist_count: usize,
    hist_pos: Option<usize>,
    cursor_vis: bool,
    blink_ticks: u32,
}

impl Terminal {
    const fn new() -> Self {
        Self {
            lines: [const { TermLine::empty() }; SCROLL_LINES],
            head: 0,
            count: 0,
            input: [0; 64],
            input_len: 0,
            history: [[0; 64]; HIST_LEN],
            hist_lens: [0; HIST_LEN],
            hist_count: 0,
            hist_pos: None,
            cursor_vis: true,
            blink_ticks: 0,
        }
    }

    fn clear_lines(&mut self) {
        self.head = 0;
        self.count = 0;
    }

    fn push_raw(&mut self, s: &str, color: u32) {
        let idx = if self.count < SCROLL_LINES {
            let i = (self.head + self.count) % SCROLL_LINES;
            self.count += 1;
            i
        } else {
            let i = self.head;
            self.head = (self.head + 1) % SCROLL_LINES;
            i
        };
        let n = s.len().min(MAX_COLS);
        self.lines[idx].text[..n].copy_from_slice(&s.as_bytes()[..n]);
        self.lines[idx].len = n;
        self.lines[idx].color = color;
    }

    fn println_wrapped(&mut self, text: &str, color: u32) {
        for raw_line in text.split('\n') {
            if raw_line.is_empty() {
                continue;
            }
            let bytes = raw_line.as_bytes();
            let mut off = 0usize;
            while off < bytes.len() {
                let end = (off + MAX_COLS).min(bytes.len());
                if let Ok(chunk) = core::str::from_utf8(&bytes[off..end]) {
                    self.push_raw(chunk, color);
                }
                off = end;
            }
        }
    }

    fn save_history(&mut self, cmd: &[u8]) {
        if cmd.is_empty() {
            return;
        }
        let n = cmd.len().min(64);
        for i in (1..HIST_LEN).rev() {
            self.history[i] = self.history[i - 1];
            self.hist_lens[i] = self.hist_lens[i - 1];
        }
        self.history[0][..n].copy_from_slice(&cmd[..n]);
        self.hist_lens[0] = n;
        self.hist_count = (self.hist_count + 1).min(HIST_LEN);
        self.hist_pos = None;
    }
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let Ok(mut desktop) = DesktopClient::connect() else {
        return 1;
    };
    let vfs = libdelta::wait_for_service(SVC_VFS);
    let caps = libdelta::sys_caps().unwrap_or_else(|_| SysCaps::empty());

    let mut cfg = OsConfig::defaults();
    cfg.load_from_vfs(vfs);
    desktop.set_frost(cfg.blur);
    register_term_menus(&desktop, cfg.lang);

    let mut term = Terminal::new();
    term.println_wrapped(
        concat!(
            "Hollow Star OS+ Terminal Emulator v",
            env!("CARGO_PKG_VERSION"),
            " (Ubuntu / Mono 8x14)"
        ),
        ACCENT,
    );
    term.println_wrapped(
        "Type 'help' for VFS/DeltaFS/system commands, or [F2] for Menu / [Esc] Desktop.",
        MUTED,
    );

    let mut dirty = true;
    // Only the caret blinked: present just its cell (keeps the mouse cursor smooth).
    let mut blink_only = false;
    loop {
        if dirty {
            let (cx, cy, cw, ch) = render_terminal(&mut desktop, &cfg, &term);
            if blink_only {
                desktop.present_rect(cx, cy, cw, ch);
            } else {
                desktop.present();
            }
            dirty = false;
            blink_only = false;
        }

        let (key, ch) = match desktop.poll_event() {
            None => {
                term.blink_ticks = term.blink_ticks.wrapping_add(1);
                if term.blink_ticks >= 30 {
                    term.blink_ticks = 0;
                    term.cursor_vis = !term.cursor_vis;
                    blink_only = !dirty;
                    dirty = true;
                }
                libdelta_ui::sleep_ms(16);
                continue;
            }
            Some(InputEvent::Key(k, c)) => (k, c),
            Some(InputEvent::Scroll(d)) => (if d > 0 { KeyCode::Up } else { KeyCode::Down }, 0),
            // Right click pastes (classic terminal behaviour); left click just focuses.
            Some(InputEvent::Drag { .. } | InputEvent::Release { .. }) => continue,
            Some(InputEvent::Click { buttons, .. }) => {
                if buttons & libdelta_ui::delta_abi::pointer_btn::RIGHT != 0 {
                    (KeyCode::CtrlV, 0)
                } else {
                    continue;
                }
            }
        };

        term.cursor_vis = true;
        term.blink_ticks = 0;

        match key {
            KeyCode::MenuAction => match ch {
                1 => {
                    let _ = exec_term_cmd(&mut term, vfs, &caps, "df");
                    dirty = true;
                }
                2 => {
                    let _ = exec_term_cmd(&mut term, vfs, &caps, "sysinfo");
                    dirty = true;
                }
                3 => {
                    let _ = exec_term_cmd(&mut term, vfs, &caps, "dkexstat");
                    dirty = true;
                }
                4 => {
                    term.clear_lines();
                    dirty = true;
                }
                6 => {
                    desktop.clipboard_set(&term.input[..term.input_len]);
                }
                7 => {
                    if term.count > 0 {
                        let idx = (term.head + term.count - 1) % SCROLL_LINES;
                        let ln = &term.lines[idx];
                        desktop.clipboard_set(&ln.text[..ln.len]);
                    }
                }
                8 => {
                    paste_into_prompt(&mut term, &desktop);
                    dirty = true;
                }
                5 => {
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                10 => {
                    desktop.request_reboot();
                    return 0;
                }
                11 => {
                    desktop.request_shutdown();
                    return 0;
                }
                _ => {}
            },
            KeyCode::Esc => {
                desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                return 0;
            }
            KeyCode::CtrlC => {
                term.input_len = 0;
                term.println_wrapped("^C", WARN_RED);
                dirty = true;
            }
            KeyCode::CtrlV => {
                paste_into_prompt(&mut term, &desktop);
                dirty = true;
            }
            KeyCode::CtrlX => {
                desktop.clipboard_set(&term.input[..term.input_len]);
                term.input_len = 0;
                dirty = true;
            }
            KeyCode::Backspace => {
                if term.input_len > 0 {
                    term.input_len -= 1;
                    dirty = true;
                }
            }
            KeyCode::Up => {
                if term.hist_count > 0 {
                    let next = match term.hist_pos {
                        None => 0,
                        Some(p) if p + 1 < term.hist_count => p + 1,
                        Some(p) => p,
                    };
                    term.hist_pos = Some(next);
                    let len = term.hist_lens[next];
                    term.input[..len].copy_from_slice(&term.history[next][..len]);
                    term.input_len = len;
                    dirty = true;
                }
            }
            KeyCode::Down => {
                if let Some(p) = term.hist_pos {
                    if p == 0 {
                        term.hist_pos = None;
                        term.input_len = 0;
                    } else {
                        let next = p - 1;
                        term.hist_pos = Some(next);
                        let len = term.hist_lens[next];
                        term.input[..len].copy_from_slice(&term.history[next][..len]);
                        term.input_len = len;
                    }
                    dirty = true;
                }
            }
            KeyCode::Enter => {
                let mut cmd_copy = [0u8; 64];
                let cmd_len = term.input_len;
                cmd_copy[..cmd_len].copy_from_slice(&term.input[..cmd_len]);
                term.input_len = 0;

                let cmd = core::str::from_utf8(&cmd_copy[..cmd_len])
                    .unwrap_or("")
                    .trim();
                let mut echo = [0u8; 80];
                let mut ew = BufWriter::new(&mut echo);
                ew.str("delta> ");
                ew.str(cmd);
                term.println_wrapped(ew.as_str(), CYAN);

                if !cmd.is_empty() {
                    term.save_history(cmd.as_bytes());
                    if let Some(target_elf) = exec_term_cmd(&mut term, vfs, &caps, cmd) {
                        if target_elf == "__REBOOT__" {
                            desktop.request_reboot();
                        } else if target_elf == "__SHUTDOWN__" {
                            desktop.request_shutdown();
                        } else if target_elf.is_empty() {
                            desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                        } else {
                            desktop.request_launch(target_elf, 0);
                        }
                        return 0;
                    }
                }
                dirty = true;
            }
            KeyCode::Char if (0x20..=0x7E).contains(&ch) && term.input_len < term.input.len() => {
                term.input[term.input_len] = ch;
                term.input_len += 1;
                dirty = true;
            }
            _ => {}
        }
    }
}

/// Inserts printable clipboard bytes into the prompt (stops at the first newline).
fn paste_into_prompt(term: &mut Terminal, desktop: &DesktopClient) {
    let mut clip = [0u8; CLIPBOARD_MAX];
    let n = desktop.clipboard_get(&mut clip);
    for &b in &clip[..n] {
        if b == b'\n' || b == b'\r' {
            break;
        }
        if (0x20..=0x7E).contains(&b) && term.input_len < term.input.len() {
            term.input[term.input_len] = b;
            term.input_len += 1;
        }
    }
}

/// Executes a terminal command; returns `Some(path)` if the caller should launch another `.hsapp`
/// (or empty string to return to `Launcher.hsapp`).
fn exec_term_cmd<'a>(
    term: &mut Terminal,
    vfs: usize,
    caps: &SysCaps,
    cmd: &'a str,
) -> Option<&'a str> {
    let (op, arg) = match cmd.split_once(' ') {
        Some((a, b)) => (a, b.trim()),
        None => (cmd, ""),
    };

    let mut io_buf = [0u8; 2048];
    match op {
        "help" | "?" => {
            term.println_wrapped(
                "Commands: help, clear, ls [dir], cat <file>, write <file> <txt>",
                TEXT,
            );
            term.println_wrapped(
                "  mkdir <dir>, rm <file>, df, sysinfo, dkexstat, dylibs, uname",
                TEXT,
            );
            term.println_wrapped("  expand, run <elf>, usbdiag, reboot, shutdown, exit", TEXT);
        }
        "usbdiag" | "lsusb" => {
            let Ok(kbd) = libdelta::service_lookup(SVC_KBD) else {
                term.println_wrapped("svc.kbd not running", WARN_RED);
                return None;
            };
            term.println_wrapped("USB enumeration log (drv-kbd):", ACCENT);
            let mut line = 0u8;
            loop {
                let mut req_pkt = KbdDiagPacket::empty();
                req_pkt.line = line;
                let req = pack_msg(MSG_KBD_DIAG, &req_pkt);
                let mut reply = IpcMessage::new(0);
                let Some(pkt) = libdelta::port_call(kbd, &req, &mut reply)
                    .ok()
                    .filter(|_| reply.tag == MSG_KBD_ACK && reply.flags == 0)
                    .and_then(|_| unpack_msg::<KbdDiagPacket>(&reply))
                else {
                    term.println_wrapped("(drv-kbd does not support MSG_KBD_DIAG)", WARN_RED);
                    break;
                };
                if line >= pkt.count {
                    break;
                }
                let color = if pkt.text_str().contains("FAIL") {
                    WARN_RED
                } else {
                    TEXT
                };
                term.println_wrapped(pkt.text_str(), color);
                line += 1;
            }
        }
        "dkexstat" => match libdelta::vfs_readdir(vfs, "/system/Library/Extensions", &mut io_buf) {
            Ok(n) => {
                if let Ok(listing) = core::str::from_utf8(&io_buf[..n]) {
                    term.println_wrapped(
                        "Loaded .dkex Extensions (/system/Library/Extensions):",
                        ACCENT,
                    );
                    for line in listing.lines() {
                        let name = line
                            .trim()
                            .trim_start_matches("[DIR]")
                            .trim_start_matches("[APP]")
                            .trim()
                            .trim_end_matches('/');
                        if name.ends_with(".dkex") {
                            let mut pbuf = [0u8; 96];
                            let mut pw = BufWriter::new(&mut pbuf);
                            pw.str("/system/Library/Extensions/");
                            pw.str(name);
                            pw.str("/Info.plist");
                            let mut plist_buf = [0u8; 512];
                            let mut out = [0u8; 74];
                            let mut ow = BufWriter::new(&mut out);
                            ow.str(name);
                            if let Ok(pn) =
                                libdelta::vfs_read_file(vfs, pw.as_str(), &mut plist_buf)
                                && let Ok(pstr) = core::str::from_utf8(&plist_buf[..pn])
                            {
                                if let Some(svc) =
                                    libdelta::dyld::parse_plist_string(pstr, "DeltaService")
                                {
                                    ow.str(" -> ");
                                    ow.str(svc);
                                }
                                if let Some(bid) =
                                    libdelta::dyld::parse_plist_string(pstr, "CFBundleIdentifier")
                                {
                                    ow.str(" (");
                                    ow.str(bid);
                                    ow.str(")");
                                }
                            }
                            term.println_wrapped(ow.as_str(), CYAN);
                        }
                    }
                }
            }
            Err(_) => {
                term.println_wrapped("dkexstat: /system/Library/Extensions missing", WARN_RED)
            }
        },
        "dylibs" => {
            if let Ok(kit) = libdelta::dyld::Dylib::open(vfs, "/system/lib/libdelta_kit.dylib") {
                // SAFETY: `delta_kit_abi_version` is `extern "C" fn() -> u32`.
                let abi = unsafe { kit.call_u32("delta_kit_abi_version") }.unwrap_or(0);
                let mut line = [0u8; 74];
                let mut w = BufWriter::new(&mut line);
                w.str("libdelta_kit.dylib: syms=");
                w.u32(kit.symbol_count() as u32);
                w.str(", bytes=");
                w.u32(kit.mapped_bytes() as u32);
                w.str(", abi=0x");
                let hex = b"0123456789ABCDEF";
                for sh in (0..8).rev() {
                    let b = [hex[((abi >> (sh * 4)) & 0xF) as usize]];
                    if let Ok(s) = core::str::from_utf8(&b) {
                        w.str(s);
                    }
                }
                term.println_wrapped(w.as_str(), OK_GREEN);
            } else {
                term.println_wrapped(
                    "dylibs: failed to map /system/lib/libdelta_kit.dylib",
                    WARN_RED,
                );
            }
        }
        "clear" | "cls" => {
            term.clear_lines();
        }
        "ls" => {
            let path = if arg.is_empty() { "/" } else { arg };
            match libdelta::vfs_readdir(vfs, path, &mut io_buf) {
                Ok(n) => {
                    if let Ok(s) = core::str::from_utf8(&io_buf[..n]) {
                        if s.is_empty() {
                            term.println_wrapped("(empty)", MUTED);
                        } else {
                            term.println_wrapped(s, TEXT);
                        }
                    }
                }
                Err(_) => term.println_wrapped("ls: directory not found", WARN_RED),
            }
        }
        "cat" => {
            if arg.is_empty() {
                term.println_wrapped("usage: cat <path>", WARN_RED);
            } else {
                match libdelta::vfs_read_file(vfs, arg, &mut io_buf) {
                    Ok(n) => {
                        if let Ok(s) = core::str::from_utf8(&io_buf[..n]) {
                            term.println_wrapped(s, TEXT);
                        } else {
                            term.println_wrapped("(binary file)", MUTED);
                        }
                    }
                    Err(_) => term.println_wrapped("cat: unable to read file", WARN_RED),
                }
            }
        }
        "write" => {
            if let Some((path, data)) = arg.split_once(' ') {
                match libdelta::vfs_write_file(vfs, path.trim(), data.as_bytes()) {
                    Ok(_) => term.println_wrapped("write: OK (DeltaFS committed)", OK_GREEN),
                    Err(_) => term.println_wrapped("write: failed", WARN_RED),
                }
            } else {
                term.println_wrapped("usage: write <path> <text>", WARN_RED);
            }
        }
        "mkdir" => match libdelta::vfs_mkdir(vfs, arg) {
            Ok(()) => term.println_wrapped("mkdir: OK", OK_GREEN),
            Err(_) => term.println_wrapped("mkdir: failed", WARN_RED),
        },
        "rm" => match libdelta::vfs_remove(vfs, arg) {
            Ok(()) => term.println_wrapped("rm: OK", OK_GREEN),
            Err(_) => term.println_wrapped("rm: failed", WARN_RED),
        },
        "df" => {
            // SAFETY: `VfsPartitionStat` is POD zero-initializable.
            let mut stats: [VfsPartitionStat; 4] = [unsafe { core::mem::zeroed() }; 4];
            let n = libdelta::vfs_statfs(vfs, &mut stats).unwrap_or(0);
            for st in &stats[..n] {
                let mut line = [0u8; 74];
                let mut w = BufWriter::new(&mut line);
                let m = core::str::from_utf8(&st.mount[..st.mount_len as usize]).unwrap_or("?");
                let f = core::str::from_utf8(&st.fs_type[..st.fs_len as usize]).unwrap_or("?");
                w.str(m);
                w.str(" -> ");
                w.str(f);
                w.str("  (");
                w.u32((st.total_bytes.saturating_sub(st.free_bytes) / 1024) as u32);
                w.str("/");
                w.u32((st.total_bytes / 1024) as u32);
                w.str(" KiB)");
                term.println_wrapped(w.as_str(), TEXT);
            }
        }
        "uname" => {
            if let Ok(n) = libdelta::vfs_read_file(vfs, "/proc/version", &mut io_buf)
                && let Ok(s) = core::str::from_utf8(&io_buf[..n])
            {
                term.println_wrapped(s, TEXT);
            } else {
                term.println_wrapped(
                    concat!("Delta Kernel AArch64 v", env!("CARGO_PKG_VERSION")),
                    TEXT,
                );
            }
        }
        "sysinfo" => {
            let mut line = [0u8; 74];
            let mut w = BufWriter::new(&mut line);
            w.str("Board: ");
            w.str(caps.board_name_str());
            w.str(" | RAM ");
            w.u32((caps.ram_free_bytes / (1024 * 1024)) as u32);
            w.str("/");
            w.u32((caps.ram_total_bytes / (1024 * 1024)) as u32);
            w.str(" MiB");
            term.println_wrapped(w.as_str(), TEXT);

            let mut up = [0u8; 48];
            let mut uw = BufWriter::new(&mut up);
            uw.str("Uptime: ");
            uw.u32((caps.uptime_ms / 1000) as u32);
            uw.str(" s | Wi-Fi: ");
            uw.str(if caps.has_wifi != 0 { "Yes" } else { "No" });
            term.println_wrapped(uw.as_str(), MUTED);
        }
        "expand" => match libdelta::vfs_expand_user(vfs, 0) {
            Ok(bytes) => {
                let mut line = [0u8; 74];
                let mut w = BufWriter::new(&mut line);
                w.str("/user DeltaFS expanded to ");
                w.u32((bytes / 1024) as u32);
                w.str(" KiB");
                term.println_wrapped(w.as_str(), OK_GREEN);
            }
            Err(_) => term.println_wrapped("expand: failed or already at card end", WARN_RED),
        },
        "run" => {
            if arg.is_empty() {
                term.println_wrapped("usage: run </system/apps/.../exec>", WARN_RED);
            } else {
                return Some(arg);
            }
        }
        "reboot" | "reset" => return Some("__REBOOT__"),
        "shutdown" | "poweroff" => return Some("__SHUTDOWN__"),
        "exit" | "quit" => return Some(""),
        _ => {
            term.println_wrapped("Unknown command. Type 'help'.", WARN_RED);
        }
    }
    None
}

/// Renders the whole terminal and returns the caret cell rectangle `(x, y, w, h)` on screen.
fn render_terminal(
    desktop: &mut DesktopClient,
    cfg: &OsConfig,
    term: &Terminal,
) -> (i32, i32, i32, i32) {
    let lang = cfg.lang;
    let c = &mut desktop.canvas;
    let w = c.width as i32;
    let h = c.height as i32;
    draw_wallpaper(c);

    let top_y = BAR_H as i32 + 6;
    // Header chrome (Ubuntu proportional font, frosted glass)
    c.frost_box(
        12,
        top_y,
        w - 24,
        32,
        ArcSharpStyle::cyberdeck_card(),
        PANEL,
        205,
        ACCENT_YELLOW,
        ACCENT_AMBER,
    );
    c.draw_text(
        24,
        top_y + 9,
        tr(
            lang,
            "Terminal Emulator (Mono 8x14)",
            "Emulator Terminala (Mono 8x14)",
        ),
        ACCENT_YELLOW,
    );
    c.draw_text_right(
        w - 24,
        top_y + 9,
        tr(lang, "[F2] Menu  [Esc] Desktop", "[F2] Menu  [Esc] Pulpit"),
        MUTED,
    );

    // Console body adapts dynamically to full active display resolution below persistent Topbar.
    let body_y = top_y + 38;
    let body_h = (h - body_y - 30).max(140);
    c.frost_box(
        12,
        body_y,
        w - 24,
        body_h,
        ArcSharpStyle::sharp(),
        0x000F_1420,
        232,
        BORDER,
        BORDER,
    );

    let max_rows = (((body_h - 42) / 17) as usize).clamp(8, SCROLL_LINES);
    let visible = term.count.min(max_rows);
    let skip = term.count.saturating_sub(max_rows);
    let mut y = body_y + 10;
    for i in 0..visible {
        let idx = (term.head + skip + i) % SCROLL_LINES;
        let ln = &term.lines[idx];
        if let Ok(s) = core::str::from_utf8(&ln.text[..ln.len]) {
            c.draw_mono_text(22, y, s, ln.color);
        }
        y += 17;
    }

    // Active prompt line at bottom of terminal viewport
    let prompt_y = body_y + body_h - 30;
    c.fill_rect(14, prompt_y, w - 28, 24, PANEL_ALT);
    c.draw_mono_text(22, prompt_y + 5, "delta> ", ACCENT_YELLOW);
    let input_str = core::str::from_utf8(&term.input[..term.input_len]).unwrap_or("");
    c.draw_mono_text(22 + 7 * MONO_WIDTH, prompt_y + 5, input_str, TEXT);

    let cur_x = (22 + (7 + term.input_len as i32) * MONO_WIDTH).min(w - 28);
    let caret = (cur_x, prompt_y + 6, MONO_WIDTH - 1, 13);
    if term.cursor_vis {
        c.fill_rect(caret.0, caret.1, caret.2, caret.3, ACCENT_AMBER);
    }

    c.draw_text(
        18,
        h - 22,
        tr(
            lang,
            "[Up/Down] History   [Ctrl+C] Clear   [Enter] Exec   [F1] Help",
            "[Gora/Dol] Historia   [Ctrl+C] Wyczysc   [Enter] Wykonaj   [F1] Pomoc",
        ),
        MUTED,
    );
    let _ = APP_W;
    caret
}

fn register_term_menus(desktop: &DesktopClient, lang: Lang) {
    let shell_items = [
        (1, tr(lang, "Disk Usage (df)", "Miejsce (df)")),
        (2, tr(lang, "System Summary (sysinfo)", "System (sysinfo)")),
        (
            3,
            tr(
                lang,
                "Kernel Extensions (dkexstat)",
                "Rozszerzenia (dkexstat)",
            ),
        ),
        (4, tr(lang, "Clear Terminal", "Wyczysc ekran")),
        (5, tr(lang, "Exit to Desktop", "Wyjdz na Pulpit")),
    ];
    let edit_items = [
        (6, tr(lang, "Copy Prompt Line", "Kopiuj linie polecenia")),
        (7, tr(lang, "Copy Last Output", "Kopiuj ostatni wynik")),
        (8, tr(lang, "Paste (Ctrl+V)", "Wklej (Ctrl+V)")),
    ];
    let power_items = [
        (10, tr(lang, "Reboot / Reset", "Uruchom ponownie")),
        (11, tr(lang, "Shut Down", "Wylacz")),
    ];
    desktop.set_contextual_menus(&[
        (tr(lang, "Shell", "Powłoka"), &shell_items),
        (tr(lang, "Edit", "Edycja"), &edit_items),
        (tr(lang, "Power", "Zasilanie"), &power_items),
    ]);
}
