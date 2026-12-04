#![no_std]

//! Shared UI library for modular Hollow Star OS Deck `.hsapp` applications and the Cyberdeck/PDA Compositor.

pub extern crate libdelta;
pub use libdelta::delta_abi;

pub mod anim;
pub mod client;
pub mod cursor;
pub mod fx;
pub mod gfx;
pub mod i18n;
pub mod icons;
pub mod textedit;
pub mod theme;
pub mod ubuntu;
pub mod widgets;

pub use client::{DesktopClient, InputEvent};
pub use cursor::{CursorSprite, PointerTracker, PointerUpdate};
pub use fx::{
    ArcSharpStyle, CornerStyle, Rect, blur_rounded_panel, draw_soft_shadow, ease_in_out_quad,
    ease_out_cubic, lerp_color,
};
pub use gfx::{APP_H, APP_W, BAR_H, Canvas, FB_H, FB_W};
pub use i18n::{
    BLUR_DEFAULT, BLUR_MAX, BufWriter, DEFAULT_PINNED_MASK, DISPLAY_MODES, Lang, OsConfig, tr,
    wireless_enabled,
};
pub use icons::{
    IconKind, draw_battery_icon, draw_bluetooth_icon, draw_icon_2x, draw_launcher_grid_icon,
    draw_network_icon, draw_power_icon, draw_rich_icon,
};
pub use textedit::TextEdit;
pub use ubuntu::{FONT_HEIGHT, MONO_WIDTH, measure_ubuntu};
pub use widgets::{APP_LAYOUT_H, Slider, app_origin, draw_wallpaper, to_app_local};

/// Sleeps for at least `ms` real milliseconds using 1 ms kernel timer ticks while yielding CPU.
pub fn sleep_ms(ms: u64) {
    if ms == 0 {
        libdelta::yield_now();
        return;
    }
    let start = libdelta::uptime_ms();
    let deadline = start.saturating_add(ms);
    let mut guard = ms.saturating_mul(60_000).max(60_000);
    while libdelta::uptime_ms() < deadline && guard > 0 {
        libdelta::yield_now();
        guard -= 1;
    }
}
