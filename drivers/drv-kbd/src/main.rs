#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Userspace (`EL0`) BCM2837 Synopsys DWC2 USB Host & HID input driver (`svc.kbd`).
//!
//! Runs in Buffer-DMA mode against the isolated DWC2 register aperture (`Board::usb_mmio_region`),
//! enumerating every device behind the root port / USB hubs (such as Raspberry Pi 3B's LAN9514)
//! and binding one **HID keyboard** (`MSG_KBD_READ`) plus one **HID pointing device**
//! (`MSG_KBD_POINTER`): Boot Protocol mice and Report Protocol pointers parsed from their
//! HID Report Descriptor (QEMU `-device usb-tablet` / `usb-mouse`, touch panels).

use core::ptr::{read_volatile, write_volatile};

use libdelta::delta_abi::hid::{KeyboardLayout, MouseLayout, decode_boot_mouse};
use libdelta::delta_abi::{
    IpcMessage, KBD_DIAG_KEYBOARD, KBD_DIAG_POINTER, KBD_DIAG_PROBED, KbdDiagPacket, KbdPacket,
    KeyCode, MSG_KBD_ACK, MSG_KBD_DIAG, MSG_KBD_POINTER, MSG_KBD_READ, POINTER_FLAG_ABSOLUTE,
    POINTER_FLAG_PRESENT, POINTER_FLAG_REPORT, PointerPacket, SVC_FB, SVC_KBD, errno, pack_msg,
    unpack_msg,
};

// DWC2 Core & Host register offsets
const GAHBCFG: usize = 0x008;
const GUSBCFG: usize = 0x00C;
const GRSTCTL: usize = 0x010;
const GINTSTS: usize = 0x014;
const GINTMSK: usize = 0x018;
const GRXFSIZ: usize = 0x024;
const GNPTXFSIZ: usize = 0x028;
const HPTXFSIZ: usize = 0x100;

const HCFG: usize = 0x400;
const HFIR: usize = 0x404;
const HPRT: usize = 0x440;

const HCCHAR0: usize = 0x500;
const HCSPLT0: usize = 0x504;
const HCINT0: usize = 0x508;
const HCINTMSK0: usize = 0x50C;
const HCTSIZ0: usize = 0x510;
const HCDMA0: usize = 0x514;

// GRSTCTL / HPRT bits
const GRST_CSFTRST: u32 = 1 << 0;
const GRST_RXFFLSH: u32 = 1 << 4;
const GRST_TXFFLSH: u32 = 1 << 5;
const GRST_TXFNUM_ALL: u32 = 0x10 << 6;
const GRST_AHBIDLE: u32 = 1 << 31;

const HPRT_CONNSTS: u32 = 1 << 0;
const HPRT_CONNDET: u32 = 1 << 1;
const HPRT_ENA: u32 = 1 << 2;
const HPRT_ENCHNG: u32 = 1 << 3;
const HPRT_OVRCURRCHNG: u32 = 1 << 5;
const HPRT_RST: u32 = 1 << 8;
const HPRT_PWR: u32 = 1 << 12;
const HPRT_SPD_SHIFT: u32 = 17;
const HPRT_W1C_MASK: u32 = HPRT_CONNDET | HPRT_ENA | HPRT_ENCHNG | HPRT_OVRCURRCHNG;

// HCINT bits
const HCINT_XFERCOMP: u32 = 1 << 0;
const HCINT_CHHLTD: u32 = 1 << 1;
const HCINT_STALL: u32 = 1 << 3;
const HCINT_NAK: u32 = 1 << 4;
const HCINT_ACK: u32 = 1 << 5;
const HCINT_NYET: u32 = 1 << 6;
const HCINT_XACTERR: u32 = 1 << 7;
const HCINT_BBLERR: u32 = 1 << 8;
const HCINT_DATATGLERR: u32 = 1 << 10;

const HFNUM: usize = 0x408;
const HCCHAR_CHENA: u32 = 1 << 31;
const HCCHAR_ODDFRM: u32 = 1 << 29;
/// Wall-clock limits (spin counts were far too short on a real 1.2 GHz Cortex-A53: a hub may
/// NAK the status stage of `SET_CONFIGURATION` for several ms while it configures).
const CTRL_TIMEOUT_MS: u64 = 250;
const INTR_TIMEOUT_MS: u64 = 4;
const SPLIT_TIMEOUT_MS: u64 = 8;
/// Wall-clock budget for a device NAKing a split control stage.
const SPLIT_CTRL_NAK_MS: u64 = 500;
/// Retries for transaction errors (`XactErr`) / timeouts, like the hardware error counter in Linux.
const XACT_RETRIES: u32 = 3;
const HCSPLT_SPLTENA: u32 = 1 << 31;
const HCSPLT_COMPSPLT: u32 = 1 << 16;

const PID_DATA0: u32 = 0;
const PID_DATA1: u32 = 2;
const PID_SETUP: u32 = 3;

const EPTYPE_CTRL: u32 = 0;
const EPTYPE_INTR: u32 = 3;

#[derive(Clone, Copy)]
struct KeyQueue {
    buf: [KbdPacket; 64],
    head: usize,
    tail: usize,
}

impl KeyQueue {
    const fn new() -> Self {
        Self {
            buf: [KbdPacket {
                kind: 0,
                ch: 0,
                _pad: [0; 2],
            }; 64],
            head: 0,
            tail: 0,
        }
    }

    fn push(&mut self, kind: KeyCode, ch: u8) {
        let next = (self.tail + 1) % self.buf.len();
        if next == self.head {
            return;
        }
        self.buf[self.tail] = KbdPacket {
            kind: kind as u8,
            ch,
            _pad: [0; 2],
        };
        self.tail = next;
    }

    fn pop(&mut self) -> Option<KbdPacket> {
        if self.head == self.tail {
            None
        } else {
            let p = self.buf[self.head];
            self.head = (self.head + 1) % self.buf.len();
            Some(p)
        }
    }
}

#[derive(Clone, Copy)]
struct UsbTarget {
    addr: u8,
    intr_ep: u8,
    max_pkt: u16,
    low_speed: bool,
    hub_addr: u8,
    hub_port: u8,
    data_pid: u32,
}

/// How reports of one bound HID interrupt endpoint are decoded.
#[derive(Clone, Copy)]
enum HidDecode {
    /// Fixed 8-byte Boot Keyboard report (no usable Report Descriptor).
    BootKeyboard,
    /// Fixed 3-4 byte Boot Mouse report (no usable Report Descriptor).
    BootMouse,
    /// Report Protocol, decoded with the interface's Report Descriptor. One endpoint may carry
    /// both (combo 2.4 GHz receivers multiplex keyboard / mouse / consumer keys by Report ID).
    Report {
        kbd: Option<KeyboardLayout>,
        mouse: Option<MouseLayout>,
    },
}

/// One bound HID interface (interrupt-IN endpoint) and its key-change state.
#[derive(Clone, Copy)]
struct HidEndpoint {
    usb: UsbTarget,
    iface: u8,
    decode: HidDecode,
    /// Previous boot-format keyboard report (`[mods, 0, k1..k6]`) for press detection.
    prev: [u8; 8],
    /// Raw reports still to mirror into the diagnostic log.
    log_reports: u8,
    /// Upstream `(hub address, port)` of the device (`(0, 0)` = root port).
    parent: (u8, u8),
}

impl HidEndpoint {
    fn has_kbd(&self) -> bool {
        matches!(
            self.decode,
            HidDecode::BootKeyboard | HidDecode::Report { kbd: Some(_), .. }
        )
    }

    fn has_mouse(&self) -> bool {
        matches!(
            self.decode,
            HidDecode::BootMouse | HidDecode::Report { mouse: Some(_), .. }
        )
    }
}

const MAX_HID_EPS: usize = 8;
const MAX_HUBS: usize = 4;
/// Hub port status poll period for hot-plug (no DWC2 core reset needed).
const HOTPLUG_POLL_MS: u64 = 1_000;
/// Enumeration attempts per connected port before it is left alone until it is re-plugged.
const PORT_MAX_TRIES: u8 = 3;

/// A configured hub whose downstream ports are polled for hot-plug.
#[derive(Clone, Copy)]
struct HubInfo {
    addr: u8,
    mps: u16,
    is_hs: bool,
    depth: u8,
    nports: u8,
    /// Upstream `(hub address, port)` (`(0, 0)` = root port).
    parent: (u8, u8),
    /// Bit `n` set: a device on port `n` was enumerated.
    occupied: u8,
    /// Failed enumeration attempts per port (index = port).
    tries: [u8; 8],
}

const MAX_HID_IFACES: usize = 4;

/// HID interface summary collected while walking a configuration descriptor.
#[derive(Clone, Copy)]
struct HidIface {
    num: u8,
    subclass: u8,
    protocol: u8,
    ep: u8,
    mps: u16,
    report_len: u16,
}

impl HidIface {
    const EMPTY: Self = Self {
        num: 0,
        subclass: 0,
        protocol: 0,
        ep: 0,
        mps: 8,
        report_len: 0,
    };
}

/// Outcome of enumerating one hub port.
enum PortOutcome {
    /// Nothing connected.
    Empty,
    /// Device enumerated and at least one HID interface bound.
    Bound,
    /// Error, or a device without bindable HID interfaces.
    Other,
}

/// Outcome of one enumeration pass with a given DMA bus alias.
enum Probe {
    /// Root port empty: nothing to enumerate with any alias.
    NoDevice,
    /// Root descriptor transfer failed / was garbage: try the next DMA alias.
    DmaFailed,
    /// Root device enumerated (bindings, if any, are in `kbd` / `mouse`).
    Enumerated,
}

const DIAG_LINES: usize = 24;
const DIAG_COLS: usize = 64;

/// Ring of short enumeration log lines exposed via `MSG_KBD_DIAG` (shown on screen by the
/// compositor when no input device binds, and by the Terminal `usbdiag` command).
struct DiagLog {
    lines: [[u8; DIAG_COLS]; DIAG_LINES],
    lens: [u8; DIAG_LINES],
    head: usize,
    count: usize,
}

impl DiagLog {
    const fn new() -> Self {
        Self {
            lines: [[0; DIAG_COLS]; DIAG_LINES],
            lens: [0; DIAG_LINES],
            head: 0,
            count: 0,
        }
    }

    fn clear(&mut self) {
        self.head = 0;
        self.count = 0;
    }

    fn push(&mut self, line: &Line) {
        let idx = (self.head + self.count) % DIAG_LINES;
        if self.count == DIAG_LINES {
            self.head = (self.head + 1) % DIAG_LINES;
        } else {
            self.count += 1;
        }
        self.lines[idx] = line.buf;
        self.lens[idx] = line.len as u8;
    }

    fn get(&self, i: usize) -> &[u8] {
        let idx = (self.head + i) % DIAG_LINES;
        &self.lines[idx][..usize::from(self.lens[idx])]
    }
}

/// Tiny `no_std` line formatter for the diagnostic log.
struct Line {
    buf: [u8; DIAG_COLS],
    len: usize,
}

impl Line {
    fn new(s: &str) -> Self {
        let mut l = Self {
            buf: [0; DIAG_COLS],
            len: 0,
        };
        l.s(s);
        l
    }

    fn byte(&mut self, b: u8) {
        if self.len < DIAG_COLS {
            self.buf[self.len] = b;
            self.len += 1;
        }
    }

    fn s(&mut self, s: &str) -> &mut Self {
        for &b in s.as_bytes() {
            self.byte(b);
        }
        self
    }

    fn hex(&mut self, v: u32, digits: u32) -> &mut Self {
        for i in (0..digits).rev() {
            let n = ((v >> (i * 4)) & 0xF) as u8;
            self.byte(if n < 10 { b'0' + n } else { b'A' + n - 10 });
        }
        self
    }

    fn dec(&mut self, mut v: u32) -> &mut Self {
        let mut tmp = [0u8; 10];
        let mut i = tmp.len();
        loop {
            i -= 1;
            tmp[i] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        for &c in &tmp[i..] {
            self.byte(c);
        }
        self
    }
}

/// Most significant failure reason in an `HCINTn` value (for the on-screen log).
fn hcint_name(h: u32) -> &'static str {
    if (h & HCINT_STALL) != 0 {
        "STALL"
    } else if (h & HCINT_BBLERR) != 0 {
        "BABBLE"
    } else if (h & HCINT_XACTERR) != 0 {
        "XACTERR"
    } else if (h & HCINT_DATATGLERR) != 0 {
        "TOGGLE"
    } else if (h & HCINT_NYET) != 0 {
        "NYET"
    } else if (h & HCINT_NAK) != 0 {
        "NAK"
    } else {
        "HALT"
    }
}

fn speed_name(spd: u32) -> &'static str {
    match spd {
        0 => "HS",
        1 => "FS",
        2 => "LS",
        _ => "??",
    }
}

struct Dwc2Host {
    base: usize,
    dma_pa: usize,
    dma_va: usize,
    dma_bus_offset: u32,
    /// `HCINT0` captured by the last channel halt (error / NAK / timeout) for diagnostics.
    last_hcint: core::cell::Cell<u32>,
    /// Control stage of the last transfer: `0x10` SETUP, `0x20 + n` data packet `n`, `0x30` status.
    last_stage: core::cell::Cell<u8>,
    /// Split phase of the last transfer: `0` none, `1` SSPLIT, `2` CSPLIT.
    last_split: core::cell::Cell<u8>,
    diag: DiagLog,
    probe_runs: u32,
    /// DMA bus alias that produced a valid root descriptor (tried first on re-probes).
    good_alias: Option<u32>,
    /// `(keyboard, mouse)` bound state of the previous probe, to avoid repeating the UART log.
    last_result: Option<(bool, bool)>,
    next_addr: u8,
    eps: [Option<HidEndpoint>; MAX_HID_EPS],
    hubs: [Option<HubInfo>; MAX_HUBS],
    /// Upstream `(hub, port)` of the device being configured (tags new endpoints).
    cur_parent: (u8, u8),
    queue: KeyQueue,
    /// Pointer motion accumulated from reports read by any poll, delivered on `MSG_KBD_POINTER`.
    ptr_acc: PointerPacket,
    repeat_key: u8,
    repeat_mods: u8,
    /// SUPER went down with no other key held and nothing else was pressed since.
    super_armed: bool,
    repeat_start_ms: u64,
    last_repeat_ms: u64,
}

impl Dwc2Host {
    fn new(base: usize, dma_pa: usize, dma_va: usize) -> Self {
        Self {
            base,
            dma_pa,
            dma_va,
            dma_bus_offset: 0,
            last_hcint: core::cell::Cell::new(0),
            last_stage: core::cell::Cell::new(0),
            last_split: core::cell::Cell::new(0),
            diag: DiagLog::new(),
            probe_runs: 0,
            good_alias: None,
            last_result: None,
            next_addr: 2,
            eps: [None; MAX_HID_EPS],
            hubs: [None; MAX_HUBS],
            cur_parent: (0, 0),
            queue: KeyQueue::new(),
            ptr_acc: PointerPacket::default(),
            repeat_key: 0,
            repeat_mods: 0,
            super_armed: false,
            repeat_start_ms: 0,
            last_repeat_ms: 0,
        }
    }

    fn now_ms() -> u64 {
        libdelta::sys_caps().map(|c| c.uptime_ms).unwrap_or(0)
    }

    #[inline]
    fn hcdma_addr(&self) -> u32 {
        (self.dma_pa as u32) | self.dma_bus_offset
    }

    #[inline]
    fn read(&self, off: usize) -> u32 {
        // SAFETY: `self.base + off` lies within the isolated 16 KiB DWC2 Device-nGnRnE mapping.
        unsafe { read_volatile((self.base + off) as *const u32) }
    }

    #[inline]
    fn write(&self, off: usize, val: u32) {
        // SAFETY: `self.base + off` lies within the isolated 16 KiB DWC2 Device-nGnRnE mapping.
        unsafe { write_volatile((self.base + off) as *mut u32, val) }
    }

    fn delay_ms(&self, ms: u64) {
        let end = Self::now_ms().saturating_add(ms.max(1));
        while Self::now_ms() < end {
            libdelta::yield_now();
        }
    }

    fn flush_fifos(&self) {
        self.write(GRSTCTL, GRST_RXFFLSH | GRST_TXFFLSH | GRST_TXFNUM_ALL);
        for _ in 0..50_000 {
            if (self.read(GRSTCTL) & (GRST_RXFFLSH | GRST_TXFFLSH)) == 0 {
                break;
            }
            core::hint::spin_loop();
        }
    }

    fn halt_ch0(&self) {
        let ch = self.read(HCCHAR0);
        if (ch & (1 << 31)) != 0 {
            self.write(HCCHAR0, (ch & !(1 << 31)) | (1 << 30));
            for _ in 0..10_000 {
                if (self.read(HCINT0) & HCINT_CHHLTD) != 0 || (self.read(HCCHAR0) & (1 << 31)) == 0
                {
                    break;
                }
                core::hint::spin_loop();
            }
        }
    }

    fn reset_core(&self) {
        for _ in 0..200_000 {
            if (self.read(GRSTCTL) & GRST_AHBIDLE) != 0 {
                break;
            }
            core::hint::spin_loop();
        }
        self.write(GRSTCTL, GRST_CSFTRST);
        for _ in 0..200_000 {
            if (self.read(GRSTCTL) & GRST_CSFTRST) == 0 {
                break;
            }
            core::hint::spin_loop();
        }
        self.delay_ms(10);

        // Force Host mode, enable Buffer DMA mode (`GAHBCFG.DMAEn`), configure FIFOs & clocks.
        // Buffer DMA (`DMAEn`) with INCR4 AHB bursts, as Linux `dwc2` uses on BCM283x.
        self.write(GAHBCFG, (1 << 5) | (3 << 1));
        let mut gusb = self.read(GUSBCFG);
        gusb &= !((1 << 29) | (1 << 30) | (0xF << 10));
        gusb |= (1 << 29) | (5 << 10); // Force host mode + HS TRDT
        self.write(GUSBCFG, gusb);
        self.delay_ms(25);

        self.write(GRXFSIZ, 512);
        self.write(GNPTXFSIZ, (256 << 16) | 512);
        self.write(HPTXFSIZ, (256 << 16) | 768);
        self.flush_fifos();

        // Keep `FSLSSUPP = 0` initially so High-Speed LAN9514 (RPi 3B) links at 480 Mbps.
        let hcfg = self.read(HCFG) & !0x7;
        self.write(HCFG, hcfg);
        self.write(GINTMSK, 0);
        self.write(GINTSTS, 0xFFFF_FFFF);

        // Power root port and wait up to 250 ms for downstream hub/device attach.
        let hprt = (self.read(HPRT) & !HPRT_W1C_MASK) | HPRT_PWR;
        self.write(HPRT, hprt);
        let deadline = Self::now_ms().saturating_add(250);
        while (self.read(HPRT) & HPRT_CONNSTS) == 0 && Self::now_ms() < deadline {
            self.delay_ms(5);
        }
    }

    fn reset_root_port(&self) -> Option<u32> {
        let mut hprt = self.read(HPRT);
        if (hprt & HPRT_CONNSTS) == 0 {
            return None;
        }
        // Assert USB bus reset (>= 50 ms per USB 2.0 spec)
        hprt = (self.read(HPRT) & !HPRT_W1C_MASK) | HPRT_RST;
        self.write(HPRT, hprt);
        self.delay_ms(60);

        // Deassert reset & allow recovery time
        hprt = (self.read(HPRT) & !HPRT_W1C_MASK) & !HPRT_RST;
        self.write(HPRT, hprt);
        self.delay_ms(20);

        let status = self.read(HPRT);
        self.write(HPRT, (status & !HPRT_W1C_MASK) | HPRT_CONNDET | HPRT_ENCHNG);
        if (status & HPRT_ENA) == 0 {
            self.delay_ms(10);
        }
        let spd = (self.read(HPRT) >> HPRT_SPD_SHIFT) & 0x3;
        if spd != 0 {
            // Direct Full/Low-Speed device (QEMU usb-kbd or Zero 2 W OTG): switch HCFG to 48 MHz FS/LS clock.
            self.write(HCFG, 0x05);
            self.write(HFIR, 48_000);
        } else {
            // High-Speed root (Raspberry Pi 3B LAN9514 hub): 125 us microframes. HFIR counts PHY
            // clocks: UTMI+ 8-bit = 60 MHz -> 7500, 16-bit (`GUSBCFG.PHYIf`) = 30 MHz -> 3750.
            // (Previously 60000 = 1 ms frames, which breaks hub split-transaction timing.)
            self.write(HCFG, self.read(HCFG) & !0x7);
            let phy16 = (self.read(GUSBCFG) & (1 << 3)) != 0;
            self.write(HFIR, if phy16 { 3_750 } else { 7_500 });
        }
        Some(spd)
    }

    /// Builds `HCCHARn` (without `ChEna`) for one transfer.
    fn hcchar(dev_addr: u8, ep: u8, ep_type: u32, mps: u16, low_speed: bool, dir_in: bool) -> u32 {
        u32::from(mps.max(8))
            | (u32::from(ep & 0xF) << 11)
            | if dir_in { 1 << 15 } else { 0 }
            | if low_speed { 1 << 17 } else { 0 }
            | (ep_type << 18)
            | (1 << 20) // MC/EC = 1 transaction per (micro)frame
            | (u32::from(dev_addr) << 22)
    }

    /// Programs channel 0, enables it and waits (wall-clock `timeout_ms`) until the core halts
    /// it. Returns `HCINT0` at halt, or `0` on timeout (channel force-halted).
    ///
    /// Buffer-DMA semantics (as in Linux `dwc2`): for non-split control/bulk transfers the core
    /// retries NAKs by itself and only halts on completion or error, so NAK is NOT terminal.
    /// Periodic (interrupt) and split transactions halt after each attempt (`NAK`/`NYET`/`ACK`),
    /// and `stop_on_nak` lets an interrupt poll return immediately when the device has no data.
    fn run_ch0(
        &self,
        hcchar: u32,
        hcsplt: u32,
        hctsiz: u32,
        timeout_ms: u64,
        stop_on_nak: bool,
    ) -> u32 {
        if (self.read(HCCHAR0) & HCCHAR_CHENA) != 0 {
            self.halt_ch0();
        }
        self.write(HCINT0, 0xFFFF_FFFF);
        self.write(HCINTMSK0, 0x7FF);
        self.write(HCSPLT0, hcsplt);
        self.write(HCTSIZ0, hctsiz);
        self.write(HCDMA0, self.hcdma_addr());
        let mut ch = hcchar;
        if ((ch >> 18) & 0x3) == EPTYPE_INTR || ((ch >> 18) & 0x3) == 1 {
            // Periodic: schedule for the NEXT (micro)frame parity (`HCCHAR.OddFrm`).
            if (self.read(HFNUM) & 1) == 0 {
                ch |= HCCHAR_ODDFRM;
            }
        }
        self.write(HCCHAR0, ch | HCCHAR_CHENA);

        let deadline = Self::now_ms().saturating_add(timeout_ms.max(1));
        let mut spins = 0u32;
        loop {
            let hcint = self.read(HCINT0);
            if (hcint & (HCINT_CHHLTD | HCINT_XFERCOMP)) != 0
                || (stop_on_nak && (hcint & HCINT_NAK) != 0)
            {
                if (hcint & HCINT_CHHLTD) == 0 {
                    // Completion/NAK flagged before the halt: make sure the channel is idle.
                    for _ in 0..20_000 {
                        if (self.read(HCCHAR0) & HCCHAR_CHENA) == 0 {
                            break;
                        }
                        core::hint::spin_loop();
                    }
                    if (self.read(HCCHAR0) & HCCHAR_CHENA) != 0 {
                        self.halt_ch0();
                    }
                }
                self.last_hcint.set(hcint);
                return hcint;
            }
            spins = spins.wrapping_add(1);
            if spins.is_multiple_of(2048) && Self::now_ms() >= deadline {
                self.halt_ch0();
                self.last_hcint.set(0);
                return 0;
            }
            core::hint::spin_loop();
        }
    }

    fn dma_out_prepare(&self, data: &[u8]) -> u32 {
        let len = data.len().min(512);
        if len > 0 {
            // SAFETY: `self.dma_va` is a 4 KiB Non-Cacheable DMA page and `len <= 512`.
            unsafe {
                core::ptr::copy_nonoverlapping(data.as_ptr(), self.dma_va as *mut u8, len);
            }
        }
        #[cfg(target_arch = "aarch64")]
        // SAFETY: Ensure `NormalNc` stores reach memory before DWC2 DMA starts.
        unsafe {
            core::arch::asm!("dsb sy", options(nostack, preserves_flags));
        }
        len as u32
    }

    #[allow(clippy::too_many_arguments)]
    fn xfer_out(
        &self,
        dev_addr: u8,
        ep: u8,
        ep_type: u32,
        mps: u16,
        low_speed: bool,
        hub_addr: u8,
        hub_port: u8,
        pid: u32,
        data: &[u8],
    ) -> Result<(), ()> {
        let len32 = self.dma_out_prepare(data);
        let pktcnt = if len32 == 0 {
            1
        } else {
            len32.div_ceil(u32::from(mps.max(8)))
        };
        let hcchar = Self::hcchar(dev_addr, ep, ep_type, mps, low_speed, false);
        let tsiz = (pid << 29) | (pktcnt << 19) | len32;

        if hub_addr == 0 {
            self.last_split.set(0);
            for _ in 0..XACT_RETRIES {
                let h = self.run_ch0(hcchar, 0, tsiz, CTRL_TIMEOUT_MS, false);
                if (h & HCINT_XFERCOMP) != 0 {
                    return Ok(());
                }
                if (h & (HCINT_STALL | HCINT_BBLERR)) != 0 {
                    return Err(());
                }
                // XactErr / timeout / unexpected NAK halt: retry the same transaction.
                self.delay_ms(1);
            }
            return Err(());
        }

        let splt = Self::split_base(hub_addr, hub_port);
        self.split_xfer(hcchar, splt, tsiz, false)
            .map(|_| ())
            .map_err(|_| ())
    }

    #[allow(clippy::too_many_arguments)]
    fn xfer_in(
        &self,
        dev_addr: u8,
        ep: u8,
        ep_type: u32,
        mps: u16,
        low_speed: bool,
        hub_addr: u8,
        hub_port: u8,
        pid: u32,
        dst: &mut [u8],
    ) -> Result<usize, u32> {
        let want = dst.len().min(512);
        let pktcnt = if want == 0 {
            1
        } else {
            want.div_ceil(usize::from(mps.max(8))) as u32
        };
        let hcchar = Self::hcchar(dev_addr, ep, ep_type, mps, low_speed, true);
        let tsiz = (pid << 29) | (pktcnt << 19) | (want as u32);
        let periodic = ep_type == EPTYPE_INTR;

        if hub_addr == 0 {
            self.last_split.set(0);
            let timeout = if periodic {
                INTR_TIMEOUT_MS
            } else {
                CTRL_TIMEOUT_MS
            };
            let mut last = 0u32;
            for _ in 0..XACT_RETRIES {
                let h = self.run_ch0(hcchar, 0, tsiz, timeout, periodic);
                last = h;
                if (h & HCINT_XFERCOMP) != 0 {
                    return Ok(self.copy_dma_in(want, dst));
                }
                if (h & HCINT_NAK) != 0 && periodic {
                    return Err(HCINT_NAK);
                }
                if (h & (HCINT_STALL | HCINT_BBLERR | HCINT_DATATGLERR)) != 0 {
                    return Err(h);
                }
                if periodic && h == 0 {
                    return Err(0);
                }
                self.delay_ms(1);
            }
            return Err(last);
        }

        let splt = Self::split_base(hub_addr, hub_port);
        match self.split_xfer(hcchar, splt, tsiz, periodic) {
            Ok(()) => Ok(self.copy_dma_in(want, dst)),
            Err(h) => Err(h),
        }
    }

    /// `HCSPLTn` for a Full/Low-Speed device behind High-Speed hub `hub_addr` port `hub_port`.
    fn split_base(hub_addr: u8, hub_port: u8) -> u32 {
        HCSPLT_SPLTENA | (3 << 14) | (u32::from(hub_addr) << 7) | u32::from(hub_port)
    }

    /// Runs one Start-Split / Complete-Split transaction pair (USB 2.0 TT), as Linux `dwc2`:
    /// SSPLIT until the hub ACKs, then CSPLIT while it answers NYET. `NAK` on CSPLIT means the
    /// device NAKed: an interrupt poll returns "no data", a control stage restarts the SSPLIT.
    fn split_xfer(&self, hcchar: u32, splt: u32, tsiz: u32, periodic: bool) -> Result<(), u32> {
        let mut errors = 0u32;
        let mut tt_naks = 0u32;
        // Control transfers: a device may NAK the data/status stage while it prepares the answer
        // (keyboards often do for several ms). Retry NAKs on a wall-clock budget, one attempt per
        // microframe — Linux allows up to 5 s per control URB. (A fixed 64-iteration limit made
        // `GET_DESCRIPTOR` / `GET_CONFIG` fail with NAK on a real RPi 3B behind the LAN9514.)
        let deadline = Self::now_ms().saturating_add(SPLIT_CTRL_NAK_MS);
        'start: loop {
            if !periodic && Self::now_ms() >= deadline {
                return Err(self.last_hcint.get() | HCINT_NAK);
            }
            self.last_split.set(1);
            let h = self.run_ch0(hcchar, splt, tsiz, SPLIT_TIMEOUT_MS, false);
            if (h & HCINT_XFERCOMP) != 0 {
                return Ok(());
            }
            if (h & HCINT_ACK) == 0 {
                if (h & HCINT_STALL) != 0 {
                    return Err(h);
                }
                if (h & HCINT_NAK) != 0 {
                    // Hub TT buffer busy: retry in the next microframe.
                    tt_naks += 1;
                    if periodic && tt_naks > 3 {
                        return Err(HCINT_NAK);
                    }
                    self.wait_next_uframe();
                    continue 'start;
                }
                errors += 1;
                if errors >= XACT_RETRIES {
                    return Err(h);
                }
                self.wait_next_uframe();
                continue 'start;
            }
            for _ in 0..256 {
                self.last_split.set(2);
                let h = self.run_ch0(
                    hcchar,
                    splt | HCSPLT_COMPSPLT,
                    tsiz,
                    SPLIT_TIMEOUT_MS,
                    false,
                );
                if (h & HCINT_XFERCOMP) != 0 {
                    return Ok(());
                }
                if (h & HCINT_NYET) != 0 {
                    continue; // transaction still in flight in the hub TT
                }
                if (h & HCINT_NAK) != 0 {
                    if periodic {
                        return Err(HCINT_NAK);
                    }
                    // Device not ready yet: restart with a new SSPLIT next microframe.
                    self.wait_next_uframe();
                    continue 'start;
                }
                if (h & (HCINT_STALL | HCINT_BBLERR | HCINT_DATATGLERR)) != 0 {
                    return Err(h);
                }
                errors += 1;
                if errors >= XACT_RETRIES {
                    return Err(h);
                }
                self.wait_next_uframe();
                continue 'start;
            }
            return Err(HCINT_NYET);
        }
    }

    /// Spins until the host (micro)frame number changes (bounded), pacing NAK / error retries.
    fn wait_next_uframe(&self) {
        let start = self.read(HFNUM) & 0x3FFF;
        for _ in 0..200_000 {
            if (self.read(HFNUM) & 0x3FFF) != start {
                return;
            }
            core::hint::spin_loop();
        }
    }

    fn copy_dma_in(&self, want: usize, dst: &mut [u8]) -> usize {
        #[cfg(target_arch = "aarch64")]
        // SAFETY: Order DMA payload reads after hardware completion flag.
        unsafe {
            core::arch::asm!("dsb sy", options(nostack, preserves_flags));
        }
        let rem = (self.read(HCTSIZ0) & 0x7_FFFF) as usize;
        let received = want.saturating_sub(rem);
        if received > 0 && !dst.is_empty() {
            // SAFETY: `self.dma_va` holds `received <= dst.len()` DMA IN bytes.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    self.dma_va as *const u8,
                    dst.as_mut_ptr(),
                    received,
                );
            }
        }
        received
    }

    #[allow(clippy::too_many_arguments)]
    fn control_transfer(
        &self,
        dev_addr: u8,
        mps: u16,
        low_speed: bool,
        hub_addr: u8,
        hub_port: u8,
        setup: [u8; 8],
        data_in: Option<&mut [u8]>,
    ) -> Result<usize, ()> {
        // SETUP stage
        self.last_stage.set(0x10);
        self.xfer_out(
            dev_addr,
            0,
            EPTYPE_CTRL,
            mps,
            low_speed,
            hub_addr,
            hub_port,
            PID_SETUP,
            &setup,
        )?;

        let dir_in = (setup[0] & 0x80) != 0;
        let mut total_in = 0usize;

        if dir_in && let Some(buf) = data_in {
            let mut pid = PID_DATA1;
            let step = usize::from(mps.max(8));
            let mut pkt_no = 0u8;
            while total_in < buf.len() {
                self.last_stage.set(0x20 + pkt_no.min(15));
                pkt_no = pkt_no.saturating_add(1);
                let chunk_end = (total_in + step).min(buf.len());
                let n = match self.xfer_in(
                    dev_addr,
                    0,
                    EPTYPE_CTRL,
                    mps,
                    low_speed,
                    hub_addr,
                    hub_port,
                    pid,
                    &mut buf[total_in..chunk_end],
                ) {
                    Ok(n) => n,
                    Err(_) => return Err(()),
                };
                total_in += n;
                if n < step {
                    break;
                }
                pid = if pid == PID_DATA1 {
                    PID_DATA0
                } else {
                    PID_DATA1
                };
            }
            // Status OUT ZLP
            self.last_stage.set(0x30);
            let _ = self.xfer_out(
                dev_addr,
                0,
                EPTYPE_CTRL,
                mps,
                low_speed,
                hub_addr,
                hub_port,
                PID_DATA1,
                &[],
            );
        } else {
            // Status IN ZLP
            self.last_stage.set(0x30);
            let mut empty = [0u8; 0];
            let _ = self.xfer_in(
                dev_addr,
                0,
                EPTYPE_CTRL,
                mps,
                low_speed,
                hub_addr,
                hub_port,
                PID_DATA1,
                &mut empty,
            );
        }

        Ok(total_in)
    }

    /// Resets the DWC2 core and (re)enumerates every HID keyboard / pointing device on the bus.
    fn probe_and_bind_hid(&mut self) -> bool {
        self.diag.clear();
        self.probe_runs += 1;
        // Real BCM2837: DMA masters must use the uncached VC bus alias (`phys | 0xC000_0000`);
        // `0` is kept as a fallback. Another alias is tried ONLY when DMA itself looks broken
        // (root descriptor transfer failed or returned garbage), never just because no HID
        // device is plugged in.
        let aliases = match self.good_alias {
            Some(0) => [0u32, 0xC000_0000],
            _ => [0xC000_0000u32, 0],
        };
        for offset in aliases {
            self.dma_bus_offset = offset;
            self.eps = [None; MAX_HID_EPS];
            self.hubs = [None; MAX_HUBS];
            self.cur_parent = (0, 0);
            self.next_addr = 2;
            let mut l = Line::new("probe #");
            l.dec(self.probe_runs).s(" DMA alias 0x").hex(offset, 8);
            self.diag.push(&l);
            match self.try_probe_with_current_dma() {
                Probe::DmaFailed => continue,
                Probe::NoDevice => break,
                Probe::Enumerated => {
                    self.good_alias = Some(offset);
                    break;
                }
            }
        }
        self.log_summary();
        self.has_keyboard() || self.has_mouse()
    }

    fn has_keyboard(&self) -> bool {
        self.eps.iter().flatten().any(HidEndpoint::has_kbd)
    }

    fn has_mouse(&self) -> bool {
        self.eps.iter().flatten().any(HidEndpoint::has_mouse)
    }

    fn log_summary(&mut self) {
        let mut l = Line::new("result: keyboard=");
        l.s(if self.has_keyboard() { "OK" } else { "none" })
            .s(" mouse=")
            .s(if self.has_mouse() { "OK" } else { "none" });
        self.diag.push(&l);
        // Mirror the log on the serial console (boards with a UART) when the outcome changes.
        let result = (self.has_keyboard(), self.has_mouse());
        if self.last_result == Some(result) {
            return;
        }
        self.last_result = Some(result);
        for i in 0..self.diag.count {
            let line = self.diag.get(i);
            libdelta::print("[el0/drv-kbd] ");
            libdelta::print(core::str::from_utf8(line).unwrap_or("?"));
            libdelta::print("\n");
        }
    }

    /// Answers `MSG_KBD_DIAG` for line `req.line`.
    fn diag_reply(&self, req: &KbdDiagPacket) -> KbdDiagPacket {
        let mut rep = KbdDiagPacket::empty();
        rep.line = req.line;
        rep.count = self.diag.count as u8;
        rep.flags = (if self.has_keyboard() {
            KBD_DIAG_KEYBOARD
        } else {
            0
        }) | (if self.has_mouse() {
            KBD_DIAG_POINTER
        } else {
            0
        }) | (if self.probe_runs > 0 {
            KBD_DIAG_PROBED
        } else {
            0
        });
        if usize::from(req.line) < self.diag.count {
            let t = self.diag.get(usize::from(req.line));
            let n = t.len().min(rep.text.len());
            rep.text[..n].copy_from_slice(&t[..n]);
            rep.len = n as u8;
        }
        rep
    }

    fn log_fail(&mut self, what: &str) {
        let h = self.last_hcint.get();
        let mut l = Line::new(what);
        l.s(" FAIL ");
        if h == 0 {
            l.s("timeout");
        } else {
            l.s("0x").hex(h, 3).s(" ").s(hcint_name(h));
        }
        match self.last_stage.get() {
            0x10 => {
                l.s(" @setup");
            }
            0x30 => {
                l.s(" @status");
            }
            st if st >= 0x20 => {
                l.s(" @data").dec(u32::from(st - 0x20));
            }
            _ => {}
        }
        l.s(match self.last_split.get() {
            1 => "/ss",
            2 => "/cs",
            _ => "",
        });
        self.diag.push(&l);
    }

    /// Reads the full 18-byte device descriptor at `addr` (after `SET_ADDRESS`).
    fn read_dev_desc(&self, addr: u8, mps: u16, ls: bool, hub: u8, port: u8) -> Option<[u8; 18]> {
        let mut d = [0u8; 18];
        let n = self
            .control_transfer(
                addr,
                mps,
                ls,
                hub,
                port,
                [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 18, 0x00],
                Some(&mut d),
            )
            .ok()?;
        (n >= 12).then_some(d)
    }

    fn all_bound(&self) -> bool {
        self.has_keyboard() && self.has_mouse()
    }

    /// Hot-plug without a DWC2 core reset (like the Linux hub driver, but polled): reads the
    /// status of every downstream port of each known hub, enumerates newly connected devices
    /// (e.g. a keyboard whose controller signals connect later than the boot-time scan) and
    /// drops the bindings of unplugged ones. Returns `true` if anything changed.
    fn hotplug_tick(&mut self) -> bool {
        let mut changed = false;
        for hi in 0..MAX_HUBS {
            let Some(hub) = self.hubs[hi] else {
                continue;
            };
            for port in 1..=hub.nports.min(7) {
                let mut st = [0u8; 4];
                if self
                    .control_transfer(
                        hub.addr,
                        hub.mps,
                        false,
                        0,
                        0,
                        [0xA3, 0x00, 0x00, 0x00, port, 0x00, 4, 0x00],
                        Some(&mut st),
                    )
                    .is_err()
                {
                    continue;
                }
                let Some(cur) = self.hubs[hi] else {
                    break;
                };
                let pi = usize::from(port);
                let connected = st[0] & 0x01 != 0;
                let occupied = cur.occupied & (1 << pi) != 0;
                if connected && !occupied && cur.tries[pi] < PORT_MAX_TRIES {
                    let mut l = Line::new("hot-plug: hub@");
                    l.dec(u32::from(hub.addr)).s(" p").dec(u32::from(port));
                    self.diag.push(&l);
                    self.enumerate_hub_port(hi, port);
                    changed = true;
                } else if !connected && (occupied || cur.tries[pi] != 0) {
                    if occupied {
                        let mut l = Line::new("unplug: hub@");
                        l.dec(u32::from(hub.addr)).s(" p").dec(u32::from(port));
                        self.diag.push(&l);
                        self.detach(hub.addr, port);
                        changed = true;
                    }
                    if let Some(h) = self.hubs[hi].as_mut() {
                        h.occupied &= !(1 << pi);
                        h.tries[pi] = 0;
                    }
                }
            }
        }
        if changed {
            self.log_summary();
        }
        changed
    }

    /// Drops endpoints (and child hubs with their endpoints) behind `(hub_addr, port)`.
    fn detach(&mut self, hub_addr: u8, port: u8) {
        let parent = (hub_addr, port);
        for hi in 0..MAX_HUBS {
            if let Some(h) = self.hubs[hi]
                && h.parent == parent
            {
                for p in 1..=h.nports.min(7) {
                    self.detach(h.addr, p);
                }
                self.hubs[hi] = None;
            }
        }
        for ep in self.eps.iter_mut() {
            if ep.is_some_and(|e| e.parent == parent) {
                *ep = None;
            }
        }
    }

    fn has_hubs(&self) -> bool {
        self.hubs.iter().any(Option::is_some)
    }

    fn try_probe_with_current_dma(&mut self) -> Probe {
        self.reset_core();
        let Some(root_spd) = self.reset_root_port() else {
            let mut l = Line::new("root: nothing connected HPRT=0x");
            l.hex(self.read(HPRT), 8);
            self.diag.push(&l);
            return Probe::NoDevice;
        };
        let root_ls = root_spd == 2;
        let root_hs = root_spd == 0;
        let mut l = Line::new("root: port enabled speed=");
        l.s(speed_name(root_spd));
        self.diag.push(&l);

        // Read only the first 8 bytes of the Device Descriptor at address 0: a High-Speed device
        // (mps0 = 64, e.g. the LAN9514 hub) answers 18 bytes in ONE packet, which overflows an
        // 8-byte request (babble) and aborted the whole enumeration on a real RPi 3B.
        let mut dev_desc = [0u8; 8];
        if self
            .control_transfer(
                0,
                8,
                root_ls,
                0,
                0,
                [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 8, 0x00],
                Some(&mut dev_desc),
            )
            .is_err()
        {
            self.log_fail("root: GET_DESCRIPTOR(8)");
            return Probe::DmaFailed;
        }
        if dev_desc[1] != 0x01 {
            // bDescriptorType must be DEVICE: anything else means the DMA alias is wrong.
            let mut l = Line::new("root: bad descriptor (DMA?) type=0x");
            l.hex(u32::from(dev_desc[1]), 2);
            self.diag.push(&l);
            return Probe::DmaFailed;
        }
        let mps0 = u16::from(dev_desc[7]).max(8);

        // SET_ADDRESS = 1
        if self
            .control_transfer(
                0,
                mps0,
                root_ls,
                0,
                0,
                [0x00, 0x05, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
                None,
            )
            .is_err()
        {
            self.log_fail("root: SET_ADDRESS(1)");
            return Probe::DmaFailed;
        }
        self.delay_ms(10);
        let mut l = Line::new("root: class=");
        l.hex(u32::from(dev_desc[4]), 2)
            .s(" mps0=")
            .dec(u32::from(mps0));
        if let Some(full) = self.read_dev_desc(1, mps0, root_ls, 0, 0) {
            l.s(" id=")
                .hex(u32::from(u16::from_le_bytes([full[8], full[9]])), 4)
                .s(":")
                .hex(u32::from(u16::from_le_bytes([full[10], full[11]])), 4);
        }
        self.diag.push(&l);

        if dev_desc[4] == 0x09 {
            // USB Hub (e.g. Raspberry Pi 3B LAN9514 or multi-device QEMU hub):
            // probe all downstream ports with distinct addresses `2..=15`.
            self.probe_hub_ports(1, mps0, root_hs, 1);
        } else {
            self.configure_hid_device(1, mps0, root_ls, 0, 0);
        }
        Probe::Enumerated
    }

    fn probe_hub_ports(&mut self, hub_addr: u8, hub_mps: u16, hub_is_hs: bool, depth: u8) -> bool {
        let parent = self.cur_parent;
        // SET_CONFIGURATION(1) on Hub
        if self
            .control_transfer(
                hub_addr,
                hub_mps,
                false,
                0,
                0,
                [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
                None,
            )
            .is_err()
        {
            self.log_fail("hub: SET_CONFIGURATION");
            return false;
        }

        let mut hub_desc = [0u8; 8];
        let nbr_ports = if self
            .control_transfer(
                hub_addr,
                hub_mps,
                false,
                0,
                0,
                [0xA0, 0x06, 0x00, 0x29, 0x00, 0x00, 8, 0x00],
                Some(&mut hub_desc),
            )
            .is_ok()
            && hub_desc[2] >= 1
        {
            hub_desc[2].min(7)
        } else {
            6
        };
        let mut l = Line::new("hub@");
        l.dec(u32::from(hub_addr))
            .s(": ")
            .dec(u32::from(nbr_ports))
            .s(" ports ")
            .s(if hub_is_hs { "HS" } else { "FS" });
        self.diag.push(&l);

        for port in 1..=nbr_ports {
            // SET_FEATURE(PORT_POWER = 8)
            let _ = self.control_transfer(
                hub_addr,
                hub_mps,
                false,
                0,
                0,
                [0x23, 0x03, 8, 0x00, port, 0x00, 0x00, 0x00],
                None,
            );
        }
        self.delay_ms(120);

        let Some(hi) = self.hubs.iter().position(Option::is_none) else {
            self.diag.push(&Line::new("hub: table full"));
            return false;
        };
        self.hubs[hi] = Some(HubInfo {
            addr: hub_addr,
            mps: hub_mps,
            is_hs: hub_is_hs,
            depth,
            nports: nbr_ports,
            parent,
            occupied: 0,
            tries: [0; 8],
        });

        let mut bound_any = false;
        let mut empty = Line::new(" empty:");
        let mut any_empty = false;
        for port in 1..=nbr_ports {
            // Scan every port: a mouse receiver may expose its own (macro) keyboard interface,
            // so "keyboard + mouse bound" must not hide a real keyboard on a later port.
            match self.enumerate_hub_port(hi, port) {
                PortOutcome::Empty => {
                    empty.s(" p").dec(u32::from(port));
                    any_empty = true;
                }
                PortOutcome::Bound => bound_any = true,
                PortOutcome::Other => {}
            }
        }
        if any_empty {
            empty.s(" (hot-plug polled)");
            self.diag.push(&empty);
        }
        bound_any
    }

    /// Resets and enumerates the device on `port` of hub `self.hubs[hi]` (if connected).
    fn enumerate_hub_port(&mut self, hi: usize, port: u8) -> PortOutcome {
        let Some(hub) = self.hubs[hi] else {
            return PortOutcome::Other;
        };
        let (hub_addr, hub_mps, hub_is_hs, depth) = (hub.addr, hub.mps, hub.is_hs, hub.depth);
        let pi = usize::from(port).min(7);
        let mut pstat = [0u8; 4];
        if self
            .control_transfer(
                hub_addr,
                hub_mps,
                false,
                0,
                0,
                [0xA3, 0x00, 0x00, 0x00, port, 0x00, 4, 0x00],
                Some(&mut pstat),
            )
            .is_err()
        {
            let mut l = Line::new(" p");
            l.dec(u32::from(port)).s(": GET_STATUS");
            self.log_fail(core::str::from_utf8(&l.buf[..l.len]).unwrap_or(" p?"));
            return PortOutcome::Other;
        }
        if (pstat[0] & 0x01) == 0 {
            return PortOutcome::Empty;
        }
        // Counts as an attempt until the device gets an address (then the port is occupied).
        if let Some(h) = self.hubs[hi].as_mut() {
            h.tries[pi] = h.tries[pi].saturating_add(1);
        }
        // Clear C_PORT_CONNECTION (16) and assert SET_FEATURE(PORT_RESET = 4)
        let _ = self.control_transfer(
            hub_addr,
            hub_mps,
            false,
            0,
            0,
            [0x23, 0x01, 16, 0x00, port, 0x00, 0x00, 0x00],
            None,
        );
        let _ = self.control_transfer(
            hub_addr,
            hub_mps,
            false,
            0,
            0,
            [0x23, 0x03, 4, 0x00, port, 0x00, 0x00, 0x00],
            None,
        );
        self.delay_ms(60);
        // CLEAR_FEATURE(C_PORT_RESET = 20) per USB 2.0 hub spec
        let _ = self.control_transfer(
            hub_addr,
            hub_mps,
            false,
            0,
            0,
            [0x23, 0x01, 20, 0x00, port, 0x00, 0x00, 0x00],
            None,
        );
        self.delay_ms(15);

        if self
            .control_transfer(
                hub_addr,
                hub_mps,
                false,
                0,
                0,
                [0xA3, 0x00, 0x00, 0x00, port, 0x00, 4, 0x00],
                Some(&mut pstat),
            )
            .is_err()
            || (pstat[0] & 0x03) != 0x03
        {
            let mut l = Line::new(" p");
            l.dec(u32::from(port))
                .s(": not enabled after reset st=0x")
                .hex(u32::from(u16::from_le_bytes([pstat[0], pstat[1]])), 4);
            self.diag.push(&l);
            return PortOutcome::Other; // Port not connected & enabled
        }

        let is_ls = (pstat[1] & 0x02) != 0;
        let is_hs = (pstat[1] & 0x04) != 0;
        // Only FS/LS children behind a High-Speed hub use DWC2 Split Transactions (`HCSPLT`).
        let split_hub = if hub_is_hs && !is_hs { hub_addr } else { 0 };

        let mut tag = Line::new(" p");
        tag.dec(u32::from(port))
            .s(" ")
            .s(if is_hs {
                "HS"
            } else if is_ls {
                "LS"
            } else {
                "FS"
            })
            .s(if split_hub != 0 { "/split" } else { "" });

        let mut ddesc = [0u8; 8];
        if self
            .control_transfer(
                0,
                8,
                is_ls,
                split_hub,
                port,
                [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 8, 0x00],
                Some(&mut ddesc),
            )
            .is_ok()
        {
            let child_addr = self.next_addr;
            if child_addr > 127 {
                return PortOutcome::Other;
            }
            self.next_addr = self.next_addr.saturating_add(1);
            let child_mps = u16::from(ddesc[7]).max(8);
            if self
                .control_transfer(
                    0,
                    child_mps,
                    is_ls,
                    split_hub,
                    port,
                    [0x00, 0x05, child_addr, 0x00, 0x00, 0x00, 0x00, 0x00],
                    None,
                )
                .is_ok()
            {
                self.delay_ms(5);
                if let Some(h) = self.hubs[hi].as_mut() {
                    h.occupied |= 1 << pi;
                }
                self.cur_parent = (hub_addr, port);
                let mut l = Line::new("");
                l.s(core::str::from_utf8(&tag.buf[..tag.len]).unwrap_or(""));
                l.s(" cls=").hex(u32::from(ddesc[4]), 2);
                if let Some(full) =
                    self.read_dev_desc(child_addr, child_mps, is_ls, split_hub, port)
                {
                    l.s(" id=")
                        .hex(u32::from(u16::from_le_bytes([full[8], full[9]])), 4)
                        .s(":")
                        .hex(u32::from(u16::from_le_bytes([full[10], full[11]])), 4);
                } else {
                    let h = self.last_hcint.get();
                    l.s(" desc18 ");
                    if h == 0 {
                        l.s("timeout");
                    } else {
                        l.s(hcint_name(h));
                    }
                }
                l.s(" mps0=").dec(u32::from(child_mps));
                self.diag.push(&l);
                let bound = if ddesc[4] == 0x09 {
                    depth < 2
                        && split_hub == 0
                        && self.probe_hub_ports(child_addr, child_mps, is_hs, depth + 1)
                } else {
                    self.configure_hid_device(child_addr, child_mps, is_ls, split_hub, port)
                };
                self.cur_parent = (0, 0);
                return if bound {
                    PortOutcome::Bound
                } else {
                    PortOutcome::Other
                };
            } else {
                tag.s(": SET_ADDRESS");
                let t = tag.buf;
                let n = tag.len;
                self.log_fail(core::str::from_utf8(&t[..n]).unwrap_or(""));
            }
        } else {
            tag.s(": GET_DESCRIPTOR(8)");
            let t = tag.buf;
            let n = tag.len;
            self.log_fail(core::str::from_utf8(&t[..n]).unwrap_or(""));
        }
        PortOutcome::Other
    }

    /// Parses the configuration descriptor of one USB device and binds its HID keyboard and/or
    /// pointing-device interfaces (a single device may expose both, e.g. wireless combo receivers).
    fn configure_hid_device(
        &mut self,
        dev_addr: u8,
        ep0_mps: u16,
        low_speed: bool,
        hub_addr: u8,
        hub_port: u8,
    ) -> bool {
        // Like Linux/Windows: read the 9-byte configuration header first, then exactly
        // `wTotalLength`. Asking for 256 bytes made some receivers (e.g. 3151:3020) end the data
        // stage on a full packet without a ZLP, so every further IN was NAKed forever.
        let mut hdr = [0u8; 9];
        match self.control_transfer(
            dev_addr,
            ep0_mps,
            low_speed,
            hub_addr,
            hub_port,
            [0x80, 0x06, 0x00, 0x02, 0x00, 0x00, 9, 0x00],
            Some(&mut hdr),
        ) {
            Ok(n) if n >= 4 && hdr[1] == 0x02 => {}
            _ => {
                self.log_fail("   GET_CONFIG(9)");
                return false;
            }
        }
        let total = usize::from(u16::from_le_bytes([hdr[2], hdr[3]])).clamp(9, 256);
        let mut cfg = [0u8; 256];
        let Ok(cfg_len) = self.control_transfer(
            dev_addr,
            ep0_mps,
            low_speed,
            hub_addr,
            hub_port,
            [
                0x80,
                0x06,
                0x00,
                0x02,
                0x00,
                0x00,
                (total & 0xFF) as u8,
                (total >> 8) as u8,
            ],
            Some(&mut cfg[..total]),
        ) else {
            let mut l = Line::new("   GET_CONFIG(");
            l.dec(total as u32).s(")");
            let t = l.buf;
            let n = l.len;
            self.log_fail(core::str::from_utf8(&t[..n]).unwrap_or(""));
            return false;
        };

        let mut config_val = 1u8;
        let mut ifaces = [HidIface::EMPTY; MAX_HID_IFACES];
        let mut n_ifaces = 0usize;
        let mut cur: Option<usize> = None;

        let mut i = 0usize;
        while i + 2 <= cfg_len {
            let dlen = cfg[i] as usize;
            let dtype = cfg[i + 1];
            if dlen < 2 || i + dlen > cfg_len {
                break;
            }
            match dtype {
                2 if dlen >= 6 => config_val = cfg[i + 5],
                4 if dlen >= 9 => {
                    cur = None;
                    // Only the first alternate setting (`bAlternateSetting == 0`) of HID interfaces.
                    if cfg[i + 5] == 3 && cfg[i + 3] == 0 && n_ifaces < MAX_HID_IFACES {
                        ifaces[n_ifaces] = HidIface {
                            num: cfg[i + 2],
                            subclass: cfg[i + 6],
                            protocol: cfg[i + 7],
                            ep: 0,
                            mps: 8,
                            report_len: 0,
                        };
                        cur = Some(n_ifaces);
                        n_ifaces += 1;
                    }
                }
                0x21 if dlen >= 9 => {
                    if let Some(idx) = cur
                        && cfg[i + 6] == 0x22
                    {
                        ifaces[idx].report_len = u16::from_le_bytes([cfg[i + 7], cfg[i + 8]]);
                    }
                }
                5 if dlen >= 7 => {
                    if let Some(idx) = cur
                        && ifaces[idx].ep == 0
                    {
                        let ep_addr = cfg[i + 2];
                        let attrs = cfg[i + 3];
                        if (ep_addr & 0x80) != 0 && (attrs & 0x03) == 3 {
                            ifaces[idx].ep = ep_addr & 0x0F;
                            ifaces[idx].mps =
                                u16::from_le_bytes([cfg[i + 4], cfg[i + 5]]).clamp(8, 64);
                        }
                    }
                }
                _ => {}
            }
            i += dlen;
        }

        let ifaces = &ifaces[..n_ifaces];
        if ifaces.iter().all(|f| f.ep == 0) {
            if n_ifaces > 0 {
                self.diag
                    .push(&Line::new("   HID iface without IN interrupt ep"));
            }
            return false;
        }
        for f in ifaces {
            let mut l = Line::new("   if");
            l.dec(u32::from(f.num))
                .s(" HID sub=")
                .dec(u32::from(f.subclass))
                .s(" proto=")
                .dec(u32::from(f.protocol))
                .s(" ep=")
                .dec(u32::from(f.ep))
                .s(" mps=")
                .dec(u32::from(f.mps))
                .s(" rep=")
                .dec(u32::from(f.report_len));
            self.diag.push(&l);
        }

        // SET_CONFIGURATION (required before HID class requests and GET_DESCRIPTOR(Report) on some devices)
        let _ = self.control_transfer(
            dev_addr,
            ep0_mps,
            low_speed,
            hub_addr,
            hub_port,
            [0x00, 0x09, config_val, 0x00, 0x00, 0x00, 0x00, 0x00],
            None,
        );

        // Like Linux `usbhid`: every HID interface whose Report Descriptor describes keys or
        // pointer axes stays in Report Protocol and is decoded from that descriptor (combo
        // receivers send `[ReportID, ...]` reports that Boot decoding garbles). Boot Protocol
        // is only a fallback when the descriptor is unavailable or unparseable.
        let mut bound = false;
        for f in ifaces.iter().copied().filter(|f| f.ep != 0) {
            let Some(slot) = self.eps.iter().position(Option::is_none) else {
                self.diag.push(&Line::new("   (HID endpoint table full)"));
                break;
            };
            let (kbd_l, mouse_l) = if f.report_len > 0 {
                self.fetch_layouts(dev_addr, ep0_mps, low_speed, hub_addr, hub_port, &f)
            } else {
                (None, None)
            };
            let decode = if kbd_l.is_some() || mouse_l.is_some() {
                HidDecode::Report {
                    kbd: kbd_l,
                    mouse: mouse_l,
                }
            } else if f.protocol == 2 {
                HidDecode::BootMouse
            } else if f.protocol == 1 {
                HidDecode::BootKeyboard
            } else {
                let mut l = Line::new("   -> if");
                l.dec(u32::from(f.num)).s(" ignored (no keys/axes)");
                self.diag.push(&l);
                continue;
            };
            let boot = matches!(decode, HidDecode::BootKeyboard | HidDecode::BootMouse);
            self.hid_set_protocol_and_idle(
                dev_addr,
                ep0_mps,
                low_speed,
                hub_addr,
                hub_port,
                f.num,
                f.subclass == 1,
                boot,
            );
            let ep = HidEndpoint {
                usb: UsbTarget {
                    addr: dev_addr,
                    intr_ep: f.ep,
                    max_pkt: f.mps,
                    low_speed,
                    hub_addr,
                    hub_port,
                    data_pid: PID_DATA0,
                },
                iface: f.num,
                decode,
                prev: [0; 8],
                log_reports: 2,
                parent: self.cur_parent,
            };
            self.eps[slot] = Some(ep);
            bound = true;

            let mut l = Line::new("   -> if");
            l.dec(u32::from(f.num));
            match decode {
                HidDecode::BootKeyboard => {
                    l.s(" keyboard (boot)");
                    libdelta::print("[el0/drv-kbd] HID keyboard interface bound (boot)\n");
                }
                HidDecode::BootMouse => {
                    l.s(" mouse (boot)");
                    libdelta::print("[el0/drv-kbd] HID Boot Mouse bound (relative)\n");
                }
                HidDecode::Report { kbd, mouse } => {
                    if let Some(k) = kbd {
                        l.s(" kbd id=").dec(u32::from(k.report_id));
                        libdelta::print("[el0/drv-kbd] HID keyboard interface bound\n");
                    }
                    if let Some(m) = mouse {
                        l.s(if m.is_absolute() { " abs" } else { " mouse" })
                            .s(" id=")
                            .dec(u32::from(m.report_id))
                            .s(" x")
                            .dec(u32::from(m.x.bits))
                            .s("@")
                            .dec(u32::from(m.x.bit_off));
                        libdelta::print(if m.is_absolute() {
                            "[el0/drv-kbd] HID pointer bound (report protocol, absolute)\n"
                        } else {
                            "[el0/drv-kbd] HID pointer bound (report protocol, relative)\n"
                        });
                    }
                }
            }
            self.diag.push(&l);
        }
        bound
    }

    /// `SET_PROTOCOL` (Boot Interface Subclass only) and `SET_IDLE(0)` for HID interface `iface`.
    #[allow(clippy::too_many_arguments)]
    fn hid_set_protocol_and_idle(
        &self,
        dev_addr: u8,
        ep0_mps: u16,
        low_speed: bool,
        hub_addr: u8,
        hub_port: u8,
        iface: u8,
        boot_subclass: bool,
        boot: bool,
    ) {
        if boot_subclass {
            // HID SET_PROTOCOL(0 = Boot, 1 = Report). Stalls are harmless and ignored.
            let _ = self.control_transfer(
                dev_addr,
                ep0_mps,
                low_speed,
                hub_addr,
                hub_port,
                [0x21, 0x0B, u8::from(!boot), 0x00, iface, 0x00, 0x00, 0x00],
                None,
            );
        }
        // HID SET_IDLE(0): report only on change (NAK otherwise).
        let _ = self.control_transfer(
            dev_addr,
            ep0_mps,
            low_speed,
            hub_addr,
            hub_port,
            [0x21, 0x0A, 0x00, 0x00, iface, 0x00, 0x00, 0x00],
            None,
        );
    }

    /// Reads the interface HID Report Descriptor and returns its keyboard / pointer layouts.
    fn fetch_layouts(
        &self,
        dev_addr: u8,
        ep0_mps: u16,
        low_speed: bool,
        hub_addr: u8,
        hub_port: u8,
        f: &HidIface,
    ) -> (Option<KeyboardLayout>, Option<MouseLayout>) {
        let mut desc = [0u8; 256];
        let want = usize::from(f.report_len).min(desc.len());
        let res = self.control_transfer(
            dev_addr,
            ep0_mps,
            low_speed,
            hub_addr,
            hub_port,
            [
                0x81,
                0x06,
                0x00,
                0x22,
                f.num,
                0x00,
                (want & 0xFF) as u8,
                (want >> 8) as u8,
            ],
            Some(&mut desc[..want]),
        );
        match res {
            Ok(len) => (
                KeyboardLayout::parse(&desc[..len]),
                MouseLayout::parse(&desc[..len]),
            ),
            Err(_) => (None, None),
        }
    }

    /// Issues one interrupt-IN poll on `target`, toggling DATA0/DATA1 on success or toggle error.
    fn poll_intr(&self, target: &mut UsbTarget, buf: &mut [u8]) -> Result<usize, u32> {
        let res = self.xfer_in(
            target.addr,
            target.intr_ep,
            EPTYPE_INTR,
            target.max_pkt,
            target.low_speed,
            target.hub_addr,
            target.hub_port,
            target.data_pid,
            buf,
        );
        let toggle = match res {
            Ok(n) => n > 0,
            Err(hcint) => (hcint & HCINT_DATATGLERR) != 0,
        };
        if toggle {
            target.data_pid = if target.data_pid == PID_DATA0 {
                PID_DATA1
            } else {
                PID_DATA0
            };
        }
        res
    }

    /// Polls every bound endpoint offering keys (`want_kbd`) or pointer input once; decoded
    /// reports feed the key queue and the pointer accumulator, whichever they contain.
    fn poll_endpoints(&mut self, want_kbd: bool) -> bool {
        let mut got_key_report = false;
        for i in 0..MAX_HID_EPS {
            let Some(mut ep) = self.eps[i] else {
                continue;
            };
            if (want_kbd && !ep.has_kbd()) || (!want_kbd && !ep.has_mouse()) {
                continue;
            }
            let mut report = [0u8; 64];
            let len = usize::from(ep.usb.max_pkt).clamp(8, 64);
            if let Ok(n) = self.poll_intr(&mut ep.usb, &mut report[..len])
                && n > 0
            {
                got_key_report |= self.handle_report(&mut ep, &report[..n]);
            }
            self.eps[i] = Some(ep);
        }
        got_key_report
    }

    /// Decodes one raw report of `ep`; returns `true` if it was a keyboard report.
    fn handle_report(&mut self, ep: &mut HidEndpoint, rep: &[u8]) -> bool {
        if ep.log_reports > 0 && rep.iter().any(|&b| b != 0) {
            ep.log_reports -= 1;
            let mut l = Line::new("   if");
            l.dec(u32::from(ep.iface)).s(" rep:");
            for &b in rep.iter().take(12) {
                l.s(" ").hex(u32::from(b), 2);
            }
            self.diag.push(&l);
        }
        match ep.decode {
            HidDecode::BootKeyboard => {
                if rep.len() < 3 {
                    return false;
                }
                let mut rep8 = [0u8; 8];
                let m = rep.len().min(8);
                rep8[..m].copy_from_slice(&rep[..m]);
                self.key_report(ep, rep8);
                true
            }
            HidDecode::BootMouse => {
                if let Some(p) = decode_boot_mouse(rep) {
                    self.add_pointer(p);
                }
                false
            }
            HidDecode::Report { kbd, mouse } => {
                if let Some(p) = mouse.and_then(|m| m.decode(rep)) {
                    self.add_pointer(p);
                }
                match kbd.and_then(|k| k.decode(rep)) {
                    Some(rep8) => {
                        self.key_report(ep, rep8);
                        true
                    }
                    None => false,
                }
            }
        }
    }

    fn add_pointer(&mut self, p: PointerPacket) {
        let acc = &mut self.ptr_acc;
        if p.flags & POINTER_FLAG_ABSOLUTE != 0 {
            acc.x = p.x;
            acc.y = p.y;
        } else {
            acc.x = acc.x.saturating_add(p.x);
            acc.y = acc.y.saturating_add(p.y);
        }
        acc.wheel = acc.wheel.saturating_add(p.wheel);
        acc.buttons = p.buttons;
        acc.flags |= p.flags | POINTER_FLAG_PRESENT | POINTER_FLAG_REPORT;
    }

    /// Polls the pointing device(s) and returns the accumulated normalized report (if any).
    fn poll_mouse(&mut self) -> PointerPacket {
        if !self.has_mouse() {
            return PointerPacket::default();
        }
        self.poll_endpoints(false);
        let pkt = self.ptr_acc;
        self.ptr_acc = PointerPacket::default();
        if pkt.flags & POINTER_FLAG_REPORT != 0 {
            pkt
        } else {
            PointerPacket {
                flags: POINTER_FLAG_PRESENT,
                ..PointerPacket::default()
            }
        }
    }

    fn poll_keyboard(&mut self) {
        if !self.has_keyboard() {
            return;
        }
        if self.poll_endpoints(true) || self.repeat_key == 0 {
            return;
        }
        // No new report: repeat a held navigation key (420 ms delay, 95 ms rate).
        let t = Self::now_ms();
        if t.saturating_sub(self.repeat_start_ms) >= 420
            && t.saturating_sub(self.last_repeat_ms) >= 95
        {
            self.last_repeat_ms = t;
            emit_hid_usage(self.repeat_key, self.repeat_mods, &mut self.queue);
        }
    }

    /// Emits newly pressed keys of a boot-format report and tracks the held navigation key.
    fn key_report(&mut self, ep: &mut HidEndpoint, rep: [u8; 8]) {
        let mods = rep[0];
        // SUPER alone (press + release, no other key in between) => `KeyCode::Super`, like the
        // Windows key opening Start. Modifier bits 3 / 7 = Left / Right GUI.
        const GUI: u8 = 0x88;
        let any_key = rep[2..8].iter().any(|&k| k != 0);
        let gui = mods & GUI != 0;
        let prev_gui = ep.prev[0] & GUI != 0;
        if gui && !prev_gui {
            self.super_armed = !any_key && mods & !GUI == 0;
        } else if gui && (any_key || mods & !GUI != 0) {
            self.super_armed = false;
        } else if !gui && prev_gui {
            if self.super_armed {
                self.queue.push(KeyCode::Super, 0);
            }
            self.super_armed = false;
        }
        let mut active_nav = 0u8;
        for &code in &rep[2..8] {
            if code == 0 {
                continue;
            }
            if matches!(code, 0x4F..=0x52 | 0x2A) {
                active_nav = code;
            }
            if !ep.prev[2..8].contains(&code) {
                emit_hid_usage(code, mods, &mut self.queue);
            }
        }
        ep.prev = rep;
        self.repeat_mods = mods;
        if active_nav != self.repeat_key {
            self.repeat_key = active_nav;
            let t = Self::now_ms();
            self.repeat_start_ms = t;
            self.last_repeat_ms = t;
        }
    }
}

fn emit_hid_usage(usage: u8, mods: u8, queue: &mut KeyQueue) {
    let shift = (mods & 0x22) != 0;
    let ctrl = (mods & 0x11) != 0;
    let alt = (mods & 0x44) != 0;

    if alt && usage == 0x2B {
        queue.push(KeyCode::AltTab, 0);
        return;
    }

    if ctrl {
        match usage {
            0x16 => queue.push(KeyCode::CtrlS, 0), // S
            0x14 => queue.push(KeyCode::CtrlQ, 0), // Q
            0x06 => queue.push(KeyCode::CtrlC, 0), // C
            0x11 => queue.push(KeyCode::CtrlN, 0), // N
            0x09 => queue.push(KeyCode::CtrlF, 0), // F
            0x19 => queue.push(KeyCode::CtrlV, 0), // V
            0x1B => queue.push(KeyCode::CtrlX, 0), // X
            0x04 => queue.push(KeyCode::CtrlA, 0), // A
            _ => {}
        }
        return;
    }

    match usage {
        0x28 | 0x58 => queue.push(KeyCode::Enter, 0),
        0x29 => queue.push(KeyCode::Esc, 0),
        0x2A => queue.push(KeyCode::Backspace, 0),
        0x2B => queue.push(KeyCode::Tab, 0),
        0x3A => queue.push(KeyCode::F1, 0),
        0x3B => queue.push(KeyCode::F2, 0),
        0x4F => queue.push(KeyCode::Right, 0),
        0x50 => queue.push(KeyCode::Left, 0),
        0x51 => queue.push(KeyCode::Down, 0),
        0x52 => queue.push(KeyCode::Up, 0),
        _ => {
            if let Some(ch) = hid_to_ascii(usage, shift) {
                queue.push(KeyCode::Char, ch);
            }
        }
    }
}

fn hid_to_ascii(usage: u8, shift: bool) -> Option<u8> {
    match usage {
        0x04..=0x1D => {
            let base = if shift { b'A' } else { b'a' };
            Some(base + (usage - 0x04))
        }
        0x1E..=0x26 => {
            const UNSHIFTED: [u8; 9] = *b"123456789";
            const SHIFTED: [u8; 9] = *b"!@#$%^&*(";
            let i = usize::from(usage - 0x1E);
            Some(if shift { SHIFTED[i] } else { UNSHIFTED[i] })
        }
        0x27 => Some(if shift { b')' } else { b'0' }),
        0x2C => Some(b' '),
        0x2D => Some(if shift { b'_' } else { b'-' }),
        0x2E => Some(if shift { b'+' } else { b'=' }),
        0x2F => Some(if shift { b'{' } else { b'[' }),
        0x30 => Some(if shift { b'}' } else { b']' }),
        0x31 => Some(if shift { b'|' } else { b'\\' }),
        0x33 => Some(if shift { b':' } else { b';' }),
        0x34 => Some(if shift { b'"' } else { b'\'' }),
        0x35 => Some(if shift { b'~' } else { b'`' }),
        0x36 => Some(if shift { b'<' } else { b',' }),
        0x37 => Some(if shift { b'>' } else { b'.' }),
        0x38 => Some(if shift { b'?' } else { b'/' }),
        0x54 => Some(b'/'),
        0x55 => Some(b'*'),
        0x56 => Some(b'-'),
        0x57 => Some(b'+'),
        0x59..=0x61 => Some(b'1' + (usage - 0x59)),
        0x62 => Some(b'0'),
        0x63 => Some(b'.'),
        _ => None,
    }
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    // Wait for `drv-fb` to initialize VideoCore power domains (including USB HCD power bit).
    let _fb_cap = libdelta::wait_for_service(SVC_FB);
    let Ok(mmio) = libdelta::usb_mmio_info() else {
        return 1;
    };
    let Ok(dma) = libdelta::alloc_dma_page() else {
        return 1;
    };

    let Ok(port) = libdelta::port_create(24) else {
        return 2;
    };
    if libdelta::service_register(SVC_KBD, port).is_err() {
        return 3;
    }

    let mut host = Dwc2Host::new(mmio.virt_base, dma.phys_addr, dma.user_va);

    if host.probe_and_bind_hid() {
        libdelta::print("[el0/drv-kbd] USB HID input online (EL0, svc.kbd)\n");
    } else {
        libdelta::print(
            "[el0/drv-kbd] DWC2 USB Host ready (awaiting USB keyboard/mouse, svc.kbd)\n",
        );
    }

    let mut msg = IpcMessage::new(0);
    let mut reprobe = Reprobe::new(Dwc2Host::now_ms());
    loop {
        if libdelta::port_recv(port, &mut msg).is_ok() {
            match msg.tag {
                MSG_KBD_READ => {
                    reprobe.maybe_reprobe(&mut host);
                    host.poll_keyboard();
                    let pkt = host.queue.pop().unwrap_or(KbdPacket {
                        kind: 0,
                        ch: 0,
                        _pad: [0; 2],
                    });
                    if msg.reply_port != 0 {
                        let reply = pack_msg(MSG_KBD_ACK, &pkt);
                        let _ = libdelta::port_reply(msg.reply_port as usize, &reply);
                    }
                }
                MSG_KBD_DIAG => {
                    let req = unpack_msg::<KbdDiagPacket>(&msg).unwrap_or(KbdDiagPacket::empty());
                    if msg.reply_port != 0 {
                        let reply = pack_msg(MSG_KBD_ACK, &host.diag_reply(&req));
                        let _ = libdelta::port_reply(msg.reply_port as usize, &reply);
                    }
                }
                MSG_KBD_POINTER => {
                    let pkt = host.poll_mouse();
                    if msg.reply_port != 0 {
                        let reply = pack_msg(MSG_KBD_ACK, &pkt);
                        let _ = libdelta::port_reply(msg.reply_port as usize, &reply);
                    }
                }
                _ => {
                    if msg.reply_port != 0 {
                        let mut err = IpcMessage::new(MSG_KBD_ACK);
                        err.flags = errno::ENOSYS as u32;
                        let _ = libdelta::port_reply(msg.reply_port as usize, &err);
                    }
                }
            }
        } else {
            libdelta::yield_now();
        }
    }
}

/// Hot-plug re-enumeration policy. A full re-probe resets the DWC2 core (briefly dropping any
/// bound device), so: nothing bound => retry every 2 s; only one of keyboard / pointer bound =>
/// retry a few times at 10 s intervals (late-powered devices behind LAN9514), then stop.
struct Reprobe {
    last_ms: u64,
    partial_attempts: u8,
}

impl Reprobe {
    const PARTIAL_MAX_ATTEMPTS: u8 = 3;

    fn new(now: u64) -> Self {
        Self {
            last_ms: now,
            partial_attempts: 0,
        }
    }

    fn maybe_reprobe(&mut self, host: &mut Dwc2Host) {
        if host.has_hubs() {
            // Devices behind a hub (RPi 3B LAN9514): poll port status instead of resetting the
            // core, so a late or re-plugged keyboard binds without dropping the mouse.
            let now = Dwc2Host::now_ms();
            if now.saturating_sub(self.last_ms) >= HOTPLUG_POLL_MS {
                self.last_ms = now;
                if host.hotplug_tick() && (host.has_keyboard() || host.has_mouse()) {
                    libdelta::print("[el0/drv-kbd] USB hot-plug: bindings updated\n");
                }
            }
            return;
        }
        let none_bound = !host.has_keyboard() && !host.has_mouse();
        let partial = !none_bound && !host.all_bound();
        let interval = if none_bound {
            2_000
        } else if partial && self.partial_attempts < Self::PARTIAL_MAX_ATTEMPTS {
            10_000
        } else {
            return;
        };
        let now = Dwc2Host::now_ms();
        if now.saturating_sub(self.last_ms) < interval {
            return;
        }
        self.last_ms = now;
        if partial {
            self.partial_attempts += 1;
        }
        if host.probe_and_bind_hid() {
            libdelta::print("[el0/drv-kbd] USB HID device(s) attached!\n");
        }
    }
}
