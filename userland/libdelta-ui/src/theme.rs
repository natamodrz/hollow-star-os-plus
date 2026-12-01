//! System colour schemes ("accent palettes") and mouse cursor colours.
//!
//! Apps keep drawing with the classic accent constants ([`ACCENT_YELLOW`], [`ACCENT_AMBER`],
//! [`ACCENT_GOLD_DIM`]); the [`Canvas`](crate::Canvas) primitives pass every colour through
//! [`map`], which swaps those exact values for the active scheme. Each process selects the scheme
//! from `os.cfg` (`accent=`) via [`set_scheme`] — `OsConfig::load_from_vfs` does it automatically.

use core::sync::atomic::{AtomicU8, Ordering};

use crate::gfx::{ACCENT_AMBER, ACCENT_GOLD_DIM, ACCENT_YELLOW};
use crate::i18n::Lang;

/// One accent palette: primary (`ACCENT_YELLOW`), light (`ACCENT_AMBER`), dim (`ACCENT_GOLD_DIM`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentScheme {
    pub name_en: &'static str,
    pub name_pl: &'static str,
    pub primary: u32,
    pub light: u32,
    pub dim: u32,
}

/// Built-in schemes (index stored as `accent=` in `os.cfg`; `0` = classic Hollow Star amber).
pub const SCHEMES: [AccentScheme; 6] = [
    AccentScheme {
        name_en: "Amber",
        name_pl: "Bursztyn",
        primary: ACCENT_YELLOW,
        light: ACCENT_AMBER,
        dim: ACCENT_GOLD_DIM,
    },
    AccentScheme {
        name_en: "Sky Blue",
        name_pl: "Niebieski",
        primary: 0x003A_8EF6,
        light: 0x0083_BCFF,
        dim: 0x001F_4E8C,
    },
    AccentScheme {
        name_en: "Emerald",
        name_pl: "Szmaragd",
        primary: 0x0029_C26E,
        light: 0x0080_E6AB,
        dim: 0x0017_6B3F,
    },
    AccentScheme {
        name_en: "Crimson",
        name_pl: "Karmazyn",
        primary: 0x00E8_4A55,
        light: 0x00FF_8F96,
        dim: 0x007F_2229,
    },
    AccentScheme {
        name_en: "Violet",
        name_pl: "Fiolet",
        primary: 0x009D_6BFF,
        light: 0x00C6_A9FF,
        dim: 0x0054_398A,
    },
    AccentScheme {
        name_en: "Teal",
        name_pl: "Morski",
        primary: 0x0018_B8B2,
        light: 0x0070_E2DC,
        dim: 0x0010_6460,
    },
];

pub const SCHEME_COUNT: u8 = SCHEMES.len() as u8;

/// Mouse cursor colour choices (index stored as `cursor=` in `os.cfg`; `0` = white arrow with
/// a system-accent tip).
pub const CURSOR_STYLES: [(&str, &str); 4] = [
    ("White + accent tip", "Bialy + akcent"),
    ("System accent", "Kolor systemu"),
    ("Black", "Czarny"),
    ("Cyan", "Turkusowy"),
];

pub const CURSOR_STYLE_COUNT: u8 = CURSOR_STYLES.len() as u8;

static SCHEME: AtomicU8 = AtomicU8::new(0);

/// Selects the active accent scheme for this process (out-of-range values fall back to `0`).
pub fn set_scheme(index: u8) {
    let i = if index < SCHEME_COUNT { index } else { 0 };
    SCHEME.store(i, Ordering::Relaxed);
}

pub fn scheme_index() -> u8 {
    SCHEME.load(Ordering::Relaxed)
}

pub fn scheme() -> AccentScheme {
    SCHEMES[usize::from(scheme_index())]
}

pub fn scheme_name(index: u8, lang: Lang) -> &'static str {
    let s = &SCHEMES[usize::from(index.min(SCHEME_COUNT - 1))];
    match lang {
        Lang::Pl => s.name_pl,
        _ => s.name_en,
    }
}

pub fn cursor_style_name(index: u8, lang: Lang) -> &'static str {
    let (en, pl) = CURSOR_STYLES[usize::from(index.min(CURSOR_STYLE_COUNT - 1))];
    match lang {
        Lang::Pl => pl,
        _ => en,
    }
}

/// Maps a classic accent colour to the active scheme; every other colour passes through.
#[inline]
pub fn map(c: u32) -> u32 {
    let i = SCHEME.load(Ordering::Relaxed);
    if i == 0 {
        return c;
    }
    let s = &SCHEMES[usize::from(i.min(SCHEME_COUNT - 1))];
    match c {
        ACCENT_YELLOW => s.primary,
        ACCENT_AMBER => s.light,
        ACCENT_GOLD_DIM => s.dim,
        _ => c,
    }
}

/// `(outline, fill, tip)` colours of the mouse cursor for `style` under the active scheme.
pub fn cursor_colors(style: u8) -> (u32, u32, u32) {
    let s = scheme();
    match style {
        // Default: classic white arrow, only the accent tip follows the colour scheme.
        1 => (0x0005_0811, s.primary, s.light),
        2 => (0x00F4_F1E8, 0x0010_141C, s.primary),
        3 => (0x0005_0811, 0x005C_E1E6, 0x00F4_F1E8),
        _ => (0x0005_0811, 0x00F4_F1E8, s.primary),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_only_accent_colours() {
        set_scheme(0);
        assert_eq!(map(ACCENT_YELLOW), ACCENT_YELLOW);
        set_scheme(1);
        assert_eq!(map(ACCENT_YELLOW), SCHEMES[1].primary);
        assert_eq!(map(ACCENT_AMBER), SCHEMES[1].light);
        assert_eq!(map(ACCENT_GOLD_DIM), SCHEMES[1].dim);
        assert_eq!(map(0x0012_3456), 0x0012_3456);
        set_scheme(200);
        assert_eq!(scheme_index(), 0);
        let (_, fill, tip) = cursor_colors(0);
        assert_eq!((fill, tip), (0x00F4_F1E8, ACCENT_YELLOW));
        assert_eq!(cursor_colors(1).1, ACCENT_YELLOW);
    }
}
