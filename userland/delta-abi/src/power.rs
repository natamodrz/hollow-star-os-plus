//! UPS / battery fuel-gauge ABI (`svc.power`, served by `drv-power`) and register decoders.
//!
//! `drv-power` probes the HAT I2C bus for common UPS fuel gauges at boot. Clients send
//! `MSG_POWER_STATUS` with an empty [`PowerStatusPacket`] and get the current state back.
//! `present == 0` means no gauge answered: the Topbar hides its battery icon.

/// Request / reply: current battery state ([`PowerStatusPacket`]).
pub const MSG_POWER_STATUS: u64 = 0x801;
/// Reply tag from `drv-power`.
pub const MSG_POWER_ACK: u64 = 0x8FF;

/// [`PowerStatusPacket::flags`]: the battery is charging.
pub const POWER_FLAG_CHARGING: u8 = 1 << 0;
/// [`PowerStatusPacket::flags`]: external power (USB / mains) is connected.
pub const POWER_FLAG_EXTERNAL: u8 = 1 << 1;

/// Fuel gauge families recognised by `drv-power` ([`PowerStatusPacket::gauge`]).
pub mod gauge {
    pub const NONE: u8 = 0;
    /// Maxim MAX17040/17043/17048 @ `0x36` (Geekworm X7xx, UPS-Lite, many UPS HATs).
    pub const MAX1704X: u8 = 1;
    /// TI BQ27441 @ `0x55` (LiPo "babysitter" boards).
    pub const BQ27441: u8 = 2;
    /// CellWise CW2015 @ `0x62`.
    pub const CW2015: u8 = 3;
    /// PiSugar 3 @ `0x57`.
    pub const PISUGAR3: u8 = 4;
    /// TI INA219 power monitor @ `0x40..=0x45` (Waveshare UPS HATs): percent from voltage.
    pub const INA219: u8 = 5;
}

/// Human-readable gauge name for diagnostics.
pub fn gauge_name(g: u8) -> &'static str {
    match g {
        gauge::MAX1704X => "MAX1704x",
        gauge::BQ27441 => "BQ27441",
        gauge::CW2015 => "CW2015",
        gauge::PISUGAR3 => "PiSugar 3",
        gauge::INA219 => "INA219",
        _ => "-",
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerStatusPacket {
    /// `1` when a fuel gauge answered on the I2C bus.
    pub present: u8,
    /// [`gauge`] family.
    pub gauge: u8,
    /// State of charge `0..=100`.
    pub percent: u8,
    /// `POWER_FLAG_*`.
    pub flags: u8,
    /// Battery / pack voltage in mV (`0` = unknown).
    pub millivolts: u16,
    /// 7-bit I2C address of the gauge.
    pub i2c_addr: u8,
    pub _pad: u8,
}

/// MAX1704x `SOC` register (`0x04`, big-endian): high byte = whole percent.
pub fn max1704x_percent(soc: u16) -> u8 {
    ((soc >> 8) as u8).min(100)
}

/// CW2015 `SOC` register (`0x04`, big-endian): high byte = whole percent.
pub fn cw2015_percent(soc: u16) -> u8 {
    ((soc >> 8) as u8).min(100)
}

/// CW2015 `VCELL` register (`0x02`, big-endian, 14 bits of 305 uV).
pub fn cw2015_millivolts(vcell: u16) -> u16 {
    ((u32::from(vcell & 0x3FFF) * 305) / 1000) as u16
}

/// INA219 bus-voltage register (`0x02`, big-endian): bits `15:3` in 4 mV steps.
pub fn ina219_bus_millivolts(raw: u16) -> u16 {
    (raw >> 3).saturating_mul(4)
}

/// Li-ion state of charge estimated from pack voltage (linear 3.0 V .. 4.2 V per cell, the
/// curve the Waveshare UPS HAT tools use). Packs above 5.5 V are treated as 2S.
pub fn liion_percent_from_mv(mv: u16) -> u8 {
    let cells: u32 = if mv > 5_500 { 2 } else { 1 };
    let per_cell = u32::from(mv) / cells;
    (per_cell.saturating_sub(3_000) * 100 / 1_200).min(100) as u8
}

/// `true` when an INA219 bus voltage looks like a 1S or 2S Li-ion pack (not a bare 5 V rail).
pub fn ina219_plausible_battery(mv: u16) -> bool {
    (2_800..=4_400).contains(&mv) || (5_600..=8_800).contains(&mv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max1704x_and_cw2015_soc() {
        assert_eq!(max1704x_percent(0x5780), 87);
        assert_eq!(max1704x_percent(0x6700), 100); // gauges can overshoot slightly
        assert_eq!(cw2015_percent(0x3200), 50);
        assert_eq!(cw2015_millivolts(0x3333), 3997);
    }

    #[test]
    fn ina219_voltage_and_estimate() {
        // 7.8 V on a 2S pack -> 3.9 V per cell -> 75 %.
        let raw = (7_800 / 4) << 3;
        assert_eq!(ina219_bus_millivolts(raw), 7_800);
        assert_eq!(liion_percent_from_mv(7_800), 75);
        assert_eq!(liion_percent_from_mv(4_200), 100);
        assert_eq!(liion_percent_from_mv(2_900), 0);
        assert!(ina219_plausible_battery(3_700));
        assert!(ina219_plausible_battery(8_100));
        assert!(!ina219_plausible_battery(5_100)); // a 5 V rail, not a battery
        assert!(!ina219_plausible_battery(0));
    }

    #[test]
    fn packet_fits_ipc() {
        assert!(core::mem::size_of::<PowerStatusPacket>() <= crate::IPC_MAX_DATA);
    }
}
