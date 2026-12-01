#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Hollow Star OS+ Core Utilities Suite (`/system/apps/Apps.hsapp/exec`).
//!
//! Renders inside the compositor-provided `Shm` canvas via `libdelta_ui`:
//! `arg = 0` Sys Info | `1` Markdown Notes | `2` File Explorer |
//! `3` Media Player RT | `4` Calculator | `5` Games | `6` Settings.
//!
//! Every screen is fully usable with the mouse (`DesktopClient::poll_event`): clicks are mapped to
//! the same actions as the keyboard. Panels are frosted-glass over the starfield wallpaper with the
//! blur strength from **Settings -> Blur** (`os.cfg` `blur=`); Notes / Calc / Files use the system
//! clipboard (`Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Ctrl+A`).

mod calc;
mod games;

use games::{GameId, GameState, Key as GameKey};
use libdelta_ui::delta_abi::{
    AudioPacket, CLIPBOARD_MAX, FbPacket, IpcMessage, KeyCode, MSG_AUDIO_PLAY_TONE,
    MSG_FB_GET_INFO, SVC_AUDIO, SVC_FB, SVC_VFS, SysCaps, VfsPartitionStat, pack_msg, pointer_btn,
    unpack_msg,
};
use libdelta_ui::gfx::{
    ACCENT, ACCENT_AMBER, ACCENT_YELLOW, APP_W, BG, BORDER, CYAN, Canvas, MUTED, OK_GREEN, PANEL,
    PANEL_ALT, TEXT,
};
use libdelta_ui::{
    APP_LAYOUT_H, ArcSharpStyle, BLUR_MAX, BufWriter, DISPLAY_MODES, DesktopClient, InputEvent,
    Lang, OsConfig, Rect, Slider, TextEdit, app_origin, draw_wallpaper, measure_ubuntu, theme,
    to_app_local, tr, wireless_enabled,
};

const SETTINGS_ROWS: usize = 8;
const SET_ROW_Y: i32 = 64;
const SET_ROW_STEP: i32 = 42;
const SET_ROW_H: i32 = 36;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppMode {
    SysInfo = 0,
    Notes = 1,
    Files = 2,
    Media = 3,
    Calc = 4,
    GamesMenu = 5,
    Settings = 6,
}

impl AppMode {
    fn from_arg(arg: u64) -> Self {
        match arg {
            0 => Self::SysInfo,
            1 => Self::Notes,
            2 => Self::Files,
            3 => Self::Media,
            4 => Self::Calc,
            5 => Self::GamesMenu,
            6 => Self::Settings,
            _ => Self::SysInfo,
        }
    }
}

struct AppState {
    vfs: usize,
    fb_port: usize,
    audio: usize,
    caps: SysCaps,
    cfg: OsConfig,
    temp_mc: u32,
    bundle_count: u32,
    dkex_count: u32,
    dylib_count: u32,
    mode: AppMode,
    in_gameplay: bool,
    // Notes
    /// Note text with caret, mouse/keyboard selection and scroll position.
    note: TextEdit<512>,
    note_path: &'static str,
    note_status: &'static str,
    note_filter: [u8; 24],
    note_filter_len: usize,
    note_find_active: bool,
    /// Caret blink phase and idle tick counter.
    note_caret_on: bool,
    note_blink_ticks: u32,
    /// Caret rectangle `(x, y, w, h)` on screen from the last Notes render (blink presents).
    note_caret_rect: core::cell::Cell<Option<(i32, i32, i32, i32)>>,
    /// Left button held after pressing inside the editor: drags extend the selection.
    note_dragging: bool,
    /// Settings slider row being dragged with the mouse.
    settings_drag: Option<usize>,
    // Files
    file_dir: [u8; 64],
    file_dir_len: usize,
    file_sel: usize,
    file_preview: [u8; 256],
    file_preview_len: usize,
    // Media
    media_track: usize,
    media_playing: bool,
    // Calc
    calc_expr: [u8; 48],
    calc_len: usize,
    calc_res: [u8; 48],
    calc_res_len: usize,
    calc_fraction: bool,
    // Games & Settings
    game_menu_sel: usize,
    game: GameState,
    settings_sel: usize,
}

impl AppState {
    fn new(
        vfs: usize,
        fb_port: usize,
        audio: usize,
        caps: SysCaps,
        cfg: OsConfig,
        arg: u64,
    ) -> Self {
        let mut s = Self {
            vfs,
            fb_port,
            audio,
            caps,
            cfg,
            temp_mc: query_soc_temp_mc(fb_port).unwrap_or(42_000),
            bundle_count: 0,
            dkex_count: 0,
            dylib_count: 0,
            mode: AppMode::from_arg(arg),
            in_gameplay: false,
            note: TextEdit::new(),
            note_path: "/user/notes/welcome.md",
            note_status: "",
            note_filter: [0; 24],
            note_filter_len: 0,
            note_find_active: false,
            note_caret_on: true,
            note_blink_ticks: 0,
            note_caret_rect: core::cell::Cell::new(None),
            note_dragging: false,
            settings_drag: None,
            file_dir: [0; 64],
            file_dir_len: 1,
            file_sel: 0,
            file_preview: [0; 256],
            file_preview_len: 0,
            media_track: 0,
            media_playing: false,
            calc_expr: [0; 48],
            calc_len: 0,
            calc_res: [0; 48],
            calc_res_len: 0,
            calc_fraction: false,
            game_menu_sel: 0,
            game: GameState::new(GameId::Brick),
            settings_sel: 0,
        };
        s.file_dir[0] = b'/';
        s.refresh_counts();
        s.load_note("/user/notes/welcome.md");
        s.set_calc_default();
        s
    }

    fn refresh_counts(&mut self) {
        self.dkex_count = count_entries(self.vfs, "/system/Library/Extensions", ".dkex");
        self.dylib_count = count_entries(self.vfs, "/system/lib", ".dylib");
        self.bundle_count = count_entries(self.vfs, "/system/apps", ".hsapp")
            + count_entries(self.vfs, "/user/apps", ".hsapp");
    }

    fn load_note(&mut self, path: &'static str) {
        self.note_path = path;
        let n = libdelta::vfs_read_file(self.vfs, path, self.note.storage_mut()).unwrap_or(0);
        self.note.set_len(n);
    }

    fn save_note(&mut self) {
        let _ = libdelta::vfs_mkdir(self.vfs, "/user/notes");
        let _ = libdelta::vfs_write_file(self.vfs, self.note_path, self.note.text());
        self.note_status = tr(self.cfg.lang, "Saved!", "Zapisano!");
    }

    fn set_calc_default(&mut self) {
        let sample = b"sqrt(144)+3/2";
        self.calc_expr[..sample.len()].copy_from_slice(sample);
        self.calc_len = sample.len();
        self.eval_calc();
    }

    fn eval_calc(&mut self) {
        let expr = core::str::from_utf8(&self.calc_expr[..self.calc_len]).unwrap_or("");
        match calc::eval_expr(expr) {
            Ok(v) => {
                self.calc_res_len = if self.calc_fraction {
                    calc::format_fraction(v, &mut self.calc_res)
                } else {
                    calc::format_decimal(v, &mut self.calc_res)
                };
            }
            Err(e) => {
                let b = e.as_bytes();
                let n = b.len().min(self.calc_res.len());
                self.calc_res[..n].copy_from_slice(&b[..n]);
                self.calc_res_len = n;
            }
        }
    }
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let Ok(mut desktop) = DesktopClient::connect() else {
        return 1;
    };
    let vfs = libdelta::wait_for_service(SVC_VFS);
    let fb_port = libdelta::wait_for_service(SVC_FB);
    let audio = libdelta::wait_for_service(SVC_AUDIO);
    let caps = libdelta::sys_caps().unwrap_or_else(|_| SysCaps::empty());

    let mut cfg = OsConfig::defaults();
    cfg.load_from_vfs(vfs);

    let mut app = AppState::new(vfs, fb_port, audio, caps, cfg, desktop.launch_arg);
    desktop.set_frost(app.cfg.blur);
    register_mode_menus(&desktop, app.mode, app.cfg.lang);
    let mut dirty = true;
    // Only the Notes caret blinked: present just its rectangle (keeps the mouse cursor smooth).
    let mut blink_only = false;
    // The previous frame was a game frame (the first one must be a full present).
    let mut was_gameplay = false;

    loop {
        if dirty || app.in_gameplay {
            if app.in_gameplay {
                app.game.tick();
                if app.game.game_over {
                    let prev = match app.game.active {
                        GameId::Brick => app.cfg.high_score_brick,
                        GameId::Tetris => app.cfg.high_score_tetris,
                        GameId::Racing => app.cfg.high_score_race,
                    };
                    if app.game.score > prev {
                        match app.game.active {
                            GameId::Brick => app.cfg.high_score_brick = app.game.score,
                            GameId::Tetris => app.cfg.high_score_tetris = app.game.score,
                            GameId::Racing => app.cfg.high_score_race = app.game.score,
                        }
                        app.cfg.save_to_vfs(vfs);
                    }
                }
            }
            app.note_caret_rect.set(None);
            render_app(&mut desktop.canvas, &app);
            if app.in_gameplay && was_gameplay {
                // Game frames only change the fixed app layout area: present just that, so the
                // compositor skips the frosted Topbar and full-frame copies every 24 ms.
                let (ox, oy) = app_origin(desktop.canvas.width, desktop.canvas.height);
                desktop.present_rect(ox, oy, APP_W as i32, APP_LAYOUT_H);
            } else {
                match app.note_caret_rect.get() {
                    Some((x, y, w, h)) if blink_only => desktop.present_rect(x, y, w, h),
                    _ => desktop.present(),
                }
            }
            was_gameplay = app.in_gameplay;
            dirty = false;
            blink_only = false;
        }

        let (key, ch) = match desktop.poll_event() {
            None => {
                if app.mode == AppMode::Notes && !app.in_gameplay {
                    app.note_blink_ticks += 1;
                    if app.note_blink_ticks >= 30 {
                        app.note_blink_ticks = 0;
                        app.note_caret_on = !app.note_caret_on;
                        blink_only = !dirty;
                        dirty = true;
                    }
                }
                libdelta_ui::sleep_ms(if app.in_gameplay { 24 } else { 16 });
                continue;
            }
            Some(InputEvent::Key(k, c)) => (k, c),
            Some(InputEvent::Scroll(d)) if app.mode == AppMode::Notes && !app.in_gameplay => {
                let visible = notes_visible_lines(&app);
                app.note.scroll_by(-3 * i32::from(d.signum()), visible);
                dirty = true;
                continue;
            }
            Some(InputEvent::Scroll(d)) => {
                if d > 0 {
                    (KeyCode::Up, 0)
                } else {
                    (KeyCode::Down, 0)
                }
            }
            Some(InputEvent::Drag { x, y, .. }) => {
                let (lx, ly) = to_app_local(desktop.canvas.width, desktop.canvas.height, x, y);
                dirty |= pointer_drag(&mut app, &mut desktop, lx, ly);
                continue;
            }
            Some(InputEvent::Release { x, y, .. }) => {
                let (lx, ly) = to_app_local(desktop.canvas.width, desktop.canvas.height, x, y);
                dirty |= pointer_drag(&mut app, &mut desktop, lx, ly);
                app.note_dragging = false;
                if let Some(sel) = app.settings_drag.take() {
                    apply_setting_change(&mut app, &mut desktop, sel);
                    dirty = true;
                }
                continue;
            }
            Some(InputEvent::Click { x, y, buttons }) => {
                let (lx, ly) = to_app_local(desktop.canvas.width, desktop.canvas.height, x, y);
                match click_to_action(&mut app, lx, ly, buttons) {
                    ClickOutcome::None => continue,
                    ClickOutcome::Redraw => {
                        dirty = true;
                        continue;
                    }
                    ClickOutcome::Setting(sel) => {
                        apply_setting_change(&mut app, &mut desktop, sel);
                        dirty = true;
                        continue;
                    }
                    ClickOutcome::Key(k, c) => {
                        dirty = true;
                        (k, c)
                    }
                }
            }
        };

        if app.in_gameplay {
            match key {
                KeyCode::Esc => {
                    app.in_gameplay = false;
                    dirty = true;
                }
                KeyCode::Left => app.game.on_key(GameKey::Left),
                KeyCode::Right => app.game.on_key(GameKey::Right),
                KeyCode::Up => app.game.on_key(GameKey::Up),
                KeyCode::Down => app.game.on_key(GameKey::Down),
                KeyCode::Enter => app.game.on_key(GameKey::Action),
                KeyCode::Char if ch == b' ' => app.game.on_key(GameKey::Action),
                _ => {}
            }
            continue;
        }

        if key == KeyCode::MenuAction {
            match ch {
                90 => {
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                91 => {
                    desktop.request_reboot();
                    return 0;
                }
                92 => {
                    desktop.request_shutdown();
                    return 0;
                }
                1 => match app.mode {
                    AppMode::SysInfo => {
                        app.caps = libdelta::sys_caps().unwrap_or(app.caps);
                        app.temp_mc = query_soc_temp_mc(app.fb_port).unwrap_or(app.temp_mc);
                        app.refresh_counts();
                        dirty = true;
                    }
                    AppMode::Notes => {
                        app.save_note();
                        dirty = true;
                    }
                    AppMode::Files => {
                        activate_file_entry(&mut app);
                        dirty = true;
                    }
                    AppMode::Media => {
                        app.media_playing = true;
                        render_app(&mut desktop.canvas, &app);
                        desktop.present();
                        play_demo_track(
                            app.audio,
                            app.media_track,
                            app.cfg.volume,
                            app.cfg.audio_route,
                        );
                        app.media_playing = false;
                        dirty = true;
                    }
                    AppMode::Calc => {
                        app.calc_fraction = !app.calc_fraction;
                        app.eval_calc();
                        dirty = true;
                    }
                    AppMode::GamesMenu => {
                        let gid = match app.game_menu_sel {
                            0 => GameId::Brick,
                            1 => GameId::Tetris,
                            _ => GameId::Racing,
                        };
                        app.game.reset(gid);
                        app.in_gameplay = true;
                    }
                    AppMode::Settings => {
                        adjust_setting(&mut app.cfg, 0, 1);
                        app.cfg.save_to_vfs(app.vfs);
                        register_mode_menus(&desktop, app.mode, app.cfg.lang);
                        desktop.notify_config_updated();
                        dirty = true;
                    }
                },
                2 => match app.mode {
                    AppMode::Notes => {
                        app.load_note("/user/notes/scratch.md");
                        app.note.clear();
                        app.note_status = tr(app.cfg.lang, "New note", "Nowa notatka");
                        dirty = true;
                    }
                    AppMode::Files => {
                        pop_dir_segment(&mut app.file_dir, &mut app.file_dir_len);
                        app.file_sel = 0;
                        app.file_preview_len = 0;
                        dirty = true;
                    }
                    AppMode::Media => {
                        app.media_track = (app.media_track + 1) % 3;
                        dirty = true;
                    }
                    AppMode::Calc => {
                        app.set_calc_default();
                        dirty = true;
                    }
                    AppMode::GamesMenu => {
                        app.game_menu_sel = (app.game_menu_sel + 1) % 3;
                        dirty = true;
                    }
                    AppMode::Settings => {
                        adjust_setting(&mut app.cfg, 4, 1);
                        app.cfg.save_to_vfs(app.vfs);
                        let _ = desktop
                            .set_resolution(u32::from(app.cfg.res_w), u32::from(app.cfg.res_h));
                        desktop.notify_config_updated();
                        dirty = true;
                    }
                    AppMode::SysInfo => {}
                },
                4..=7 if app.mode == AppMode::Notes => {
                    let k = [
                        KeyCode::CtrlX,
                        KeyCode::CtrlC,
                        KeyCode::CtrlV,
                        KeyCode::CtrlA,
                    ][usize::from(ch - 4)];
                    notes_clipboard(&mut app, &desktop, k);
                    dirty = true;
                }
                4 | 5 if app.mode == AppMode::Calc => {
                    calc_clipboard(
                        &mut app,
                        &desktop,
                        if ch == 4 {
                            KeyCode::CtrlC
                        } else {
                            KeyCode::CtrlV
                        },
                    );
                    dirty = true;
                }
                4 if app.mode == AppMode::Files => {
                    files_copy_path(&mut app, &desktop);
                    dirty = true;
                }
                3 => match app.mode {
                    AppMode::Notes => {
                        app.note_find_active = !app.note_find_active;
                        dirty = true;
                    }
                    AppMode::Files => {
                        let _ = libdelta::vfs_expand_user(app.vfs, 0);
                        dirty = true;
                    }
                    AppMode::Calc => {
                        app.calc_len = 0;
                        app.calc_res_len = 0;
                        dirty = true;
                    }
                    AppMode::Settings => {
                        app.cfg.setup_done = false;
                        app.cfg.save_to_vfs(app.vfs);
                        desktop.notify_config_updated();
                        dirty = true;
                    }
                    _ => {}
                },
                _ => {}
            }
            continue;
        }

        match app.mode {
            AppMode::SysInfo => match key {
                KeyCode::Esc | KeyCode::Enter => {
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                KeyCode::Char if ch == b'r' || ch == b'R' => {
                    app.caps = libdelta::sys_caps().unwrap_or(app.caps);
                    app.temp_mc = query_soc_temp_mc(app.fb_port).unwrap_or(app.temp_mc);
                    app.refresh_counts();
                    dirty = true;
                }
                _ => {}
            },
            AppMode::Notes => {
                app.note_status = "";
                app.note_caret_on = true;
                app.note_blink_ticks = 0;
                match key {
                    KeyCode::Esc => {
                        if app.note_find_active {
                            app.note_find_active = false;
                        } else {
                            desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                            return 0;
                        }
                        dirty = true;
                    }
                    KeyCode::CtrlS => {
                        app.save_note();
                        dirty = true;
                    }
                    KeyCode::CtrlN => {
                        app.load_note("/user/notes/scratch.md");
                        app.note.clear();
                        app.note_status = tr(app.cfg.lang, "New note", "Nowa notatka");
                        dirty = true;
                    }
                    KeyCode::CtrlF => {
                        app.note_find_active = !app.note_find_active;
                        dirty = true;
                    }
                    KeyCode::CtrlA | KeyCode::CtrlC | KeyCode::CtrlX | KeyCode::CtrlV => {
                        notes_clipboard(&mut app, &desktop, key);
                        dirty = true;
                    }
                    KeyCode::Backspace => {
                        if app.note_find_active {
                            if app.note_filter_len > 0 {
                                app.note_filter_len -= 1;
                            }
                        } else {
                            app.note.backspace();
                        }
                        dirty = true;
                    }
                    KeyCode::Enter => {
                        if app.note_find_active {
                            app.note_find_active = false;
                        } else {
                            app.note.insert(b"\n");
                        }
                        dirty = true;
                    }
                    KeyCode::Left => {
                        app.note.move_left();
                        dirty = true;
                    }
                    KeyCode::Right => {
                        app.note.move_right();
                        dirty = true;
                    }
                    KeyCode::Up => {
                        app.note.move_line(-1);
                        dirty = true;
                    }
                    KeyCode::Down => {
                        app.note.move_line(1);
                        dirty = true;
                    }
                    KeyCode::Char if (0x20..=0x7E).contains(&ch) => {
                        if app.note_find_active {
                            if app.note_filter_len < app.note_filter.len() {
                                app.note_filter[app.note_filter_len] = ch;
                                app.note_filter_len += 1;
                            }
                        } else {
                            app.note.insert(&[ch]);
                        }
                        dirty = true;
                    }
                    _ => {}
                }
                let visible = notes_visible_lines(&app);
                app.note.ensure_cursor_visible(visible);
            }
            AppMode::Files => match key {
                KeyCode::Esc => {
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                KeyCode::Up => {
                    app.file_sel = app.file_sel.saturating_sub(1);
                    dirty = true;
                }
                KeyCode::Down => {
                    app.file_sel += 1;
                    dirty = true;
                }
                KeyCode::Left | KeyCode::Backspace => {
                    pop_dir_segment(&mut app.file_dir, &mut app.file_dir_len);
                    app.file_sel = 0;
                    app.file_preview_len = 0;
                    dirty = true;
                }
                KeyCode::Enter | KeyCode::Right => {
                    activate_file_entry(&mut app);
                    dirty = true;
                }
                KeyCode::Char if ch == b'e' || ch == b'E' => {
                    let _ = libdelta::vfs_expand_user(app.vfs, 0);
                    dirty = true;
                }
                KeyCode::CtrlC => {
                    files_copy_path(&mut app, &desktop);
                    dirty = true;
                }
                _ => {}
            },
            AppMode::Media => match key {
                KeyCode::Esc => {
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                KeyCode::Up => {
                    app.media_track = (app.media_track + 2) % 3;
                    dirty = true;
                }
                KeyCode::Down | KeyCode::Tab => {
                    app.media_track = (app.media_track + 1) % 3;
                    dirty = true;
                }
                KeyCode::Enter => {
                    app.media_playing = true;
                    render_app(&mut desktop.canvas, &app);
                    desktop.present();
                    play_demo_track(
                        app.audio,
                        app.media_track,
                        app.cfg.volume,
                        app.cfg.audio_route,
                    );
                    app.media_playing = false;
                    dirty = true;
                }
                KeyCode::Char if ch == b' ' => {
                    app.media_playing = true;
                    render_app(&mut desktop.canvas, &app);
                    desktop.present();
                    play_demo_track(
                        app.audio,
                        app.media_track,
                        app.cfg.volume,
                        app.cfg.audio_route,
                    );
                    app.media_playing = false;
                    dirty = true;
                }
                _ => {}
            },
            AppMode::Calc => match key {
                KeyCode::Esc => {
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                KeyCode::Tab => {
                    app.calc_fraction = !app.calc_fraction;
                    app.eval_calc();
                    dirty = true;
                }
                KeyCode::Backspace => {
                    if app.calc_len > 0 {
                        app.calc_len -= 1;
                        app.eval_calc();
                    }
                    dirty = true;
                }
                KeyCode::Enter => {
                    app.eval_calc();
                    dirty = true;
                }
                KeyCode::Char if ch == b'c' || ch == b'C' => {
                    app.calc_len = 0;
                    app.calc_res_len = 0;
                    dirty = true;
                }
                KeyCode::CtrlC | KeyCode::CtrlV | KeyCode::CtrlX => {
                    calc_clipboard(&mut app, &desktop, key);
                    dirty = true;
                }
                KeyCode::Char if (0x20..=0x7E).contains(&ch) => {
                    if app.calc_len < app.calc_expr.len() {
                        app.calc_expr[app.calc_len] = ch;
                        app.calc_len += 1;
                        app.eval_calc();
                    }
                    dirty = true;
                }
                _ => {}
            },
            AppMode::GamesMenu => match key {
                KeyCode::Esc => {
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                KeyCode::Up => {
                    app.game_menu_sel = (app.game_menu_sel + 2) % 3;
                    dirty = true;
                }
                KeyCode::Down | KeyCode::Tab => {
                    app.game_menu_sel = (app.game_menu_sel + 1) % 3;
                    dirty = true;
                }
                KeyCode::Enter => {
                    let gid = match app.game_menu_sel {
                        0 => GameId::Brick,
                        1 => GameId::Tetris,
                        _ => GameId::Racing,
                    };
                    app.game.reset(gid);
                    app.in_gameplay = true;
                }
                KeyCode::Char if (b'1'..=b'3').contains(&ch) => {
                    let idx = usize::from(ch - b'1');
                    let gid = [GameId::Brick, GameId::Tetris, GameId::Racing][idx];
                    app.game.reset(gid);
                    app.in_gameplay = true;
                }
                _ => {}
            },
            AppMode::Settings => match key {
                KeyCode::Esc => {
                    desktop.request_launch("/system/apps/Launcher.hsapp/exec", 0);
                    return 0;
                }
                KeyCode::Up => {
                    app.settings_sel = (app.settings_sel + SETTINGS_ROWS - 1) % SETTINGS_ROWS;
                    dirty = true;
                }
                KeyCode::Down | KeyCode::Tab => {
                    app.settings_sel = (app.settings_sel + 1) % SETTINGS_ROWS;
                    dirty = true;
                }
                KeyCode::Left => {
                    adjust_setting(&mut app.cfg, app.settings_sel, -1);
                    let sel = app.settings_sel;
                    apply_setting_change(&mut app, &mut desktop, sel);
                    dirty = true;
                }
                KeyCode::Right | KeyCode::Enter => {
                    adjust_setting(&mut app.cfg, app.settings_sel, 1);
                    let sel = app.settings_sel;
                    apply_setting_change(&mut app, &mut desktop, sel);
                    dirty = true;
                }
                KeyCode::Char if ch == b'r' || ch == b'R' => {
                    app.cfg.setup_done = false;
                    app.cfg.save_to_vfs(app.vfs);
                    desktop.notify_config_updated();
                    dirty = true;
                }
                _ => {}
            },
        }
    }
}

fn adjust_setting(cfg: &mut OsConfig, sel: usize, delta: i32) {
    match sel {
        0 => {
            cfg.lang = if cfg.lang == Lang::En {
                Lang::Pl
            } else {
                Lang::En
            };
        }
        1 => {
            let v = i32::from(cfg.volume) + delta * 10;
            cfg.volume = v.clamp(0, 100) as u8;
        }
        2 => {
            cfg.audio_route = 1 - cfg.audio_route;
        }
        3 => {
            let b = i32::from(cfg.brightness) + delta * 10;
            cfg.brightness = b.clamp(30, 100) as u8;
        }
        5 => {
            let b = i32::from(cfg.blur) + delta;
            cfg.blur = b.clamp(0, i32::from(BLUR_MAX)) as u8;
        }
        6 => {
            let n = i32::from(theme::SCHEME_COUNT);
            cfg.accent = (i32::from(cfg.accent) + delta).rem_euclid(n) as u8;
        }
        7 => {
            let n = i32::from(theme::CURSOR_STYLE_COUNT);
            cfg.cursor = (i32::from(cfg.cursor) + delta).rem_euclid(n) as u8;
        }
        _ => {
            let cur = DISPLAY_MODES
                .iter()
                .position(|&m| m == (cfg.res_w, cfg.res_h))
                .unwrap_or(0) as i32;
            let len = DISPLAY_MODES.len() as i32;
            let next = (cur + delta).rem_euclid(len) as usize;
            let (nw, nh) = DISPLAY_MODES[next];
            cfg.res_w = nw;
            cfg.res_h = nh;
        }
    }
}

/// Persists a changed setting row and applies its side effects (menus, resolution, blur, compositor).
fn apply_setting_change(app: &mut AppState, desktop: &mut DesktopClient, sel: usize) {
    app.settings_sel = sel;
    app.cfg.save_to_vfs(app.vfs);
    match sel {
        0 => register_mode_menus(desktop, app.mode, app.cfg.lang),
        4 => {
            let _ = desktop.set_resolution(u32::from(app.cfg.res_w), u32::from(app.cfg.res_h));
        }
        5 => desktop.set_frost(app.cfg.blur),
        // The compositor reloads `os.cfg` (Topbar + cursor) on `notify_config_updated`.
        6 => theme::set_scheme(app.cfg.accent),
        _ => {}
    }
    desktop.notify_config_updated();
}

fn render_app(c: &mut Canvas, app: &AppState) {
    if app.in_gameplay {
        c.set_origin(0, 0);
        c.clear(BG);
    } else {
        draw_wallpaper(c);
    }
    let (ox, oy) = app_origin(c.width, c.height);
    c.set_origin(ox, oy);

    if app.in_gameplay {
        let hs = match app.game.active {
            GameId::Brick => app.cfg.high_score_brick,
            GameId::Tetris => app.cfg.high_score_tetris,
            GameId::Racing => app.cfg.high_score_race,
        };
        app.game.draw(c, app.cfg.lang, hs);
        return;
    }

    let lang = app.cfg.lang;

    match app.mode {
        AppMode::SysInfo => render_sysinfo(c, app, lang),
        AppMode::Notes => render_notes(c, app, lang),
        AppMode::Files => render_files(c, app, lang),
        AppMode::Media => render_media(c, app, lang),
        AppMode::Calc => render_calc(c, app, lang),
        AppMode::GamesMenu => render_games_menu(c, app, lang),
        AppMode::Settings => render_settings(c, app, lang),
    }
}

fn draw_app_header(c: &mut Canvas, title: &str, hint: &str) {
    c.frost_box(
        16,
        10,
        (APP_W - 32) as i32,
        40,
        ArcSharpStyle::cyberdeck_card(),
        PANEL,
        205,
        ACCENT_YELLOW,
        ACCENT_AMBER,
    );
    c.draw_text(28, 23, title, ACCENT_YELLOW);
    c.draw_text_right((APP_W - 28) as i32, 23, hint, MUTED);
}

/// Translucent frosted content panel (solid when blur is `0`).
fn panel(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, tint: u32, border: u32) {
    let alpha = if tint == BG { 220 } else { 190 };
    c.frost_box(
        x,
        y,
        w,
        h,
        ArcSharpStyle::pda_tile(),
        tint,
        alpha,
        border,
        border,
    );
}

/// Small clickable text button (same geometry is used for hit-testing).
fn draw_button(c: &mut Canvas, r: Rect, label: &str, hot: bool) {
    c.draw_arc_box(
        r.x,
        r.y,
        r.w,
        r.h,
        ArcSharpStyle::pda_tile(),
        if hot { PANEL_ALT } else { PANEL },
        if hot { ACCENT_YELLOW } else { BORDER },
        if hot { ACCENT_AMBER } else { BORDER },
    );
    c.draw_text_centered(
        r.x + r.w / 2,
        r.y + (r.h - 14) / 2,
        label,
        if hot { ACCENT } else { TEXT },
        1,
    );
}

const SYS_BTN_DESKTOP: Rect = Rect::new(34, 392, 150, 28);
const SYS_BTN_REFRESH: Rect = Rect::new(196, 392, 150, 28);

fn render_sysinfo(c: &mut Canvas, app: &AppState, lang: Lang) {
    draw_app_header(
        c,
        tr(lang, "System Info & Telemetry", "Informacje o Systemie"),
        "[R] Refresh  [F2] Menu  [Esc] Desktop",
    );
    panel(c, 16, 62, (APP_W - 32) as i32, 370, PANEL, BORDER);

    c.draw_text(34, 76, app.caps.board_name_str(), ACCENT);

    let mut line = [0u8; 80];
    let mut w = BufWriter::new(&mut line);
    w.str(tr(
        lang,
        "Architecture: ARM64 (4x Cortex-A53 SMP) | EL0 Microkernel",
        "Architektura: ARM64 (4x Cortex-A53 SMP) | Mikrojądro EL0",
    ));
    c.draw_text(34, 100, w.as_str(), TEXT);

    let mut ram = [0u8; 64];
    let mut rw = BufWriter::new(&mut ram);
    rw.str(tr(lang, "Memory: ", "Pamięć: "));
    rw.u32((app.caps.ram_free_bytes / (1024 * 1024)) as u32);
    rw.str(" MiB free / ");
    rw.u32((app.caps.ram_total_bytes / (1024 * 1024)) as u32);
    rw.str(" MiB total");
    c.draw_text(34, 124, rw.as_str(), OK_GREEN);

    let mut th = [0u8; 64];
    let mut tw = BufWriter::new(&mut th);
    tw.str(tr(lang, "SoC Temp: ", "Temp SoC: "));
    tw.u32(app.temp_mc / 1000);
    tw.str(" C | Uptime: ");
    tw.u32((app.caps.uptime_ms / 1000) as u32);
    tw.str(" s");
    c.draw_text(34, 148, tw.as_str(), CYAN);

    c.draw_text(
        34,
        172,
        if wireless_enabled(&app.caps) {
            tr(
                lang,
                "Wireless: Wi-Fi / BT available",
                "Łączność: Wi-Fi / BT dostępne",
            )
        } else {
            tr(
                lang,
                "Wireless: None (Raspberry Pi Ethernet)",
                "Łączność: Brak modułu Wi-Fi/BT",
            )
        },
        MUTED,
    );

    let mut pkg = [0u8; 80];
    let mut pw = BufWriter::new(&mut pkg);
    pw.str(tr(lang, "Packages & Ext: ", "Pakiety i rozszerzenia: "));
    pw.u32(app.bundle_count);
    pw.str(" .hsapp  |  ");
    pw.u32(app.dkex_count);
    pw.str(" .dkex  |  ");
    pw.u32(app.dylib_count);
    pw.str(" .dylib");
    c.draw_text(34, 198, pw.as_str(), ACCENT_AMBER);

    c.draw_text(
        34,
        232,
        tr(
            lang,
            "Mounted Filesystems (VFS):",
            "Zamontowane systemy plików (VFS):",
        ),
        ACCENT,
    );
    // SAFETY: `VfsPartitionStat` is POD zero-initializable.
    let mut stats: [VfsPartitionStat; 4] = [unsafe { core::mem::zeroed() }; 4];
    let n = libdelta::vfs_statfs(app.vfs, &mut stats).unwrap_or(0);
    let mut y = 258;
    for st in &stats[..n] {
        let mut sb = [0u8; 72];
        let mut sw = BufWriter::new(&mut sb);
        let m = core::str::from_utf8(&st.mount[..st.mount_len as usize]).unwrap_or("?");
        let f = core::str::from_utf8(&st.fs_type[..st.fs_len as usize]).unwrap_or("?");
        sw.str(m);
        sw.str(" -> ");
        sw.str(f);
        sw.str(" (");
        sw.u32((st.total_bytes.saturating_sub(st.free_bytes) / 1024) as u32);
        sw.str("/");
        sw.u32((st.total_bytes / 1024) as u32);
        sw.str(" KiB)");
        c.draw_text(46, y, sw.as_str(), TEXT);
        y += 24;
    }

    c.draw_text(
        34,
        362,
        "Mach/OSX: /system/Library/Extensions (*.dkex) + /system/lib/*.dylib",
        CYAN,
    );
    draw_button(
        c,
        SYS_BTN_DESKTOP,
        tr(lang, "Desktop [Esc]", "Pulpit [Esc]"),
        false,
    );
    draw_button(
        c,
        SYS_BTN_REFRESH,
        tr(lang, "Refresh [R]", "Odswiez [R]"),
        false,
    );
}

fn render_notes(c: &mut Canvas, app: &AppState, lang: Lang) {
    draw_app_header(
        c,
        tr(lang, "Markdown Notes", "Notatki Markdown"),
        "[Ctrl+S] Save  [Ctrl+N] New  [Ctrl+F] Find  [Esc]",
    );
    panel(c, 16, 62, (APP_W - 32) as i32, 344, BG, BORDER);

    c.draw_text(28, 72, app.note_path, CYAN);
    if !app.note_status.is_empty() {
        c.draw_text_right((APP_W - 28) as i32, 72, app.note_status, OK_GREEN);
    }

    if app.note_find_active {
        c.draw_box(28, 94, (APP_W - 56) as i32, 24, PANEL, ACCENT);
        let q = core::str::from_utf8(&app.note_filter[..app.note_filter_len]).unwrap_or("");
        c.draw_text(36, 99, "Find: ", ACCENT);
        c.draw_text(78, 99, q, TEXT);
    }

    let filter = core::str::from_utf8(&app.note_filter[..app.note_filter_len]).unwrap_or("");
    let first_y = notes_first_line_y(app);
    let visible = notes_visible_lines(app);
    let text = app.note.text();
    let sel = app.note.selection();
    let cursor = app.note.cursor();

    for (row, (start, end)) in app
        .note
        .line_ranges()
        .enumerate()
        .skip(app.note.scroll)
        .take(visible)
    {
        let y = first_y + (row - app.note.scroll) as i32 * NOTES_LINE_H;
        let bytes = &text[start..end];
        let line = core::str::from_utf8(bytes).unwrap_or("");

        // Selection highlight (character-precise; a selected line break extends a little).
        if let Some((s0, s1)) = sel {
            let a = s0.max(start);
            let b = s1.min(end);
            if a <= b && s0 <= end && s1 > start {
                let x0 = NOTES_TEXT_X + note_measure(&bytes[..a - start]);
                let mut x1 = NOTES_TEXT_X + note_measure(&bytes[..b - start]);
                if s1 > end {
                    x1 += 6;
                }
                if x1 > x0 {
                    c.fill_rect(x0, y - 2, x1 - x0, 19, NOTES_SEL_BG);
                }
            }
        }

        let color = if !filter.is_empty() && line.contains(filter) {
            OK_GREEN
        } else if line.starts_with('#') {
            ACCENT
        } else if line.starts_with('-') || line.starts_with('*') {
            CYAN
        } else {
            TEXT
        };
        c.draw_text(NOTES_TEXT_X, y, line, color);

        if !app.note_find_active && (start..=end).contains(&cursor) {
            let cx = NOTES_TEXT_X + note_measure(&bytes[..cursor - start]);
            let (ox, oy) = c.origin();
            app.note_caret_rect.set(Some((cx + ox, y - 2 + oy, 2, 18)));
            if app.note_caret_on {
                c.fill_rect(cx, y - 2, 2, 18, ACCENT_AMBER);
            }
        }
    }

    // Caret position / scroll indicator.
    let (line_no, col) = app.note.cursor_line_col();
    let mut pos = [0u8; 40];
    let mut pw = BufWriter::new(&mut pos);
    pw.str(tr(lang, "Ln ", "Wiersz "));
    pw.u32(line_no as u32 + 1);
    pw.str(tr(lang, ", Col ", ", Kol "));
    pw.u32(col as u32 + 1);
    pw.str("  ");
    pw.u32(app.note.len() as u32);
    pw.str("/512 B");
    c.draw_text_right((APP_W - 28) as i32, 386, pw.as_str(), MUTED);

    for (i, (label, _)) in notes_toolbar(lang).iter().enumerate() {
        draw_button(c, notes_toolbar_rect(i), label, false);
    }
}

const NOTES_LINE_H: i32 = 20;
const NOTES_LAST_Y: i32 = 362;
const NOTES_TEXT_X: i32 = 28;
const NOTES_SEL_BG: u32 = 0x0035_4A6E;

fn note_measure(bytes: &[u8]) -> i32 {
    measure_ubuntu(core::str::from_utf8(bytes).unwrap_or(""), 1)
}

fn notes_visible_lines(app: &AppState) -> usize {
    ((NOTES_LAST_Y - notes_first_line_y(app)) / NOTES_LINE_H + 1).max(1) as usize
}

/// Text index under app-local point `(x, y)` in the Notes editor (clamped to the viewport rows).
fn notes_index_at(app: &AppState, x: i32, y: i32) -> usize {
    let first = notes_first_line_y(app);
    let row = ((y - (first - 2)).max(0) / NOTES_LINE_H) as usize;
    let row = row.min(notes_visible_lines(app) - 1);
    app.note
        .index_at(app.note.scroll + row, x - NOTES_TEXT_X, note_measure)
}

/// Handles a pointer drag / release at app-local `(x, y)`: extends the Notes selection (with
/// auto-scroll at the viewport edges) or moves a dragged Settings slider. Returns `dirty`.
fn pointer_drag(app: &mut AppState, desktop: &mut DesktopClient, x: i32, y: i32) -> bool {
    if app.mode == AppMode::Notes && app.note_dragging {
        let visible = notes_visible_lines(app);
        if y < notes_first_line_y(app) - 2 {
            app.note.scroll_by(-1, visible);
        } else if y > NOTES_LAST_Y + NOTES_LINE_H {
            app.note.scroll_by(1, visible);
        }
        let idx = notes_index_at(app, x, y);
        app.note.move_to(idx, true);
        app.note_caret_on = true;
        return true;
    }
    if app.mode == AppMode::Settings
        && let Some(row) = app.settings_drag
        && let Some((slider, _, _)) = settings_slider(row)
    {
        let r = slider.rect;
        let pos = slider
            .value_at(x.clamp(r.x, r.x + r.w), r.y + r.h / 2)
            .unwrap_or(0);
        if pos != settings_slider_pos(&app.cfg, row) {
            settings_set_slider(&mut app.cfg, row, pos);
            if row == 5 {
                desktop.set_frost(app.cfg.blur);
            }
            return true;
        }
    }
    false
}

fn notes_first_line_y(app: &AppState) -> i32 {
    if app.note_find_active { 126 } else { 100 }
}

fn notes_toolbar(lang: Lang) -> [(&'static str, KeyCode); 7] {
    [
        (tr(lang, "Save", "Zapisz"), KeyCode::CtrlS),
        (tr(lang, "New", "Nowa"), KeyCode::CtrlN),
        (tr(lang, "Find", "Szukaj"), KeyCode::CtrlF),
        (tr(lang, "Cut", "Wytnij"), KeyCode::CtrlX),
        (tr(lang, "Copy", "Kopiuj"), KeyCode::CtrlC),
        (tr(lang, "Paste", "Wklej"), KeyCode::CtrlV),
        (tr(lang, "All", "Wszystko"), KeyCode::CtrlA),
    ]
}

fn notes_toolbar_rect(i: usize) -> Rect {
    Rect::new(16 + (i as i32) * 87, 412, 82, 26)
}

fn notes_clipboard(app: &mut AppState, desktop: &DesktopClient, key: KeyCode) {
    let lang = app.cfg.lang;
    match key {
        KeyCode::CtrlA => {
            app.note.select_all();
            app.note_status = tr(lang, "All selected", "Zaznaczono wszystko");
        }
        KeyCode::CtrlC => {
            match app.note.selected_text() {
                Some(t) => desktop.clipboard_set(t),
                None => desktop.clipboard_set(app.note.text()),
            }
            app.note_status = if app.note.selection().is_some() {
                tr(lang, "Copied selection", "Skopiowano zaznaczenie")
            } else {
                tr(lang, "Copied whole note", "Skopiowano cala notatke")
            };
        }
        KeyCode::CtrlX => {
            if let Some(t) = app.note.selected_text() {
                desktop.clipboard_set(t);
                app.note.delete_selection();
                app.note_status = tr(lang, "Cut", "Wycieto");
            } else {
                app.note_status = tr(lang, "Select text first", "Najpierw zaznacz tekst");
            }
        }
        KeyCode::CtrlV => {
            let mut clip = [0u8; CLIPBOARD_MAX];
            let n = desktop.clipboard_get(&mut clip);
            let mut clean = [0u8; CLIPBOARD_MAX];
            let mut m = 0usize;
            for &b in &clip[..n] {
                if b == b'\n' || (0x20..=0x7E).contains(&b) {
                    clean[m] = b;
                    m += 1;
                }
            }
            app.note.insert(&clean[..m]);
            app.note_status = tr(lang, "Pasted", "Wklejono");
        }
        _ => {}
    }
    let visible = notes_visible_lines(app);
    app.note.ensure_cursor_visible(visible);
}

fn render_files(c: &mut Canvas, app: &AppState, lang: Lang) {
    draw_app_header(
        c,
        tr(
            lang,
            "File Explorer (DeltaFS / FAT32)",
            "Eksplorator Plików",
        ),
        "[Up/Down] [Enter] Open  [Back] Up  [E] Expand  [Esc]",
    );
    let dir = core::str::from_utf8(&app.file_dir[..app.file_dir_len]).unwrap_or("/");
    c.draw_text(20, 58, dir, CYAN);
    draw_button(c, FILES_BTN_UP, tr(lang, "Up ..", "W gore .."), false);
    draw_button(
        c,
        FILES_BTN_COPY,
        tr(lang, "Copy path", "Kopiuj sciezke"),
        false,
    );

    panel(c, 16, 80, 290, 354, PANEL, BORDER);
    panel(c, 316, 80, (APP_W - 332) as i32, 354, BG, BORDER);

    let mut listing_buf = [0u8; 1024];
    let n = libdelta::vfs_readdir(app.vfs, dir, &mut listing_buf).unwrap_or(0);
    let listing = core::str::from_utf8(&listing_buf[..n]).unwrap_or("");

    let mut y = 92;
    for (idx, line) in listing.lines().enumerate() {
        if y > 410 {
            break;
        }
        let selected = idx == app.file_sel;
        if selected {
            c.fill_rect(20, y - 2, 282, 20, PANEL_ALT);
        }
        c.draw_text(28, y, line, if selected { ACCENT } else { TEXT });
        y += 22;
    }

    c.draw_text(330, 92, tr(lang, "Preview:", "Podgląd:"), ACCENT);
    let prev = core::str::from_utf8(&app.file_preview[..app.file_preview_len]).unwrap_or("");
    let mut py = 118;
    for pline in prev.lines() {
        if py > 410 {
            break;
        }
        c.draw_mono_text(330, py, pline, MUTED);
        py += 16;
    }
}

const FILES_BTN_UP: Rect = Rect::new(330, 54, 100, 22);
const FILES_BTN_COPY: Rect = Rect::new(438, 54, 186, 22);
const FILES_ROW_Y: i32 = 92;
const FILES_ROW_H: i32 = 22;

/// Copies the full path of the selected Files entry to the clipboard.
fn files_copy_path(app: &mut AppState, desktop: &DesktopClient) {
    let dir = core::str::from_utf8(&app.file_dir[..app.file_dir_len]).unwrap_or("/");
    let mut listing_buf = [0u8; 1024];
    let n = libdelta::vfs_readdir(app.vfs, dir, &mut listing_buf).unwrap_or(0);
    let listing = core::str::from_utf8(&listing_buf[..n]).unwrap_or("");
    let name = listing
        .lines()
        .nth(app.file_sel)
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("");
    let mut path = [0u8; 160];
    let mut w = BufWriter::new(&mut path);
    w.str(dir);
    if !dir.ends_with('/') {
        w.str("/");
    }
    w.str(name);
    desktop.clipboard_set(w.as_bytes());
}

fn activate_file_entry(app: &mut AppState) {
    let dir = core::str::from_utf8(&app.file_dir[..app.file_dir_len]).unwrap_or("/");
    let mut listing_buf = [0u8; 1024];
    let n = libdelta::vfs_readdir(app.vfs, dir, &mut listing_buf).unwrap_or(0);
    let listing = core::str::from_utf8(&listing_buf[..n]).unwrap_or("");
    let Some(entry_line) = listing.lines().nth(app.file_sel) else {
        return;
    };
    let clean_name = entry_line
        .trim()
        .trim_end_matches('/')
        .split_whitespace()
        .next()
        .unwrap_or("");
    if clean_name.is_empty() {
        return;
    }

    let mut next_path = [0u8; 64];
    let mut np_len = 0usize;
    let base = dir.as_bytes();
    let max_b = base.len().min(60);
    next_path[..max_b].copy_from_slice(&base[..max_b]);
    np_len += max_b;
    if np_len == 0 || next_path[np_len - 1] != b'/' {
        next_path[np_len] = b'/';
        np_len += 1;
    }
    let add = clean_name.as_bytes();
    let cp = add.len().min(64 - np_len);
    next_path[np_len..np_len + cp].copy_from_slice(&add[..cp]);
    np_len += cp;

    let path_str = core::str::from_utf8(&next_path[..np_len]).unwrap_or("/");
    let mut test_dir = [0u8; 64];
    if entry_line.trim_end().ends_with('/')
        || libdelta::vfs_readdir(app.vfs, path_str, &mut test_dir).is_ok()
    {
        app.file_dir[..np_len].copy_from_slice(&next_path[..np_len]);
        app.file_dir_len = np_len;
        app.file_sel = 0;
        app.file_preview_len = 0;
    } else if let Ok(fn_bytes) = libdelta::vfs_read_file(app.vfs, path_str, &mut app.file_preview) {
        app.file_preview_len = fn_bytes;
    }
}

fn pop_dir_segment(buf: &mut [u8; 64], len: &mut usize) {
    while *len > 1 && buf[*len - 1] == b'/' {
        *len -= 1;
    }
    while *len > 1 && buf[*len - 1] != b'/' {
        *len -= 1;
    }
    if *len > 1 {
        *len -= 1;
    } else {
        buf[0] = b'/';
        *len = 1;
    }
}

fn render_media(c: &mut Canvas, app: &AppState, lang: Lang) {
    draw_app_header(
        c,
        tr(lang, "RT Audio Media Player", "Odtwarzacz Audio RT"),
        "[Up/Down] Track  [Enter/Space] Play  [Esc] Launcher",
    );
    let tracks = [
        (
            "Hollow Star Theme (BeOS Synth Chime)",
            "440 / 554 / 659 Hz RT PWM",
        ),
        (
            "Midnight Orbit (Arpeggio)",
            "330 / 440 / 659 / 880 Hz RT PWM",
        ),
        (
            "Retro Arcade Boot (Fanfare)",
            "523 / 659 / 784 / 1046 Hz RT PWM",
        ),
    ];

    let mut y = 78;
    for (idx, (name, sub)) in tracks.iter().enumerate() {
        let sel = idx == app.media_track;
        panel(
            c,
            24,
            y,
            (APP_W - 48) as i32,
            72,
            PANEL,
            if sel { ACCENT } else { BORDER },
        );
        c.draw_text(42, y + 16, name, if sel { ACCENT } else { TEXT });
        c.draw_text(42, y + 40, sub, MUTED);
        if sel && app.media_playing {
            c.draw_text_right((APP_W - 42) as i32, y + 26, "PLAYING RT...", OK_GREEN);
        }
        y += 88;
    }

    c.draw_text(
        24,
        368,
        tr(
            lang,
            "Audio server priority tier: Real-Time 110 (Delta Scheduler)",
            "Priorytet serwera dźwięku: Real-Time 110 (Harmonogram Delta)",
        ),
        CYAN,
    );
}

fn play_demo_track(audio: usize, track: usize, volume: u8, route: u8) {
    let notes: &[(u16, u16)] = match track {
        0 => &[(440, 120), (554, 120), (659, 140), (880, 180)],
        1 => &[(330, 90), (440, 90), (659, 90), (880, 120), (659, 90)],
        _ => &[(523, 80), (659, 80), (784, 80), (1046, 200)],
    };
    for &(freq, ms) in notes {
        let pkt = AudioPacket {
            shm_id: 0,
            frames_mixed: 0,
            sample_count: 0,
            freq_hz: freq,
            duration_ms: ms,
            volume: volume.max(25),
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

fn render_calc(c: &mut Canvas, app: &AppState, lang: Lang) {
    draw_app_header(
        c,
        tr(lang, "Scientific Calculator", "Kalkulator Naukowy"),
        "[Type expr] [Tab] Dec/Frac [C] Clear [Esc]",
    );
    panel(c, 32, 64, (APP_W - 64) as i32, 86, PANEL, BORDER);
    let expr = core::str::from_utf8(&app.calc_expr[..app.calc_len]).unwrap_or("");
    c.draw_mono_text(48, 78, expr, CYAN);

    let res = core::str::from_utf8(&app.calc_res[..app.calc_res_len]).unwrap_or("");
    c.draw_text_scaled(48, 112, "= ", MUTED, 1);
    c.draw_text_scaled(72, 108, res, ACCENT, 2);

    panel(c, 32, 160, (APP_W - 64) as i32, 278, BG, BORDER);
    for (i, &(label, _)) in CALC_KEYS.iter().enumerate() {
        let r = calc_key_rect(i);
        let op = !label.as_bytes()[0].is_ascii_digit() && label != ".";
        c.draw_arc_box(
            r.x,
            r.y,
            r.w,
            r.h,
            ArcSharpStyle::pda_tile(),
            if op { PANEL_ALT } else { PANEL },
            if label == "=" { ACCENT_YELLOW } else { BORDER },
            if label == "=" { ACCENT_AMBER } else { BORDER },
        );
        c.draw_text_centered(
            r.x + r.w / 2,
            r.y + (r.h - 14) / 2,
            label,
            if label == "=" {
                ACCENT
            } else if op {
                CYAN
            } else {
                TEXT
            },
            1,
        );
    }
    c.draw_text(
        48,
        136,
        if app.calc_fraction {
            tr(
                lang,
                "Mode: Fraction (a/b)  [Tab]",
                "Tryb: Ułamek (a/b)  [Tab]",
            )
        } else {
            tr(lang, "Mode: Decimal  [Tab]", "Tryb: Dziesiętny  [Tab]")
        },
        MUTED,
    );
}

/// On-screen calculator keypad: `(label, synthesized key)`; `0` char means a special key.
const CALC_KEYS: [(&str, (KeyCode, u8)); 24] = [
    ("7", (KeyCode::Char, b'7')),
    ("8", (KeyCode::Char, b'8')),
    ("9", (KeyCode::Char, b'9')),
    ("/", (KeyCode::Char, b'/')),
    ("(", (KeyCode::Char, b'(')),
    ("C", (KeyCode::Char, b'c')),
    ("4", (KeyCode::Char, b'4')),
    ("5", (KeyCode::Char, b'5')),
    ("6", (KeyCode::Char, b'6')),
    ("*", (KeyCode::Char, b'*')),
    (")", (KeyCode::Char, b')')),
    ("<-", (KeyCode::Backspace, 0)),
    ("1", (KeyCode::Char, b'1')),
    ("2", (KeyCode::Char, b'2')),
    ("3", (KeyCode::Char, b'3')),
    ("-", (KeyCode::Char, b'-')),
    ("^", (KeyCode::Char, b'^')),
    ("sqrt", (KeyCode::None, 1)),
    ("0", (KeyCode::Char, b'0')),
    (".", (KeyCode::Char, b'.')),
    ("=", (KeyCode::Enter, 0)),
    ("+", (KeyCode::Char, b'+')),
    ("a/b", (KeyCode::Tab, 0)),
    ("Copy", (KeyCode::CtrlC, 0)),
];

fn calc_key_rect(i: usize) -> Rect {
    let col = (i % 6) as i32;
    let row = (i / 6) as i32;
    Rect::new(44 + col * 94, 172 + row * 66, 86, 56)
}

/// Copies the result (`Ctrl+C`), cuts the expression (`Ctrl+X`) or pastes into it (`Ctrl+V`).
fn calc_clipboard(app: &mut AppState, desktop: &DesktopClient, key: KeyCode) {
    match key {
        KeyCode::CtrlC => desktop.clipboard_set(&app.calc_res[..app.calc_res_len]),
        KeyCode::CtrlX => {
            desktop.clipboard_set(&app.calc_expr[..app.calc_len]);
            app.calc_len = 0;
            app.eval_calc();
        }
        KeyCode::CtrlV => {
            let mut clip = [0u8; 64];
            let n = desktop.clipboard_get(&mut clip);
            for &b in &clip[..n] {
                if (0x21..=0x7E).contains(&b) && app.calc_len < app.calc_expr.len() {
                    app.calc_expr[app.calc_len] = b;
                    app.calc_len += 1;
                }
            }
            app.eval_calc();
        }
        _ => {}
    }
}

fn render_games_menu(c: &mut Canvas, app: &AppState, lang: Lang) {
    draw_app_header(
        c,
        tr(lang, "Games Arcade", "Gry Zręcznościowe"),
        "[Up/Down/1-3] Select  [Enter] Play  [Esc] Launcher",
    );
    let games = [
        ("1. Brick Breaker", app.cfg.high_score_brick),
        ("2. Tetris", app.cfg.high_score_tetris),
        (
            tr(lang, "3. Retro Racing", "3. Wyścigi Retro"),
            app.cfg.high_score_race,
        ),
    ];

    let mut y = 84;
    for (idx, (title, hs)) in games.iter().enumerate() {
        let sel = idx == app.game_menu_sel;
        panel(
            c,
            36,
            y,
            (APP_W - 72) as i32,
            78,
            PANEL,
            if sel { ACCENT } else { BORDER },
        );
        c.draw_text_scaled(56, y + 18, title, if sel { ACCENT } else { TEXT }, 1);
        let mut buf = [0u8; 32];
        let mut w = BufWriter::new(&mut buf);
        w.str(tr(lang, "High Score: ", "Rekord: "));
        w.u32(*hs);
        c.draw_text(56, y + 46, w.as_str(), OK_GREEN);
        y += 96;
    }
}

/// Settings row kinds: sliders are set directly by click, choices cycle with `<` / `>`.
fn settings_slider(idx: usize) -> Option<(Slider, u32, u32)> {
    let y = SET_ROW_Y + (idx as i32) * SET_ROW_STEP + (SET_ROW_H - 14) / 2;
    match idx {
        1 => Some((Slider::new(330, y, 200, 10), 0, 10)),
        3 => Some((Slider::new(330, y, 200, 7), 3, 10)),
        5 => Some((Slider::new(330, y, 200, u32::from(BLUR_MAX)), 0, 1)),
        _ => None,
    }
}

/// Current slider position (in slider steps) of setting row `idx`.
fn settings_slider_pos(cfg: &OsConfig, idx: usize) -> u32 {
    match idx {
        1 => u32::from(cfg.volume) / 10,
        3 => (u32::from(cfg.brightness) / 10).saturating_sub(3),
        5 => u32::from(cfg.blur),
        _ => 0,
    }
}

fn settings_set_slider(cfg: &mut OsConfig, idx: usize, pos: u32) {
    match idx {
        1 => cfg.volume = (pos.min(10) * 10) as u8,
        3 => cfg.brightness = ((pos.min(7) + 3) * 10) as u8,
        5 => cfg.blur = pos.min(u32::from(BLUR_MAX)) as u8,
        _ => {}
    }
}

fn settings_row_rect(idx: usize) -> Rect {
    Rect::new(
        36,
        SET_ROW_Y + (idx as i32) * SET_ROW_STEP,
        (APP_W - 72) as i32,
        SET_ROW_H,
    )
}

fn settings_arrow_rects(idx: usize) -> (Rect, Rect) {
    let r = settings_row_rect(idx);
    let y = r.y + (SET_ROW_H - 26) / 2;
    (
        Rect::new(330, y, 30, 26),
        Rect::new(r.x + r.w - 44, y, 30, 26),
    )
}

fn render_settings(c: &mut Canvas, app: &AppState, lang: Lang) {
    draw_app_header(
        c,
        tr(lang, "System Settings", "Ustawienia Systemu"),
        tr(
            lang,
            "[Up/Down] [Left/Right] or click  [R] Setup  [Esc]",
            "[Gora/Dol] [Lewo/Prawo] lub klik  [R] Setup  [Esc]",
        ),
    );

    let mut vol_s = [0u8; 16];
    let mut vw = BufWriter::new(&mut vol_s);
    vw.u32(u32::from(app.cfg.volume));
    vw.str("%");

    let mut br_s = [0u8; 16];
    let mut bw = BufWriter::new(&mut br_s);
    bw.u32(u32::from(app.cfg.brightness));
    bw.str("%");

    let mut res_s = [0u8; 20];
    let mut rw = BufWriter::new(&mut res_s);
    rw.u32(u32::from(app.cfg.res_w));
    rw.str("x");
    rw.u32(u32::from(app.cfg.res_h));

    let mut bl_s = [0u8; 16];
    let mut blw = BufWriter::new(&mut bl_s);
    if app.cfg.blur == 0 {
        blw.str(tr(lang, "Off", "Wyl."));
    } else {
        blw.u32(u32::from(app.cfg.blur));
        blw.str(" px");
    }

    let rows: [(&str, &str); SETTINGS_ROWS] = [
        (
            tr(lang, "Language", "Język interfejsu"),
            if app.cfg.lang == Lang::Pl {
                "Polski"
            } else {
                "English"
            },
        ),
        (tr(lang, "Audio Volume", "Głośność Audio"), vw.as_str()),
        (
            tr(lang, "Audio Route", "Wyjście Audio"),
            if app.cfg.audio_route == 1 {
                "HDMI"
            } else {
                "Jack 3.5mm"
            },
        ),
        (tr(lang, "Screen Brightness", "Jasność Ekranu"), bw.as_str()),
        (
            tr(lang, "Display Resolution", "Rozdzielczość ekranu"),
            rw.as_str(),
        ),
        (
            tr(lang, "Blur (Frosted Glass)", "Rozmycie (Blur)"),
            blw.as_str(),
        ),
        (
            tr(lang, "Color Scheme", "Kolorystyka systemu"),
            theme::scheme_name(app.cfg.accent, lang),
        ),
        (
            tr(lang, "Cursor Color", "Kolor kursora"),
            theme::cursor_style_name(app.cfg.cursor, lang),
        ),
    ];

    for (idx, (label, val)) in rows.iter().enumerate() {
        let sel = idx == app.settings_sel;
        let r = settings_row_rect(idx);
        panel(
            c,
            r.x,
            r.y,
            r.w,
            r.h,
            PANEL,
            if sel { ACCENT } else { BORDER },
        );
        let ty = r.y + (SET_ROW_H - 14) / 2 - 1;
        c.draw_text(56, ty, label, if sel { ACCENT } else { TEXT });
        if let Some((slider, _, _)) = settings_slider(idx) {
            slider.draw(c, settings_slider_pos(&app.cfg, idx), sel);
            c.draw_text_right(r.x + r.w - 16, ty, val, OK_GREEN);
        } else {
            let (lt, gt) = settings_arrow_rects(idx);
            draw_button(c, lt, "<", false);
            draw_button(c, gt, ">", false);
            c.draw_text_centered((lt.x + lt.w + gt.x) / 2, ty, val, OK_GREEN, 1);
            // Colour swatch for the scheme / cursor rows.
            let swatch = match idx {
                6 => Some(theme::SCHEMES[usize::from(app.cfg.accent)].primary),
                7 => Some(theme::cursor_colors(app.cfg.cursor).1),
                _ => None,
            };
            if let Some(col) = swatch {
                let sx = lt.x + lt.w + 10;
                c.fill_rect(sx, r.y + (SET_ROW_H - 14) / 2, 14, 14, col);
                c.draw_rect(sx, r.y + (SET_ROW_H - 14) / 2, 14, 14, BORDER);
            }
        }
    }

    c.draw_text(
        36,
        SET_ROW_Y + SETTINGS_ROWS as i32 * SET_ROW_STEP + 6,
        tr(
            lang,
            "Press [R] to reset 1st Setup wizard flag on next Desktop launch.",
            "Naciśnij [R] aby przywrócić kreator 1st Setup przy następnym starcie.",
        ),
        MUTED,
    );
}

enum ClickOutcome {
    None,
    Redraw,
    /// Feed a synthesized key through the normal keyboard path.
    Key(KeyCode, u8),
    /// Settings row `n` changed via the mouse: persist + apply.
    Setting(usize),
}

/// Maps a pointer press at app-local `(x, y)` to the equivalent action of the active screen.
fn click_to_action(app: &mut AppState, x: i32, y: i32, buttons: u8) -> ClickOutcome {
    let left = buttons & pointer_btn::LEFT != 0;
    if app.in_gameplay {
        return if left {
            ClickOutcome::Key(KeyCode::Enter, 0)
        } else {
            ClickOutcome::Key(KeyCode::Esc, 0)
        };
    }
    if !left {
        // Right click pastes in text screens, otherwise ignored.
        return match app.mode {
            AppMode::Notes | AppMode::Calc => ClickOutcome::Key(KeyCode::CtrlV, 0),
            _ => ClickOutcome::None,
        };
    }
    match app.mode {
        AppMode::SysInfo => {
            if SYS_BTN_DESKTOP.contains(x, y) {
                ClickOutcome::Key(KeyCode::Esc, 0)
            } else if SYS_BTN_REFRESH.contains(x, y) {
                ClickOutcome::Key(KeyCode::Char, b'r')
            } else {
                ClickOutcome::None
            }
        }
        AppMode::Notes => {
            for (i, (_, key)) in notes_toolbar(app.cfg.lang).iter().enumerate() {
                if notes_toolbar_rect(i).contains(x, y) {
                    return ClickOutcome::Key(*key, 0);
                }
            }
            if app.note_find_active && Rect::new(28, 94, (APP_W - 56) as i32, 24).contains(x, y) {
                return ClickOutcome::None;
            }
            if !Rect::new(16, 62, (APP_W - 32) as i32, 320).contains(x, y) {
                return ClickOutcome::None;
            }
            // Press places the caret; dragging (`PointerDrag`) extends the selection from here.
            let idx = notes_index_at(app, x, y);
            app.note.move_to(idx, false);
            app.note_dragging = true;
            app.note_caret_on = true;
            app.note_blink_ticks = 0;
            app.note_status = "";
            ClickOutcome::Redraw
        }
        AppMode::Files => {
            if FILES_BTN_UP.contains(x, y) {
                return ClickOutcome::Key(KeyCode::Left, 0);
            }
            if FILES_BTN_COPY.contains(x, y) {
                return ClickOutcome::Key(KeyCode::CtrlC, 0);
            }
            if !(16..306).contains(&x) || y < FILES_ROW_Y - 2 {
                return ClickOutcome::None;
            }
            let idx = ((y - (FILES_ROW_Y - 2)) / FILES_ROW_H) as usize;
            if FILES_ROW_Y + (idx as i32) * FILES_ROW_H > 410 {
                return ClickOutcome::None;
            }
            if idx == app.file_sel {
                ClickOutcome::Key(KeyCode::Enter, 0)
            } else {
                app.file_sel = idx;
                ClickOutcome::Redraw
            }
        }
        AppMode::Media => list_click(
            &mut app.media_track,
            3,
            78,
            88,
            72,
            y,
            (24, (APP_W - 24) as i32),
            x,
        ),
        AppMode::GamesMenu => list_click(
            &mut app.game_menu_sel,
            3,
            84,
            96,
            78,
            y,
            (36, (APP_W - 36) as i32),
            x,
        ),
        AppMode::Calc => {
            for (i, &(label, (key, ch))) in CALC_KEYS.iter().enumerate() {
                if calc_key_rect(i).contains(x, y) {
                    if label == "sqrt" {
                        for &b in b"sqrt(" {
                            if app.calc_len < app.calc_expr.len() {
                                app.calc_expr[app.calc_len] = b;
                                app.calc_len += 1;
                            }
                        }
                        app.eval_calc();
                        return ClickOutcome::Redraw;
                    }
                    return ClickOutcome::Key(key, ch);
                }
            }
            ClickOutcome::None
        }
        AppMode::Settings => {
            for idx in 0..SETTINGS_ROWS {
                if !settings_row_rect(idx).contains(x, y) {
                    continue;
                }
                app.settings_sel = idx;
                if let Some((slider, _, _)) = settings_slider(idx) {
                    if let Some(pos) = slider.value_at(x, y) {
                        settings_set_slider(&mut app.cfg, idx, pos);
                        app.settings_drag = Some(idx);
                        return ClickOutcome::Setting(idx);
                    }
                    return ClickOutcome::Redraw;
                }
                let (lt, gt) = settings_arrow_rects(idx);
                if lt.contains(x, y) {
                    return ClickOutcome::Key(KeyCode::Left, 0);
                }
                if gt.contains(x, y) || !matches!(idx, 4 | 6 | 7) {
                    // Clicking a two-state row (language / audio route) toggles it.
                    return ClickOutcome::Key(KeyCode::Right, 0);
                }
                return ClickOutcome::Redraw;
            }
            ClickOutcome::None
        }
    }
}

/// Vertical card list: first click selects, clicking the selected card activates (`Enter`).
#[allow(clippy::too_many_arguments)]
fn list_click(
    sel: &mut usize,
    count: usize,
    y0: i32,
    step: i32,
    h: i32,
    y: i32,
    (x0, x1): (i32, i32),
    x: i32,
) -> ClickOutcome {
    if x < x0 || x >= x1 || y < y0 {
        return ClickOutcome::None;
    }
    let idx = ((y - y0) / step) as usize;
    if idx >= count || y - y0 - (idx as i32) * step >= h {
        return ClickOutcome::None;
    }
    if idx == *sel {
        ClickOutcome::Key(KeyCode::Enter, 0)
    } else {
        *sel = idx;
        ClickOutcome::Redraw
    }
}

fn query_soc_temp_mc(fb_port: usize) -> Option<u32> {
    let req_pkt = FbPacket {
        shm_id: 0,
        width: 0,
        height: 0,
        pitch: 0,
        bpp: 0,
        shm_bytes: 0,
        soc_temp_mc: 0,
        brightness: 100,
        hw_active: 0,
        _pad: [0; 2],
        status: 0,
        dirty: [0; 4],
    };
    let req = pack_msg(MSG_FB_GET_INFO, &req_pkt);
    let mut reply = IpcMessage::new(0);
    libdelta::port_call(fb_port, &req, &mut reply).ok()?;
    let pkt = unpack_msg::<FbPacket>(&reply)?;
    if pkt.soc_temp_mc > 0 {
        Some(pkt.soc_temp_mc as u32)
    } else {
        None
    }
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

fn register_mode_menus(desktop: &DesktopClient, mode: AppMode, lang: Lang) {
    let power_lbl = tr(lang, "Power", "Zasilanie");
    let power_items = [
        (90, tr(lang, "Return to Desktop", "Wroc na Pulpit")),
        (91, tr(lang, "Reboot / Reset", "Uruchom ponownie")),
        (92, tr(lang, "Shut Down", "Wylacz")),
    ];

    match mode {
        AppMode::SysInfo => {
            let sys_items = [(1, tr(lang, "Refresh Telemetry", "Odswiez dane"))];
            desktop.set_contextual_menus(&[
                (tr(lang, "Telemetry", "Telemetria"), &sys_items),
                (power_lbl, &power_items),
            ]);
        }
        AppMode::Notes => {
            let file_items = [
                (1, tr(lang, "Save Note (Ctrl+S)", "Zapisz (Ctrl+S)")),
                (2, tr(lang, "New Scratch Note", "Nowa notatka")),
                (90, tr(lang, "Close to Desktop", "Zamknij na Pulpit")),
            ];
            let edit_items = [
                (4, tr(lang, "Cut (Ctrl+X)", "Wytnij (Ctrl+X)")),
                (5, tr(lang, "Copy (Ctrl+C)", "Kopiuj (Ctrl+C)")),
                (6, tr(lang, "Paste (Ctrl+V)", "Wklej (Ctrl+V)")),
                (7, tr(lang, "Select All (Ctrl+A)", "Zaznacz wszystko")),
                (3, tr(lang, "Find / Filter (Ctrl+F)", "Szukaj (Ctrl+F)")),
            ];
            desktop.set_contextual_menus(&[
                (tr(lang, "File", "Plik"), &file_items),
                (tr(lang, "Edit", "Edycja"), &edit_items),
                (power_lbl, &power_items),
            ]);
        }
        AppMode::Files => {
            let file_items = [
                (1, tr(lang, "Open / Preview", "Otworz / Podglad")),
                (2, tr(lang, "Parent Directory", "Katalog wyzej")),
                (4, tr(lang, "Copy Path (Ctrl+C)", "Kopiuj sciezke")),
                (3, tr(lang, "Expand /user DeltaFS", "Rozszerz /user")),
            ];
            desktop.set_contextual_menus(&[
                (tr(lang, "File", "Plik"), &file_items),
                (power_lbl, &power_items),
            ]);
        }
        AppMode::Media => {
            let media_items = [
                (1, tr(lang, "Play Selected Track", "Odtworz utwor")),
                (2, tr(lang, "Next Track", "Nastepny utwor")),
            ];
            desktop.set_contextual_menus(&[
                (tr(lang, "Playback", "Odtwarzanie"), &media_items),
                (power_lbl, &power_items),
            ]);
        }
        AppMode::Calc => {
            let mode_items = [
                (1, tr(lang, "Toggle Dec / Frac", "Ulamek / Dziesietny")),
                (2, tr(lang, "Sample Formula", "Przykladowy wzor")),
                (3, tr(lang, "Clear", "Wyczysc")),
                (4, tr(lang, "Copy Result (Ctrl+C)", "Kopiuj wynik")),
                (5, tr(lang, "Paste (Ctrl+V)", "Wklej (Ctrl+V)")),
            ];
            desktop.set_contextual_menus(&[
                (tr(lang, "Mode", "Tryb"), &mode_items),
                (power_lbl, &power_items),
            ]);
        }
        AppMode::GamesMenu => {
            let game_items = [
                (1, tr(lang, "Play Selected Game", "Uruchom gre")),
                (2, tr(lang, "Next Game", "Nastepna gra")),
            ];
            desktop.set_contextual_menus(&[
                (tr(lang, "Arcade", "Gry"), &game_items),
                (power_lbl, &power_items),
            ]);
        }
        AppMode::Settings => {
            let set_items = [
                (1, tr(lang, "Switch EN / PL", "Zmien EN / PL")),
                (2, tr(lang, "Cycle Resolution", "Zmien rozdzielczosc")),
                (3, tr(lang, "Re-run 1st Setup", "Przywroc 1st Setup")),
            ];
            desktop.set_contextual_menus(&[
                (tr(lang, "Settings", "Ustawienia"), &set_items),
                (power_lbl, &power_items),
            ]);
        }
    }
}
