//! Settings > System Diagnostics: every diagnostic view in one place, as tabs.
//!
//! - **Overview**: board, CPU, memory, SoC temperature, uptime, wireless, packages.
//! - **USB devices**: the `drv-kbd` enumeration log (`MSG_KBD_DIAG`) and bound keyboard/pointer.
//! - **Storage**: mounted filesystems with usage bars and the SD card layout (`/user` growth).
//! - **Kernel**: `/proc/version`, `/proc/mounts`, `/proc/partitions`, Mach `.dkex` / `.dylib`.

use libdelta_ui::delta_abi::{
    IpcMessage, KBD_DIAG_KEYBOARD, KBD_DIAG_POINTER, KbdDiagPacket, MSG_KBD_ACK, MSG_KBD_DIAG,
    SVC_KBD, SysCaps, VfsPartitionStat, pack_msg, unpack_msg,
};
use libdelta_ui::gfx::{
    ACCENT, ACCENT_AMBER, ACCENT_YELLOW, APP_W, BORDER, CYAN, Canvas, MUTED, OK_GREEN, PANEL, TEXT,
    WARN_RED,
};
use libdelta_ui::{BufWriter, Lang, Rect, tr, wireless_enabled};

use crate::{draw_button, panel};

pub const TAB_COUNT: u8 = 4;
const USB_LINES: usize = 24;
const PROC_MAX: usize = 640;

const TAB_Y: i32 = 58;
const TAB_W: i32 = 146;
const TAB_H: i32 = 24;
const CONTENT: Rect = Rect::new(16, 88, (APP_W - 32) as i32, 296);
pub const BTN_BACK: Rect = Rect::new(16, 392, 190, 28);
pub const BTN_REFRESH: Rect = Rect::new(214, 392, 150, 28);

fn tab_rect(i: u8) -> Rect {
    Rect::new(16 + i32::from(i) * (TAB_W + 6), TAB_Y, TAB_W, TAB_H)
}

fn tab_label(i: u8, lang: Lang) -> &'static str {
    match i {
        0 => tr(lang, "Overview", "Przeglad"),
        1 => tr(lang, "USB devices", "Urzadzenia USB"),
        2 => tr(lang, "Storage", "Pamiec masowa"),
        _ => tr(lang, "Kernel", "Jadro"),
    }
}

/// Values for the Overview tab gathered by `Apps.hsapp`.
pub struct Overview<'a> {
    pub caps: &'a SysCaps,
    pub temp_mc: u32,
    pub bundles: u32,
    pub dkex: u32,
    pub dylibs: u32,
}

pub struct Diagnostics {
    pub tab: u8,
    usb_lines: [[u8; 80]; USB_LINES],
    usb_lens: [u8; USB_LINES],
    usb_count: usize,
    usb_flags: u8,
    usb_ok: bool,
    proc_text: [u8; PROC_MAX],
    proc_len: usize,
    stats: [VfsPartitionStat; 4],
    stat_count: usize,
    card_sectors: u64,
    user_end: u64,
}

impl Diagnostics {
    pub fn new() -> Self {
        Self {
            tab: 0,
            usb_lines: [[0; 80]; USB_LINES],
            usb_lens: [0; USB_LINES],
            usb_count: 0,
            usb_flags: 0,
            usb_ok: false,
            proc_text: [0; PROC_MAX],
            proc_len: 0,
            // SAFETY: `VfsPartitionStat` is plain old data; all-zero is a valid empty value.
            stats: [unsafe { core::mem::zeroed() }; 4],
            stat_count: 0,
            card_sectors: 0,
            user_end: 0,
        }
    }

    /// Re-reads every data source (USB log, filesystems, SD layout, `/proc`).
    pub fn refresh(&mut self, vfs: usize) {
        self.refresh_usb();
        self.stat_count = libdelta::vfs_statfs(vfs, &mut self.stats).unwrap_or(0);
        let (card, end) = libdelta::vfs_user_grow_info(vfs).unwrap_or((0, 0));
        self.card_sectors = card;
        self.user_end = end;

        self.proc_len = 0;
        for (title, path) in [
            ("# /proc/version", "/proc/version"),
            ("# /proc/mounts", "/proc/mounts"),
            ("# /proc/partitions", "/proc/partitions"),
        ] {
            self.append_proc(title.as_bytes());
            self.append_proc(b"\n");
            let mut buf = [0u8; 256];
            let n = libdelta::vfs_read_file(vfs, path, &mut buf).unwrap_or(0);
            self.append_proc(&buf[..n]);
            if n > 0 && buf[n - 1] != b'\n' {
                self.append_proc(b"\n");
            }
        }
    }

    fn append_proc(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(PROC_MAX - self.proc_len);
        self.proc_text[self.proc_len..self.proc_len + n].copy_from_slice(&bytes[..n]);
        self.proc_len += n;
    }

    fn refresh_usb(&mut self) {
        self.usb_count = 0;
        self.usb_ok = false;
        let Ok(kbd) = libdelta::service_lookup(SVC_KBD) else {
            return;
        };
        let Some(head) = query_usb_diag(kbd, 0) else {
            return;
        };
        self.usb_ok = true;
        self.usb_flags = head.flags;
        let count = usize::from(head.count).min(USB_LINES);
        for i in 0..count {
            let pkt = if i == 0 {
                head
            } else {
                match query_usb_diag(kbd, i as u8) {
                    Some(p) => p,
                    None => break,
                }
            };
            let n = usize::from(pkt.len).min(80);
            self.usb_lines[i] = [0; 80];
            self.usb_lines[i][..n].copy_from_slice(&pkt.text[..n]);
            self.usb_lens[i] = n as u8;
            self.usb_count = i + 1;
        }
    }

    pub fn next_tab(&mut self, delta: i32) {
        let n = i32::from(TAB_COUNT);
        self.tab = (i32::from(self.tab) + delta).rem_euclid(n) as u8;
    }

    /// Tab under app-local `(x, y)`, if any.
    pub fn tab_at(x: i32, y: i32) -> Option<u8> {
        (0..TAB_COUNT).find(|&i| tab_rect(i).contains(x, y))
    }

    pub fn render(&self, c: &mut Canvas, lang: Lang, ov: &Overview<'_>) {
        crate::draw_app_header(
            c,
            tr(lang, "System Diagnostics", "Diagnostyka systemu"),
            tr(
                lang,
                "[Tab] Next  [R] Refresh  [Esc] Settings",
                "[Tab] Dalej  [R] Odswiez  [Esc] Ustawienia",
            ),
        );
        for i in 0..TAB_COUNT {
            draw_button(c, tab_rect(i), tab_label(i, lang), i == self.tab);
        }
        panel(c, CONTENT.x, CONTENT.y, CONTENT.w, CONTENT.h, PANEL, BORDER);
        match self.tab {
            0 => render_overview(c, lang, ov),
            1 => self.render_usb(c, lang),
            2 => self.render_storage(c, lang),
            _ => self.render_kernel(c, lang),
        }
        draw_button(
            c,
            BTN_BACK,
            tr(lang, "< Settings [Esc]", "< Ustawienia [Esc]"),
            false,
        );
        draw_button(
            c,
            BTN_REFRESH,
            tr(lang, "Refresh [R]", "Odswiez [R]"),
            false,
        );
    }

    fn render_usb(&self, c: &mut Canvas, lang: Lang) {
        let x = CONTENT.x + 16;
        let mut y = CONTENT.y + 12;
        if !self.usb_ok {
            c.draw_text(
                x,
                y,
                tr(
                    lang,
                    "USB driver not available.",
                    "Sterownik USB niedostepny.",
                ),
                WARN_RED,
            );
            return;
        }
        let ok = |b: bool| if b { "OK" } else { "-" };
        let mut s = [0u8; 80];
        let mut w = BufWriter::new(&mut s);
        w.str(tr(lang, "Keyboard: ", "Klawiatura: "));
        w.str(ok(self.usb_flags & KBD_DIAG_KEYBOARD != 0));
        w.str(tr(lang, "    Mouse / pointer: ", "    Mysz / wskaznik: "));
        w.str(ok(self.usb_flags & KBD_DIAG_POINTER != 0));
        let all = self.usb_flags & (KBD_DIAG_KEYBOARD | KBD_DIAG_POINTER)
            == (KBD_DIAG_KEYBOARD | KBD_DIAG_POINTER);
        c.draw_text(x, y, w.as_str(), if all { OK_GREEN } else { ACCENT_AMBER });
        y += 22;
        let max_rows = ((CONTENT.y + CONTENT.h - 10 - y) / 15) as usize;
        let skip = self.usb_count.saturating_sub(max_rows);
        for i in skip..self.usb_count {
            let line = core::str::from_utf8(&self.usb_lines[i][..usize::from(self.usb_lens[i])])
                .unwrap_or("?");
            c.draw_mono_text(x, y, line, TEXT);
            y += 15;
        }
    }

    fn render_storage(&self, c: &mut Canvas, lang: Lang) {
        let x = CONTENT.x + 16;
        let mut y = CONTENT.y + 12;
        let bar_x = x + 250;
        let bar_w = CONTENT.w - 290;
        for st in &self.stats[..self.stat_count] {
            let m = core::str::from_utf8(&st.mount[..usize::from(st.mount_len)]).unwrap_or("?");
            let f = core::str::from_utf8(&st.fs_type[..usize::from(st.fs_len)]).unwrap_or("?");
            let used = st.total_bytes.saturating_sub(st.free_bytes);
            let mut s = [0u8; 80];
            let mut w = BufWriter::new(&mut s);
            w.str(m);
            w.str("  (");
            w.str(f);
            w.str(")");
            c.draw_text(x, y, w.as_str(), TEXT);
            let mut u = [0u8; 48];
            let mut uw = BufWriter::new(&mut u);
            uw.u32((used / (1024 * 1024)) as u32);
            uw.str(" / ");
            uw.u32((st.total_bytes / (1024 * 1024)).max(1) as u32);
            uw.str(" MiB");
            c.draw_text(x + 120, y, uw.as_str(), MUTED);
            c.fill_rect(bar_x, y + 4, bar_w, 8, BORDER);
            let fill = if st.total_bytes > 0 {
                (i64::from(bar_w) * used as i64 / st.total_bytes as i64) as i32
            } else {
                0
            };
            if fill > 0 {
                c.fill_gradient_h(bar_x, y + 4, fill.max(2), 8, ACCENT_YELLOW, ACCENT_AMBER);
            }
            y += 30;
        }
        y += 8;
        c.draw_text(x, y, tr(lang, "SD card", "Karta SD"), ACCENT);
        y += 22;
        let mib = |s: u64| (s / 2048) as u32;
        let mut s = [0u8; 96];
        let mut w = BufWriter::new(&mut s);
        w.str(tr(lang, "Capacity: ", "Pojemnosc: "));
        w.u32(mib(self.card_sectors));
        w.str(tr(
            lang,
            " MiB   /user ends at ",
            " MiB   /user konczy sie na ",
        ));
        w.u32(mib(self.user_end));
        w.str(" MiB");
        c.draw_text(x, y, w.as_str(), TEXT);
        y += 22;
        let free = self.card_sectors.saturating_sub(self.user_end);
        let mut s2 = [0u8; 96];
        let mut w2 = BufWriter::new(&mut s2);
        w2.str(tr(lang, "Unpartitioned: ", "Nieprzydzielone: "));
        w2.u32(mib(free));
        w2.str(" MiB");
        if free >= 64 * 2048 {
            w2.str(tr(
                lang,
                "  (grown on next boot)",
                "  (powiekszenie przy starcie)",
            ));
        }
        c.draw_text(x, y, w2.as_str(), MUTED);
    }

    fn render_kernel(&self, c: &mut Canvas, _lang: Lang) {
        let x = CONTENT.x + 16;
        let mut y = CONTENT.y + 12;
        let text = core::str::from_utf8(&self.proc_text[..self.proc_len]).unwrap_or("");
        let max_chars = ((CONTENT.w - 32) / 8) as usize;
        for line in text.lines() {
            if y > CONTENT.y + CONTENT.h - 34 {
                break;
            }
            let mut end = line.len().min(max_chars);
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            let col = if line.starts_with('#') { ACCENT } else { TEXT };
            c.draw_mono_text(x, y, &line[..end], col);
            y += 15;
        }
        c.draw_text(
            x,
            CONTENT.y + CONTENT.h - 24,
            "Mach/OSX: /system/Library/Extensions (*.dkex) + /system/lib/*.dylib",
            CYAN,
        );
    }
}

fn render_overview(c: &mut Canvas, lang: Lang, ov: &Overview<'_>) {
    let x = CONTENT.x + 18;
    let mut y = CONTENT.y + 14;
    c.draw_text(x, y, ov.caps.board_name_str(), ACCENT);
    y += 26;
    c.draw_text(
        x,
        y,
        tr(
            lang,
            "Architecture: ARM64 (4x Cortex-A53 SMP) | EL0 Microkernel",
            "Architektura: ARM64 (4x Cortex-A53 SMP) | Mikrojadro EL0",
        ),
        TEXT,
    );
    y += 26;
    let mut ram = [0u8; 64];
    let mut rw = BufWriter::new(&mut ram);
    rw.str(tr(lang, "Memory: ", "Pamiec: "));
    rw.u32((ov.caps.ram_free_bytes / (1024 * 1024)) as u32);
    rw.str(" MiB free / ");
    rw.u32((ov.caps.ram_total_bytes / (1024 * 1024)) as u32);
    rw.str(" MiB total");
    c.draw_text(x, y, rw.as_str(), OK_GREEN);
    y += 26;
    let mut th = [0u8; 64];
    let mut tw = BufWriter::new(&mut th);
    tw.str(tr(lang, "SoC Temp: ", "Temp SoC: "));
    tw.u32(ov.temp_mc / 1000);
    tw.str(" C | Uptime: ");
    tw.u32((ov.caps.uptime_ms / 1000) as u32);
    tw.str(" s");
    c.draw_text(x, y, tw.as_str(), CYAN);
    y += 26;
    c.draw_text(
        x,
        y,
        if wireless_enabled(ov.caps) {
            tr(
                lang,
                "Wireless: Wi-Fi / BT available",
                "Lacznosc: Wi-Fi / BT dostepne",
            )
        } else {
            tr(
                lang,
                "Wireless: None (Raspberry Pi Ethernet)",
                "Lacznosc: brak modulu Wi-Fi/BT",
            )
        },
        MUTED,
    );
    y += 26;
    let mut pkg = [0u8; 80];
    let mut pw = BufWriter::new(&mut pkg);
    pw.str(tr(lang, "Packages & Ext: ", "Pakiety i rozszerzenia: "));
    pw.u32(ov.bundles);
    pw.str(" .hsapp  |  ");
    pw.u32(ov.dkex);
    pw.str(" .dkex  |  ");
    pw.u32(ov.dylibs);
    pw.str(" .dylib");
    c.draw_text(x, y, pw.as_str(), ACCENT_AMBER);
    y += 26;
    let mut v = [0u8; 64];
    let mut vw = BufWriter::new(&mut v);
    vw.str("Hollow Star OS+ v");
    vw.str(env!("CARGO_PKG_VERSION"));
    c.draw_text(x, y, vw.as_str(), MUTED);
}

fn query_usb_diag(kbd: usize, line: u8) -> Option<KbdDiagPacket> {
    let mut req_pkt = KbdDiagPacket::empty();
    req_pkt.line = line;
    let req = pack_msg(MSG_KBD_DIAG, &req_pkt);
    let mut reply = IpcMessage::new(0);
    libdelta::port_call(kbd, &req, &mut reply).ok()?;
    if reply.tag != MSG_KBD_ACK || reply.flags != 0 {
        return None;
    }
    unpack_msg::<KbdDiagPacket>(&reply)
}
