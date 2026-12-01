#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Hollow Star OS+ Desktop Shell, Dock, Topbar & Centered Mini-Launcher (`/system/apps/Launcher.hsapp/exec`).
//!
//! Layout (`TBA-1`):
//! - Clean Desktop wallpaper with ONLY a **large clock** centered near the top and **date** below it.
//! - **Topbar** (visible on Desktop / Mini-Launcher, hidden inside running apps):
//!   - Left: time & date, battery level, Wi-Fi/Ethernet (`<..>`), Bluetooth.
//!   - Right: `[★ Logo]`, `File`/`Plik`, `Edit`/`Edycja`, `View`/`Widok` dropdown menus.
//!   - Zero `CYBERDECK` labels.
//! - **Dock** in the **bottom-left corner** with frosted glass blur: `[3x3 squares Launcher]` + `{pinned apps}`.
//! - **Mini-Launcher** opens **centered in a small frosted-blur window** with smooth animation.
//! - Launching any app exits Launcher and lets the app run **100% fullscreen** (hiding Topbar & Dock).

use libdelta_ui::calibri::measure_calibri;
use libdelta_ui::delta_abi::{KeyCode, SVC_VFS, SysCaps};
use libdelta_ui::gfx::{
    ACCENT_AMBER, ACCENT_YELLOW, BAR_H, BG, BORDER, CYAN, Canvas, MUTED, OK_GREEN, PANEL,
    PANEL_ALT, TEXT,
};
use libdelta_ui::{
    ArcSharpStyle, BufWriter, CornerStyle, DesktopClient, IconKind, Lang, OsConfig, Rect,
    draw_battery_icon, draw_bluetooth_icon, draw_launcher_grid_icon, draw_network_icon,
    draw_rich_icon, ease_out_cubic, lerp_color, sleep_ms, tr,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusArea {
    Dock,
    LauncherWindow,
    TopbarMenu,
}

#[derive(Clone, Copy)]
enum MenuAction {
    OpenLauncher,
    LaunchApp(usize),
    ToggleLang,
    ResetSetup,
    AboutToggle,
}

struct MenuOption {
    en: &'static str,
    pl: &'static str,
    action: MenuAction,
}

const LOGO_MENU: [MenuOption; 3] = [
    MenuOption {
        en: "Open Launcher",
        pl: "Otwórz Launcher",
        action: MenuAction::OpenLauncher,
    },
    MenuOption {
        en: "About Hollow Star+",
        pl: "O systemie Hollow Star+",
        action: MenuAction::AboutToggle,
    },
    MenuOption {
        en: "1st Setup Wizard",
        pl: "Kreator 1st Setup",
        action: MenuAction::LaunchApp(9),
    },
];

const FILE_MENU: [MenuOption; 3] = [
    MenuOption {
        en: "New Terminal",
        pl: "Nowy Terminal",
        action: MenuAction::LaunchApp(0),
    },
    MenuOption {
        en: "File Explorer",
        pl: "Menedżer Plików",
        action: MenuAction::LaunchApp(3),
    },
    MenuOption {
        en: "New Note (.md)",
        pl: "Nowa Notatka (.md)",
        action: MenuAction::LaunchApp(2),
    },
];

const EDIT_MENU: [MenuOption; 2] = [
    MenuOption {
        en: "System Settings",
        pl: "Ustawienia Systemu",
        action: MenuAction::LaunchApp(7),
    },
    MenuOption {
        en: "Switch EN / PL",
        pl: "Zmień język EN / PL",
        action: MenuAction::ToggleLang,
    },
];

const VIEW_MENU: [MenuOption; 2] = [
    MenuOption {
        en: "System Info",
        pl: "Informacje o Systemie",
        action: MenuAction::LaunchApp(1),
    },
    MenuOption {
        en: "Re-run 1st Setup",
        pl: "Przywróć 1st Setup",
        action: MenuAction::ResetSetup,
    },
];

fn menu_items(menu_idx: usize) -> &'static [MenuOption] {
    match menu_idx {
        0 => &LOGO_MENU,
        1 => &FILE_MENU,
        2 => &EDIT_MENU,
        _ => &VIEW_MENU,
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

    let blur_bytes = desktop.canvas.width * desktop.canvas.height * 4;
    let blur_shm = libdelta::shm_create(blur_bytes).ok();

    let dkex_count = count_entries(vfs, "/system/Library/Extensions", ".dkex");
    let bundle_count =
        count_entries(vfs, "/system/apps", ".hsapp") + count_entries(vfs, "/user/apps", ".hsapp");

    let mut state = DesktopUiState::new(cfg, caps, bundle_count, dkex_count);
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

        let Some((key, ch)) = desktop.poll_key() else {
            sleep_ms(16);
            continue;
        };

        // Direct numeric shortcuts `1..9, 0` work seamlessly from Desktop or Mini-Launcher.
        if key == KeyCode::Char
            && let Some(app_idx) = char_to_app_idx(ch)
            && state.focus != FocusArea::TopbarMenu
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
                    state.focus = FocusArea::TopbarMenu;
                    state.menu_open = true;
                    state.menu_item_sel = 0;
                    dirty = true;
                }
                KeyCode::Up => {
                    state.focus = FocusArea::LauncherWindow;
                    animate_launcher_window(&mut desktop, &state, blur_shm, true);
                    dirty = true;
                }
                KeyCode::Char if ch == b'm' || ch == b'M' => {
                    state.focus = FocusArea::TopbarMenu;
                    state.menu_open = true;
                    state.menu_item_sel = 0;
                    dirty = true;
                }
                KeyCode::Char if ch == b'l' || ch == b'L' || ch == b' ' => {
                    state.focus = FocusArea::LauncherWindow;
                    animate_launcher_window(&mut desktop, &state, blur_shm, true);
                    dirty = true;
                }
                KeyCode::Enter => {
                    if state.dock_sel == 0 {
                        state.focus = FocusArea::LauncherWindow;
                        animate_launcher_window(&mut desktop, &state, blur_shm, true);
                        dirty = true;
                    } else if let Some(app_idx) = state.dock_app_at(state.dock_sel) {
                        launch_app(&mut desktop, &state, blur_shm, app_idx);
                        cleanup_blur(blur_shm);
                        return 0;
                    }
                }
                KeyCode::Esc if state.about_open => {
                    state.about_open = false;
                    dirty = true;
                }
                _ => {}
            },
            FocusArea::LauncherWindow => match key {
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
                    let bit = 1u32 << state.launcher_sel;
                    state.cfg.pinned_mask ^= bit;
                    state.cfg.save_to_vfs(vfs);
                    let count = state.dock_item_count();
                    if state.dock_sel >= count {
                        state.dock_sel = count - 1;
                    }
                    dirty = true;
                }
                KeyCode::Enter => {
                    launch_app(&mut desktop, &state, blur_shm, state.launcher_sel);
                    cleanup_blur(blur_shm);
                    return 0;
                }
                KeyCode::Esc | KeyCode::Char if key == KeyCode::Esc || ch == b'l' || ch == b'L' => {
                    animate_launcher_window(&mut desktop, &state, blur_shm, false);
                    state.focus = FocusArea::Dock;
                    dirty = true;
                }
                _ => {}
            },
            FocusArea::TopbarMenu => match key {
                KeyCode::Left => {
                    state.menu_sel = (state.menu_sel + 3) % 4;
                    state.menu_item_sel = 0;
                    dirty = true;
                }
                KeyCode::Right => {
                    state.menu_sel = (state.menu_sel + 1) % 4;
                    state.menu_item_sel = 0;
                    dirty = true;
                }
                KeyCode::Down => {
                    let len = menu_items(state.menu_sel).len();
                    state.menu_item_sel = (state.menu_item_sel + 1) % len;
                    dirty = true;
                }
                KeyCode::Up => {
                    let len = menu_items(state.menu_sel).len();
                    state.menu_item_sel = (state.menu_item_sel + len - 1) % len;
                    dirty = true;
                }
                KeyCode::Enter => {
                    let items = menu_items(state.menu_sel);
                    let opt = &items[state.menu_item_sel.min(items.len() - 1)];
                    state.menu_open = false;
                    match opt.action {
                        MenuAction::OpenLauncher => {
                            state.focus = FocusArea::LauncherWindow;
                            animate_launcher_window(&mut desktop, &state, blur_shm, true);
                        }
                        MenuAction::LaunchApp(idx) => {
                            launch_app(&mut desktop, &state, blur_shm, idx);
                            cleanup_blur(blur_shm);
                            return 0;
                        }
                        MenuAction::ToggleLang => {
                            state.cfg.lang = if state.cfg.lang == Lang::En {
                                Lang::Pl
                            } else {
                                Lang::En
                            };
                            state.cfg.save_to_vfs(vfs);
                            desktop.notify_config_updated();
                            state.focus = FocusArea::Dock;
                        }
                        MenuAction::ResetSetup => {
                            state.cfg.setup_done = false;
                            state.cfg.save_to_vfs(vfs);
                            state.focus = FocusArea::Dock;
                        }
                        MenuAction::AboutToggle => {
                            state.about_open = !state.about_open;
                            state.focus = FocusArea::Dock;
                        }
                    }
                    dirty = true;
                }
                KeyCode::Esc | KeyCode::Tab => {
                    state.menu_open = false;
                    state.focus = FocusArea::Dock;
                    dirty = true;
                }
                KeyCode::Char if ch == b'm' || ch == b'M' => {
                    state.menu_open = false;
                    state.focus = FocusArea::Dock;
                    dirty = true;
                }
                _ => {}
            },
        }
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
    caps: SysCaps,
    bundle_count: u32,
    dkex_count: u32,
    focus: FocusArea,
    dock_sel: usize,
    launcher_sel: usize,
    menu_sel: usize,
    menu_open: bool,
    menu_item_sel: usize,
    about_open: bool,
}

impl DesktopUiState {
    fn new(cfg: OsConfig, caps: SysCaps, bundle_count: u32, dkex_count: u32) -> Self {
        Self {
            cfg,
            caps,
            bundle_count,
            dkex_count,
            focus: FocusArea::Dock,
            dock_sel: 0,
            launcher_sel: 0,
            menu_sel: 0,
            menu_open: false,
            menu_item_sel: 0,
            about_open: false,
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
    // Brief smooth zoom-out transition toward fullscreen before spawning child `.hsapp`.
    let w = desktop.canvas.width as i32;
    let h = desktop.canvas.height as i32;
    for step in 1..=3u32 {
        let p = (ease_out_cubic((step * 65_536) / 3) >> 8) as i32;
        render_scene(desktop, state, blur_shm, None);
        let cw = 180 + ((w - 180) * p) / 255;
        let ch = 120 + ((h - 120) * p) / 255;
        desktop.canvas.draw_arc_box(
            (w - cw) / 2,
            (h - ch) / 2,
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

fn animate_launcher_window(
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
    let w = c.width;
    let h = c.height;

    draw_wallpaper(c);
    draw_desktop_clock_and_date(c, &state.cfg);
    draw_topbar(c, state, blur_shm);
    draw_dock(c, state, blur_shm);

    if state.focus == FocusArea::LauncherWindow || launcher_scale_q8.is_some() {
        draw_centered_launcher_window(c, state, blur_shm, launcher_scale_q8.unwrap_or(255));
    } else if state.menu_open && state.focus == FocusArea::TopbarMenu {
        draw_topbar_dropdown(c, state, blur_shm);
    } else if state.about_open {
        draw_about_modal(c, state, blur_shm);
    }
    let _ = (w, h);
}

fn draw_wallpaper(c: &mut Canvas) {
    let w = c.width as i32;
    let h = c.height as i32;

    // Rich deep-slate atmospheric night sky gradient
    c.fill_gradient_v(0, 0, w, h / 2, 0x000A_0F1D, 0x0015_2038);
    c.fill_gradient_v(0, h / 2, w, h - h / 2, 0x0015_2038, 0x001D_2A44);

    // Subtle warm golden horizon aura near the upper clock and bottom-left dock
    c.fill_rect_alpha(w / 2 - 140, 48, 280, 96, 0x002B_2418, 42);
    c.fill_rect_alpha(12, h - 108, 260, 88, 0x0022_3354, 48);

    // Delicate crisp starfield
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

    // Subtle Hollow Star watermark centered softly on desktop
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

    // Soft shadow for depth behind large clock
    c.draw_text_centered(cx + 2, top_y + 2, tw.as_str(), 0x0005_0811, clock_scale);
    c.draw_text_centered(cx, top_y, tw.as_str(), TEXT, clock_scale);

    // Date directly below the large clock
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

/// Topbar: LEFT = time & date, battery, Wi-Fi/Ethernet `<..>`, Bluetooth; RIGHT = Logo, File, Edit, View.
fn draw_topbar(c: &mut Canvas, state: &DesktopUiState, blur_shm: Option<(u64, usize)>) {
    let w = c.width;
    let h = c.height;
    let bar_h = BAR_H as i32;

    if let Some(scratch) = blur_scratch(blur_shm, w, h) {
        c.blur_tinted(Rect::new(0, 0, w as i32, bar_h), 3, PANEL, 195, scratch);
    } else {
        c.fill_rect(0, 0, w as i32, bar_h, PANEL);
    }
    c.fill_gradient_h(0, bar_h - 1, w as i32, 1, ACCENT_YELLOW, BORDER);

    // LEFT side: time & date, battery, Wi-Fi/Ethernet (<..>), Bluetooth
    let mut lx = 10;
    let mut td = [0u8; 24];
    let mut tdw = BufWriter::new(&mut td);
    tdw.u32_pad2(u32::from(state.cfg.clock_hh));
    tdw.str(":");
    tdw.u32_pad2(u32::from(state.cfg.clock_mm));
    tdw.str("  ");
    tdw.u32_pad2(u32::from(state.cfg.date_day));
    tdw.str(".");
    tdw.u32_pad2(u32::from(state.cfg.date_month));
    c.draw_text(lx, 7, tdw.as_str(), TEXT);
    lx += measure_calibri(tdw.as_str(), 1) + 12;

    draw_battery_icon(c, lx, 8, 94);
    c.draw_text(lx + 23, 7, "94%", OK_GREEN);
    lx += 56;

    draw_network_icon(c, lx, 7, state.caps.has_wifi != 0);
    lx += 36;

    draw_bluetooth_icon(c, lx, 8, state.caps.has_bluetooth != 0);

    // RIGHT side: menu bar (Logo ★, File/Plik, Edit/Edycja, View/Widok) — NO "CYBERDECK"
    let labels = topbar_menu_labels(state.cfg.lang);
    let active_menu = state.focus == FocusArea::TopbarMenu;
    let mut rx = w as i32 - 10;

    for idx in (0..4).rev() {
        let lbl = labels[idx];
        let item_w = if idx == 0 {
            24
        } else {
            measure_calibri(lbl, 1) + 14
        };
        rx -= item_w;
        let selected = active_menu && state.menu_sel == idx;
        if selected {
            c.draw_arc_box(
                rx,
                4,
                item_w,
                bar_h - 8,
                ArcSharpStyle::cyberdeck_card(),
                PANEL_ALT,
                ACCENT_YELLOW,
                ACCENT_AMBER,
            );
        }
        if idx == 0 {
            c.draw_arc_star(rx + item_w / 2, bar_h / 2, 7, ACCENT_YELLOW, ACCENT_AMBER);
        } else {
            c.draw_text(rx + 7, 7, lbl, if selected { ACCENT_AMBER } else { TEXT });
        }
        rx -= 4;
    }
}

fn topbar_menu_labels(lang: Lang) -> [&'static str; 4] {
    [
        "*",
        tr(lang, "File", "Plik"),
        tr(lang, "Edit", "Edycja"),
        tr(lang, "View", "Widok"),
    ]
}

fn menu_right_edge(c_w: i32, lang: Lang, target_idx: usize) -> i32 {
    let labels = topbar_menu_labels(lang);
    let mut rx = c_w - 10;
    for idx in (0..4).rev() {
        let item_w = if idx == 0 {
            24
        } else {
            measure_calibri(labels[idx], 1) + 14
        };
        if idx == target_idx {
            return rx;
        }
        rx -= item_w + 4;
    }
    c_w - 10
}

fn draw_topbar_dropdown(c: &mut Canvas, state: &DesktopUiState, blur_shm: Option<(u64, usize)>) {
    let items = menu_items(state.menu_sel);
    let drop_w = 196;
    let row_h = 28;
    let drop_h = items.len() as i32 * row_h + 12;
    let right_x = menu_right_edge(c.width as i32, state.cfg.lang, state.menu_sel);
    let drop_x = (right_x - drop_w).max(8);
    let drop_y = BAR_H as i32 + 4;
    let rect = Rect::new(drop_x, drop_y, drop_w, drop_h);

    if let Some(scratch) = blur_scratch(blur_shm, c.width, c.height) {
        c.draw_frosted_box(
            rect,
            ArcSharpStyle::modal(),
            4,
            PANEL,
            195,
            ACCENT_YELLOW,
            ACCENT_AMBER,
            scratch,
        );
    } else {
        c.draw_box(drop_x, drop_y, drop_w, drop_h, PANEL, ACCENT_YELLOW);
    }

    for (i, opt) in items.iter().enumerate() {
        let ry = drop_y + 6 + (i as i32) * row_h;
        let sel = i == state.menu_item_sel;
        if sel {
            c.fill_rect(drop_x + 6, ry, drop_w - 12, row_h - 2, PANEL_ALT);
            c.fill_rect(drop_x + 6, ry + 4, 3, row_h - 10, ACCENT_YELLOW);
        }
        let label = tr(state.cfg.lang, opt.en, opt.pl);
        c.draw_text(
            drop_x + 16,
            ry + 5,
            label,
            if sel { ACCENT_AMBER } else { TEXT },
        );
    }
}

/// Bottom-left Dock: `[3x3 separated cubes Launcher]` + `{pinned apps}`.
fn draw_dock(c: &mut Canvas, state: &DesktopUiState, blur_shm: Option<(u64, usize)>) {
    let w = c.width;
    let h = c.height;
    let (pins, pin_count) = state.pinned_indices();
    let slots = 1 + pin_count;
    let icon_sz = 34i32;
    let slot_gap = 10i32;
    let div_w = if pin_count > 0 { 12 } else { 0 };
    let pad_x = 12i32;
    let dock_h = 52i32;
    let dock_w = pad_x * 2 + (slots as i32) * icon_sz + ((slots as i32 - 1) * slot_gap) + div_w;
    let dock_x = 14i32;
    let dock_y = (h as i32 - dock_h - 12).max(BAR_H as i32 + 20);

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

    // Slot 0: 3x3 separated cubes Launcher icon
    let launcher_focused = dock_active && state.dock_sel == 0;
    draw_launcher_grid_icon(c, cur_x, icon_y, icon_sz, launcher_focused);
    if launcher_focused {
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

    // Tooltip pill cleanly floating right above the focused Dock icon
    if dock_active && state.focus != FocusArea::LauncherWindow {
        let tip = if state.dock_sel == 0 {
            tr(state.cfg.lang, "Launcher (3x3)", "Launcher (3x3)")
        } else if let Some(app_idx) = state.dock_app_at(state.dock_sel) {
            tr(state.cfg.lang, APPS[app_idx].en, APPS[app_idx].pl)
        } else {
            ""
        };
        if !tip.is_empty() {
            let tw = measure_calibri(tip, 1) + 20;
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

/// Centered compact frosted-blur mini-window Launcher.
fn draw_centered_launcher_window(
    c: &mut Canvas,
    state: &DesktopUiState,
    blur_shm: Option<(u64, usize)>,
    scale_q8: i32,
) {
    let lang = state.cfg.lang;
    let w = c.width as i32;
    let h = c.height as i32;

    let target_w = 468.min(w - 40);
    let target_h = 276.min(h - BAR_H as i32 - 86);
    let win_w = 180 + ((target_w - 180) * scale_q8) / 255;
    let win_h = 110 + ((target_h - 110) * scale_q8) / 255;
    let win_x = (w - win_w) / 2;
    let win_y = BAR_H as i32 + ((h - BAR_H as i32 - 48) - win_h) / 2;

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

    // Mini-window Header
    c.draw_arc_star(win_x + 22, win_y + 20, 8, ACCENT_YELLOW, ACCENT_AMBER);
    c.draw_text(
        win_x + 36,
        win_y + 12,
        tr(lang, "Applications", "Aplikacje"),
        ACCENT_YELLOW,
    );

    let mut stats = [0u8; 40];
    let mut sw = BufWriter::new(&mut stats);
    sw.u32(state.bundle_count);
    sw.str(" .hsapp | ");
    sw.u32(state.dkex_count);
    sw.str(" .dkex");
    c.draw_text_right(win_x + win_w - 16, win_y + 12, sw.as_str(), MUTED);
    c.fill_gradient_h(win_x + 14, win_y + 36, win_w - 28, 1, ACCENT_YELLOW, BORDER);

    // 5 columns x 2 rows grid inside the small centered window
    let cols = 5i32;
    let pad_x = 16i32;
    let gap = 8i32;
    let cell_w = (win_w - pad_x * 2 - (cols - 1) * gap) / cols;
    let cell_h = 84i32;
    let start_y = win_y + 48;

    for (idx, item) in APPS.iter().enumerate() {
        let col = (idx as i32) % cols;
        let row = (idx as i32) / cols;
        let cx = win_x + pad_x + col * (cell_w + gap);
        let cy = start_y + row * (cell_h + 10);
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
            "[Enter / 1-9,0] Open Fullscreen   [P] Pin to Dock   [Esc] Close",
            "[Enter / 1-9,0] Otwórz   [P] Przypnij do Docka   [Esc] Zamknij",
        ),
        CYAN,
        1,
    );
}

fn draw_about_modal(c: &mut Canvas, state: &DesktopUiState, blur_shm: Option<(u64, usize)>) {
    let w = 360.min(c.width as i32 - 40);
    let h = 160;
    let x = (c.width as i32 - w) / 2;
    let y = (c.height as i32 - h) / 2;
    let rect = Rect::new(x, y, w, h);
    if let Some(scratch) = blur_scratch(blur_shm, c.width, c.height) {
        c.draw_frosted_box(
            rect,
            ArcSharpStyle::modal(),
            4,
            PANEL,
            200,
            ACCENT_YELLOW,
            ACCENT_AMBER,
            scratch,
        );
    }
    c.draw_arc_star(x + w / 2, y + 34, 14, ACCENT_YELLOW, ACCENT_AMBER);
    c.draw_text_centered(x + w / 2, y + 60, "Hollow Star OS+ v0.6.0-rc.2", TEXT, 1);
    c.draw_text_centered(
        x + w / 2,
        y + 84,
        state.caps.board_name_str(),
        ACCENT_AMBER,
        1,
    );
    c.draw_text_centered(
        x + w / 2,
        y + 114,
        tr(state.cfg.lang, "[Esc] Close", "[Esc] Zamknij"),
        MUTED,
        1,
    );
    let _ = lerp_color;
}

fn count_entries(vfs: usize, dir: &str, suffix: &str) -> u32 {
    let mut buf = [0u8; 1024];
    let Ok(n) = libdelta::vfs_readdir(vfs, dir, &mut buf) else {
        return 0;
    };
    let Ok(listing) = core::str::from_utf8(&buf[..n]) else {
        return 0;
    };
    listing.lines().filter(|l| l.contains(suffix)).count() as u32
}
