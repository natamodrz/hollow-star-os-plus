#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Userspace (`EL0`) UPS / battery fuel-gauge server (`svc.power`).
//!
//! Muxes the 40-pin header I2C pins (GPIO2 = SDA1, GPIO3 = SCL1, ALT0), then probes the bus for
//! common UPS HAT fuel gauges (see [`delta_abi::power::gauge`]). When one answers, its state of
//! charge is re-read every few seconds. When none does, `svc.power` reports `present = 0` and
//! the Topbar hides the battery icon; the bus is re-probed every 30 s in case a HAT wakes up.
//!
//! The board crate supplies both MMIO pages (`Board::i2c_mmio_regions`); nothing here depends on
//! a fixed address.

use core::ptr::{read_volatile, write_volatile};

use libdelta::delta_abi::power::{
    MSG_POWER_ACK, MSG_POWER_STATUS, POWER_FLAG_CHARGING, POWER_FLAG_EXTERNAL, PowerStatusPacket,
    cw2015_millivolts, cw2015_percent, gauge, gauge_name, ina219_bus_millivolts,
    ina219_plausible_battery, liion_percent_from_mv, max1704x_percent,
};
use libdelta::delta_abi::{IpcMessage, SVC_POWER, pack_msg};

// BCM283x BSC (I2C master) registers.
const BSC_C: usize = 0x00;
const BSC_S: usize = 0x04;
const BSC_DLEN: usize = 0x08;
const BSC_A: usize = 0x0C;
const BSC_FIFO: usize = 0x10;
const BSC_DIV: usize = 0x14;

const C_I2CEN: u32 = 1 << 15;
const C_ST: u32 = 1 << 7;
const C_CLEAR: u32 = 1 << 4;
const C_READ: u32 = 1 << 0;

const S_CLKT: u32 = 1 << 9;
const S_ERR: u32 = 1 << 8;
const S_RXD: u32 = 1 << 5;
const S_DONE: u32 = 1 << 1;

/// GPIO function select register for pins 0..9.
const GPFSEL0: usize = 0x00;
/// ~62-100 kHz from a 250-400 MHz core clock: safe for every supported gauge.
const I2C_DIV: u32 = 4000;
/// One transfer must finish within this many milliseconds.
const XFER_TIMEOUT_MS: u64 = 15;

const POLL_PRESENT_MS: u64 = 5_000;
const POLL_ABSENT_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug)]
enum I2cError {
    /// Address or data byte not acknowledged (no device).
    Nack,
    /// Controller never finished (no controller emulation or bus stuck).
    Timeout,
}

struct Bsc {
    base: usize,
}

impl Bsc {
    fn rd(&self, off: usize) -> u32 {
        // SAFETY: `base` is this process's private Device-nGnRnE mapping of the 4 KiB BSC page
        // (granted by the kernel via `GetI2cMmioInfo`); `off` is a register inside it.
        unsafe { read_volatile((self.base + off) as *const u32) }
    }

    fn wr(&self, off: usize, v: u32) {
        // SAFETY: as in `rd`; BSC registers accept 32-bit writes.
        unsafe { write_volatile((self.base + off) as *mut u32, v) }
    }

    fn reset(&self) {
        self.wr(BSC_C, C_I2CEN | C_CLEAR);
        self.wr(BSC_S, S_CLKT | S_ERR | S_DONE);
    }

    fn wait_done(&self, mut on_rx: impl FnMut(u32)) -> Result<(), I2cError> {
        let deadline = libdelta::uptime_ms() + XFER_TIMEOUT_MS;
        loop {
            let s = self.rd(BSC_S);
            if s & S_RXD != 0 {
                on_rx(self.rd(BSC_FIFO));
                continue;
            }
            if s & (S_ERR | S_CLKT) != 0 {
                self.reset();
                return Err(I2cError::Nack);
            }
            if s & S_DONE != 0 {
                // Drain bytes that landed together with DONE.
                while self.rd(BSC_S) & S_RXD != 0 {
                    on_rx(self.rd(BSC_FIFO));
                }
                self.wr(BSC_S, S_DONE);
                return Ok(());
            }
            if libdelta::uptime_ms() > deadline {
                self.reset();
                return Err(I2cError::Timeout);
            }
        }
    }

    fn write(&self, addr: u8, bytes: &[u8]) -> Result<(), I2cError> {
        self.reset();
        self.wr(BSC_A, u32::from(addr));
        self.wr(BSC_DLEN, bytes.len() as u32);
        for &b in bytes {
            self.wr(BSC_FIFO, u32::from(b));
        }
        self.wr(BSC_C, C_I2CEN | C_ST);
        self.wait_done(|_| {})
    }

    fn read(&self, addr: u8, out: &mut [u8]) -> Result<(), I2cError> {
        self.reset();
        self.wr(BSC_A, u32::from(addr));
        self.wr(BSC_DLEN, out.len() as u32);
        self.wr(BSC_C, C_I2CEN | C_ST | C_READ);
        let mut n = 0;
        self.wait_done(|b| {
            if n < out.len() {
                out[n] = b as u8;
                n += 1;
            }
        })?;
        if n == out.len() {
            Ok(())
        } else {
            Err(I2cError::Timeout)
        }
    }

    /// Register read: pointer write, stop, then a read (every supported gauge accepts this).
    fn read_reg(&self, addr: u8, reg: u8, out: &mut [u8]) -> Result<(), I2cError> {
        self.write(addr, &[reg])?;
        self.read(addr, out)
    }

    fn read_be16(&self, addr: u8, reg: u8) -> Result<u16, I2cError> {
        let mut b = [0u8; 2];
        self.read_reg(addr, reg, &mut b)?;
        Ok(u16::from_be_bytes(b))
    }

    fn read_le16(&self, addr: u8, reg: u8) -> Result<u16, I2cError> {
        let mut b = [0u8; 2];
        self.read_reg(addr, reg, &mut b)?;
        Ok(u16::from_le_bytes(b))
    }

    fn read_u8(&self, addr: u8, reg: u8) -> Result<u8, I2cError> {
        let mut b = [0u8; 1];
        self.read_reg(addr, reg, &mut b)?;
        Ok(b[0])
    }
}

/// Puts GPIO2 / GPIO3 into ALT0 (SDA1 / SCL1).
fn mux_i2c_pins(gpio_base: usize) {
    let reg = (gpio_base + GPFSEL0) as *mut u32;
    // SAFETY: `gpio_base` is this process's private mapping of the 4 KiB GPIO page; GPFSEL0 is
    // a 32-bit read/write register. Only the 6 bits of pins 2 and 3 are changed.
    unsafe {
        let mut v = read_volatile(reg);
        v &= !(0b111 << 6 | 0b111 << 9);
        v |= 0b100 << 6 | 0b100 << 9;
        write_volatile(reg, v);
    }
}

/// Reads the current state from a known gauge.
fn read_gauge(bus: &Bsc, kind: u8, addr: u8) -> Option<PowerStatusPacket> {
    let mut st = PowerStatusPacket {
        present: 1,
        gauge: kind,
        i2c_addr: addr,
        ..PowerStatusPacket::default()
    };
    match kind {
        gauge::MAX1704X => {
            st.percent = max1704x_percent(bus.read_be16(addr, 0x04).ok()?);
        }
        gauge::BQ27441 => {
            let soc = bus.read_le16(addr, 0x1C).ok()?;
            if soc > 100 {
                return None;
            }
            st.percent = soc as u8;
            st.millivolts = bus.read_le16(addr, 0x04).unwrap_or(0);
            let avg_ma = bus.read_le16(addr, 0x10).unwrap_or(0) as i16;
            if avg_ma > 0 {
                st.flags |= POWER_FLAG_CHARGING | POWER_FLAG_EXTERNAL;
            }
        }
        gauge::CW2015 => {
            st.percent = cw2015_percent(bus.read_be16(addr, 0x04).ok()?);
            st.millivolts = bus.read_be16(addr, 0x02).map_or(0, cw2015_millivolts);
        }
        gauge::PISUGAR3 => {
            let pct = bus.read_u8(addr, 0x2A).ok()?;
            if pct > 100 {
                return None;
            }
            st.percent = pct;
            if bus.read_u8(addr, 0x02).is_ok_and(|v| v & 0x80 != 0) {
                st.flags |= POWER_FLAG_EXTERNAL;
            }
        }
        gauge::INA219 => {
            let mv = ina219_bus_millivolts(bus.read_be16(addr, 0x02).ok()?);
            if !ina219_plausible_battery(mv) {
                return None;
            }
            st.millivolts = mv;
            st.percent = liion_percent_from_mv(mv);
        }
        _ => return None,
    }
    Some(st)
}

/// Probes the supported gauge addresses; returns the first that answers sensibly.
fn probe(bus: &Bsc) -> Option<(u8, u8)> {
    // MAX1704x: VERSION register answers.
    if bus.read_be16(0x36, 0x08).is_ok() && read_gauge(bus, gauge::MAX1704X, 0x36).is_some() {
        return Some((gauge::MAX1704X, 0x36));
    }
    if read_gauge(bus, gauge::BQ27441, 0x55).is_some() {
        return Some((gauge::BQ27441, 0x55));
    }
    if bus.read_u8(0x62, 0x00).is_ok() {
        // Wake the CW2015 from sleep (MODE register = normal).
        let _ = bus.write(0x62, &[0x0A, 0x00]);
        if read_gauge(bus, gauge::CW2015, 0x62).is_some() {
            return Some((gauge::CW2015, 0x62));
        }
    }
    if read_gauge(bus, gauge::PISUGAR3, 0x57).is_some() {
        return Some((gauge::PISUGAR3, 0x57));
    }
    for addr in 0x40..=0x45u8 {
        if bus.read_be16(addr, 0x00).is_ok() && read_gauge(bus, gauge::INA219, addr).is_some() {
            return Some((gauge::INA219, addr));
        }
    }
    None
}

fn log_status(found: Option<(u8, u8)>, st: &PowerStatusPacket) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut buf = [0u8; 96];
    let mut n = 0;
    let mut push = |bytes: &[u8]| {
        let k = bytes.len().min(buf.len() - n);
        buf[n..n + k].copy_from_slice(&bytes[..k]);
        n += k;
    };
    match found {
        Some((kind, addr)) => {
            push(b"[el0/drv-power] UPS fuel gauge: ");
            push(gauge_name(kind).as_bytes());
            push(b" @0x");
            push(&[HEX[usize::from(addr >> 4)], HEX[usize::from(addr & 0xF)]]);
            push(b", ");
            let p = st.percent;
            if p >= 100 {
                push(b"100");
            } else if p >= 10 {
                push(&[b'0' + p / 10, b'0' + p % 10]);
            } else {
                push(&[b'0' + p]);
            }
            push(b"%\n");
        }
        None => {
            push(b"[el0/drv-power] No UPS / battery fuel gauge on I2C1 - battery icon hidden\n")
        }
    }
    libdelta::print(core::str::from_utf8(&buf[..n]).unwrap_or("[el0/drv-power] ?\n"));
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let Ok(mmio) = libdelta::i2c_mmio_info() else {
        return 1;
    };
    mux_i2c_pins(mmio.gpio_virt_base);
    let bus = Bsc {
        base: mmio.bsc_virt_base,
    };
    bus.wr(BSC_DIV, I2C_DIV);
    bus.reset();

    let Ok(port) = libdelta::port_create(8) else {
        return 2;
    };
    if libdelta::service_register(SVC_POWER, port).is_err() {
        return 3;
    }

    let mut found = probe(&bus);
    let mut status = found
        .and_then(|(k, a)| read_gauge(&bus, k, a))
        .unwrap_or_default();
    log_status(found, &status);
    let mut last_poll = libdelta::uptime_ms();

    let mut msg = IpcMessage::new(0);
    loop {
        let now = libdelta::uptime_ms();
        let interval = if found.is_some() {
            POLL_PRESENT_MS
        } else {
            POLL_ABSENT_MS
        };
        if now.saturating_sub(last_poll) >= interval {
            last_poll = now;
            let was_present = found.is_some();
            if found.is_none() {
                found = probe(&bus);
            }
            status = found
                .and_then(|(k, a)| read_gauge(&bus, k, a))
                .unwrap_or_default();
            if status.present == 0 {
                found = None;
            }
            if was_present != found.is_some() {
                log_status(found, &status);
            }
        }

        if libdelta::port_recv(port, &mut msg).is_err() {
            libdelta::yield_now();
            continue;
        }
        if msg.tag == MSG_POWER_STATUS && msg.reply_port != 0 {
            let reply = pack_msg(MSG_POWER_ACK, &status);
            let _ = libdelta::port_reply(msg.reply_port as usize, &reply);
        }
    }
}
