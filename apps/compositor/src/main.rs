#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Hollow Star OS Deck Display Compositor (`/system/bin/compositor.elf`).
//!
//! Responsibilities (`svc.desktop`):
//! - Displays the animated **Boot Logo** on startup before entering `Setup.hsapp` or Desktop (`Launcher.hsapp`).
//! - Manages dynamic screen resolutions (`MSG_DESKTOP_SET_MODE` -> `svc.fb` `MSG_FB_SET_MODE`).
//! - Renders the **persistent Topbar** (`[★ Logo + App Contextual Menus]` on the **left**;
//!   `[Time/Date, Battery, Wi-Fi/Ethernet <..>, Bluetooth]` on the **right**) across both Desktop and open apps.
//! - Routes contextual menu items (`MSG_DESKTOP_SET_MENU` -> `KeyCode::MenuAction`), handles `[F1]` Quick Help,
//!   `[F2]` Global Topbar Menu, About modal, and clean **Reboot / Shut Down** (`PowerControl`).
//! - Draws the **software mouse cursor** (`svc.kbd` `MSG_KBD_POINTER`), handles clicks on the Topbar,
//!   dropdowns and overlays, and forwards other clicks / wheel steps to the active app
//!   (`KeyCode::PointerClick` / `KeyCode::Scroll`).

use core::cell::Cell;

use libdelta_ui::anim::{Easing, animate, lerp_q16};
use libdelta_ui::delta_abi::SVC_POWER;
use libdelta_ui::delta_abi::gpu::{self, GpuComposePacket, GpuLayer, RENDERER_V3D};
use libdelta_ui::delta_abi::power::{POWER_FLAG_CHARGING, PowerStatusPacket};
use libdelta_ui::delta_abi::{
    AudioPacket, CLIPBOARD_MAX, DesktopPacket, FbPacket, IpcMessage, KBD_DIAG_KEYBOARD,
    KBD_DIAG_POINTER, KBD_DIAG_PROBED, KbdDiagPacket, KbdPacket, KeyCode, MSG_AUDIO_PLAY_TONE,
    MSG_DESKTOP_ACK, MSG_DESKTOP_CLIP_GET, MSG_DESKTOP_CLIP_SET, MSG_DESKTOP_CONNECT,
    MSG_DESKTOP_EXIT_TO_SHELL, MSG_DESKTOP_LAUNCH, MSG_DESKTOP_OPEN_MENU, MSG_DESKTOP_POLL_KEY,
    MSG_DESKTOP_POWER, MSG_DESKTOP_PRESENT, MSG_DESKTOP_REFRESH_CFG, MSG_DESKTOP_SET_MENU,
    MSG_DESKTOP_SET_MODE, MSG_FB_PRESENT, MSG_FB_SET_MODE, MSG_KBD_ACK, MSG_KBD_DIAG,
    MSG_KBD_POINTER, MSG_KBD_READ, POINTER_FLAG_REPORT, POWER_CMD_REBOOT, PointerPacket, SVC_AUDIO,
    SVC_DESKTOP, SVC_FB, SVC_KBD, SVC_UART, SVC_VFS, SysCaps, errno, pack_msg, pointer_btn,
    unpack_msg,
};
use libdelta_ui::gfx::{
    ACCENT, ACCENT_AMBER, ACCENT_YELLOW, BAR_H, BG, BORDER, CYAN, Canvas, FB_H, FB_W, MUTED,
    OK_GREEN, PANEL, PANEL_ALT, TEXT, WARN_RED,
};
use libdelta_ui::{
    ArcSharpStyle, BufWriter, CursorSprite, OsConfig, PointerTracker, Rect, draw_battery_icon,
    draw_bluetooth_icon, draw_network_icon, draw_power_icon, draw_soft_shadow, ease_out_cubic,
    measure_ubuntu, sleep_ms, tr,
};

const MAX_APP_MENUS: usize = 3;
const MAX_MENU_ITEMS: usize = 6;
const MAX_MENU_LABEL: usize = 32;

const SYS_ACT_PRIMARY: u8 = 240;
/// DWM (TBA-2): dropdown menus unroll from the Topbar over this many milliseconds.
const MENU_ANIM_MS: u64 = 140;
/// DWM: modal panels (About, `F1` help) grow open over this many milliseconds.
const PANEL_ANIM_MS: u64 = 170;
/// DWM: soft drop shadow under menus and modals.
const SHADOW_SPREAD: i32 = 10;
const SHADOW_STRENGTH: u8 = 90;

/// How often the Topbar asks `svc.power` for the battery state.
const POWER_POLL_MS: u64 = 5_000;
/// Smaller damage (cursor moves) is copied by the CPU: cheaper than a GPU job over whole tiles.
const GPU_MIN_PIXELS: i32 = 128 * 128;
const SYS_ACT_ABOUT: u8 = 241;
const SYS_ACT_SETUP: u8 = 242;
const SYS_ACT_REBOOT: u8 = 243;
const SYS_ACT_SHUTDOWN: u8 = 244;
/// Grow `/user` on boot only when at least 64 MiB of the SD card is unpartitioned (the
/// 64 MiB test images keep a small tail and must boot unchanged).
const GROW_MIN_FREE_SECTORS: u64 = 64 * 2048;
/// Progress steps of the `/user` growth (each one an incremental `MSG_VFS_EXPAND_USER`).
const GROW_STEPS: u32 = 20;

const DESKTOP_START_ACTION: u8 = 200;
/// Launcher launch argument: open the Start window right away (SUPER pressed inside an app).
const LAUNCHER_ARG_START: u64 = 1;

#[derive(Clone, Copy)]
struct AppMenuItem {
    action_id: u8,
    label: [u8; MAX_MENU_LABEL],
    len: usize,
}

impl AppMenuItem {
    const fn empty() -> Self {
        Self {
            action_id: 0,
            label: [0; MAX_MENU_LABEL],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.label[..self.len]).unwrap_or("")
    }
}

#[derive(Clone, Copy)]
struct AppMenuTab {
    active: bool,
    title: [u8; 20],
    title_len: usize,
    items: [AppMenuItem; MAX_MENU_ITEMS],
    item_count: usize,
}

impl AppMenuTab {
    const fn empty() -> Self {
        Self {
            active: false,
            title: [0; 20],
            title_len: 0,
            items: [const { AppMenuItem::empty() }; MAX_MENU_ITEMS],
            item_count: 0,
        }
    }

    fn title_str(&self) -> &str {
        core::str::from_utf8(&self.title[..self.title_len]).unwrap_or("")
    }
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let uart = libdelta::wait_for_service(SVC_UART);
    let vfs = libdelta::wait_for_service(SVC_VFS);
    let fb_port = libdelta::wait_for_service(SVC_FB);
    let audio = libdelta::wait_for_service(SVC_AUDIO);
    let _ = libdelta::wait_for_service(SVC_KBD);

    let mut cfg = OsConfig::defaults();
    cfg.load_from_vfs(vfs);
    let caps = libdelta::sys_caps().unwrap_or_else(|_| SysCaps::empty());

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
    let mut comp = CompositorState::new(
        fb_port,
        (fb_shm_id, fb_va),
        init_w,
        init_h,
        cfg,
        caps,
        blur_shm,
    );
    comp.apply_cursor_colors();

    play_boot_chime(audio, comp.cfg.volume, comp.cfg.audio_route);
    comp.animate_boot_logo(&mut fb_canvas);
    comp.maybe_grow_user_partition(&mut fb_canvas, vfs, uart);

    libdelta::print_via(
        uart,
        "[el0/compositor] Desktop compositor ready (svc.desktop, USB HID kbd, Ubuntu UI).\n",
    );
    comp.select_renderer(uart);

    let mut current_exec = [0u8; 64];
    let initial_path = if comp.cfg.setup_done {
        "/system/apps/Launcher.hsapp/exec"
    } else {
        "/system/apps/Setup.hsapp/exec"
    };
    let mut current_len = copy_path(&mut current_exec, initial_path);
    // System clipboard shared by all `.hsapp` sessions (`MSG_DESKTOP_CLIP_SET` / `_GET`).
    let mut clip = [0u8; CLIPBOARD_MAX];
    let mut clip_len = 0usize;
    let mut current_arg = 0u64;

    loop {
        let path_str = core::str::from_utf8(&current_exec[..current_len])
            .unwrap_or("/system/apps/Launcher.hsapp/exec");
        comp.is_desktop = path_str.contains("Launcher.hsapp");
        comp.clear_menus();
        comp.menu_open = false;
        comp.about_open = false;
        comp.pending_app_key = None;
        comp.app_drag_btn = 0;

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
            let now_ms = libdelta::uptime_ms();
            if now_ms.saturating_sub(comp.last_power_ms) >= POWER_POLL_MS {
                comp.last_power_ms = now_ms;
                comp.select_renderer(uart);
                if comp.poll_battery() {
                    comp.composite_and_present(&mut fb_canvas, child_shm);
                }
            }
            if now_ms.saturating_sub(comp.last_clock_ms) >= 60_000 {
                comp.last_clock_ms = now_ms;
                comp.cfg.clock_mm = (comp.cfg.clock_mm + 1) % 60;
                if comp.cfg.clock_mm == 0 {
                    comp.cfg.clock_hh = (comp.cfg.clock_hh + 1) % 24;
                }
                comp.cfg.save_to_vfs(vfs);
                comp.composite_and_present(&mut fb_canvas, child_shm);
            }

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
                    match unpack_msg::<DesktopPacket>(&msg).and_then(|p| p.damage()) {
                        Some(r) => comp.present_damage(&mut fb_canvas, child_shm, r),
                        None => comp.composite_and_present(&mut fb_canvas, child_shm),
                    }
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
                    if let Some((kind, ch)) = comp.pending_app_key.take() {
                        let mut pkt = DesktopPacket::empty();
                        pkt.key_kind = kind as u8;
                        pkt.key_ch = ch;
                        reply_pkt_fn(msg.reply_port, &pkt);
                        continue;
                    }

                    let mut pkt = DesktopPacket::empty();
                    match comp.poll_unified_key(&mut fb_canvas, child_shm) {
                        PollOutcome::Key(kind, ch) => {
                            pkt.key_kind = kind as u8;
                            pkt.key_ch = ch;
                        }
                        PollOutcome::Pointer(kind, x, y, buttons) => {
                            pkt.key_kind = kind as u8;
                            pkt.key_ch = buttons;
                            pkt.set_pointer_xy(x, y);
                        }
                        PollOutcome::SwitchApp(target, arg) => {
                            next_len = copy_path(&mut next_exec, target);
                            next_arg = arg;
                            session_done = true;
                            // Tell the app to exit: we are about to `wait_pid` on it and will
                            // not serve its requests any more (it used to block forever).
                            pkt.key_kind = KeyCode::SessionEnd as u8;
                        }
                        PollOutcome::Power(is_reboot) => {
                            reply_pkt_fn(msg.reply_port, &pkt);
                            comp.execute_power(&mut fb_canvas, uart, audio, is_reboot);
                        }
                        PollOutcome::None => {}
                    }
                    reply_pkt_fn(msg.reply_port, &pkt);
                }
                MSG_DESKTOP_REFRESH_CFG => {
                    comp.cfg.load_from_vfs(vfs);
                    comp.apply_cursor_colors();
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
                MSG_DESKTOP_SET_MENU => {
                    if let Some(req) = unpack_msg::<DesktopPacket>(&msg) {
                        comp.apply_menu_packet(&req);
                    }
                    reply_pkt_fn(msg.reply_port, &DesktopPacket::empty());
                }
                MSG_DESKTOP_OPEN_MENU => {
                    comp.menu_open = !comp.menu_open;
                    comp.menu_sel = 0;
                    comp.menu_item_sel = 0;
                    comp.about_open = false;
                    comp.help_open = false;
                    comp.composite_and_present(&mut fb_canvas, child_shm);
                    reply_pkt_fn(msg.reply_port, &DesktopPacket::empty());
                }
                MSG_DESKTOP_CLIP_SET => {
                    if let Some(req) = unpack_msg::<DesktopPacket>(&msg) {
                        let off = req.arg as usize;
                        let total = (req.width as usize).min(CLIPBOARD_MAX);
                        if off == 0 {
                            clip_len = 0;
                        }
                        if off == clip_len && off < total {
                            let n = usize::from(req.text_len).min(64).min(total - off);
                            clip[off..off + n].copy_from_slice(&req.text[..n]);
                            clip_len = off + n;
                        }
                    }
                    reply_pkt_fn(msg.reply_port, &DesktopPacket::empty());
                }
                MSG_DESKTOP_CLIP_GET => {
                    let off = unpack_msg::<DesktopPacket>(&msg).map_or(0, |r| r.arg as usize);
                    let start = off.min(clip_len);
                    let end = (start + 64).min(clip_len);
                    let mut rep = DesktopPacket::with_text(&clip[start..end]);
                    rep.width = clip_len as u32;
                    rep.arg = start as u64;
                    reply_pkt_fn(msg.reply_port, &rep);
                }
                MSG_DESKTOP_POWER => {
                    let is_reboot = unpack_msg::<DesktopPacket>(&msg)
                        .is_some_and(|req| req.arg == POWER_CMD_REBOOT as u64);
                    reply_pkt_fn(msg.reply_port, &DesktopPacket::empty());
                    comp.execute_power(&mut fb_canvas, uart, audio, is_reboot);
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
        comp.apply_cursor_colors();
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

enum PollOutcome {
    None,
    Key(KeyCode, u8),
    /// Pointer event forwarded to the app: `(PointerClick | PointerDrag | PointerRelease, x, y,
    /// pointer_btn bits)`.
    Pointer(KeyCode, u32, u32, u8),
    SwitchApp(&'static str, u64),
    Power(bool),
}

struct CompositorState {
    fb_port: usize,
    fb_shm_id: u64,
    fb_w: usize,
    fb_h: usize,
    kbd_port: Option<usize>,
    blur_shm: Option<(u64, usize)>,
    cfg: OsConfig,
    caps: SysCaps,
    help_open: bool,
    about_open: bool,
    menu_open: bool,
    menu_sel: usize,
    menu_item_sel: usize,
    is_desktop: bool,
    app_menus: [AppMenuTab; MAX_APP_MENUS],
    pending_app_key: Option<(KeyCode, u8)>,
    last_clock_ms: u64,
    /// UPS / battery state from `svc.power`; `None` (no fuel gauge) hides the Topbar battery.
    battery: Option<PowerStatusPacket>,
    power_cap: Option<usize>,
    last_power_ms: u64,
    boot_banner_sent: bool,
    pointer: PointerTracker,
    cursor: CursorSprite,
    /// Becomes `true` after the first pointer report: the cursor stays hidden for keyboard-only setups.
    pointer_seen: bool,
    /// Buttons whose press was delivered to the app: drags / releases are forwarded until released.
    app_drag_btn: u8,
    /// On-screen USB diagnostics shown while no keyboard / mouse is bound (`svc.kbd` `MSG_KBD_DIAG`).
    usb_diag: UsbDiag,
    /// Frame canvas mapping (`fb_w * fb_h * 4` bytes), also sampled by the GPU.
    fb_va: usize,
    /// `svc.gpu` while it draws the frames; `None` = `drv-fb` copies them.
    gpu: Cell<Option<usize>>,
    /// `svc.gpu` was found (it registers only after its self-tests).
    gpu_checked: bool,
}

const USB_DIAG_MAX: usize = 24;

struct UsbDiag {
    show: bool,
    /// Opened from the system menu: shown even when input devices are bound.
    pinned: bool,
    /// Signature of an auto-shown log the user closed (stays hidden until the log changes).
    dismissed_sig: Option<u32>,
    /// `true` when a keyboard is bound (header text only).
    has_kbd: bool,
    /// `true` when a pointer is bound (header text only).
    has_ptr: bool,
    last_poll_ms: u64,
    sig: u32,
    count: usize,
    lines: [[u8; 64]; USB_DIAG_MAX],
    lens: [u8; USB_DIAG_MAX],
}

impl UsbDiag {
    const fn new() -> Self {
        Self {
            show: false,
            pinned: false,
            dismissed_sig: None,
            has_kbd: false,
            has_ptr: false,
            last_poll_ms: 0,
            sig: 0,
            count: 0,
            lines: [[0; 64]; USB_DIAG_MAX],
            lens: [0; USB_DIAG_MAX],
        }
    }

    fn line(&self, i: usize) -> &str {
        core::str::from_utf8(&self.lines[i][..usize::from(self.lens[i])]).unwrap_or("")
    }
}

/// Bounding box of two rectangles `(x, y, w, h)`.
fn rect_union(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let x0 = a.0.min(b.0);
    let y0 = a.1.min(b.1);
    let x1 = (a.0 + a.2).max(b.0 + b.2);
    let y1 = (a.1 + a.3).max(b.1 + b.3);
    (x0, y0, x1 - x0, y1 - y0)
}

/// `true` when one bounding box of `a` and `b` is cheaper than two separate flushes.
fn rects_near(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    let u = rect_union(a, b);
    u.2 * u.3 <= 2 * (a.2 * a.3 + b.2 * b.3)
}

/// Queries one `MSG_KBD_DIAG` line from `svc.kbd`.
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

impl CompositorState {
    fn new(
        fb_port: usize,
        (fb_shm_id, fb_va): (u64, usize),
        fb_w: usize,
        fb_h: usize,
        cfg: OsConfig,
        caps: SysCaps,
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
            caps,
            help_open: false,
            about_open: false,
            menu_open: false,
            menu_sel: 0,
            menu_item_sel: 0,
            is_desktop: false,
            app_menus: [const { AppMenuTab::empty() }; MAX_APP_MENUS],
            pending_app_key: None,
            last_clock_ms: libdelta::uptime_ms(),
            battery: None,
            power_cap: None,
            last_power_ms: 0,
            boot_banner_sent: false,
            pointer: PointerTracker::new((fb_w / 2) as i32, (fb_h / 2) as i32),
            cursor: CursorSprite::new(),
            pointer_seen: false,
            app_drag_btn: 0,
            usb_diag: UsbDiag::new(),
            fb_va,
            gpu: Cell::new(None),
            gpu_checked: false,
        }
    }

    fn clear_menus(&mut self) {
        self.app_menus = [const { AppMenuTab::empty() }; MAX_APP_MENUS];
    }

    fn active_menu_tabs(&self) -> usize {
        self.app_menus.iter().filter(|m| m.active).count()
    }

    fn apply_menu_packet(&mut self, pkt: &DesktopPacket) {
        if pkt.reserved == 0 {
            self.clear_menus();
            return;
        }
        let slot = usize::from(pkt.reserved - 1);
        if slot >= MAX_APP_MENUS {
            return;
        }
        let txt = pkt.text_str().as_bytes();
        let tab = &mut self.app_menus[slot];
        if pkt.key_kind == 1 {
            let n = txt.len().min(tab.title.len());
            tab.title = [0; 20];
            tab.title[..n].copy_from_slice(&txt[..n]);
            tab.title_len = n;
            tab.active = n > 0;
            tab.item_count = 0;
        } else if tab.item_count < MAX_MENU_ITEMS && !txt.is_empty() {
            let idx = tab.item_count;
            let n = txt.len().min(MAX_MENU_LABEL);
            tab.items[idx].action_id = pkt.arg as u8;
            tab.items[idx].label = [0; MAX_MENU_LABEL];
            tab.items[idx].label[..n].copy_from_slice(&txt[..n]);
            tab.items[idx].len = n;
            tab.item_count += 1;
        }
    }

    fn sys_menu_count(&self) -> usize {
        if self.is_desktop { 5 } else { 4 }
    }

    fn sys_menu_entry(&self, idx: usize) -> (&'static str, u8) {
        let lang = self.cfg.lang;
        if self.is_desktop {
            match idx {
                0 => (tr(lang, "Open Start", "Otworz Start"), SYS_ACT_PRIMARY),
                1 => (
                    tr(
                        lang,
                        "About Hollow Star OS Deck",
                        "O systemie Hollow Star OS Deck",
                    ),
                    SYS_ACT_ABOUT,
                ),
                2 => (
                    tr(lang, "1st Setup Wizard", "Kreator 1st Setup"),
                    SYS_ACT_SETUP,
                ),
                3 => (
                    tr(lang, "Reboot / Reset", "Uruchom ponownie"),
                    SYS_ACT_REBOOT,
                ),
                _ => (tr(lang, "Shut Down", "Wylacz"), SYS_ACT_SHUTDOWN),
            }
        } else {
            match idx {
                0 => (
                    tr(lang, "Return to Desktop", "Wroc na Pulpit"),
                    SYS_ACT_PRIMARY,
                ),
                1 => (
                    tr(
                        lang,
                        "About Hollow Star OS Deck",
                        "O systemie Hollow Star OS Deck",
                    ),
                    SYS_ACT_ABOUT,
                ),
                2 => (
                    tr(lang, "Reboot / Reset", "Uruchom ponownie"),
                    SYS_ACT_REBOOT,
                ),
                _ => (tr(lang, "Shut Down", "Wylacz"), SYS_ACT_SHUTDOWN),
            }
        }
    }

    fn dropdown_len(&self, tab_idx: usize) -> usize {
        if tab_idx == 0 {
            self.sys_menu_count()
        } else {
            let slot = tab_idx - 1;
            self.app_menus.get(slot).map(|t| t.item_count).unwrap_or(0)
        }
    }

    /// Frosted blur radius from the Settings slider (`os.cfg` `blur=`).
    fn blur_r(&self) -> usize {
        usize::from(self.cfg.blur)
    }

    fn blur_scratch(&self) -> Option<&'static mut [u32]> {
        if self.cfg.blur == 0 {
            return None;
        }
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
        self.fb_va = new_va;
        self.fb_w = nw;
        self.fb_h = nh;
        let _ = libdelta::shm_unmap(old_fb_shm);
        self.allow_gpu();
        self.blur_shm = libdelta::shm_create(new_bytes).ok();

        self.cursor.forget();
        self.pointer.x = self.pointer.x.min(nw as i32 - 1);
        self.pointer.y = self.pointer.y.min(nh as i32 - 1);
        // SAFETY: `new_va` maps `nw * nh * 4` writable bytes owned by the compositor.
        *fb_canvas = unsafe { Canvas::from_shm(new_va, nw, nh) };
        fb_canvas.clear(BG);
        self.flush_fb(self.cfg.brightness);
        0
    }

    /// Lets `svc.gpu` sample the current frame canvas; gives the GPU up if that fails.
    fn allow_gpu(&self) {
        if let Some(gpu) = self.gpu.get()
            && libdelta::shm_allow_port(self.fb_shm_id, gpu).is_err()
        {
            self.gpu.set(None);
        }
    }

    /// Presents the canvas with the GPU. `false` = not done, `drv-fb` has to copy it (small
    /// damage, no GPU, or the GPU failed and is not used any more).
    fn present_gpu(&self, brightness: u8, dirty: [u16; 4]) -> bool {
        let Some(gpu) = self.gpu.get() else {
            return false;
        };
        let (w, h) = (self.fb_w as u32, self.fb_h as u32);
        let full = dirty[2] == 0 || dirty[3] == 0;
        if !full && i32::from(dirty[2]) * i32::from(dirty[3]) < GPU_MIN_PIXELS {
            return false;
        }
        let Some(t) = gpu::cl::TileRect::covering(dirty, w, h) else {
            return true;
        };
        let px = |tile: u32, max: u32| (tile * gpu::cl::TILE_SIZE).min(max) as usize;
        let (x0, y0, x1, y1) = (px(t.x0, w), px(t.y0, h), px(t.x1, w), px(t.y1, h));
        let stride = self.fb_w * 4;
        // SAFETY: `fb_va` maps `fb_w * fb_h * 4` bytes and the rectangle is clipped to the frame.
        unsafe {
            libdelta::cache_clean_rect(
                self.fb_va + y0 * stride + x0 * 4,
                stride,
                (x1 - x0) * 4,
                y1 - y0,
            );
        }
        let mut pkt = GpuComposePacket {
            width: w as u16,
            height: h as u16,
            dirty,
            brightness,
            count: 1,
            ..GpuComposePacket::default()
        };
        pkt.layers[0] = GpuLayer {
            shm_id: self.fb_shm_id as u32,
            w: w as u16,
            h: h as u16,
            opacity: 255,
            ..GpuLayer::default()
        };
        if libdelta::gpu_compose(gpu, &pkt).is_err() {
            libdelta::print("[el0/compositor] GPU frame failed - using the CPU renderer\n");
            self.gpu.set(None);
            return false;
        }
        true
    }

    /// Picks the frame renderer once `svc.gpu` has finished its self-tests, and logs it.
    fn select_renderer(&mut self, uart: usize) {
        if self.gpu_checked {
            return;
        }
        let Ok(cap) = libdelta::service_lookup(libdelta_ui::delta_abi::SVC_GPU) else {
            return;
        };
        self.gpu_checked = true;
        let info = libdelta::gpu_info(cap).unwrap_or_default();
        if info.renderer == RENDERER_V3D {
            self.gpu.set(Some(cap));
            self.allow_gpu();
        }
        log_dwm_renderer(uart, &info);
    }

    fn flush_fb(&self, brightness: u8) {
        self.flush_fb_rect(brightness, None);
    }

    /// Presents the framebuffer canvas; `Some((x, y, w, h))` limits the copy to that rectangle.
    fn flush_fb_rect(&self, brightness: u8, rect: Option<(i32, i32, i32, i32)>) {
        let dirty = match rect {
            Some((x, y, w, h)) => {
                let x0 = x.clamp(0, self.fb_w as i32);
                let y0 = y.clamp(0, self.fb_h as i32);
                let x1 = (x + w).clamp(0, self.fb_w as i32);
                let y1 = (y + h).clamp(0, self.fb_h as i32);
                if x1 <= x0 || y1 <= y0 {
                    return;
                }
                [x0 as u16, y0 as u16, (x1 - x0) as u16, (y1 - y0) as u16]
            }
            None => [0; 4],
        };
        let had_gpu = self.gpu.get().is_some();
        if self.present_gpu(brightness, dirty) {
            return;
        }
        // A GPU job that just failed may have left half-drawn tiles: repaint everything.
        let dirty = if had_gpu && self.gpu.get().is_none() {
            [0; 4]
        } else {
            dirty
        };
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
            dirty,
        };
        let req = pack_msg(MSG_FB_PRESENT, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.fb_port, &req, &mut reply);
    }

    /// First-boot `/user` growth on a Raspberry Pi: if the SD card has at least
    /// [`GROW_MIN_FREE_SECTORS`] unpartitioned after `/user` (an image flashed onto a bigger
    /// card), grow the partition and its DeltaFS volume to the end of the card in steps with a
    /// progress bar on the boot screen, then reboot. Any error leaves the old size and boots on.
    /// Refreshes [`Self::battery`] from `svc.power`; returns `true` when the Topbar must redraw.
    fn poll_battery(&mut self) -> bool {
        if self.power_cap.is_none() {
            // `drv-power` only runs on boards with a HAT I2C bus; keep looking until it registers.
            self.power_cap = libdelta::service_lookup(SVC_POWER).ok();
        }
        let now = self.power_cap.and_then(|cap| {
            libdelta::power_status(cap)
                .ok()
                .filter(|st| st.present != 0)
        });
        let changed = match (self.battery, now) {
            (Some(a), Some(b)) => a.percent != b.percent || a.flags != b.flags,
            (None, None) => false,
            _ => true,
        };
        self.battery = now;
        changed
    }

    /// Records the last `/user` growth (`os.cfg` `grow_st` / `grow_from` / `grow_to`) for
    /// Settings > System Diagnostics.
    fn record_growth(&mut self, vfs: usize, state: u8, from_mib: u32) {
        self.cfg.grow_state = state;
        self.cfg.grow_from_mib = from_mib;
        self.cfg.grow_to_mib = user_partition_mib(vfs);
        self.cfg.save_to_vfs(vfs);
    }

    fn maybe_grow_user_partition(&mut self, c: &mut Canvas, vfs: usize, uart: usize) {
        if !self.caps.board_name_str().contains("Raspberry Pi") {
            return;
        }
        let Ok((card, end)) = libdelta::vfs_user_grow_info(vfs) else {
            return;
        };
        let grow = end != 0 && card > end && card - end >= GROW_MIN_FREE_SECTORS;
        let mut line = [0u8; 120];
        let mut w = libdelta_ui::BufWriter::new(&mut line);
        w.str("[el0/compositor] SD card ");
        w.u32((card / 2048) as u32);
        w.str(" MiB, /user ends at ");
        w.u32((end / 2048) as u32);
        w.str(if grow {
            " MiB -> growing /user\n"
        } else {
            " MiB -> no growth needed\n"
        });
        libdelta::print_via(uart, w.as_str());
        if !grow {
            return;
        }
        libdelta::print_via(
            uart,
            "[el0/compositor] Growing /user to the end of the SD card...\n",
        );
        let lang = self.cfg.lang;
        let mib = |sectors: u64| (sectors / 2048) as u32;
        let (start_mib, card_mib) = (mib(end), mib(card));
        let user_before_mib = user_partition_mib(vfs);
        for step in 0..=GROW_STEPS {
            let done = u64::from(step);
            let target = end + (card - end) * done / u64::from(GROW_STEPS);
            if step > 0 && libdelta::vfs_expand_user(vfs, target).is_err() {
                self.draw_grow_screen(
                    c,
                    step * 100 / GROW_STEPS,
                    tr(
                        lang,
                        "Could not grow /user - starting with the current size",
                        "Nie udalo sie powiekszyc /user - start z obecnym rozmiarem",
                    ),
                    start_mib,
                    card_mib,
                    true,
                );
                libdelta::print_via(uart, "[el0/compositor] /user growth failed\n");
                self.record_growth(vfs, libdelta_ui::i18n::GROW_FAILED, user_before_mib);
                sleep_ms(2_500);
                return;
            }
            self.draw_grow_screen(
                c,
                step * 100 / GROW_STEPS,
                tr(
                    lang,
                    "Expanding /user to use the whole SD card - do not power off",
                    "Rozszerzanie /user na cala karte SD - nie wylaczaj zasilania",
                ),
                start_mib,
                card_mib,
                false,
            );
        }
        self.draw_grow_screen(
            c,
            100,
            tr(
                lang,
                "Done - restarting...",
                "Gotowe - ponowne uruchamianie...",
            ),
            start_mib,
            card_mib,
            false,
        );
        self.record_growth(vfs, libdelta_ui::i18n::GROW_OK, user_before_mib);
        libdelta::print_via(uart, "[el0/compositor] /user grown; rebooting\n");
        sleep_ms(1_200);
        libdelta::reboot();
    }

    fn draw_grow_screen(
        &self,
        c: &mut Canvas,
        percent: u32,
        status: &str,
        from_mib: u32,
        to_mib: u32,
        failed: bool,
    ) {
        let cx = (self.fb_w / 2) as i32;
        let cy = (self.fb_h / 2) as i32 - 22;
        c.set_origin(0, 0);
        c.clear(BG);
        c.fill_rect_alpha(cx - 84, cy - 52, 168, 104, 0x001E_2942, 90);
        c.draw_arc_star(cx, cy, 38, ACCENT_YELLOW, ACCENT_AMBER);
        c.draw_text_centered(cx, cy + 44, "HOLLOW STAR OS DECK", TEXT, 1);

        let bar_w = 280i32;
        let bar_x = cx - bar_w / 2;
        let bar_y = cy + 72;
        c.draw_arc_box(
            bar_x,
            bar_y,
            bar_w,
            10,
            ArcSharpStyle::cyberdeck_card(),
            PANEL,
            BORDER,
            BORDER,
        );
        let fill_w = (bar_w - 4) * percent.min(100) as i32 / 100;
        if fill_w > 0 {
            c.fill_gradient_h(bar_x + 2, bar_y + 2, fill_w, 6, ACCENT_YELLOW, ACCENT_AMBER);
        }
        let mut line = [0u8; 64];
        let mut w = BufWriter::new(&mut line);
        w.str("/user: ");
        w.u32(from_mib);
        w.str(" MiB -> ");
        w.u32(to_mib);
        w.str(" MiB   ");
        w.u32(percent.min(100));
        w.str("%");
        c.draw_text_centered(cx, bar_y + 20, w.as_str(), MUTED, 1);
        c.draw_text_centered(
            cx,
            bar_y + 42,
            status,
            if failed { WARN_RED } else { TEXT },
            1,
        );
        self.flush_fb(self.cfg.brightness);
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
            c.fill_rect_alpha(cx - 84, cy - 52, 168, 104, 0x001E_2942, 90);
            let r = 24 + (14 * prog) / 255;
            c.draw_arc_star(cx, cy, r, ACCENT_YELLOW, ACCENT_AMBER);
            c.draw_text_centered(cx, cy + 44, "HOLLOW STAR OS DECK", TEXT, 1);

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

    fn execute_power(&self, c: &mut Canvas, uart: usize, audio: usize, is_reboot: bool) -> ! {
        let lang = self.cfg.lang;
        let cx = (self.fb_w / 2) as i32;
        let cy = (self.fb_h / 2) as i32 - 16;

        c.set_origin(0, 0);
        c.clear(0x000A_0E19);
        let box_w = 340.min(self.fb_w as i32 - 32);
        let box_h = 156;
        let rect = Rect::new(cx - box_w / 2, cy - box_h / 2 + 12, box_w, box_h);
        if let Some(scratch) = self.blur_scratch() {
            c.draw_frosted_box(
                rect,
                ArcSharpStyle::modal(),
                self.blur_r(),
                PANEL,
                210,
                ACCENT_YELLOW,
                ACCENT_AMBER,
                scratch,
            );
        } else {
            c.draw_box(rect.x, rect.y, rect.w, rect.h, PANEL, ACCENT_YELLOW);
        }
        c.draw_arc_star(cx, rect.y + 42, 16, ACCENT_YELLOW, ACCENT_AMBER);
        draw_power_icon(
            c,
            cx - 6,
            rect.y + 68,
            if is_reboot { ACCENT_AMBER } else { WARN_RED },
        );
        let title = if is_reboot {
            tr(
                lang,
                "Rebooting Hollow Star OS Deck...",
                "Restartowanie systemu...",
            )
        } else {
            tr(
                lang,
                "Shutting down Hollow Star OS Deck...",
                "Wylaczanie systemu Hollow Star OS Deck...",
            )
        };
        c.draw_text_centered(cx, rect.y + 94, title, TEXT, 1);
        let sub = if is_reboot {
            tr(
                lang,
                "DeltaFS synced. Resetting SoC.",
                "DeltaFS zapisany. Reset SoC.",
            )
        } else {
            tr(
                lang,
                "DeltaFS synced. Safe to power off.",
                "DeltaFS zapisany. Mozna odlaczyc zasilanie.",
            )
        };
        c.draw_text_centered(cx, rect.y + 118, sub, MUTED, 1);
        self.flush_fb(self.cfg.brightness);

        // Gentle descending chime
        for (freq, ms) in [(587u16, 65u16), (440, 80)] {
            let pkt = AudioPacket {
                shm_id: 0,
                frames_mixed: 0,
                sample_count: 0,
                freq_hz: freq,
                duration_ms: ms,
                volume: self.cfg.volume.max(15),
                route: self.cfg.audio_route,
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

        if is_reboot {
            libdelta::print_via(uart, "[boot] Reboot requested by user.\n");
            sleep_ms(120);
            libdelta::reboot();
        } else {
            libdelta::print_via(uart, "[boot] System halted safely. You may power off.\n");
            sleep_ms(120);
            libdelta::shutdown();
        }
    }

    /// Applies the configured cursor colour (system accent / white / black / cyan).
    fn apply_cursor_colors(&mut self) {
        self.cursor
            .set_colors(libdelta_ui::theme::cursor_colors(self.cfg.cursor));
    }

    /// Partial present of app damage `(x, y, w, h)`: copies only that rectangle from the app
    /// frame and flushes it. Falls back to a full composite when the Topbar or an overlay
    /// (menu, help, About, USB log) could overlap it.
    fn present_damage(
        &mut self,
        fb_canvas: &mut Canvas,
        child_shm: Option<(u64, usize)>,
        (x, y, w, h): (u32, u32, u32, u32),
    ) {
        let Some((_, app_va)) = child_shm else {
            return;
        };
        let x0 = (x as usize).min(self.fb_w);
        let y0 = (y as usize).min(self.fb_h);
        let x1 = (x as usize).saturating_add(w as usize).min(self.fb_w);
        let y1 = (y as usize).saturating_add(h as usize).min(self.fb_h);
        let overlay = self.menu_open || self.about_open || self.help_open || self.usb_diag.show;
        if overlay || y0 < BAR_H || x0 >= x1 || y0 >= y1 {
            self.composite_and_present(fb_canvas, child_shm);
            return;
        }
        fb_canvas.set_origin(0, 0);
        self.cursor.erase(fb_canvas);
        let fw = self.fb_w;
        // SAFETY: `app_va` was mapped and verified to hold at least `fb_w * fb_h * 4` bytes.
        let src = unsafe { core::slice::from_raw_parts(app_va as *const u32, fw * self.fb_h) };
        let dst = fb_canvas.pixels_mut();
        for row in y0..y1 {
            dst[row * fw + x0..row * fw + x1].copy_from_slice(&src[row * fw + x0..row * fw + x1]);
        }
        if self.pointer_seen {
            // Pixels outside the damage are restored and repainted identically.
            self.cursor.draw(fb_canvas, self.pointer.x, self.pointer.y);
        }
        self.flush_fb_rect(
            self.cfg.brightness,
            Some((x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32)),
        );
    }

    fn composite_and_present(&mut self, fb_canvas: &mut Canvas, child_shm: Option<(u64, usize)>) {
        fb_canvas.set_origin(0, 0);
        self.cursor.erase(fb_canvas);
        if let Some((_, app_va)) = child_shm {
            let copy_pixels = self.fb_w * self.fb_h;
            // SAFETY: `app_va` was mapped and verified to hold at least `fb_w * fb_h * 4` bytes.
            let src = unsafe { core::slice::from_raw_parts(app_va as *const u32, copy_pixels) };
            fb_canvas.pixels_mut()[..copy_pixels].copy_from_slice(src);
        }

        self.draw_persistent_topbar(fb_canvas);
        if self.menu_open {
            self.draw_panel_shadow(fb_canvas, self.dropdown_rect());
            self.draw_topbar_dropdown(fb_canvas);
        } else if self.about_open {
            self.draw_panel_shadow(fb_canvas, self.about_rect());
            self.draw_about_modal(fb_canvas);
        }
        if self.help_open {
            self.draw_panel_shadow(fb_canvas, self.help_rect());
            self.draw_help_overlay(fb_canvas);
        }
        if self.usb_diag.show {
            self.draw_usb_diag(fb_canvas);
        }
        if self.pointer_seen {
            self.cursor.forget();
            self.cursor.draw(fb_canvas, self.pointer.x, self.pointer.y);
        }

        self.flush_fb(self.cfg.brightness);
    }

    /// Persistent Topbar visible across Desktop and active applications:
    /// LEFT: `[★]` System Menu + active app contextual menus (`File`, `Edit`, `View`, ...) + `[F2]` hint;
    /// RIGHT: Time & Date, Battery, Wi-Fi/Ethernet `<..>`, Bluetooth.
    fn draw_persistent_topbar(&self, c: &mut Canvas) {
        let w = c.width;
        let bar_h = BAR_H as i32;

        if let Some(scratch) = self.blur_scratch() {
            c.blur_tinted(
                Rect::new(0, 0, w as i32, bar_h),
                self.blur_r().min(3),
                PANEL,
                200,
                scratch,
            );
        } else {
            c.fill_rect(0, 0, w as i32, bar_h, PANEL);
        }
        c.fill_gradient_h(0, bar_h - 1, w as i32, 1, ACCENT_YELLOW, BORDER);

        // LEFT side: [★] + active contextual menu tabs
        let mut lx = 10i32;
        let total_tabs = 1 + self.active_menu_tabs();
        for tab_idx in 0..total_tabs {
            let (item_w, title) = if tab_idx == 0 {
                (26, "*")
            } else {
                let t = self.app_menus[tab_idx - 1].title_str();
                (measure_ubuntu(t, 1) + 14, t)
            };
            let selected = self.menu_open && self.menu_sel == tab_idx;
            if selected {
                c.draw_arc_box(
                    lx,
                    4,
                    item_w,
                    bar_h - 8,
                    ArcSharpStyle::cyberdeck_card(),
                    PANEL_ALT,
                    ACCENT_YELLOW,
                    ACCENT_AMBER,
                );
            }
            if tab_idx == 0 {
                c.draw_arc_star(lx + item_w / 2, bar_h / 2, 7, ACCENT_YELLOW, ACCENT_AMBER);
            } else {
                c.draw_text(lx + 7, 7, title, if selected { ACCENT_AMBER } else { TEXT });
            }
            lx += item_w + 4;
        }
        if !self.menu_open && lx + 34 < (w as i32) / 2 {
            c.draw_text(lx + 4, 7, "[F2]", MUTED);
        }

        // RIGHT side: Bluetooth, Wi-Fi/Ethernet (<..>), Battery, Time & Date
        let mut rx = w as i32 - 10;

        rx -= libdelta_ui::icons::BLUETOOTH_ICON_W;
        // No Bluetooth stack yet, so it is never enabled: render the "off" (struck) badge.
        draw_bluetooth_icon(c, rx, 7, false);
        rx -= 8;

        rx -= 30;
        // No network driver/stack yet, so no link can be up: always render the "disconnected" state.
        draw_network_icon(c, rx, 7, self.caps.has_wifi != 0, false);
        rx -= 10;

        // Battery only when a UPS / fuel gauge answered on the HAT I2C bus (`drv-power`).
        if let Some(bat) = self.battery {
            let mut pct = [0u8; 8];
            let mut pw = BufWriter::new(&mut pct);
            pw.u32(u32::from(bat.percent));
            pw.str("%");
            if bat.flags & POWER_FLAG_CHARGING != 0 {
                pw.str("+");
            }
            let text_w = measure_ubuntu(pw.as_str(), 1);
            rx -= 23 + text_w;
            draw_battery_icon(c, rx, 8, bat.percent);
            let col = if bat.percent <= 20 {
                WARN_RED
            } else {
                OK_GREEN
            };
            c.draw_text(rx + 23, 7, pw.as_str(), col);
            rx -= 12;
        }

        let mut td = [0u8; 24];
        let mut tdw = BufWriter::new(&mut td);
        tdw.u32_pad2(u32::from(self.cfg.clock_hh));
        tdw.str(":");
        tdw.u32_pad2(u32::from(self.cfg.clock_mm));
        tdw.str("  ");
        tdw.u32_pad2(u32::from(self.cfg.date_day));
        tdw.str(".");
        tdw.u32_pad2(u32::from(self.cfg.date_month));
        c.draw_text_right(rx, 7, tdw.as_str(), TEXT);
    }

    fn menu_tab_width(&self, idx: usize) -> i32 {
        if idx == 0 {
            26
        } else {
            measure_ubuntu(self.app_menus[idx - 1].title_str(), 1) + 14
        }
    }

    /// Topbar tab (`0` = `★` system menu, `1..` = app menus) under screen point `(x, y)`.
    fn topbar_tab_at(&self, x: i32, y: i32) -> Option<usize> {
        if y < 0 || y >= BAR_H as i32 {
            return None;
        }
        let mut lx = 10i32;
        for idx in 0..1 + self.active_menu_tabs() {
            let w = self.menu_tab_width(idx);
            if x >= lx - 2 && x < lx + w + 2 {
                return Some(idx);
            }
            lx += w + 4;
        }
        None
    }

    const DROP_W: i32 = 216;
    const DROP_ROW_H: i32 = 28;

    fn dropdown_rect(&self) -> Rect {
        let count = self.dropdown_len(self.menu_sel).max(1);
        let drop_h = (count as i32) * Self::DROP_ROW_H + 12;
        let drop_x = self
            .menu_tab_left_x(self.menu_sel)
            .min(self.fb_w as i32 - Self::DROP_W - 8)
            .max(8);
        Rect::new(drop_x, BAR_H as i32 + 4, Self::DROP_W, drop_h)
    }

    /// Dropdown row index under `(x, y)` while a menu is open.
    fn dropdown_item_at(&self, x: i32, y: i32) -> Option<usize> {
        let r = self.dropdown_rect();
        if x < r.x || x >= r.x + r.w || y < r.y + 6 {
            return None;
        }
        let idx = ((y - r.y - 6) / Self::DROP_ROW_H) as usize;
        (idx < self.dropdown_len(self.menu_sel)).then_some(idx)
    }

    fn menu_tab_left_x(&self, target_idx: usize) -> i32 {
        let mut lx = 10i32;
        let total = 1 + self.active_menu_tabs();
        for idx in 0..total {
            if idx == target_idx {
                return lx;
            }
            let item_w = if idx == 0 {
                26
            } else {
                measure_ubuntu(self.app_menus[idx - 1].title_str(), 1) + 14
            };
            lx += item_w + 4;
        }
        10
    }

    fn draw_topbar_dropdown(&self, c: &mut Canvas) {
        let rect = self.dropdown_rect();
        let (drop_x, drop_y, drop_w, drop_h) = (rect.x, rect.y, rect.w, rect.h);
        let row_h = Self::DROP_ROW_H;

        if let Some(scratch) = self.blur_scratch() {
            c.draw_frosted_box(
                rect,
                ArcSharpStyle::modal(),
                self.blur_r(),
                PANEL,
                205,
                ACCENT_YELLOW,
                ACCENT_AMBER,
                scratch,
            );
        } else {
            c.draw_box(drop_x, drop_y, drop_w, drop_h, PANEL, ACCENT_YELLOW);
        }

        if self.menu_sel == 0 {
            let n = self.sys_menu_count();
            for i in 0..n {
                let (label, act_id) = self.sys_menu_entry(i);
                let ry = drop_y + 6 + (i as i32) * row_h;
                let sel = i == self.menu_item_sel;
                if sel {
                    c.fill_rect(drop_x + 6, ry, drop_w - 12, row_h - 2, PANEL_ALT);
                    c.fill_rect(drop_x + 6, ry + 4, 3, row_h - 10, ACCENT_YELLOW);
                }
                let text_col = if act_id == SYS_ACT_SHUTDOWN {
                    WARN_RED
                } else if sel {
                    ACCENT_AMBER
                } else {
                    TEXT
                };
                c.draw_text(drop_x + 16, ry + 5, label, text_col);
            }
        } else {
            let slot = self.menu_sel - 1;
            let tab = &self.app_menus[slot];
            if tab.item_count == 0 {
                c.draw_text(
                    drop_x + 16,
                    drop_y + 11,
                    tr(self.cfg.lang, "(No items)", "(Brak pozycji)"),
                    MUTED,
                );
                return;
            }
            for (i, item) in tab.items.iter().enumerate().take(tab.item_count) {
                let ry = drop_y + 6 + (i as i32) * row_h;
                let sel = i == self.menu_item_sel;
                if sel {
                    c.fill_rect(drop_x + 6, ry, drop_w - 12, row_h - 2, PANEL_ALT);
                    c.fill_rect(drop_x + 6, ry + 4, 3, row_h - 10, ACCENT_YELLOW);
                }
                c.draw_text(
                    drop_x + 16,
                    ry + 5,
                    item.as_str(),
                    if sel { ACCENT_AMBER } else { TEXT },
                );
            }
        }
    }

    fn about_rect(&self) -> Rect {
        let w = 360.min(self.fb_w as i32 - 40);
        let h = 160;
        Rect::new((self.fb_w as i32 - w) / 2, (self.fb_h as i32 - h) / 2, w, h)
    }

    fn draw_about_modal(&self, c: &mut Canvas) {
        let rect = self.about_rect();
        let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
        if let Some(scratch) = self.blur_scratch() {
            c.draw_frosted_box(
                rect,
                ArcSharpStyle::modal(),
                self.blur_r(),
                PANEL,
                205,
                ACCENT_YELLOW,
                ACCENT_AMBER,
                scratch,
            );
        } else {
            c.draw_box(x, y, w, h, PANEL, ACCENT_YELLOW);
        }
        c.draw_arc_star(x + w / 2, y + 34, 14, ACCENT_YELLOW, ACCENT_AMBER);
        c.draw_text_centered(
            x + w / 2,
            y + 60,
            concat!("Hollow Star OS Deck v", env!("CARGO_PKG_VERSION")),
            TEXT,
            1,
        );
        c.draw_text_centered(
            x + w / 2,
            y + 84,
            self.caps.board_name_str(),
            ACCENT_AMBER,
            1,
        );
        c.draw_text_centered(
            x + w / 2,
            y + 114,
            tr(
                self.cfg.lang,
                "[Esc / Enter] Close",
                "[Esc / Enter] Zamknij",
            ),
            MUTED,
            1,
        );
    }

    fn help_rect(&self) -> Rect {
        let w = 492.min(self.fb_w as i32 - 40);
        let h = 290.min(self.fb_h as i32 - 40);
        Rect::new((self.fb_w as i32 - w) / 2, (self.fb_h as i32 - h) / 2, w, h)
    }

    /// DWM: screen area touched by panel `r` including its drop shadow (below the Topbar).
    fn shadow_area(&self, r: Rect) -> Rect {
        let pad = SHADOW_SPREAD + 4;
        let x0 = (r.x - pad).max(0);
        let y0 = (r.y - pad).max(BAR_H as i32);
        let x1 = (r.x + r.w + pad).min(self.fb_w as i32);
        let y1 = (r.y + r.h + pad).min(self.fb_h as i32);
        Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
    }

    /// DWM: copies the app surface back into `area` of the frame (clears it without an app).
    fn restore_app_area(&self, c: &mut Canvas, child_shm: Option<(u64, usize)>, area: Rect) {
        let fw = self.fb_w;
        let x0 = area.x.clamp(0, fw as i32) as usize;
        let x1 = (area.x + area.w).clamp(0, fw as i32) as usize;
        let y0 = area.y.clamp(0, self.fb_h as i32) as usize;
        let y1 = (area.y + area.h).clamp(0, self.fb_h as i32) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let Some((_, app_va)) = child_shm else {
            c.fill_rect(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32, BG);
            return;
        };
        // SAFETY: `app_va` was mapped and verified to hold at least `fb_w * fb_h * 4` bytes.
        let src = unsafe { core::slice::from_raw_parts(app_va as *const u32, fw * self.fb_h) };
        let dst = c.pixels_mut();
        for row in y0..y1 {
            dst[row * fw + x0..row * fw + x1].copy_from_slice(&src[row * fw + x0..row * fw + x1]);
        }
    }

    /// DWM: soft drop shadow around panel `r` (pixels inside the panel are left alone).
    fn draw_panel_shadow(&self, c: &mut Canvas, r: Rect) {
        let (w, h) = (c.width, c.height);
        draw_soft_shadow(
            c.pixels_mut(),
            w,
            h,
            r,
            ArcSharpStyle::modal(),
            SHADOW_SPREAD,
            SHADOW_STRENGTH,
        );
    }

    /// DWM: unrolls the open dropdown from the Topbar, presenting only its area each frame.
    fn animate_menu_open(&mut self, fb_canvas: &mut Canvas, child_shm: Option<(u64, usize)>) {
        if !self.menu_open || child_shm.is_none() {
            return;
        }
        let r = self.dropdown_rect();
        let area = self.shadow_area(r);
        fb_canvas.set_origin(0, 0);
        self.cursor.erase(fb_canvas);
        let this = &*self;
        animate(MENU_ANIM_MS, Easing::OutCubic, |p| {
            this.restore_app_area(fb_canvas, child_shm, area);
            this.draw_topbar_dropdown(fb_canvas);
            let vis_h = lerp_q16(r.h.min(16), r.h, p);
            let cut = r.y + vis_h;
            this.restore_app_area(
                fb_canvas,
                child_shm,
                Rect::new(area.x, cut, area.w, area.y + area.h - cut),
            );
            this.draw_panel_shadow(fb_canvas, Rect::new(r.x, r.y, r.w, vis_h));
            this.flush_fb_rect(this.cfg.brightness, Some((area.x, area.y, area.w, area.h)));
        });
    }

    /// DWM: grows a modal panel from 60 % to its full size around its centre.
    fn animate_panel_grow(
        &mut self,
        fb_canvas: &mut Canvas,
        child_shm: Option<(u64, usize)>,
        r: Rect,
    ) {
        let area = self.shadow_area(r);
        fb_canvas.set_origin(0, 0);
        self.cursor.erase(fb_canvas);
        let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
        let this = &*self;
        animate(PANEL_ANIM_MS, Easing::OutCubic, |p| {
            this.restore_app_area(fb_canvas, child_shm, area);
            let w = lerp_q16(r.w * 3 / 5, r.w, p);
            let h = lerp_q16(r.h * 3 / 5, r.h, p);
            let cur = Rect::new(cx - w / 2, cy - h / 2, w, h);
            this.draw_panel_shadow(fb_canvas, cur);
            fb_canvas.draw_arc_box(
                cur.x,
                cur.y,
                cur.w,
                cur.h,
                ArcSharpStyle::modal(),
                PANEL,
                ACCENT_YELLOW,
                ACCENT_AMBER,
            );
            this.flush_fb_rect(this.cfg.brightness, Some((area.x, area.y, area.w, area.h)));
        });
    }

    fn draw_help_overlay(&self, c: &mut Canvas) {
        let lang = self.cfg.lang;
        let r = self.help_rect();
        if let Some(scratch) = self.blur_scratch() {
            c.draw_frosted_box(
                r,
                ArcSharpStyle::modal(),
                self.blur_r(),
                PANEL,
                195,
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
                "Quick Help [F1] - Keyboard & Mouse",
                "Pomoc [F1] - Klawiatura i Mysz",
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
                "Enter         : Open Start Menu / Launch App",
                "Enter         : Otworz Start / Uruchom",
            ),
            tr(
                lang,
                "P (Start Win) : Pin or Unpin App to Dock",
                "P (Okno Start): Przypnij / Odepnij w Docku",
            ),
            tr(
                lang,
                "Super (Win)   : Open Start from anywhere",
                "Super (Win)   : Otworz Start z dowolnego miejsca",
            ),
            tr(
                lang,
                "F2 (Anywhere) : Topbar System & Context Menus",
                "F2 (Wszedzie) : Menu Gornego Paska i Aplikacji",
            ),
            tr(
                lang,
                "Esc           : Close Window / Return to Desktop",
                "Esc           : Zamknij okno / Wroc na Pulpit",
            ),
            tr(
                lang,
                "Ctrl+S / N/F  : Notes shortcuts  |  [F1] Help",
                "Ctrl+S / N/F  : Skroty Notatek  |  [F1] Pomoc",
            ),
            tr(
                lang,
                "Mouse         : Click Dock/Start/Topbar, R-click = Pin",
                "Mysz          : Klik Dock/Start/Pasek, PPM = Przypnij",
            ),
        ] {
            c.draw_text(r.x + 22, y, line, TEXT);
            y += 25;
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
        c.draw_text_right(r.x + r.w - 18, r.y + 9, "Hollow Star OS Deck", CYAN);
    }

    fn poll_unified_key(
        &mut self,
        fb_canvas: &mut Canvas,
        child_shm: Option<(u64, usize)>,
    ) -> PollOutcome {
        self.refresh_usb_diag(fb_canvas, child_shm);
        if let Some(outcome) = self.poll_pointer(fb_canvas, child_shm) {
            return outcome;
        }
        let Some(key) = self.poll_raw_key() else {
            return PollOutcome::None;
        };

        if key.0 == KeyCode::F1 {
            self.help_open = !self.help_open;
            self.menu_open = false;
            self.about_open = false;
            if self.help_open {
                // Settle the frame without menus / About, then grow the panel over it.
                self.help_open = false;
                self.composite_and_present(fb_canvas, child_shm);
                self.help_open = true;
                self.animate_panel_grow(fb_canvas, child_shm, self.help_rect());
            }
            self.composite_and_present(fb_canvas, child_shm);
            return PollOutcome::None;
        }

        if self.help_open {
            if matches!(key.0, KeyCode::Esc | KeyCode::Enter) {
                self.help_open = false;
                self.composite_and_present(fb_canvas, child_shm);
            }
            return PollOutcome::None;
        }

        if self.about_open {
            if matches!(key.0, KeyCode::Esc | KeyCode::Enter | KeyCode::F2) {
                self.about_open = false;
                self.composite_and_present(fb_canvas, child_shm);
            }
            return PollOutcome::None;
        }

        if key.0 == KeyCode::Super {
            // SUPER: open Start (Launcher). On the desktop the Launcher toggles its Start window;
            // inside an app the session ends and the Launcher starts with Start open.
            self.menu_open = false;
            if self.is_desktop {
                self.composite_and_present(fb_canvas, child_shm);
                return PollOutcome::Key(KeyCode::MenuAction, DESKTOP_START_ACTION);
            }
            return PollOutcome::SwitchApp("/system/apps/Launcher.hsapp/exec", LAUNCHER_ARG_START);
        }

        if key.0 == KeyCode::F2 {
            self.menu_open = !self.menu_open;
            self.menu_sel = 0;
            self.menu_item_sel = 0;
            self.animate_menu_open(fb_canvas, child_shm);
            self.composite_and_present(fb_canvas, child_shm);
            return PollOutcome::None;
        }

        if self.menu_open {
            let tabs = 1 + self.active_menu_tabs();
            match key.0 {
                KeyCode::Left => {
                    self.menu_sel = (self.menu_sel + tabs - 1) % tabs;
                    self.menu_item_sel = 0;
                    self.composite_and_present(fb_canvas, child_shm);
                }
                KeyCode::Right => {
                    self.menu_sel = (self.menu_sel + 1) % tabs;
                    self.menu_item_sel = 0;
                    self.composite_and_present(fb_canvas, child_shm);
                }
                KeyCode::Up => {
                    let n = self.dropdown_len(self.menu_sel).max(1);
                    self.menu_item_sel = (self.menu_item_sel + n - 1) % n;
                    self.composite_and_present(fb_canvas, child_shm);
                }
                KeyCode::Down => {
                    let n = self.dropdown_len(self.menu_sel).max(1);
                    self.menu_item_sel = (self.menu_item_sel + 1) % n;
                    self.composite_and_present(fb_canvas, child_shm);
                }
                KeyCode::Esc | KeyCode::Tab => {
                    self.menu_open = false;
                    self.composite_and_present(fb_canvas, child_shm);
                }
                KeyCode::Enter => {
                    return self.activate_menu_item(fb_canvas, child_shm);
                }
                _ => {}
            }
            return PollOutcome::None;
        }

        PollOutcome::Key(key.0, key.1)
    }

    fn activate_menu_item(
        &mut self,
        fb_canvas: &mut Canvas,
        child_shm: Option<(u64, usize)>,
    ) -> PollOutcome {
        self.menu_open = false;
        if self.menu_sel == 0 {
            let (_, act_id) = self.sys_menu_entry(self.menu_item_sel);
            match act_id {
                SYS_ACT_PRIMARY => {
                    if self.is_desktop {
                        self.composite_and_present(fb_canvas, child_shm);
                        return PollOutcome::Key(KeyCode::MenuAction, DESKTOP_START_ACTION);
                    }
                    return PollOutcome::SwitchApp("/system/apps/Launcher.hsapp/exec", 0);
                }
                SYS_ACT_ABOUT => {
                    // Settle the frame without the closed menu, then grow the panel over it.
                    self.composite_and_present(fb_canvas, child_shm);
                    self.about_open = true;
                    self.animate_panel_grow(fb_canvas, child_shm, self.about_rect());
                    self.composite_and_present(fb_canvas, child_shm);
                    return PollOutcome::None;
                }
                SYS_ACT_SETUP => {
                    return PollOutcome::SwitchApp("/system/apps/Setup.hsapp/exec", 0);
                }
                SYS_ACT_REBOOT => {
                    return PollOutcome::Power(true);
                }
                SYS_ACT_SHUTDOWN => {
                    return PollOutcome::Power(false);
                }
                _ => {}
            }
        } else {
            let slot = self.menu_sel - 1;
            let tab = &self.app_menus[slot];
            if self.menu_item_sel < tab.item_count {
                let act_id = tab.items[self.menu_item_sel].action_id;
                self.composite_and_present(fb_canvas, child_shm);
                return PollOutcome::Key(KeyCode::MenuAction, act_id);
            }
        }
        self.composite_and_present(fb_canvas, child_shm);
        PollOutcome::None
    }

    /// Polls one `svc.kbd` pointer report: moves the cursor and resolves clicks / wheel steps.
    /// Returns `Some` when the report produced an outcome (including a consumed click).
    fn poll_pointer(
        &mut self,
        fb_canvas: &mut Canvas,
        child_shm: Option<(u64, usize)>,
    ) -> Option<PollOutcome> {
        let kbd = self.kbd_port?;
        let req = IpcMessage::new(MSG_KBD_POINTER);
        let mut reply = IpcMessage::new(0);
        libdelta::port_call(kbd, &req, &mut reply).ok()?;
        if reply.tag != MSG_KBD_ACK || reply.flags != 0 {
            return None;
        }
        let pkt = unpack_msg::<PointerPacket>(&reply)?;
        if pkt.flags & POINTER_FLAG_REPORT == 0 {
            return None;
        }

        let upd = self.pointer.apply(&pkt, self.fb_w, self.fb_h);
        if !self.pointer_seen || upd.moved {
            self.pointer_seen = true;
            fb_canvas.set_origin(0, 0);
            let old = self.cursor.bounds();
            self.cursor.draw(fb_canvas, self.pointer.x, self.pointer.y);
            // Flush only the old + new cursor rectangles (not the whole frame).
            let brightness = self.cfg.brightness;
            match (old, self.cursor.bounds()) {
                (Some(a), Some(b)) if rects_near(a, b) => {
                    self.flush_fb_rect(brightness, Some(rect_union(a, b)));
                }
                (a, b) => {
                    if a.is_some() {
                        self.flush_fb_rect(brightness, a);
                    }
                    if b.is_some() {
                        self.flush_fb_rect(brightness, b);
                    }
                }
            }
        }

        let (x, y) = (self.pointer.x, self.pointer.y);
        if self.app_drag_btn != 0 {
            let released = upd.released & self.app_drag_btn;
            if released != 0 {
                self.app_drag_btn &= !released;
                return Some(PollOutcome::Pointer(
                    KeyCode::PointerRelease,
                    x as u32,
                    y as u32,
                    released,
                ));
            }
            if upd.moved && upd.pressed == 0 {
                return Some(PollOutcome::Pointer(
                    KeyCode::PointerDrag,
                    x as u32,
                    y as u32,
                    self.app_drag_btn,
                ));
            }
        }
        if upd.pressed & pointer_btn::LEFT != 0 {
            let outcome = self.handle_left_click(fb_canvas, child_shm, x, y);
            if matches!(outcome, PollOutcome::Pointer(..)) {
                self.app_drag_btn |= pointer_btn::LEFT;
            }
            return Some(outcome);
        }
        if upd.pressed & (pointer_btn::RIGHT | pointer_btn::MIDDLE) != 0 {
            if self.help_open || self.about_open || self.menu_open {
                self.help_open = false;
                self.about_open = false;
                self.menu_open = false;
                self.composite_and_present(fb_canvas, child_shm);
                return Some(PollOutcome::None);
            }
            let btn = upd.pressed & (pointer_btn::RIGHT | pointer_btn::MIDDLE);
            self.app_drag_btn |= btn;
            return Some(PollOutcome::Pointer(
                KeyCode::PointerClick,
                x as u32,
                y as u32,
                btn,
            ));
        }
        if upd.wheel != 0 {
            if self.menu_open {
                let n = self.dropdown_len(self.menu_sel).max(1);
                self.menu_item_sel = if upd.wheel > 0 {
                    (self.menu_item_sel + n - 1) % n
                } else {
                    (self.menu_item_sel + 1) % n
                };
                self.composite_and_present(fb_canvas, child_shm);
                return Some(PollOutcome::None);
            }
            if self.help_open || self.about_open {
                return Some(PollOutcome::None);
            }
            return Some(PollOutcome::Key(KeyCode::Scroll, upd.wheel as u8));
        }
        None
    }

    fn handle_left_click(
        &mut self,
        fb_canvas: &mut Canvas,
        child_shm: Option<(u64, usize)>,
        x: i32,
        y: i32,
    ) -> PollOutcome {
        if self.usb_diag.show && (self.usb_diag.pinned || self.usb_diag_rect().contains(x, y)) {
            self.usb_diag.show = false;
            self.usb_diag.pinned = false;
            self.usb_diag.dismissed_sig = Some(self.usb_diag.sig);
            self.composite_and_present(fb_canvas, child_shm);
            return PollOutcome::None;
        }
        if self.help_open || self.about_open {
            self.help_open = false;
            self.about_open = false;
            self.composite_and_present(fb_canvas, child_shm);
            return PollOutcome::None;
        }
        if self.menu_open {
            if let Some(item) = self.dropdown_item_at(x, y) {
                self.menu_item_sel = item;
                return self.activate_menu_item(fb_canvas, child_shm);
            }
            match self.topbar_tab_at(x, y) {
                Some(tab) if tab != self.menu_sel => {
                    self.menu_sel = tab;
                    self.menu_item_sel = 0;
                }
                _ => self.menu_open = false,
            }
            self.composite_and_present(fb_canvas, child_shm);
            return PollOutcome::None;
        }
        if let Some(tab) = self.topbar_tab_at(x, y) {
            self.menu_open = true;
            self.menu_sel = tab;
            self.menu_item_sel = 0;
            self.animate_menu_open(fb_canvas, child_shm);
            self.composite_and_present(fb_canvas, child_shm);
            return PollOutcome::None;
        }
        if y < BAR_H as i32 {
            // Status area (clock / battery / network) is informational for now.
            return PollOutcome::None;
        }
        PollOutcome::Pointer(KeyCode::PointerClick, x as u32, y as u32, pointer_btn::LEFT)
    }

    /// Every 1.5 s: if `drv-kbd` finished probing but bound no keyboard (or the log was opened
    /// from the system menu), fetch its enumeration log and show it on screen (users without a
    /// UART can photograph it). A click closes it until the log changes.
    fn refresh_usb_diag(&mut self, fb_canvas: &mut Canvas, child_shm: Option<(u64, usize)>) {
        let now = libdelta::uptime_ms();
        let pinned = self.usb_diag.pinned;
        if !pinned && (now < 4_000 || now.saturating_sub(self.usb_diag.last_poll_ms) < 1_500) {
            return;
        }
        self.usb_diag.last_poll_ms = now;
        let Some(kbd) = self.kbd_port else {
            return;
        };
        let Some(head) = query_usb_diag(kbd, 0) else {
            return;
        };
        self.usb_diag.has_kbd = head.flags & KBD_DIAG_KEYBOARD != 0;
        self.usb_diag.has_ptr = head.flags & KBD_DIAG_POINTER != 0;
        let no_kbd = !self.usb_diag.has_kbd && head.flags & KBD_DIAG_PROBED != 0;
        if !no_kbd && !pinned {
            if self.usb_diag.show {
                self.usb_diag.show = false;
                self.composite_and_present(fb_canvas, child_shm);
            }
            return;
        }
        let count = usize::from(head.count).min(USB_DIAG_MAX);
        let mut sig = count as u32;
        for i in 0..count {
            let pkt = if i == 0 {
                head
            } else {
                match query_usb_diag(kbd, i as u8) {
                    Some(p) => p,
                    None => break,
                }
            };
            let n = usize::from(pkt.len).min(64);
            self.usb_diag.lines[i] = [0; 64];
            self.usb_diag.lines[i][..n].copy_from_slice(&pkt.text[..n]);
            self.usb_diag.lens[i] = n as u8;
            for &b in &pkt.text[..n] {
                sig = sig.wrapping_mul(31).wrapping_add(u32::from(b));
            }
        }
        self.usb_diag.count = count;
        if !pinned && self.usb_diag.dismissed_sig == Some(sig) {
            return;
        }
        if !self.usb_diag.show || sig != self.usb_diag.sig {
            self.usb_diag.show = true;
            self.usb_diag.sig = sig;
            self.composite_and_present(fb_canvas, child_shm);
        }
    }

    const USB_DIAG_LINE_H: i32 = 15;

    /// Visible log rows and the overlay rectangle (bottom of the screen).
    fn usb_diag_rect(&self) -> Rect {
        let max_rows =
            ((self.fb_h as i32 - BAR_H as i32 - 70) / Self::USB_DIAG_LINE_H).max(4) as usize;
        let rows = self.usb_diag.count.min(max_rows);
        let h = rows as i32 * Self::USB_DIAG_LINE_H + 52;
        let w = self.fb_w as i32 - 16;
        Rect::new(8, self.fb_h as i32 - h - 8, w, h)
    }

    fn draw_usb_diag(&self, c: &mut Canvas) {
        let lang = self.cfg.lang;
        let line_h = Self::USB_DIAG_LINE_H;
        let r = self.usb_diag_rect();
        let rows = ((r.h - 52) / line_h).max(0) as usize;
        let skip = self.usb_diag.count - rows.min(self.usb_diag.count);
        let (w, h, y) = (r.w, r.h, r.y);
        let ok = self.usb_diag.has_kbd && self.usb_diag.has_ptr;
        let frame = if ok { ACCENT_AMBER } else { WARN_RED };
        c.fill_rect_alpha(8, y, w, h, 0x0008_0B14, 232);
        c.draw_rect(8, y, w, h, frame);
        let title = match (self.usb_diag.has_kbd, self.usb_diag.has_ptr) {
            (false, false) => tr(
                lang,
                "USB: no keyboard / mouse detected - diagnostic log (photo for bug report)",
                "USB: brak klawiatury / myszy - log diagnostyczny (zrob zdjecie do zgloszenia)",
            ),
            (false, true) => tr(
                lang,
                "USB: no keyboard detected - diagnostic log (photo; click to close)",
                "USB: brak klawiatury - log diagnostyczny (zdjecie; klik zamyka)",
            ),
            _ => tr(
                lang,
                "USB diagnostic log (click to close)",
                "Log diagnostyczny USB (klik zamyka)",
            ),
        };
        c.draw_text(20, y + 8, title, frame);
        let mut ly = y + 30;
        for i in skip..self.usb_diag.count {
            c.draw_mono_text(20, ly, self.usb_diag.line(i), TEXT);
            ly += line_h;
        }
        c.draw_text_right(
            w - 6,
            y + h - 20,
            concat!("drv-kbd / v", env!("CARGO_PKG_VERSION")),
            MUTED,
        );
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
        dirty: [0; 4],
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

/// Size of the `/user` MBR partition in MiB (`0` if unknown).
fn user_partition_mib(vfs: usize) -> u32 {
    libdelta::vfs_sd_layout(vfs).map_or(0, |l| {
        l.parts
            .iter()
            .find(|p| p.role == libdelta_ui::delta_abi::sd_role::USER)
            .map_or(0, |p| p.sectors / 2048)
    })
}

/// Logs which path composes DWM frames (`svc.gpu`; the CPU renderer when no V3D is usable).
fn log_dwm_renderer(uart: usize, info: &gpu::GpuInfoPacket) {
    let mut line = [0u8; 200];
    let mut w = BufWriter::new(&mut line);
    w.str("[el0/compositor] DWM renderer: ");
    w.str(libdelta_ui::delta_abi::gpu::renderer_name(info.renderer));
    if info.present != 0 {
        w.str(" (V3D detected: ");
        w.u32(info.qpus());
        w.str(" QPUs, HW fill ");
        w.str(libdelta_ui::delta_abi::gpu::test_status_name(
            info.fill_status,
        ));
        w.str(", QPU blend ");
        w.str(libdelta_ui::delta_abi::gpu::test_status_name(
            info.blend_status,
        ));
        w.str(")\n");
    } else {
        w.str(" (no V3D - software fallback)\n");
    }
    libdelta::print_via(uart, w.as_str());
}
