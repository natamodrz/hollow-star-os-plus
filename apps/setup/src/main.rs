#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Standalone `1st Setup` Wizard (`/system/apps/Setup.hsapp/exec`).
//!
//! Keyboard or mouse: click a language card, click a clock/date field to select it and click
//! its `-` / `+` halves to adjust, and use the `Back` / `Next` buttons.

use libdelta_ui::delta_abi::{KeyCode, SVC_VFS, SysCaps, pointer_btn};
use libdelta_ui::gfx::{
    ACCENT, ACCENT_AMBER, ACCENT_YELLOW, APP_W, BG, BORDER, CYAN, Canvas, MUTED, OK_GREEN, PANEL,
    PANEL_ALT, TEXT,
};
use libdelta_ui::{
    ArcSharpStyle, BufWriter, DesktopClient, InputEvent, Lang, OsConfig, Rect, app_origin,
    draw_wallpaper, to_app_local, tr, wireless_enabled,
};

const LANG_EN: Rect = Rect::new(46, 134, 548, 56);
const LANG_PL: Rect = Rect::new(46, 206, 548, 56);
const BTN_BACK: Rect = Rect::new(46, 396, 120, 28);
const BTN_NEXT: Rect = Rect::new(474, 396, 120, 28);
const BTN_FINISH: Rect = Rect::new(130, 326, 380, 46);
/// Clock / date field boxes: hours, minutes, day, month, year.
const TIME_FIELDS: [Rect; 5] = [
    Rect::new(130, 148, 170, 88),
    Rect::new(340, 148, 170, 88),
    Rect::new(130, 286, 104, 56),
    Rect::new(258, 286, 104, 56),
    Rect::new(386, 286, 124, 56),
];

/// Maps a click at app-local `(x, y)` to the equivalent key for the current wizard step.
fn click_to_key(step: usize, time_field: &mut usize, x: i32, y: i32) -> Option<(KeyCode, u8)> {
    if step > 0 && BTN_BACK.contains(x, y) {
        return Some((KeyCode::Esc, 0));
    }
    if step < 2 && BTN_NEXT.contains(x, y) {
        return Some((KeyCode::Enter, 0));
    }
    match step {
        0 if LANG_EN.contains(x, y) => Some((KeyCode::Char, b'1')),
        0 if LANG_PL.contains(x, y) => Some((KeyCode::Char, b'2')),
        1 => {
            let idx = TIME_FIELDS.iter().position(|r| r.contains(x, y))?;
            if idx != *time_field {
                *time_field = idx;
                return Some((KeyCode::None, 0));
            }
            let r = TIME_FIELDS[idx];
            Some((
                if x < r.x + r.w / 2 {
                    KeyCode::Left
                } else {
                    KeyCode::Right
                },
                0,
            ))
        }
        2 if BTN_FINISH.contains(x, y) => Some((KeyCode::Enter, 0)),
        _ => None,
    }
}

fn draw_button(c: &mut Canvas, r: Rect, label: &str, primary: bool) {
    c.draw_arc_box(
        r.x,
        r.y,
        r.w,
        r.h,
        ArcSharpStyle::pda_tile(),
        if primary { PANEL_ALT } else { PANEL },
        if primary { ACCENT_YELLOW } else { BORDER },
        if primary { ACCENT_AMBER } else { BORDER },
    );
    c.draw_text_centered(
        r.x + r.w / 2,
        r.y + (r.h - 14) / 2,
        label,
        if primary { ACCENT } else { TEXT },
        1,
    );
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
    register_setup_menus(&desktop, cfg.lang);

    let mut step = 0usize; // 0: Language, 1: Clock, 2: Ready
    let mut time_field = 0usize; // 0: Hours, 1: Minutes
    let mut dirty = true;

    loop {
        if dirty {
            render_setup(&mut desktop, &cfg, &caps, step, time_field);
            desktop.present();
            dirty = false;
        }

        let (key, ch) = match desktop.poll_event() {
            None => {
                libdelta_ui::sleep_ms(16);
                continue;
            }
            Some(InputEvent::Key(k, c)) => (k, c),
            Some(InputEvent::Scroll(d)) => (if d > 0 { KeyCode::Up } else { KeyCode::Down }, 0),
            Some(InputEvent::Drag { .. } | InputEvent::Release { .. }) => continue,
            Some(InputEvent::Click { x, y, buttons }) => {
                if buttons & pointer_btn::LEFT == 0 {
                    continue;
                }
                let (lx, ly) = to_app_local(desktop.canvas.width, desktop.canvas.height, x, y);
                match click_to_key(step, &mut time_field, lx, ly) {
                    Some((KeyCode::None, _)) => {
                        dirty = true;
                        continue;
                    }
                    Some(k) => k,
                    None => continue,
                }
            }
        };

        if key == KeyCode::MenuAction {
            match ch {
                1 => {
                    cfg.lang = if cfg.lang == Lang::En {
                        Lang::Pl
                    } else {
                        Lang::En
                    };
                    cfg.save_to_vfs(vfs);
                    register_setup_menus(&desktop, cfg.lang);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                2 => {
                    if step < 2 {
                        step += 1;
                        dirty = true;
                    } else {
                        cfg.setup_done = true;
                        cfg.save_to_vfs(vfs);
                        desktop.notify_config_updated();
                        desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                        return 0;
                    }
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
            }
            continue;
        }

        if key == KeyCode::Esc && cfg.setup_done {
            desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
            return 0;
        }

        match step {
            0 => match key {
                KeyCode::Up | KeyCode::Down | KeyCode::Tab => {
                    cfg.lang = if cfg.lang == Lang::En {
                        Lang::Pl
                    } else {
                        Lang::En
                    };
                    cfg.save_to_vfs(vfs);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                KeyCode::Char if ch == b'1' => {
                    cfg.lang = Lang::En;
                    cfg.save_to_vfs(vfs);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                KeyCode::Char if ch == b'2' => {
                    cfg.lang = Lang::Pl;
                    cfg.save_to_vfs(vfs);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                KeyCode::Enter => {
                    step = 1;
                    dirty = true;
                }
                _ => {}
            },
            1 => match key {
                KeyCode::Up => {
                    time_field = (time_field + 4) % 5;
                    dirty = true;
                }
                KeyCode::Down | KeyCode::Tab => {
                    time_field = (time_field + 1) % 5;
                    dirty = true;
                }
                KeyCode::Left => {
                    match time_field {
                        0 => cfg.clock_hh = (cfg.clock_hh + 23) % 24,
                        1 => cfg.clock_mm = (cfg.clock_mm + 55) % 60,
                        2 => {
                            cfg.date_day = if cfg.date_day <= 1 {
                                31
                            } else {
                                cfg.date_day - 1
                            }
                        }
                        3 => {
                            cfg.date_month = if cfg.date_month <= 1 {
                                12
                            } else {
                                cfg.date_month - 1
                            }
                        }
                        _ => {
                            cfg.date_year = if cfg.date_year <= 2024 {
                                2035
                            } else {
                                cfg.date_year - 1
                            }
                        }
                    }
                    cfg.save_to_vfs(vfs);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                KeyCode::Right => {
                    match time_field {
                        0 => cfg.clock_hh = (cfg.clock_hh + 1) % 24,
                        1 => cfg.clock_mm = (cfg.clock_mm + 5) % 60,
                        2 => cfg.date_day = (cfg.date_day % 31) + 1,
                        3 => cfg.date_month = (cfg.date_month % 12) + 1,
                        _ => {
                            cfg.date_year = if cfg.date_year >= 2035 {
                                2024
                            } else {
                                cfg.date_year + 1
                            }
                        }
                    }
                    cfg.save_to_vfs(vfs);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                KeyCode::Enter => {
                    step = 2;
                    dirty = true;
                }
                KeyCode::Esc => {
                    step = 0;
                    dirty = true;
                }
                _ => {}
            },
            _ => match key {
                KeyCode::Enter => {
                    cfg.setup_done = true;
                    cfg.save_to_vfs(vfs);
                    desktop.notify_config_updated();
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                KeyCode::Esc => {
                    step = 1;
                    dirty = true;
                }
                _ => {}
            },
        }
    }
}

fn render_setup(
    desktop: &mut DesktopClient,
    cfg: &OsConfig,
    caps: &SysCaps,
    step: usize,
    time_field: usize,
) {
    let lang = cfg.lang;
    let c = &mut desktop.canvas;
    draw_wallpaper(c);
    let (ox, oy) = app_origin(c.width, c.height);
    c.set_origin(ox, oy);

    // Outer setup card (frosted glass over the wallpaper, strength from `os.cfg` `blur=`)
    c.frost_box(
        24,
        18,
        (APP_W - 48) as i32,
        412,
        ArcSharpStyle::modal(),
        PANEL,
        200,
        ACCENT_YELLOW,
        ACCENT_AMBER,
    );
    c.draw_arc_star(56, 48, 13, ACCENT_YELLOW, ACCENT_AMBER);
    c.draw_text_scaled(
        82,
        36,
        tr(
            lang,
            "Hollow Star OS+ - 1st Setup",
            "Hollow Star OS+ - Konfiguracja",
        ),
        TEXT,
        1,
    );

    let mut step_buf = [0u8; 40];
    let mut sw = BufWriter::new(&mut step_buf);
    sw.str(tr(lang, "Step ", "Krok "));
    sw.u32((step + 1) as u32);
    sw.str(" / 3");
    c.draw_text_right((APP_W - 42) as i32, 36, sw.as_str(), ACCENT_AMBER);

    // Progress bar across 3 steps
    for idx in 0..3i32 {
        let bx = 46 + idx * 184;
        if idx <= step as i32 {
            c.fill_gradient_h(bx, 68, 174, 4, ACCENT_YELLOW, ACCENT_AMBER);
        } else {
            c.fill_rect(bx, 68, 174, 4, BORDER);
        }
    }

    match step {
        0 => {
            c.draw_text(
                46,
                96,
                tr(
                    lang,
                    "Choose interface language:",
                    "Wybierz jezyk interfejsu:",
                ),
                TEXT,
            );
            let en_border = if lang == Lang::En { ACCENT } else { BORDER };
            let pl_border = if lang == Lang::Pl { ACCENT } else { BORDER };

            c.draw_box(46, 134, 548, 56, BG, en_border);
            c.draw_text(
                68,
                154,
                "[1] English (Default)  - Delta Kernel Desktop & POSIX Shell",
                if lang == Lang::En { ACCENT } else { TEXT },
            );

            c.draw_box(46, 206, 548, 56, BG, pl_border);
            c.draw_text(
                68,
                226,
                "[2] Polski             - System Hollow Star OS+ po polsku",
                if lang == Lang::Pl { ACCENT } else { TEXT },
            );

            c.draw_text(
                46,
                300,
                tr(
                    lang,
                    "Board detected: settings stored on /user/config/os.cfg (DeltaFS WAL)",
                    "Ustawienia zapisywane w /user/config/os.cfg (DeltaFS z dziennikiem)",
                ),
                MUTED,
            );
            c.draw_text(
                46,
                370,
                tr(
                    lang,
                    "[Up/Down/Tab/1/2] or click: language   [Enter] Next   [F1] Help",
                    "[Strzalki/Tab/1/2] lub klik: jezyk   [Enter] Dalej   [F1] Pomoc",
                ),
                CYAN,
            );
            draw_button(c, BTN_NEXT, tr(lang, "Next >", "Dalej >"), true);
        }
        1 => {
            c.draw_text(
                46,
                96,
                tr(
                    lang,
                    "Set system clock (HH:MM):",
                    "Ustaw zegar systemowy (GG:MM):",
                ),
                TEXT,
            );
            c.draw_box(
                130,
                148,
                170,
                88,
                BG,
                if time_field == 0 { ACCENT } else { BORDER },
            );
            c.draw_box(
                340,
                148,
                170,
                88,
                BG,
                if time_field == 1 { ACCENT } else { BORDER },
            );

            let mut hb = [0u8; 8];
            let mut hw = BufWriter::new(&mut hb);
            hw.u32_pad2(u32::from(cfg.clock_hh));
            c.draw_text_centered(
                215,
                172,
                hw.as_str(),
                if time_field == 0 { ACCENT } else { TEXT },
                3,
            );
            c.draw_text_centered(215, 246, tr(lang, "Hours", "Godziny"), MUTED, 1);

            c.draw_text_centered(320, 172, ":", MUTED, 3);

            let mut mb = [0u8; 8];
            let mut mw = BufWriter::new(&mut mb);
            mw.u32_pad2(u32::from(cfg.clock_mm));
            c.draw_text_centered(
                425,
                172,
                mw.as_str(),
                if time_field == 1 { ACCENT } else { TEXT },
                3,
            );
            c.draw_text_centered(425, 246, tr(lang, "Minutes", "Minuty"), MUTED, 1);

            // Date boxes (DD - MM - YYYY) right below clock
            c.draw_box(
                130,
                286,
                104,
                56,
                BG,
                if time_field == 2 { ACCENT } else { BORDER },
            );
            c.draw_box(
                258,
                286,
                104,
                56,
                BG,
                if time_field == 3 { ACCENT } else { BORDER },
            );
            c.draw_box(
                386,
                286,
                124,
                56,
                BG,
                if time_field == 4 { ACCENT } else { BORDER },
            );

            let mut db = [0u8; 8];
            let mut dw = BufWriter::new(&mut db);
            dw.u32_pad2(u32::from(cfg.date_day));
            c.draw_text_centered(
                182,
                302,
                dw.as_str(),
                if time_field == 2 { ACCENT } else { TEXT },
                2,
            );

            let mut mob = [0u8; 8];
            let mut mow = BufWriter::new(&mut mob);
            mow.u32_pad2(u32::from(cfg.date_month));
            c.draw_text_centered(
                310,
                302,
                mow.as_str(),
                if time_field == 3 { ACCENT } else { TEXT },
                2,
            );

            let mut yb = [0u8; 8];
            let mut yw = BufWriter::new(&mut yb);
            yw.u32(u32::from(cfg.date_year));
            c.draw_text_centered(
                448,
                302,
                yw.as_str(),
                if time_field == 4 { ACCENT } else { TEXT },
                2,
            );

            c.draw_text_centered(
                320,
                352,
                tr(lang, "Date (DD - MM - YYYY)", "Data (DD - MM - RRRR)"),
                MUTED,
                1,
            );

            c.draw_text(
                46,
                372,
                tr(
                    lang,
                    "[Up/Down] Field  [Left/Right] -/+  Mouse: click field, left/right half",
                    "[Gora/Dol] Pole  [Lewo/Prawo] -/+  Mysz: klik pola, lewa/prawa polowa",
                ),
                CYAN,
            );
            let sel = TIME_FIELDS[time_field.min(4)];
            c.draw_text(sel.x + 6, sel.y + sel.h / 2 - 7, "-", ACCENT_AMBER);
            c.draw_text_right(sel.x + sel.w - 6, sel.y + sel.h / 2 - 7, "+", ACCENT_AMBER);
            draw_button(c, BTN_BACK, tr(lang, "< Back", "< Wstecz"), false);
            draw_button(c, BTN_NEXT, tr(lang, "Next >", "Dalej >"), true);
        }
        _ => {
            c.draw_text(
                46,
                96,
                tr(
                    lang,
                    "Setup complete! Hardware profile:",
                    "Konfiguracja gotowa! Profil sprzetu:",
                ),
                OK_GREEN,
            );

            c.draw_box(46, 134, 548, 168, BG, BORDER);
            c.draw_text(68, 154, caps.board_name_str(), ACCENT);

            let mut mb = [0u8; 96];
            let mut mw = BufWriter::new(&mut mb);
            mw.str("ARM64 SMP Cortex-A53 | RAM: ");
            mw.u32((caps.ram_total_bytes / (1024 * 1024)) as u32);
            mw.str(" MiB | Free: ");
            mw.u32((caps.ram_free_bytes / (1024 * 1024)) as u32);
            mw.str(" MiB");
            c.draw_text(68, 184, mw.as_str(), TEXT);

            c.draw_text(
                68,
                214,
                if wireless_enabled(caps) {
                    tr(
                        lang,
                        "Wireless Radio: Wi-Fi / Bluetooth detected (ready)",
                        "Lacznosc: Wykryto modul Wi-Fi / Bluetooth",
                    )
                } else {
                    tr(
                        lang,
                        "Wireless Radio: Not present (Wi-Fi/BT UI auto-hidden)",
                        "Lacznosc: Brak Wi-Fi/BT (opcje automatycznie ukryte)",
                    )
                },
                MUTED,
            );

            c.draw_text(
                68,
                244,
                tr(
                    lang,
                    "Partitions: /boot (FAT32)  /system (DeltaFS)  /user (DeltaFS WAL)",
                    "Partycje: /boot (FAT32)  /system (DeltaFS)  /user (DeltaFS WAL)",
                ),
                MUTED,
            );

            draw_button(c, BTN_BACK, tr(lang, "< Back", "< Wstecz"), false);
            c.draw_box(130, 326, 380, 46, PANEL, ACCENT);
            c.draw_text_centered(
                320,
                341,
                tr(
                    lang,
                    "[Enter] Open Hollow Star Desktop",
                    "[Enter] Otworz Pulpit Hollow Star",
                ),
                ACCENT,
                1,
            );
        }
    }
}

fn register_setup_menus(desktop: &DesktopClient, lang: Lang) {
    let setup_items = [
        (1, tr(lang, "Switch EN / PL", "Zmien EN / PL")),
        (2, tr(lang, "Next Step / Finish", "Nastepny krok")),
    ];
    let power_items = [
        (10, tr(lang, "Reboot / Reset", "Uruchom ponownie")),
        (11, tr(lang, "Shut Down", "Wylacz")),
    ];
    desktop.set_contextual_menus(&[
        (tr(lang, "Setup", "Konfiguracja"), &setup_items),
        (tr(lang, "Power", "Zasilanie"), &power_items),
    ]);
}
