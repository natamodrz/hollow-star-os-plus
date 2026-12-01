#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Hollow Star OS+ Desktop Wallpaper, Bottom-Left Start Dock & Centered Start Window
//! (`/system/apps/Launcher.hsapp/exec`).
//!
//! Layout:
//! - Clean Desktop wallpaper with ONLY a **large clock** centered near the top and **date** below it.
//! - Global **Topbar** is rendered persistently on top by `compositor` (`svc.desktop`):
//!   - Left: `[★ Logo]` + contextual menus (`File`/`Plik`, `Edit`/`Edycja`, `View`/`Widok`).
//!   - Right: time & date, battery level, Wi-Fi/Ethernet (`<..>`), Bluetooth.
//! - **Dock** in the **bottom-left corner** with frosted glass blur: `[★ Start]` + `{pinned apps}`.
//! - **Start Window** opens **centered in a small frosted-blur window** with smooth animation.
//! - **Mouse:** left-click Dock slots / Start tiles to open, right-click a Start tile to pin/unpin,
//!   click outside the Start window to close it.

use libdelta_ui::delta_abi::{KeyCode, SVC_VFS, pointer_btn};
use libdelta_ui::gfx::{
    ACCENT_AMBER, ACCENT_YELLOW, BAR_H, BG, BORDER, CYAN, Canvas, MUTED, PANEL, PANEL_ALT, TEXT,
};
use libdelta_ui::{
    ArcSharpStyle, BufWriter, CornerStyle, DesktopClient, IconKind, InputEvent, Lang, OsConfig,
    Rect, draw_launcher_grid_icon, draw_rich_icon, ease_out_cubic, measure_ubuntu, sleep_ms, tr,
};

struct AppEntry {
    key_hint: &'static str,
    en: &'static str,
    pl: &'static str,
    icon: IconKind,
    exec_path: &'static str,
    arg: u64,
}

const APPS: [AppEntry; 10] = [
    AppEntry {
        key_hint: "1",
        en: "Terminal",
        pl: "Terminal",
        icon: IconKind::Terminal,
        exec_path: "/system/apps/Terminal.hsapp/exec",
        arg: 0,
    },
    AppEntry {
        key_hint: "2",
        en: "Sys Info",
        pl: "System",
        icon: IconKind::SysInfo,
        exec_path: "/system/apps/Apps.hsapp/exec",
        arg: 0,
    },
    AppEntry {
        key_hint: "3",
        en: "Notes .md",
        pl: "Notatki .md",
        icon: IconKind::Notes,
        exec_path: "/system/apps/Apps.hsapp/exec",
        arg: 1,
    },
    AppEntry {
        key_hint: "4",
        en: "Files",
        pl: "Pliki",
        icon: IconKind::Files,
        exec_path: "/system/apps/Apps.hsapp/exec",
        arg: 2,
    },
    AppEntry {
        key_hint: "5",
        en: "Media RT",
        pl: "Audio RT",
        icon: IconKind::Media,
        exec_path: "/system/apps/Apps.hsapp/exec",
        arg: 3,
    },
    AppEntry {
        key_hint: "6",
        en: "Calc",
        pl: "Kalkulator",
        icon: IconKind::Calc,
        exec_path: "/system/apps/Apps.hsapp/exec",
        arg: 4,
    },
    AppEntry {
        key_hint: "7",
        en: "Games",
        pl: "Gry",
        icon: IconKind::Games,
        exec_path: "/system/apps/Apps.hsapp/exec",
        arg: 5,
    },
    AppEntry {
        key_hint: "8",
        en: "Settings",
        pl: "Ustawienia",
        icon: IconKind::Settings,
        exec_path: "/system/apps/Apps.hsapp/exec",
        arg: 6,
    },
    AppEntry {
        key_hint: "9",
        en: "Hello .hsapp",
        pl: "Hello .hsapp",
        icon: IconKind::Hsapp,
        exec_path: "/system/apps/Hello.hsapp/exec",
        arg: 0,
    },
    AppEntry {
        key_hint: "0",
        en: "1st Setup",
        pl: "Konfiguracja",
        icon: IconKind::Setup,
        exec_path: "/system/apps/Setup.hsapp/exec",
        arg: 0,
    },
];

const ACT_NEW_TERM: u8 = 1;
const ACT_EXPLORER: u8 = 2;
const ACT_NEW_NOTE: u8 = 3;
const ACT_SETTINGS: u8 = 4;
const ACT_TOGGLE_LANG: u8 = 10;
const ACT_TOGGLE_START: u8 = 11;
const ACT_SYSINFO: u8 = 20;
const ACT_RESET_SETUP: u8 = 21;
const ACT_FROM_SYSTEM_START: u8 = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusArea {
    Dock,
    StartWindow,
}

fn register_desktop_menus(desktop: &DesktopClient, lang: Lang) {
    let file_lbl = tr(lang, "File", "Plik");
    let edit_lbl = tr(lang, "Edit", "Edycja");
    let view_lbl = tr(lang, "View", "Widok");

    let file_items = [
        (ACT_NEW_TERM, tr(lang, "New Terminal", "Nowy Terminal")),
        (ACT_EXPLORER, tr(lang, "File Explorer", "Menedzer Plikow")),
        (
            ACT_NEW_NOTE,
            tr(lang, "New Note (.md)", "Nowa Notatka (.md)"),
        ),
        (ACT_SETTINGS, tr(lang, "Settings", "Ustawienia")),
    ];
    let edit_items = [
        (ACT_TOGGLE_LANG, tr(lang, "Switch EN / PL", "Zmien EN / PL")),
        (ACT_TOGGLE_START, tr(lang, "Open Start", "Otworz Start")),
    ];
    let view_items = [
        (
            ACT_SYSINFO,
            tr(lang, "System Info", "Informacje o Systemie"),
        ),
        (
            ACT_RESET_SETUP,
            tr(lang, "Re-run 1st Setup", "Przywroc 1st Setup"),
        ),
    ];

    desktop.set_contextual_menus(&[
        (file_lbl, &file_items),
        (edit_lbl, &edit_items),
        (view_lbl, &view_items),
    ]);
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let Ok(mut desktop) = DesktopClient::connect() else {
        return 1;
    };
    let vfs = libdelta::wait_for_service(SVC_VFS);

    let mut cfg = OsConfig::defaults();
    cfg.load_from_vfs(vfs);
    register_desktop_menus(&desktop, cfg.lang);

    let blur_bytes = desktop.canvas.width * desktop.canvas.height * 4;
    let blur_shm = libdelta::shm_create(blur_bytes).ok();

    let mut state = DesktopUiState::new(cfg);
    let mut dirty = true;
    let mut last_clock_ms = libdelta::uptime_ms();

    loop {
        if dirty {
            render_scene(&mut desktop, &state, blur_shm, None);
            desktop.present();
            dirty = false;
        }

        let now = libdelta::uptime_ms();
        if now.saturating_sub(last_clock_ms) >= 60_000 {
            last_clock_ms = now;
            state.cfg.clock_mm = (state.cfg.clock_mm + 1) % 60;
            if state.cfg.clock_mm == 0 {
                state.cfg.clock_hh = (state.cfg.clock_hh + 1) % 24;
            }
            state.cfg.save_to_vfs(vfs);
            dirty = true;
            continue;
        }

        let (key, ch) = match desktop.poll_event() {
            None => {
                sleep_ms(16);
                continue;
            }
            Some(InputEvent::Key(key, ch)) => (key, ch),
            Some(InputEvent::Scroll(_)) => continue,
            Some(InputEvent::Click { x, y, buttons }) => {
                match handle_click(&mut desktop, &mut state, blur_shm, vfs, x, y, buttons) {
                    ClickResult::Launched => {
                        cleanup_blur(blur_shm);
                        return 0;
                    }
                    ClickResult::Redraw => dirty = true,
                    ClickResult::Ignored => {}
                }
                continue;
            }
        };

        if key == KeyCode::MenuAction {
            match ch {
                ACT_NEW_TERM => {
                    launch_app(&mut desktop, &state, blur_shm, 0);
                    cleanup_blur(blur_shm);
                    return 0;
                }
                ACT_NEW_NOTE => {
                    launch_app(&mut desktop, &state, blur_shm, 2);
                    cleanup_blur(blur_shm);
                    return 0;
                }
                ACT_EXPLORER => {
                    launch_app(&mut desktop, &state, blur_shm, 3);
                    cleanup_blur(blur_shm);
                    return 0;
                }
                ACT_SETTINGS => {
                    launch_app(&mut desktop, &state, blur_shm, 7);
                    cleanup_blur(blur_shm);
                    return 0;
                }
                ACT_SYSINFO => {
                    launch_app(&mut desktop, &state, blur_shm, 1);
                    cleanup_blur(blur_shm);
                    return 0;
                }
                ACT_TOGGLE_LANG => {
                    state.cfg.lang = if state.cfg.lang == Lang::En {
                        Lang::Pl
                    } else {
                        Lang::En
                    };
                    state.cfg.save_to_vfs(vfs);
                    register_desktop_menus(&desktop, state.cfg.lang);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                ACT_TOGGLE_START | ACT_FROM_SYSTEM_START => {
                    if state.focus == FocusArea::Dock {
                        state.focus = FocusArea::StartWindow;
                        animate_start_window(&mut desktop, &state, blur_shm, true);
                    } else {
                        animate_start_window(&mut desktop, &state, blur_shm, false);
                        state.focus = FocusArea::Dock;
                    }
                    dirty = true;
                }
                ACT_RESET_SETUP => {
                    state.cfg.setup_done = false;
                    state.cfg.save_to_vfs(vfs);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                _ => {}
            }
            continue;
        }

        // Direct numeric shortcuts `1..9, 0` work seamlessly from Desktop or Start Window.
        if key == KeyCode::Char
            && let Some(app_idx) = char_to_app_idx(ch)
        {
            launch_app(&mut desktop, &state, blur_shm, app_idx);
            cleanup_blur(blur_shm);
            return 0;
        }

        match state.focus {
            FocusArea::Dock => match key {
                KeyCode::Left => {
                    let count = state.dock_item_count();
                    state.dock_sel = (state.dock_sel + count - 1) % count;
                    dirty = true;
                }
                KeyCode::Right => {
                    let count = state.dock_item_count();
                    state.dock_sel = (state.dock_sel + 1) % count;
                    dirty = true;
                }
                KeyCode::Tab => {
                    desktop.open_topbar_menu();
                }
                KeyCode::Char if ch == b'm' || ch == b'M' => {
                    desktop.open_topbar_menu();
                }
                KeyCode::Up => {
                    state.focus = FocusArea::StartWindow;
                    animate_start_window(&mut desktop, &state, blur_shm, true);
                    dirty = true;
                }
                KeyCode::Char if ch == b'l' || ch == b'L' || ch == b' ' => {
                    state.focus = FocusArea::StartWindow;
                    animate_start_window(&mut desktop, &state, blur_shm, true);
                    dirty = true;
                }
                KeyCode::Enter => {
                    if state.dock_sel == 0 {
                        state.focus = FocusArea::StartWindow;
                        animate_start_window(&mut desktop, &state, blur_shm, true);
                        dirty = true;
                    } else if let Some(app_idx) = state.dock_app_at(state.dock_sel) {
                        launch_app(&mut desktop, &state, blur_shm, app_idx);
                        cleanup_blur(blur_shm);
                        return 0;
                    }
                }
                _ => {}
            },
            FocusArea::StartWindow => match key {
                KeyCode::Right | KeyCode::Tab => {
                    state.launcher_sel = (state.launcher_sel + 1) % APPS.len();
                    dirty = true;
                }
                KeyCode::Left => {
                    state.launcher_sel = (state.launcher_sel + APPS.len() - 1) % APPS.len();
                    dirty = true;
                }
                KeyCode::Down => {
                    state.launcher_sel = (state.launcher_sel + 5) % APPS.len();
                    dirty = true;
                }
                KeyCode::Up => {
                    state.launcher_sel = (state.launcher_sel + APPS.len() - 5) % APPS.len();
                    dirty = true;
                }
                KeyCode::Char if ch == b'p' || ch == b'P' => {
                    let sel = state.launcher_sel;
                    toggle_pin(&mut state, vfs, sel);
                    dirty = true;
                }
                KeyCode::Enter => {
                    launch_app(&mut desktop, &state, blur_shm, state.launcher_sel);
                    cleanup_blur(blur_shm);
                    return 0;
                }
                KeyCode::Esc | KeyCode::Char if key == KeyCode::Esc || ch == b'l' || ch == b'L' => {
                    animate_start_window(&mut desktop, &state, blur_shm, false);
                    state.focus = FocusArea::Dock;
                    dirty = true;
                }
                _ => {}
            },
        }
    }
}

enum ClickResult {
    Ignored,
    Redraw,
    Launched,
}

fn handle_click(
    desktop: &mut DesktopClient,
    state: &mut DesktopUiState,
    blur_shm: Option<(u64, usize)>,
    vfs: usize,
    x: i32,
    y: i32,
    buttons: u8,
) -> ClickResult {
    let (w, h) = (desktop.canvas.width as i32, desktop.canvas.height as i32);

    if state.focus == FocusArea::StartWindow {
        if let Some(idx) = start_cell_at(w, h, x, y) {
            state.launcher_sel = idx;
            if buttons & pointer_btn::RIGHT != 0 {
                toggle_pin(state, vfs, idx);
                return ClickResult::Redraw;
            }
            if buttons & pointer_btn::LEFT != 0 {
                launch_app(desktop, state, blur_shm, idx);
                return ClickResult::Launched;
            }
            return ClickResult::Ignored;
        }
        if start_window_rect(w, h, 255).contains(x, y) {
            return ClickResult::Ignored;
        }
        // Click outside the Start window closes it (and may still hit a Dock slot below).
        animate_start_window(desktop, state, blur_shm, false);
        state.focus = FocusArea::Dock;
        if dock_slot_at(state, w, h, x, y).is_none() {
            return ClickResult::Redraw;
        }
    }

    let Some(slot) = dock_slot_at(state, w, h, x, y) else {
        return ClickResult::Ignored;
    };
    if buttons & pointer_btn::LEFT == 0 {
        return ClickResult::Ignored;
    }
    state.dock_sel = slot;
    if slot == 0 {
        state.focus = FocusArea::StartWindow;
        animate_start_window(desktop, state, blur_shm, true);
        return ClickResult::Redraw;
    }
    if let Some(app_idx) = state.dock_app_at(slot) {
        launch_app(desktop, state, blur_shm, app_idx);
        return ClickResult::Launched;
    }
    ClickResult::Redraw
}

fn toggle_pin(state: &mut DesktopUiState, vfs: usize, idx: usize) {
    state.cfg.pinned_mask ^= 1u32 << idx;
    state.cfg.save_to_vfs(vfs);
    let count = state.dock_item_count();
    if state.dock_sel >= count {
        state.dock_sel = count - 1;
    }
}

fn char_to_app_idx(ch: u8) -> Option<usize> {
    match ch {
        b'1'..=b'9' => Some(usize::from(ch - b'1')),
        b'0' => Some(9),
        _ => None,
    }
}

fn cleanup_blur(blur_shm: Option<(u64, usize)>) {
    if let Some((id, _)) = blur_shm {
        let _ = libdelta::shm_unmap(id);
    }
}

struct DesktopUiState {
    cfg: OsConfig,
    focus: FocusArea,
    dock_sel: usize,
    launcher_sel: usize,
}

impl DesktopUiState {
    fn new(cfg: OsConfig) -> Self {
        Self {
            cfg,
            focus: FocusArea::Dock,
            dock_sel: 0,
            launcher_sel: 0,
        }
    }

    fn pinned_indices(&self) -> ([usize; APPS.len()], usize) {
        let mut out = [0usize; APPS.len()];
        let mut n = 0usize;
        for idx in 0..APPS.len() {
            if (self.cfg.pinned_mask & (1u32 << idx)) != 0 {
                out[n] = idx;
                n += 1;
            }
        }
        (out, n)
    }

    fn dock_item_count(&self) -> usize {
        let (_, n) = self.pinned_indices();
        1 + n
    }

    fn dock_app_at(&self, dock_slot: usize) -> Option<usize> {
        if dock_slot == 0 {
            return None;
        }
        let (pins, n) = self.pinned_indices();
        let p_idx = dock_slot - 1;
        if p_idx < n { Some(pins[p_idx]) } else { None }
    }
}

fn launch_app(
    desktop: &mut DesktopClient,
    state: &DesktopUiState,
    blur_shm: Option<(u64, usize)>,
    app_idx: usize,
) {
    let entry = &APPS[app_idx.min(APPS.len() - 1)];
    let w = desktop.canvas.width as i32;
    let h = desktop.canvas.height as i32;
    for step in 1..=3u32 {
        let p = (ease_out_cubic((step * 65_536) / 3) >> 8) as i32;
        render_scene(desktop, state, blur_shm, None);
        let cw = 180 + ((w - 180) * p) / 255;
        let ch = 120 + ((h - BAR_H as i32 - 120) * p) / 255;
        desktop.canvas.draw_arc_box(
            (w - cw) / 2,
            BAR_H as i32 + ((h - BAR_H as i32 - ch) / 2),
            cw,
            ch,
            ArcSharpStyle::modal(),
            BG,
            ACCENT_YELLOW,
            ACCENT_AMBER,
        );
        desktop.present();
        sleep_ms(12);
    }
    desktop.request_launch(entry.exec_path, entry.arg);
}

fn animate_start_window(
    desktop: &mut DesktopClient,
    state: &DesktopUiState,
    blur_shm: Option<(u64, usize)>,
    opening: bool,
) {
    for step in 1..=3u32 {
        let raw = if opening {
            (step * 65_536) / 3
        } else {
            ((3 - step) * 65_536) / 3
        };
        let scale_q8 = (ease_out_cubic(raw) >> 8).max(40) as i32;
        render_scene(desktop, state, blur_shm, Some(scale_q8));
        desktop.present();
        sleep_ms(14);
    }
}

fn blur_scratch(blur_shm: Option<(u64, usize)>, w: usize, h: usize) -> Option<&'static mut [u32]> {
    let (_, va) = blur_shm?;
    // SAFETY: `blur_shm` is exclusively owned by `Launcher.hsapp` sized for `w * h * 4` bytes.
    Some(unsafe { core::slice::from_raw_parts_mut(va as *mut u32, w * h) })
}

fn render_scene(
    desktop: &mut DesktopClient,
    state: &DesktopUiState,
    blur_shm: Option<(u64, usize)>,
    launcher_scale_q8: Option<i32>,
) {
    let c = &mut desktop.canvas;
    c.set_origin(0, 0);

    draw_wallpaper(c);
    draw_desktop_clock_and_date(c, &state.cfg);
    draw_dock(c, state, blur_shm);

    if state.focus == FocusArea::StartWindow || launcher_scale_q8.is_some() {
        draw_centered_start_window(c, state, blur_shm, launcher_scale_q8.unwrap_or(255));
    }
}

fn draw_wallpaper(c: &mut Canvas) {
    let w = c.width as i32;
    let h = c.height as i32;

    c.fill_gradient_v(0, 0, w, h / 2, 0x000A_0F1D, 0x0015_2038);
    c.fill_gradient_v(0, h / 2, w, h - h / 2, 0x0015_2038, 0x001D_2A44);

    c.fill_rect_alpha(w / 2 - 140, 48, 280, 96, 0x002B_2418, 42);
    c.fill_rect_alpha(12, h - 108, 280, 88, 0x0022_3354, 48);

    const STARS: [(u16, u16, u8); 28] = [
        (42, 64, 1),
        (110, 148, 2),
        (165, 88, 1),
        (214, 198, 2),
        (272, 120, 1),
        (340, 260, 2),
        (418, 92, 1),
        (486, 174, 2),
        (542, 74, 1),
        (590, 132, 2),
        (76, 290, 1),
        (144, 342, 2),
        (230, 312, 1),
        (308, 368, 2),
        (456, 284, 1),
        (518, 326, 2),
        (580, 240, 1),
        (612, 360, 2),
        (92, 210, 1),
        (380, 200, 1),
        (492, 68, 2),
        (28, 380, 1),
        (264, 250, 2),
        (402, 355, 1),
        (555, 395, 2),
        (190, 62, 1),
        (356, 140, 2),
        (444, 215, 1),
    ];
    for &(sx, sy, kind) in &STARS {
        let px = ((i32::from(sx) * w) / 640).clamp(4, w - 5);
        let py = ((i32::from(sy) * h) / 480).clamp(BAR_H as i32 + 6, h - 18);
        let col = if kind == 2 { ACCENT_AMBER } else { TEXT };
        c.put_px_alpha(px, py, col, if kind == 2 { 110 } else { 80 });
        if kind == 2 {
            c.put_px_alpha(px + 1, py, col, 45);
            c.put_px_alpha(px, py + 1, col, 45);
        }
    }

    c.draw_arc_star(w / 2, h / 2 + 12, 64, 0x0024_304A, 0x002D_384E);
}

fn draw_desktop_clock_and_date(c: &mut Canvas, cfg: &OsConfig) {
    let w = c.width as i32;
    let cx = w / 2;
    let clock_scale = if w >= 960 { 5 } else { 4 };
    let top_y = BAR_H as i32 + (c.height as i32 / 18).max(16);

    let mut tbuf = [0u8; 8];
    let mut tw = BufWriter::new(&mut tbuf);
    tw.u32_pad2(u32::from(cfg.clock_hh));
    tw.str(":");
    tw.u32_pad2(u32::from(cfg.clock_mm));

    c.draw_text_centered(cx + 2, top_y + 2, tw.as_str(), 0x0005_0811, clock_scale);
    c.draw_text_centered(cx, top_y, tw.as_str(), TEXT, clock_scale);

    let date_y = top_y + 14 * clock_scale + 10;
    let mut dbuf = [0u8; 32];
    let mut dw = BufWriter::new(&mut dbuf);
    dw.u32_pad2(u32::from(cfg.date_day));
    dw.str(" ");
    dw.str(month_name(cfg.lang, cfg.date_month));
    dw.str(" ");
    dw.u32(u32::from(cfg.date_year));
    c.draw_text_centered(cx + 1, date_y + 1, dw.as_str(), 0x0005_0811, 1);
    c.draw_text_centered(cx, date_y, dw.as_str(), ACCENT_AMBER, 1);
}

fn month_name(lang: Lang, m: u8) -> &'static str {
    match (lang, m) {
        (Lang::Pl, 1) => "Sty",
        (Lang::Pl, 2) => "Lut",
        (Lang::Pl, 3) => "Mar",
        (Lang::Pl, 4) => "Kwi",
        (Lang::Pl, 5) => "Maj",
        (Lang::Pl, 6) => "Cze",
        (Lang::Pl, 7) => "Lip",
        (Lang::Pl, 8) => "Sie",
        (Lang::Pl, 9) => "Wrz",
        (Lang::Pl, 10) => "Paź",
        (Lang::Pl, 11) => "Lis",
        (Lang::Pl, _) => "Gru",
        (Lang::En, 1) => "Jan",
        (Lang::En, 2) => "Feb",
        (Lang::En, 3) => "Mar",
        (Lang::En, 4) => "Apr",
        (Lang::En, 5) => "May",
        (Lang::En, 6) => "Jun",
        (Lang::En, 7) => "Jul",
        (Lang::En, 8) => "Aug",
        (Lang::En, 9) => "Sep",
        (Lang::En, 10) => "Oct",
        (Lang::En, 11) => "Nov",
        (Lang::En, _) => "Dec",
    }
}

const DOCK_ICON: i32 = 34;
const DOCK_GAP: i32 = 10;
const DOCK_DIV_W: i32 = 12;
const DOCK_PAD_X: i32 = 12;
const DOCK_H: i32 = 52;

/// Dock frame rectangle for a `w x h` screen.
fn dock_rect(state: &DesktopUiState, h: i32) -> Rect {
    let (_, pin_count) = state.pinned_indices();
    let slots = 1 + pin_count as i32;
    let div_w = if pin_count > 0 { DOCK_DIV_W } else { 0 };
    let dock_w = DOCK_PAD_X * 2 + slots * DOCK_ICON + (slots - 1) * DOCK_GAP + div_w;
    let dock_y = (h - DOCK_H - 6).max(BAR_H as i32 + 20);
    Rect::new(6, dock_y, dock_w, DOCK_H)
}

/// Left X of Dock slot `slot` (`0` = Start, `1..` = pinned apps).
fn dock_slot_x(dock: Rect, slot: usize) -> i32 {
    let base = dock.x + DOCK_PAD_X;
    if slot == 0 {
        base
    } else {
        base + DOCK_ICON + DOCK_GAP + DOCK_DIV_W + (slot as i32 - 1) * (DOCK_ICON + DOCK_GAP)
    }
}

/// Dock slot under screen point `(x, y)`.
fn dock_slot_at(state: &DesktopUiState, _w: i32, h: i32, x: i32, y: i32) -> Option<usize> {
    let dock = dock_rect(state, h);
    if !dock.contains(x, y) {
        return None;
    }
    (0..state.dock_item_count()).find(|&slot| {
        let sx = dock_slot_x(dock, slot);
        x >= sx - DOCK_GAP / 2 && x < sx + DOCK_ICON + DOCK_GAP / 2
    })
}

/// Bottom-left Dock: `[3x3 Start icon]` + `{pinned apps}`, positioned close to screen corner.
fn draw_dock(c: &mut Canvas, state: &DesktopUiState, blur_shm: Option<(u64, usize)>) {
    let w = c.width;
    let h = c.height;
    let (pins, pin_count) = state.pinned_indices();
    let icon_sz = DOCK_ICON;
    let slot_gap = DOCK_GAP;
    let div_w = if pin_count > 0 { DOCK_DIV_W } else { 0 };
    let pad_x = DOCK_PAD_X;
    let dock_h = DOCK_H;
    let dock = dock_rect(state, h as i32);
    let (dock_x, dock_y, dock_w) = (dock.x, dock.y, dock.w);

    let dock_rect = Rect::new(dock_x, dock_y, dock_w, dock_h);
    let dock_style = ArcSharpStyle {
        top_left: CornerStyle::Rounded(12),
        top_right: CornerStyle::Rounded(12),
        bottom_right: CornerStyle::Rounded(12),
        bottom_left: CornerStyle::Rounded(12),
    };
    if let Some(scratch) = blur_scratch(blur_shm, w, h) {
        c.draw_frosted_box(
            dock_rect,
            dock_style,
            4,
            PANEL,
            180,
            BORDER,
            ACCENT_YELLOW,
            scratch,
        );
    } else {
        c.draw_box(dock_x, dock_y, dock_w, dock_h, PANEL, BORDER);
    }

    let dock_active = state.focus == FocusArea::Dock;
    let mut cur_x = dock_x + pad_x;
    let icon_y = dock_y + (dock_h - icon_sz) / 2 - 1;

    // Slot 0: 3x3 separated cubes icon labeled "Start"
    let start_focused = dock_active && state.dock_sel == 0;
    draw_launcher_grid_icon(c, cur_x, icon_y, icon_sz, start_focused);
    if start_focused {
        c.fill_gradient_h(
            cur_x + 6,
            dock_y + dock_h - 5,
            icon_sz - 12,
            3,
            ACCENT_YELLOW,
            ACCENT_AMBER,
        );
    }

    if pin_count > 0 {
        cur_x += icon_sz + slot_gap;
        c.fill_rect(cur_x + 3, dock_y + 10, 1, dock_h - 20, BORDER);
        cur_x += div_w;
    }

    // Pinned app slots
    for (p_i, &app_idx) in pins.iter().take(pin_count).enumerate() {
        let slot_idx = 1 + p_i;
        let focused = dock_active && state.dock_sel == slot_idx;
        let item = &APPS[app_idx];
        draw_rich_icon(c, cur_x, icon_y, icon_sz, item.icon, focused);
        if focused {
            c.fill_gradient_h(
                cur_x + 6,
                dock_y + dock_h - 5,
                icon_sz - 12,
                3,
                ACCENT_YELLOW,
                ACCENT_AMBER,
            );
        }
        cur_x += icon_sz + slot_gap;
    }

    if dock_active && state.focus != FocusArea::StartWindow {
        let tip = if state.dock_sel == 0 {
            "Start"
        } else if let Some(app_idx) = state.dock_app_at(state.dock_sel) {
            tr(state.cfg.lang, APPS[app_idx].en, APPS[app_idx].pl)
        } else {
            ""
        };
        if !tip.is_empty() {
            let tw = measure_ubuntu(tip, 1) + 20;
            let tx = dock_x;
            let ty = dock_y - 26;
            c.draw_arc_box(
                tx,
                ty,
                tw,
                22,
                ArcSharpStyle::cyberdeck_card(),
                PANEL,
                ACCENT_YELLOW,
                ACCENT_AMBER,
            );
            c.draw_text(tx + 10, ty + 3, tip, ACCENT_AMBER);
        }
    }
}

/// Start window rectangle at animation scale `scale_q8` (`255` = fully open).
fn start_window_rect(w: i32, h: i32, scale_q8: i32) -> Rect {
    let target_w = 468.min(w - 40);
    let target_h = 276.min(h - BAR_H as i32 - 86);
    let win_w = 180 + ((target_w - 180) * scale_q8) / 255;
    let win_h = 110 + ((target_h - 110) * scale_q8) / 255;
    let win_x = (w - win_w) / 2;
    let win_y = BAR_H as i32 + ((h - BAR_H as i32 - 48) - win_h) / 2;
    Rect::new(win_x, win_y, win_w, win_h)
}

const START_COLS: i32 = 5;

/// App tile rectangle `idx` inside the Start window `win`.
fn start_cell_rect(win: Rect, idx: usize) -> Rect {
    let pad_x = 16i32;
    let gap = 8i32;
    let cell_w = (win.w - pad_x * 2 - (START_COLS - 1) * gap) / START_COLS;
    let cell_h = 84i32;
    let col = (idx as i32) % START_COLS;
    let row = (idx as i32) / START_COLS;
    Rect::new(
        win.x + pad_x + col * (cell_w + gap),
        win.y + 48 + row * (cell_h + 10),
        cell_w,
        cell_h,
    )
}

/// Start window app tile under screen point `(x, y)` (window fully open).
fn start_cell_at(w: i32, h: i32, x: i32, y: i32) -> Option<usize> {
    let win = start_window_rect(w, h, 255);
    (0..APPS.len()).find(|&idx| start_cell_rect(win, idx).contains(x, y))
}

/// Centered compact frosted-blur Start mini-window (without `.hsapp` / `.dkex` counts).
fn draw_centered_start_window(
    c: &mut Canvas,
    state: &DesktopUiState,
    blur_shm: Option<(u64, usize)>,
    scale_q8: i32,
) {
    let lang = state.cfg.lang;
    let w = c.width as i32;
    let h = c.height as i32;

    let win = start_window_rect(w, h, scale_q8);
    let (win_x, win_y, win_w, win_h) = (win.x, win.y, win.w, win.h);

    let style = ArcSharpStyle {
        top_left: CornerStyle::Rounded(12),
        top_right: CornerStyle::Rounded(12),
        bottom_right: CornerStyle::Rounded(12),
        bottom_left: CornerStyle::Rounded(12),
    };
    let rect = Rect::new(win_x, win_y, win_w, win_h);
    if let Some(scratch) = blur_scratch(blur_shm, c.width, c.height) {
        c.draw_frosted_box(
            rect,
            style,
            5,
            PANEL,
            195,
            ACCENT_YELLOW,
            ACCENT_AMBER,
            scratch,
        );
    } else {
        c.draw_arc_box(
            win_x,
            win_y,
            win_w,
            win_h,
            style,
            PANEL,
            ACCENT_YELLOW,
            ACCENT_AMBER,
        );
    }

    if scale_q8 < 220 {
        return;
    }

    c.draw_arc_star(win_x + 22, win_y + 20, 8, ACCENT_YELLOW, ACCENT_AMBER);
    c.draw_text(
        win_x + 36,
        win_y + 12,
        tr(lang, "Start - Applications", "Start - Aplikacje"),
        ACCENT_YELLOW,
    );
    c.draw_text_right(
        win_x + win_w - 16,
        win_y + 12,
        tr(lang, "[1-9,0]", "[1-9,0]"),
        MUTED,
    );
    c.fill_gradient_h(win_x + 14, win_y + 36, win_w - 28, 1, ACCENT_YELLOW, BORDER);

    for (idx, item) in APPS.iter().enumerate() {
        let cell = start_cell_rect(win, idx);
        let (cx, cy, cell_w, cell_h) = (cell.x, cell.y, cell.w, cell.h);
        let active = idx == state.launcher_sel;
        let pinned = (state.cfg.pinned_mask & (1u32 << idx)) != 0;

        c.draw_arc_box(
            cx,
            cy,
            cell_w,
            cell_h,
            ArcSharpStyle::pda_tile(),
            if active { PANEL_ALT } else { 0x0016_1D2E },
            if active { ACCENT_YELLOW } else { BORDER },
            if active { ACCENT_AMBER } else { BORDER },
        );

        draw_rich_icon(c, cx + (cell_w - 32) / 2, cy + 14, 32, item.icon, active);

        c.draw_text(
            cx + 6,
            cy + 4,
            item.key_hint,
            if active { ACCENT_AMBER } else { MUTED },
        );
        if pinned {
            c.fill_rect(cx + cell_w - 10, cy + 7, 4, 4, CYAN);
        }

        let label = tr(lang, item.en, item.pl);
        c.draw_text_centered(
            cx + cell_w / 2,
            cy + 56,
            label,
            if active { TEXT } else { MUTED },
            1,
        );
    }

    c.draw_text_centered(
        win_x + win_w / 2,
        win_y + win_h - 24,
        tr(
            lang,
            "[Enter] Open Fullscreen   [P] Pin to Dock   [Esc] Close",
            "[Enter] Otworz   [P] Przypnij do Docka   [Esc] Zamknij",
        ),
        CYAN,
        1,
    );
}
