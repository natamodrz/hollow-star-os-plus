#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Hollow Star OS+ Display Compositor (`/system/bin/compositor.elf`).
//!
//! Responsibilities (`svc.desktop`):
//! - Displays the animated **Boot Logo** on startup before entering `Setup.hsapp` or Desktop (`Launcher.hsapp`).
//! - Manages dynamic screen resolutions (`MSG_DESKTOP_SET_MODE` -> `svc.fb` `MSG_FB_SET_MODE`).
//! - Runs strictly **1 active foreground `.hsapp` at a time**, presenting it **100% fullscreen**
//!   without overlaying any Topbar or Dock when an application is active (while `Launcher.hsapp`
//!   renders the Desktop, Topbar, bottom-left Dock, and centered mini-Launcher window).
//! - Handles unified USB HID keyboard (`svc.kbd`) and global `[F1]` frosted Quick Help overlay.

use libdelta_ui::delta_abi::{
    AudioPacket, DesktopPacket, FbPacket, IpcMessage, KbdPacket, KeyCode, MSG_AUDIO_PLAY_TONE,
    MSG_DESKTOP_ACK, MSG_DESKTOP_CONNECT, MSG_DESKTOP_EXIT_TO_SHELL, MSG_DESKTOP_LAUNCH,
    MSG_DESKTOP_POLL_KEY, MSG_DESKTOP_PRESENT, MSG_DESKTOP_REFRESH_CFG, MSG_DESKTOP_SET_MODE,
    MSG_FB_PRESENT, MSG_FB_SET_MODE, MSG_KBD_ACK, MSG_KBD_READ, SVC_AUDIO, SVC_DESKTOP, SVC_FB,
    SVC_KBD, SVC_UART, SVC_VFS, errno, pack_msg, unpack_msg,
};
use libdelta_ui::gfx::{
    ACCENT, ACCENT_AMBER, ACCENT_YELLOW, BG, BORDER, CYAN, Canvas, FB_H, FB_W, OK_GREEN, PANEL,
    PANEL_ALT, TEXT,
};
use libdelta_ui::{ArcSharpStyle, OsConfig, Rect, ease_out_cubic, sleep_ms, tr};

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let uart = libdelta::wait_for_service(SVC_UART);
    let vfs = libdelta::wait_for_service(SVC_VFS);
    let fb_port = libdelta::wait_for_service(SVC_FB);
    let audio = libdelta::wait_for_service(SVC_AUDIO);
    let _ = libdelta::wait_for_service(SVC_KBD);

    let mut cfg = OsConfig::defaults();
    cfg.load_from_vfs(vfs);

    let (init_w, init_h) = if (cfg.res_w as usize, cfg.res_h as usize) != (FB_W, FB_H) {
        if set_fb_mode(fb_port, u32::from(cfg.res_w), u32::from(cfg.res_h)) == 0 {
            (usize::from(cfg.res_w), usize::from(cfg.res_h))
        } else {
            (FB_W, FB_H)
        }
    } else {
        (FB_W, FB_H)
    };

    let fb_bytes = init_w * init_h * 4;
    let Ok((fb_shm_id, fb_va)) = libdelta::shm_create(fb_bytes) else {
        libdelta::print_via(uart, "[el0/compositor] Failed to allocate FB Shm\n");
        return 1;
    };
    if libdelta::shm_allow_port(fb_shm_id, fb_port).is_err() {
        libdelta::print_via(uart, "[el0/compositor] Failed to authorize drv-fb Shm\n");
        let _ = libdelta::shm_unmap(fb_shm_id);
        return 2;
    }

    let desktop_port = libdelta::port_create(16).expect("create svc.desktop port");
    if libdelta::service_register(SVC_DESKTOP, desktop_port).is_err() {
        libdelta::print_via(uart, "[el0/compositor] Failed to register svc.desktop\n");
        let _ = libdelta::shm_unmap(fb_shm_id);
        return 3;
    }

    // SAFETY: `fb_va` maps `init_w * init_h * 4` writable bytes owned by the compositor.
    let mut fb_canvas = unsafe { Canvas::from_shm(fb_va, init_w, init_h) };
    fb_canvas.clear(BG);

    let blur_shm = libdelta::shm_create(fb_bytes).ok();
    let mut comp = CompositorState::new(fb_port, fb_shm_id, init_w, init_h, cfg, blur_shm);

    play_boot_chime(audio, comp.cfg.volume, comp.cfg.audio_route);
    comp.animate_boot_logo(&mut fb_canvas);

    libdelta::print_via(
        uart,
        "[el0/compositor] Desktop compositor ready (svc.desktop, USB HID kbd, Calibri UI).\n",
    );

    let mut current_exec = [0u8; 64];
    let initial_path = if comp.cfg.setup_done {
        "/system/apps/Launcher.hsapp/exec"
    } else {
        "/system/apps/Setup.hsapp/exec"
    };
    let mut current_len = copy_path(&mut current_exec, initial_path);
    let mut current_arg = 0u64;

    loop {
        let path_str = core::str::from_utf8(&current_exec[..current_len])
            .unwrap_or("/system/apps/Launcher.hsapp/exec");
        let Ok(child_pid) = libdelta::spawn_from_vfs("hsapp", path_str) else {
            libdelta::print_via(uart, "[el0/compositor] Failed to spawn: ");
            libdelta::print_via(uart, path_str);
            libdelta::print_via(uart, "\n");
            break;
        };

        let mut next_exec = [0u8; 64];
        let mut next_len = copy_path(&mut next_exec, "/system/apps/Launcher.hsapp/exec");
        let mut next_arg = 0u64;
        let mut session_done = false;
        let mut child_shm: Option<(u64, usize)> = None;
        let mut msg = IpcMessage::new(0);

        while !session_done {
            if libdelta::port_recv(desktop_port, &mut msg).is_err() {
                libdelta::yield_now();
                continue;
            }
            match msg.tag {
                MSG_DESKTOP_CONNECT => {
                    let mut reply_pkt = DesktopPacket::empty();
                    reply_pkt.width = comp.fb_w as u32;
                    reply_pkt.height = comp.fb_h as u32;
                    reply_pkt.arg = current_arg;
                    if let Some(req) = unpack_msg::<DesktopPacket>(&msg) {
                        if req.shm_id != 0 {
                            if let Some((old_id, _)) = child_shm.take() {
                                let _ = libdelta::shm_unmap(old_id);
                            }
                            let needed = comp.fb_w * comp.fb_h * 4;
                            match libdelta::shm_map(req.shm_id) {
                                Ok((va, size)) if size >= needed => {
                                    child_shm = Some((req.shm_id, va));
                                }
                                _ => {
                                    reply_pkt.status = errno::ENOMEM as i32;
                                }
                            }
                        }
                    } else {
                        reply_pkt.status = errno::EINVAL as i32;
                    }
                    reply_pkt_fn(msg.reply_port, &reply_pkt);
                }
                MSG_DESKTOP_PRESENT => {
                    comp.composite_and_present(&mut fb_canvas, child_shm);
                    if !comp.boot_banner_sent {
                        comp.boot_banner_sent = true;
                        libdelta::print_via(
                            uart,
                            "[boot] Milestone M6 (Multimedia, DeltaFS & UI) ready.\n",
                        );
                    }
                    reply_pkt_fn(msg.reply_port, &DesktopPacket::empty());
                }
                MSG_DESKTOP_POLL_KEY => {
                    let mut pkt = DesktopPacket::empty();
                    if let Some((kind, ch)) = comp.poll_unified_key(&mut fb_canvas, child_shm) {
                        pkt.key_kind = kind as u8;
                        pkt.key_ch = ch;
                    }
                    reply_pkt_fn(msg.reply_port, &pkt);
                }
                MSG_DESKTOP_REFRESH_CFG => {
                    comp.cfg.load_from_vfs(vfs);
                    comp.composite_and_present(&mut fb_canvas, child_shm);
                    reply_pkt_fn(msg.reply_port, &DesktopPacket::empty());
                }
                MSG_DESKTOP_SET_MODE => {
                    let mut rep = DesktopPacket::empty();
                    if let Some(req) = unpack_msg::<DesktopPacket>(&msg) {
                        let st =
                            comp.switch_mode(&mut fb_canvas, &mut child_shm, req.width, req.height);
                        rep.status = st;
                    } else {
                        rep.status = errno::EINVAL as i32;
                    }
                    rep.width = comp.fb_w as u32;
                    rep.height = comp.fb_h as u32;
                    reply_pkt_fn(msg.reply_port, &rep);
                }
                MSG_DESKTOP_LAUNCH => {
                    if let Some(req) = unpack_msg::<DesktopPacket>(&msg) {
                        let target = req.text_str();
                        if !target.is_empty() {
                            next_len = copy_path(&mut next_exec, target);
                            next_arg = req.arg;
                        }
                    }
                    reply_pkt_fn(msg.reply_port, &DesktopPacket::empty());
                    session_done = true;
                }
                MSG_DESKTOP_EXIT_TO_SHELL => {
                    next_len = copy_path(&mut next_exec, "/system/apps/Launcher.hsapp/exec");
                    next_arg = 0;
                    reply_pkt_fn(msg.reply_port, &DesktopPacket::empty());
                    session_done = true;
                }
                _ => {
                    let mut pkt = DesktopPacket::empty();
                    pkt.status = errno::ENOSYS as i32;
                    reply_pkt_fn(msg.reply_port, &pkt);
                }
            }
        }

        if let Some((old_id, _)) = child_shm.take() {
            let _ = libdelta::shm_unmap(old_id);
        }
        let _ = libdelta::wait_pid(child_pid);
        comp.cfg.load_from_vfs(vfs);
        current_exec = next_exec;
        current_len = next_len;
        current_arg = next_arg;
    }

    if let Some((blur_id, _)) = comp.blur_shm {
        let _ = libdelta::shm_unmap(blur_id);
    }
    let _ = libdelta::shm_unmap(comp.fb_shm_id);
    0
}

struct CompositorState {
    fb_port: usize,
    fb_shm_id: u64,
    fb_w: usize,
    fb_h: usize,
    kbd_port: Option<usize>,
    blur_shm: Option<(u64, usize)>,
    cfg: OsConfig,
    help_open: bool,
    boot_banner_sent: bool,
}

impl CompositorState {
    fn new(
        fb_port: usize,
        fb_shm_id: u64,
        fb_w: usize,
        fb_h: usize,
        cfg: OsConfig,
        blur_shm: Option<(u64, usize)>,
    ) -> Self {
        Self {
            fb_port,
            fb_shm_id,
            fb_w,
            fb_h,
            kbd_port: libdelta::service_lookup(SVC_KBD).ok(),
            blur_shm,
            cfg,
            help_open: false,
            boot_banner_sent: false,
        }
    }

    fn blur_scratch(&self) -> Option<&'static mut [u32]> {
        let (_, va) = self.blur_shm?;
        // SAFETY: `blur_shm` allocates `fb_w * fb_h * 4` bytes owned exclusively by compositor.
        Some(unsafe { core::slice::from_raw_parts_mut(va as *mut u32, self.fb_w * self.fb_h) })
    }

    fn switch_mode(
        &mut self,
        fb_canvas: &mut Canvas,
        child_shm: &mut Option<(u64, usize)>,
        req_w: u32,
        req_h: u32,
    ) -> i32 {
        let nw = req_w as usize;
        let nh = req_h as usize;
        if nw == self.fb_w && nh == self.fb_h {
            return 0;
        }
        let st = set_fb_mode(self.fb_port, req_w, req_h);
        if st != 0 {
            return st;
        }
        let new_bytes = nw * nh * 4;
        let Ok((new_shm_id, new_va)) = libdelta::shm_create(new_bytes) else {
            return errno::ENOMEM as i32;
        };
        if libdelta::shm_allow_port(new_shm_id, self.fb_port).is_err() {
            let _ = libdelta::shm_unmap(new_shm_id);
            return errno::EPERM as i32;
        }
        if let Some((old_cid, _)) = child_shm.take() {
            let _ = libdelta::shm_unmap(old_cid);
        }
        if let Some((old_blur, _)) = self.blur_shm.take() {
            let _ = libdelta::shm_unmap(old_blur);
        }
        let old_fb_shm = self.fb_shm_id;
        self.fb_shm_id = new_shm_id;
        self.fb_w = nw;
        self.fb_h = nh;
        let _ = libdelta::shm_unmap(old_fb_shm);
        self.blur_shm = libdelta::shm_create(new_bytes).ok();

        // SAFETY: `new_va` maps `nw * nh * 4` writable bytes owned by the compositor.
        *fb_canvas = unsafe { Canvas::from_shm(new_va, nw, nh) };
        fb_canvas.clear(BG);
        self.flush_fb(self.cfg.brightness);
        0
    }

    fn flush_fb(&self, brightness: u8) {
        let pkt = FbPacket {
            shm_id: self.fb_shm_id,
            width: self.fb_w as u32,
            height: self.fb_h as u32,
            pitch: (self.fb_w * 4) as u32,
            bpp: 32,
            shm_bytes: (self.fb_w * self.fb_h * 4) as u32,
            soc_temp_mc: 0,
            brightness,
            hw_active: 0,
            _pad: [0; 2],
            status: 0,
        };
        let req = pack_msg(MSG_FB_PRESENT, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.fb_port, &req, &mut reply);
    }

    /// Clean animated Boot Logo splash shown before first Setup/Desktop session (no Topbar).
    fn animate_boot_logo(&self, c: &mut Canvas) {
        let cx = (self.fb_w / 2) as i32;
        let cy = (self.fb_h / 2) as i32 - 22;
        let bar_w = 200i32;
        let bar_x = cx - bar_w / 2;
        let bar_y = cy + 68;

        for step in 1..=4u32 {
            let p = ease_out_cubic((step * 65_536) / 4);
            let prog = ((p >> 8) as i32).clamp(0, 255);
            c.clear(BG);
            // Subtle warm horizon aura behind the Hollow Star emblem
            c.fill_rect_alpha(cx - 84, cy - 52, 168, 104, 0x001E_2942, 90);
            let r = 24 + (14 * prog) / 255;
            c.draw_arc_star(cx, cy, r, ACCENT_YELLOW, ACCENT_AMBER);
            c.draw_text_centered(cx, cy + 44, "HOLLOW STAR OS+", TEXT, 1);

            c.draw_arc_box(
                bar_x,
                bar_y,
                bar_w,
                8,
                ArcSharpStyle::cyberdeck_card(),
                PANEL,
                BORDER,
                BORDER,
            );
            let fill_w = ((bar_w - 4) * prog) / 255;
            if fill_w > 0 {
                c.fill_gradient_h(bar_x + 2, bar_y + 2, fill_w, 4, ACCENT_YELLOW, ACCENT_AMBER);
            }
            self.flush_fb(self.cfg.brightness);
            sleep_ms(18);
        }
    }

    fn composite_and_present(&self, fb_canvas: &mut Canvas, child_shm: Option<(u64, usize)>) {
        if let Some((_, app_va)) = child_shm {
            let copy_pixels = self.fb_w * self.fb_h;
            // SAFETY: `app_va` was mapped and verified to hold at least `fb_w * fb_h * 4` bytes.
            let src = unsafe { core::slice::from_raw_parts(app_va as *const u32, copy_pixels) };
            fb_canvas.pixels_mut()[..copy_pixels].copy_from_slice(src);
        }

        if self.help_open {
            self.draw_help_overlay(fb_canvas);
        }

        self.flush_fb(self.cfg.brightness);
    }

    fn help_rect(&self) -> Rect {
        let w = 492.min(self.fb_w as i32 - 40);
        let h = 290.min(self.fb_h as i32 - 40);
        Rect::new((self.fb_w as i32 - w) / 2, (self.fb_h as i32 - h) / 2, w, h)
    }

    fn animate_help_reveal(&self, fb_canvas: &mut Canvas) {
        let r = self.help_rect();
        if let Some(scratch) = self.blur_scratch() {
            fb_canvas.blur_tinted(r, 4, PANEL, 165, scratch);
        }
        let cx = r.x + r.w / 2;
        let cy = r.y + r.h / 2;
        for step in 1..=3u32 {
            let p = (ease_out_cubic((step * 65_536) / 3) >> 8) as i32;
            let cur_w = 120 + ((r.w - 120) * p) / 255;
            let cur_h = 64 + ((r.h - 64) * p) / 255;
            fb_canvas.draw_arc_box(
                cx - cur_w / 2,
                cy - cur_h / 2,
                cur_w,
                cur_h,
                ArcSharpStyle::modal(),
                PANEL,
                ACCENT_YELLOW,
                ACCENT_AMBER,
            );
            self.flush_fb(self.cfg.brightness);
            sleep_ms(12);
        }
    }

    fn draw_help_overlay(&self, c: &mut Canvas) {
        let lang = self.cfg.lang;
        let r = self.help_rect();
        if let Some(scratch) = self.blur_scratch() {
            c.draw_frosted_box(
                r,
                ArcSharpStyle::modal(),
                4,
                PANEL,
                185,
                ACCENT_YELLOW,
                ACCENT_AMBER,
                scratch,
            );
        } else {
            c.draw_arc_box(
                r.x,
                r.y,
                r.w,
                r.h,
                ArcSharpStyle::modal(),
                PANEL,
                ACCENT_YELLOW,
                ACCENT_AMBER,
            );
        }
        c.fill_rect(r.x + 8, r.y + 4, r.w - 16, 28, PANEL_ALT);
        c.fill_gradient_h(r.x + 8, r.y + 32, r.w - 16, 2, ACCENT_YELLOW, ACCENT_AMBER);
        c.draw_arc_star(r.x + 22, r.y + 18, 8, ACCENT_YELLOW, ACCENT_AMBER);
        c.draw_text(
            r.x + 36,
            r.y + 9,
            tr(
                lang,
                "Quick Help [F1] - Keyboard Controls",
                "Pomoc [F1] - Sterowanie Klawiatura",
            ),
            ACCENT,
        );

        let mut y = r.y + 46;
        for line in [
            tr(
                lang,
                "Arrows / Tab  : Switch Dock, Menu, or UI Focus",
                "Strzalki / Tab: Wybor elementu / Dock / Menu",
            ),
            tr(
                lang,
                "Enter         : Open 3x3 Launcher / Start App",
                "Enter         : Otworz Launcher 3x3 / Uruchom",
            ),
            tr(
                lang,
                "P (Launcher)  : Pin or Unpin App to Dock",
                "P (Launcher)  : Przypnij / Odepnij w Docku",
            ),
            tr(
                lang,
                "Esc           : Close Window / Return to Desktop",
                "Esc           : Zamknij okno / Wroc na Pulpit",
            ),
            tr(
                lang,
                "M (Desktop)   : Open Topbar Menu (File/Edit)",
                "M (Pulpit)    : Menu Topbar (Plik/Edycja)",
            ),
            tr(
                lang,
                "Ctrl+S / N/F  : Notes shortcuts  |  [F1] Help",
                "Ctrl+S / N/F  : Skroty Notatek  |  [F1] Pomoc",
            ),
        ] {
            c.draw_text(r.x + 22, y, line, TEXT);
            y += 28;
        }

        c.draw_text_centered(
            r.x + r.w / 2,
            r.y + r.h - 32,
            tr(
                lang,
                "Press [F1], [Enter] or [Esc] to resume",
                "Nacisnij [F1], [Enter] lub [Esc] aby kontynuowac",
            ),
            OK_GREEN,
            1,
        );
        c.draw_text_right(r.x + r.w - 18, r.y + 9, "Hollow Star OS+", CYAN);
    }

    fn poll_unified_key(
        &mut self,
        fb_canvas: &mut Canvas,
        child_shm: Option<(u64, usize)>,
    ) -> Option<(KeyCode, u8)> {
        let key = self.poll_raw_key()?;
        if key.0 == KeyCode::F1 {
            self.help_open = !self.help_open;
            if self.help_open {
                self.animate_help_reveal(fb_canvas);
            }
            self.composite_and_present(fb_canvas, child_shm);
            return None;
        }
        if self.help_open {
            if matches!(key.0, KeyCode::Esc | KeyCode::Enter) {
                self.help_open = false;
                self.composite_and_present(fb_canvas, child_shm);
            }
            return None;
        }
        Some(key)
    }

    fn poll_raw_key(&mut self) -> Option<(KeyCode, u8)> {
        if self.kbd_port.is_none() {
            self.kbd_port = libdelta::service_lookup(SVC_KBD).ok();
        }
        if let Some(kbd) = self.kbd_port {
            let req = IpcMessage::new(MSG_KBD_READ);
            let mut reply = IpcMessage::new(0);
            if libdelta::port_call(kbd, &req, &mut reply).is_ok()
                && reply.tag == MSG_KBD_ACK
                && let Some(pkt) = unpack_msg::<KbdPacket>(&reply)
            {
                let kind = KeyCode::from_u8(pkt.kind);
                if kind != KeyCode::None {
                    return Some((kind, pkt.ch));
                }
            }
        }
        None
    }
}

fn set_fb_mode(fb_port: usize, width: u32, height: u32) -> i32 {
    let req_pkt = FbPacket {
        shm_id: 0,
        width,
        height,
        pitch: width * 4,
        bpp: 32,
        shm_bytes: width * height * 4,
        soc_temp_mc: 0,
        brightness: 100,
        hw_active: 0,
        _pad: [0; 2],
        status: 0,
    };
    let req = pack_msg(MSG_FB_SET_MODE, &req_pkt);
    let mut reply = IpcMessage::new(0);
    if libdelta::port_call(fb_port, &req, &mut reply).is_err() {
        return errno::EIO as i32;
    }
    unpack_msg::<FbPacket>(&reply)
        .map(|p| p.status)
        .unwrap_or(errno::EIO as i32)
}

fn reply_pkt_fn(reply_port: u64, pkt: &DesktopPacket) {
    if reply_port != 0 {
        let reply = pack_msg(MSG_DESKTOP_ACK, pkt);
        let _ = libdelta::port_reply(reply_port as usize, &reply);
    }
}

fn play_boot_chime(audio: usize, volume: u8, route: u8) {
    for (freq, ms) in [(523, 55), (659, 55), (784, 80)] {
        let pkt = AudioPacket {
            shm_id: 0,
            frames_mixed: 0,
            sample_count: 0,
            freq_hz: freq,
            duration_ms: ms,
            volume: volume.max(20),
            route,
            playing: 0,
            jack_plugged: 0,
            rt_priority: 110,
            _pad: [0; 3],
            status: 0,
        };
        let req = pack_msg(MSG_AUDIO_PLAY_TONE, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(audio, &req, &mut reply);
    }
}

fn copy_path(dst: &mut [u8; 64], path: &str) -> usize {
    let n = path.len().min(dst.len());
    dst[..n].copy_from_slice(&path.as_bytes()[..n]);
    n
}
