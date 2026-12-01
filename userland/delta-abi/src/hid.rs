//! Hardware-independent USB HID helpers shared by `drv-kbd` and host unit tests.
//!
//! - [`MouseLayout::parse`] walks a HID **Report Descriptor** and locates the button / X / Y / wheel
//!   fields of a pointing device (relative mice in Report Protocol, absolute tablets such as QEMU
//!   `usb-tablet`, touch panels).
//! - [`KeyboardLayout::parse`] locates modifier / key-array / NKRO-bitmap fields of keyboards
//!   (including keyboards behind a Report ID on combo 2.4 GHz receivers).
//! - [`decode_boot_mouse`] decodes the fixed 3–4 byte HID **Boot Protocol** mouse report.

use crate::{
    POINTER_ABS_MAX, POINTER_FLAG_ABSOLUTE, POINTER_FLAG_PRESENT, POINTER_FLAG_REPORT,
    PointerPacket,
};

const PAGE_GENERIC_DESKTOP: u32 = 0x01;
const PAGE_BUTTON: u32 = 0x09;
const USAGE_X: u32 = 0x30;
const USAGE_Y: u32 = 0x31;
const USAGE_WHEEL: u32 = 0x38;

const MAX_USAGES: usize = 16;
const MAX_REPORT_IDS: usize = 8;

/// Location of one variable field inside an input report (bit offsets exclude the Report ID byte).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HidField {
    pub bit_off: u16,
    pub bits: u8,
    pub relative: bool,
    pub logical_min: i32,
    pub logical_max: i32,
}

impl HidField {
    /// Extracts the raw field value, sign-extending when `logical_min < 0`.
    pub fn extract(&self, data: &[u8]) -> Option<i32> {
        let bits = u32::from(self.bits);
        if bits == 0 || bits > 32 {
            return None;
        }
        let start = usize::from(self.bit_off);
        let end = start + bits as usize;
        if end > data.len() * 8 {
            return None;
        }
        let mut v: u32 = 0;
        for i in 0..bits as usize {
            let bit = start + i;
            if (data[bit / 8] >> (bit % 8)) & 1 != 0 {
                v |= 1 << i;
            }
        }
        if self.logical_min < 0 && bits < 32 && (v >> (bits - 1)) & 1 != 0 {
            v |= !0u32 << bits;
        }
        Some(v as i32)
    }
}

/// Pointer field map extracted from a HID Report Descriptor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseLayout {
    /// Report ID prefix (`0` = descriptor declares no Report IDs).
    pub report_id: u8,
    /// First button bit (`Button 1`) and number of consecutive 1-bit buttons.
    pub buttons_off: u16,
    pub buttons_count: u8,
    pub x: HidField,
    pub y: HidField,
    pub wheel: Option<HidField>,
}

#[derive(Clone, Copy)]
struct GlobalState {
    usage_page: u32,
    logical_min: i32,
    logical_max: i32,
    report_size: u32,
    report_count: u32,
    report_id: u8,
}

impl GlobalState {
    const EMPTY: Self = Self {
        usage_page: 0,
        logical_min: 0,
        logical_max: 0,
        report_size: 0,
        report_count: 0,
        report_id: 0,
    };
}

fn item_unsigned(data: &[u8]) -> u32 {
    let mut v = 0u32;
    for (i, &b) in data.iter().enumerate().take(4) {
        v |= u32::from(b) << (8 * i);
    }
    v
}

fn item_signed(data: &[u8]) -> i32 {
    let v = item_unsigned(data);
    match data.len() {
        1 => i32::from(v as u8 as i8),
        2 => i32::from(v as u16 as i16),
        _ => v as i32,
    }
}

/// One `Input` main item as seen by [`walk_inputs`].
struct InputItem<'a> {
    report_id: u8,
    /// Bit offset of the item inside its report (excluding the Report ID byte).
    base: u32,
    size: u32,
    count: u32,
    constant: bool,
    variable: bool,
    relative: bool,
    usage_page: u32,
    logical_min: i32,
    logical_max: i32,
    usages: &'a [u32],
    /// `Usage Minimum..=Usage Maximum` as full `(page << 16) | id` usages.
    range: Option<(u32, u32)>,
}

impl InputItem<'_> {
    /// Full usage (`page << 16 | id`) of report field `idx`.
    fn usage(&self, idx: u32) -> u32 {
        if let Some((lo, hi)) = self.range {
            lo.saturating_add(idx).min(hi)
        } else if let Some(last) = self.usages.len().checked_sub(1) {
            self.usages[(idx as usize).min(last)]
        } else {
            0
        }
    }

    fn field(&self, idx: u32) -> Option<HidField> {
        let bit_off = self.base + idx * self.size;
        if bit_off > u32::from(u16::MAX) || self.size == 0 || self.size > 32 {
            return None;
        }
        Some(HidField {
            bit_off: bit_off as u16,
            bits: self.size as u8,
            relative: self.relative,
            logical_min: self.logical_min,
            logical_max: self.logical_max,
        })
    }
}

/// Walks a HID Report Descriptor and calls `f` for every `Input` main item, tracking global
/// state (incl. `Push` / `Pop`), local usages and per-Report-ID bit offsets.
fn walk_inputs(desc: &[u8], mut f: impl FnMut(&InputItem<'_>)) {
    let mut g = GlobalState::EMPTY;
    let mut stack = [GlobalState::EMPTY; 4];
    let mut depth = 0usize;
    let mut usages = [0u32; MAX_USAGES];
    let mut usage_n = 0usize;
    let mut usage_min: Option<u32> = None;
    let mut usage_max: Option<u32> = None;
    // Per-Report-ID running input bit offsets.
    let mut offsets = [(0u8, 0u32); MAX_REPORT_IDS];
    let mut offsets_n = 1usize;

    let mut i = 0usize;
    while i < desc.len() {
        let prefix = desc[i];
        if prefix == 0xFE {
            // Long item: [0xFE, bDataSize, bLongItemTag, data...]
            let Some(&len) = desc.get(i + 1) else { break };
            i += 3 + usize::from(len);
            continue;
        }
        let size = match prefix & 0x3 {
            3 => 4,
            n => usize::from(n),
        };
        let kind = (prefix >> 2) & 0x3;
        let tag = prefix >> 4;
        if i + 1 + size > desc.len() {
            break;
        }
        let data = &desc[i + 1..i + 1 + size];
        i += 1 + size;

        match (kind, tag) {
            // ---- Global items ----
            (1, 0x0) => g.usage_page = item_unsigned(data),
            (1, 0x1) => g.logical_min = item_signed(data),
            (1, 0x2) => {
                // Logical Maximum is unsigned when Logical Minimum is non-negative.
                g.logical_max = if g.logical_min >= 0 {
                    item_unsigned(data) as i32
                } else {
                    item_signed(data)
                }
            }
            (1, 0x7) => g.report_size = item_unsigned(data),
            (1, 0x8) => {
                g.report_id = item_unsigned(data) as u8;
                if !offsets[..offsets_n]
                    .iter()
                    .any(|(id, _)| *id == g.report_id)
                    && offsets_n < MAX_REPORT_IDS
                {
                    offsets[offsets_n] = (g.report_id, 0);
                    offsets_n += 1;
                }
            }
            (1, 0x9) => g.report_count = item_unsigned(data),
            (1, 0xA) => {
                if depth < stack.len() {
                    stack[depth] = g;
                    depth += 1;
                }
            }
            (1, 0xB) => {
                if depth > 0 {
                    depth -= 1;
                    g = stack[depth];
                }
            }
            // ---- Local items ----
            (2, 0x0) => {
                if usage_n < MAX_USAGES {
                    let u = item_unsigned(data);
                    usages[usage_n] = if size == 4 {
                        u
                    } else {
                        (g.usage_page << 16) | u
                    };
                    usage_n += 1;
                }
            }
            (2, 0x1) => {
                let u = item_unsigned(data);
                usage_min = Some(if size == 4 {
                    u
                } else {
                    (g.usage_page << 16) | u
                });
            }
            (2, 0x2) => {
                let u = item_unsigned(data);
                usage_max = Some(if size == 4 {
                    u
                } else {
                    (g.usage_page << 16) | u
                });
            }
            // ---- Main items ----
            (0, 0x8) => {
                let flags = item_unsigned(data);
                let slot = offsets[..offsets_n]
                    .iter()
                    .position(|(id, _)| *id == g.report_id)
                    .unwrap_or(0);
                let base = offsets[slot].1;
                let range = match (usage_min, usage_max) {
                    (Some(lo), Some(hi)) => Some((lo, hi.max(lo))),
                    _ => None,
                };
                f(&InputItem {
                    report_id: g.report_id,
                    base,
                    size: g.report_size,
                    count: g.report_count,
                    constant: flags & 0x1 != 0,
                    variable: flags & 0x2 != 0,
                    relative: flags & 0x4 != 0,
                    usage_page: g.usage_page,
                    logical_min: g.logical_min,
                    logical_max: g.logical_max,
                    usages: &usages[..usage_n],
                    range,
                });
                offsets[slot].1 = base.saturating_add(g.report_count.saturating_mul(g.report_size));
                usage_n = 0;
                usage_min = None;
                usage_max = None;
            }
            (0, _) => {
                // Output / Feature / Collection / End Collection reset local state.
                usage_n = 0;
                usage_min = None;
                usage_max = None;
            }
            _ => {}
        }
    }
}

impl MouseLayout {
    /// Parses a HID Report Descriptor and returns the pointer layout if it contains X and Y axes.
    /// Only fields of the Report ID that carries the first button / axis are used, so combo
    /// receivers (keyboard + mouse + consumer keys behind Report IDs) decode correctly.
    pub fn parse(desc: &[u8]) -> Option<Self> {
        let mut out = MouseLayout::default();
        let mut have_x = false;
        let mut have_y = false;
        let mut have_buttons = false;

        walk_inputs(desc, |it| {
            if it.constant || !it.variable || it.size == 0 {
                return;
            }
            for idx in 0..it.count {
                let usage = it.usage(idx);
                let page = usage >> 16;
                let id = usage & 0xFFFF;
                let Some(field) = it.field(idx) else {
                    continue;
                };
                let relevant = matches!(
                    (page, id),
                    (PAGE_BUTTON, 1..=8) | (PAGE_GENERIC_DESKTOP, USAGE_X | USAGE_Y | USAGE_WHEEL)
                );
                if !relevant {
                    continue;
                }
                let same_report =
                    !(have_x || have_y || have_buttons) || out.report_id == it.report_id;
                if !same_report {
                    continue;
                }
                match (page, id) {
                    (PAGE_BUTTON, 1) if it.size == 1 && !have_buttons => {
                        have_buttons = true;
                        out.report_id = it.report_id;
                        out.buttons_off = field.bit_off;
                        out.buttons_count = 1;
                    }
                    (PAGE_BUTTON, 2..=8)
                        if have_buttons
                            && it.size == 1
                            && u32::from(field.bit_off)
                                == u32::from(out.buttons_off) + u32::from(out.buttons_count) =>
                    {
                        out.buttons_count += 1;
                    }
                    (PAGE_GENERIC_DESKTOP, USAGE_X) if !have_x => {
                        have_x = true;
                        out.report_id = it.report_id;
                        out.x = field;
                    }
                    (PAGE_GENERIC_DESKTOP, USAGE_Y) if !have_y => {
                        have_y = true;
                        out.report_id = it.report_id;
                        out.y = field;
                    }
                    (PAGE_GENERIC_DESKTOP, USAGE_WHEEL) if out.wheel.is_none() => {
                        out.wheel = Some(field);
                    }
                    _ => {}
                }
            }
        });

        (have_x && have_y).then_some(out)
    }

    /// `true` when X/Y report absolute positions (tablet / touch) rather than deltas.
    pub fn is_absolute(&self) -> bool {
        !self.x.relative
    }

    /// Decodes one raw interrupt-IN report into a normalized [`PointerPacket`].
    pub fn decode(&self, report: &[u8]) -> Option<PointerPacket> {
        let data = if self.report_id != 0 {
            if report.first() != Some(&self.report_id) {
                return None;
            }
            &report[1..]
        } else {
            report
        };

        let mut buttons = 0u8;
        for b in 0..self.buttons_count.min(3) {
            let bit = usize::from(self.buttons_off) + usize::from(b);
            if bit / 8 < data.len() && (data[bit / 8] >> (bit % 8)) & 1 != 0 {
                buttons |= 1 << b;
            }
        }

        let raw_x = self.x.extract(data)?;
        let raw_y = self.y.extract(data)?;
        let wheel = self
            .wheel
            .and_then(|w| w.extract(data))
            .unwrap_or(0)
            .clamp(-127, 127) as i8;

        let mut flags = POINTER_FLAG_PRESENT | POINTER_FLAG_REPORT;
        let (x, y) = if self.is_absolute() {
            flags |= POINTER_FLAG_ABSOLUTE;
            (normalize_abs(raw_x, &self.x), normalize_abs(raw_y, &self.y))
        } else {
            (
                raw_x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                raw_y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            )
        };

        Some(PointerPacket {
            x,
            y,
            wheel,
            buttons,
            flags,
            _pad: 0,
        })
    }
}

/// Key field of a report-protocol keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyField {
    /// Array of `count` key usages, `bits` wide each (boot layout: 6 x 8 bits).
    Array { off: u16, bits: u8, count: u8 },
    /// One bit per usage starting at `first` (N-key rollover keyboards).
    Bitmap { off: u16, first: u8, count: u8 },
}

/// Keyboard field map extracted from a HID Report Descriptor (Keyboard/Keypad usage page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyboardLayout {
    /// Report ID prefix (`0` = no Report IDs).
    pub report_id: u8,
    /// Bit offset of the 8 modifier bits (`LeftControl..RightGUI`), if present.
    pub mods_off: Option<u16>,
    pub keys: KeyField,
}

const PAGE_KEYBOARD: u32 = 0x07;

fn read_bits(data: &[u8], off: u32, bits: u32) -> Option<u32> {
    HidField {
        bit_off: u16::try_from(off).ok()?,
        bits: bits as u8,
        relative: false,
        logical_min: 0,
        logical_max: 0,
    }
    .extract(data)
    .map(|v| v as u32)
}

impl KeyboardLayout {
    /// Parses a HID Report Descriptor and returns its keyboard layout, if it has key fields.
    pub fn parse(desc: &[u8]) -> Option<Self> {
        let mut report_id: Option<u8> = None;
        let mut mods_off: Option<u16> = None;
        let mut keys: Option<KeyField> = None;

        walk_inputs(desc, |it| {
            if it.constant || it.size == 0 || it.count == 0 {
                return;
            }
            if report_id.is_some_and(|id| id != it.report_id) {
                return;
            }
            if it.variable && it.size == 1 {
                let first = it.usage(0);
                if first >> 16 != PAGE_KEYBOARD {
                    return;
                }
                let id = first & 0xFFFF;
                if id == 0xE0 && mods_off.is_none() {
                    report_id = Some(it.report_id);
                    mods_off = u16::try_from(it.base).ok();
                } else if id < 0xE0 && keys.is_none() && it.count >= 32 {
                    report_id = Some(it.report_id);
                    if let Ok(off) = u16::try_from(it.base) {
                        keys = Some(KeyField::Bitmap {
                            off,
                            first: id as u8,
                            count: it.count.min(0xE0 - id) as u8,
                        });
                    }
                }
            } else if !it.variable && it.size <= 16 && keys.is_none() {
                let page = it.range.map_or(it.usage_page, |(lo, _)| lo >> 16);
                if page != PAGE_KEYBOARD {
                    return;
                }
                report_id = Some(it.report_id);
                if let Ok(off) = u16::try_from(it.base) {
                    keys = Some(KeyField::Array {
                        off,
                        bits: it.size as u8,
                        count: it.count.min(32) as u8,
                    });
                }
            }
        });

        Some(Self {
            report_id: report_id?,
            mods_off,
            keys: keys?,
        })
    }

    /// Decodes one input report into the 8-byte Boot Keyboard format (`[mods, 0, k1..k6]`).
    /// Returns `None` for other Report IDs and for phantom-state (roll-over error) reports.
    pub fn decode(&self, report: &[u8]) -> Option<[u8; 8]> {
        let data = if self.report_id != 0 {
            if report.first() != Some(&self.report_id) {
                return None;
            }
            &report[1..]
        } else {
            report
        };
        let mut out = [0u8; 8];
        if let Some(off) = self.mods_off {
            out[0] = read_bits(data, u32::from(off), 8)? as u8;
        }
        let mut n = 2usize;
        match self.keys {
            KeyField::Array { off, bits, count } => {
                for i in 0..u32::from(count) {
                    let u = read_bits(data, u32::from(off) + i * u32::from(bits), u32::from(bits))?;
                    match u {
                        0 => {}
                        1..=3 => return None,
                        0xE0..=0xE7 => out[0] |= 1 << (u - 0xE0),
                        u if u <= 0xFF && n < 8 => {
                            out[n] = u as u8;
                            n += 1;
                        }
                        _ => {}
                    }
                }
            }
            KeyField::Bitmap { off, first, count } => {
                for i in 0..u32::from(count) {
                    if read_bits(data, u32::from(off) + i, 1)? == 0 {
                        continue;
                    }
                    let u = u32::from(first) + i;
                    if u < 4 {
                        continue;
                    }
                    if n < 8 {
                        out[n] = u as u8;
                        n += 1;
                    }
                }
            }
        }
        Some(out)
    }
}

fn normalize_abs(v: i32, f: &HidField) -> i16 {
    let span = i64::from(f.logical_max) - i64::from(f.logical_min);
    if span <= 0 {
        return 0;
    }
    let rel = (i64::from(v) - i64::from(f.logical_min)).clamp(0, span);
    ((rel * i64::from(POINTER_ABS_MAX)) / span) as i16
}

/// Decodes a HID Boot Protocol mouse report (`[buttons, dx, dy, (wheel)]`).
pub fn decode_boot_mouse(report: &[u8]) -> Option<PointerPacket> {
    if report.len() < 3 {
        return None;
    }
    Some(PointerPacket {
        x: i16::from(report[1] as i8),
        y: i16::from(report[2] as i8),
        wheel: report.get(3).map(|&w| w as i8).unwrap_or(0),
        buttons: report[0] & 0x07,
        flags: POINTER_FLAG_PRESENT | POINTER_FLAG_REPORT,
        _pad: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QEMU `hw/usb/dev-hid.c` `qemu_tablet_hid_report_descriptor`.
    const QEMU_TABLET: &[u8] = &[
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29,
        0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05,
        0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xFF, 0x7F, 0x35, 0x00,
        0x46, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02, 0x05, 0x01, 0x09, 0x38, 0x15, 0x81,
        0x25, 0x7F, 0x35, 0x00, 0x45, 0x00, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xC0, 0xC0,
    ];

    /// Typical relative wireless mouse with Report ID 2 and 12-bit X/Y deltas.
    const RID_MOUSE: &[u8] = &[
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x02, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19,
        0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01, 0x95, 0x05, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01,
        0x75, 0x03, 0x81, 0x01, 0x05, 0x01, 0x16, 0x01, 0xF8, 0x26, 0xFF, 0x07, 0x75, 0x0C, 0x95,
        0x02, 0x09, 0x30, 0x09, 0x31, 0x81, 0x06, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01,
        0x09, 0x38, 0x81, 0x06, 0xC0, 0xC0,
    ];

    /// Boot keyboard descriptor fragment (no pointer axes).
    const KEYBOARD: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25,
        0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65,
        0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
    ];

    #[test]
    fn parses_qemu_tablet_as_absolute() {
        let l = MouseLayout::parse(QEMU_TABLET).expect("tablet layout");
        assert_eq!(l.report_id, 0);
        assert_eq!((l.buttons_off, l.buttons_count), (0, 3));
        assert_eq!((l.x.bit_off, l.x.bits), (8, 16));
        assert_eq!((l.y.bit_off, l.y.bits), (24, 16));
        assert!(l.is_absolute());
        let w = l.wheel.expect("wheel");
        assert_eq!((w.bit_off, w.bits, w.relative), (40, 8, true));

        // Left button, X = 0x4000 (~half), Y = 0x7FFF (bottom), wheel = -1
        let p = l.decode(&[0x01, 0x00, 0x40, 0xFF, 0x7F, 0xFF]).unwrap();
        assert_eq!(p.buttons, 1);
        assert_eq!(p.x, 0x4000);
        assert_eq!(p.y, 0x7FFF);
        assert_eq!(p.wheel, -1);
        assert_ne!(p.flags & POINTER_FLAG_ABSOLUTE, 0);
    }

    #[test]
    fn parses_report_id_relative_mouse() {
        let l = MouseLayout::parse(RID_MOUSE).expect("mouse layout");
        assert_eq!(l.report_id, 2);
        assert_eq!(l.buttons_count, 5);
        assert_eq!((l.x.bit_off, l.x.bits), (8, 12));
        assert_eq!((l.y.bit_off, l.y.bits), (20, 12));
        assert!(!l.is_absolute());

        // Report ID 2, right button, dx = -3 (0xFFD), dy = +5, wheel = +1
        let dx: u32 = 0xFFD;
        let dy: u32 = 0x005;
        let xy = dx | (dy << 12);
        let rep = [
            0x02,
            0x02,
            (xy & 0xFF) as u8,
            ((xy >> 8) & 0xFF) as u8,
            ((xy >> 16) & 0xFF) as u8,
            0x01,
        ];
        let p = l.decode(&rep).unwrap();
        assert_eq!(p.buttons, 2);
        assert_eq!((p.x, p.y, p.wheel), (-3, 5, 1));
        assert_eq!(p.flags & POINTER_FLAG_ABSOLUTE, 0);

        // Wrong Report ID is ignored.
        assert!(l.decode(&[0x01, 0, 0, 0, 0, 0]).is_none());
    }

    /// Combo 2.4 GHz receiver interface: Report ID 1 mouse (16-bit X/Y), ID 2 keyboard,
    /// ID 3 consumer keys (shape of YiChip / generic gaming receivers).
    const COMBO: &[u8] = &[
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19,
        0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x05, 0x81, 0x02, 0x75, 0x03,
        0x95, 0x01, 0x81, 0x01, 0x05, 0x01, 0x16, 0x01, 0x80, 0x26, 0xFF, 0x7F, 0x75, 0x10, 0x95,
        0x02, 0x09, 0x30, 0x09, 0x31, 0x81, 0x06, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01,
        0x09, 0x38, 0x81, 0x06, 0xC0, 0xC0, // mouse
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x02, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15,
        0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01,
        0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x19, 0x00, 0x2A, 0xFF, 0x00, 0x81,
        0x00, 0xC0, // keyboard
        0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x03, 0x15, 0x00, 0x26, 0xFF, 0x03, 0x19, 0x00,
        0x2A, 0xFF, 0x03, 0x75, 0x10, 0x95, 0x01, 0x81, 0x00, 0xC0, // consumer
    ];

    /// N-key rollover keyboard: modifiers + 120-key bitmap, no Report ID.
    const NKRO: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25,
        0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x19, 0x00, 0x29, 0x77, 0x95, 0x78, 0x81, 0x02,
        0xC0,
    ];

    #[test]
    fn combo_receiver_mouse_and_keyboard() {
        let m = MouseLayout::parse(COMBO).expect("mouse");
        assert_eq!(m.report_id, 1);
        assert_eq!((m.buttons_off, m.buttons_count), (0, 5));
        assert_eq!((m.x.bit_off, m.x.bits), (8, 16));
        assert_eq!((m.y.bit_off, m.y.bits), (24, 16));
        assert!(!m.is_absolute());
        // ID 1: left button, dx = -300, dy = +7, wheel -1
        let dx = (-300i16).to_le_bytes();
        let p = m
            .decode(&[0x01, 0x01, dx[0], dx[1], 0x07, 0x00, 0xFF])
            .unwrap();
        assert_eq!((p.buttons, p.x, p.y, p.wheel), (1, -300, 7, -1));
        assert!(m.decode(&[0x02, 0, 0, 0x04, 0, 0, 0, 0, 0]).is_none());

        let k = KeyboardLayout::parse(COMBO).expect("keyboard");
        assert_eq!(k.report_id, 2);
        assert_eq!(k.mods_off, Some(0));
        assert_eq!(
            k.keys,
            KeyField::Array {
                off: 16,
                bits: 8,
                count: 6
            }
        );
        // ID 2: Left Shift + 'a'
        let r = k.decode(&[0x02, 0x02, 0x00, 0x04, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(r, [0x02, 0, 0x04, 0, 0, 0, 0, 0]);
        assert!(k.decode(&[0x01, 0, 0, 0, 0, 0, 0]).is_none());
        assert!(k.decode(&[0x02, 0, 0, 1, 1, 1, 1, 1, 1]).is_none());
    }

    #[test]
    fn nkro_bitmap_and_boot_keyboard() {
        let k = KeyboardLayout::parse(NKRO).expect("nkro");
        assert_eq!(k.report_id, 0);
        assert_eq!(
            k.keys,
            KeyField::Bitmap {
                off: 8,
                first: 0,
                count: 120
            }
        );
        let mut rep = [0u8; 16];
        rep[0] = 0x01; // Left Ctrl
        rep[1 + 0x04 / 8] |= 1 << (0x04 % 8); // 'a'
        rep[1 + 0x28 / 8] |= 1 << (0x28 % 8); // Enter
        assert_eq!(k.decode(&rep).unwrap(), [0x01, 0, 0x04, 0x28, 0, 0, 0, 0]);

        let b = KeyboardLayout::parse(KEYBOARD).expect("boot keyboard");
        assert_eq!(b.report_id, 0);
        assert_eq!(
            b.decode(&[0, 0, 0x05, 0, 0, 0, 0, 0]).unwrap(),
            [0, 0, 0x05, 0, 0, 0, 0, 0]
        );
        assert!(KeyboardLayout::parse(QEMU_TABLET).is_none());
        assert!(KeyboardLayout::parse(RID_MOUSE).is_none());
    }

    #[test]
    fn keyboard_descriptor_has_no_pointer() {
        assert!(MouseLayout::parse(KEYBOARD).is_none());
    }

    #[test]
    fn boot_mouse_report() {
        let p = decode_boot_mouse(&[0x05, 0xFE, 0x03]).unwrap();
        assert_eq!((p.buttons, p.x, p.y, p.wheel), (5, -2, 3, 0));
        let p = decode_boot_mouse(&[0x00, 0x00, 0x00, 0xFF]).unwrap();
        assert_eq!(p.wheel, -1);
        assert!(decode_boot_mouse(&[0x00, 0x01]).is_none());
    }
}
