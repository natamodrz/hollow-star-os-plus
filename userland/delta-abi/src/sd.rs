//! SD card helpers shared by `drv-sd` and `vfsd`: CSD capacity decoding and `MSG_SD_INFO` flags.

/// `MSG_SD_INFO` reply flag (in `SdIoPacket::shm_id`): the CSD register was read.
pub const SD_INFO_CSD_OK: u64 = 1 << 0;
/// `MSG_SD_INFO` reply flag: high-capacity card (SDHC / SDXC, block addressed).
pub const SD_INFO_HIGH_CAPACITY: u64 = 1 << 1;
/// `MSG_SD_INFO` reply: CSD structure version (`0` = v1.0 SDSC, `1` = v2.0 SDHC/SDXC) at this shift.
pub const SD_INFO_CSD_VERSION_SHIFT: u32 = 8;

/// Card capacity in 512-byte sectors from a 136-bit `CMD9` (SEND_CSD) response as an SDHCI
/// host controller (BCM2835 EMMC / Arasan, QEMU `sdhci`) stores it.
///
/// The controller drops the CRC7 byte, so `resp[0..4]` (`RESP0..RESP3`) hold CSD bits `[127:8]`
/// shifted right by 8: CSD bit `n` is bit `n - 8` of the 120-bit value.
///
/// Returns `(sectors, csd_structure)`; `sectors` is `0` for an unknown CSD structure.
pub fn csd_capacity_sectors(resp: [u32; 4]) -> (u64, u8) {
    let bits = |hi: u32, lo: u32| -> u64 {
        // CSD bit `n` lives at bit `n - 8` of the stripped value.
        let mut v = 0u64;
        for n in (lo..=hi).rev() {
            let b = n - 8;
            let word = resp[(b / 32) as usize];
            v = (v << 1) | u64::from((word >> (b % 32)) & 1);
        }
        v
    };
    let structure = bits(127, 126) as u8;
    let sectors = match structure {
        // CSD v2.0 (SDHC / SDXC): capacity = (C_SIZE + 1) * 512 KiB.
        1 => (bits(69, 48) + 1) * 1024,
        // CSD v1.0 (SDSC): capacity = (C_SIZE + 1) * 2^(C_SIZE_MULT + 2) * 2^READ_BL_LEN.
        0 => {
            let read_bl_len = bits(83, 80);
            let c_size = bits(73, 62);
            let mult = bits(49, 47);
            ((c_size + 1) << (mult + 2) << read_bl_len) / 512
        }
        _ => 0,
    };
    (sectors, structure)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds the SDHCI `RESP0..3` words for a CSD whose fields are given as `(hi, lo, value)`.
    fn resp_with(fields: &[(u32, u32, u64)]) -> [u32; 4] {
        let mut csd: u128 = 0;
        for &(hi, lo, v) in fields {
            let width = hi - lo + 1;
            let mask = (1u128 << width) - 1;
            csd |= (u128::from(v) & mask) << lo;
        }
        let stripped = csd >> 8;
        [
            stripped as u32,
            (stripped >> 32) as u32,
            (stripped >> 64) as u32,
            (stripped >> 96) as u32,
        ]
    }

    #[test]
    fn sdhc_32gb_card() {
        // A typical "32 GB" SDHC card: C_SIZE = 60727 -> 62 185 472 sectors (~29.7 GiB).
        let resp = resp_with(&[(127, 126, 1), (69, 48, 60_727), (83, 80, 9)]);
        assert_eq!(csd_capacity_sectors(resp), (62_185_472, 1));
    }

    #[test]
    fn sdxc_card_uses_all_22_bits() {
        let resp = resp_with(&[(127, 126, 1), (69, 48, 0x3F_FFFF)]);
        assert_eq!(csd_capacity_sectors(resp).0, 0x40_0000 * 1024);
    }

    #[test]
    fn sdsc_2gb_card() {
        // READ_BL_LEN = 10 (1 KiB), C_SIZE = 4095, C_SIZE_MULT = 7 -> 2 GiB.
        let resp = resp_with(&[(127, 126, 0), (83, 80, 10), (73, 62, 4095), (49, 47, 7)]);
        assert_eq!(csd_capacity_sectors(resp), (4 * 1024 * 1024, 0));
    }

    #[test]
    fn unknown_structure_is_zero() {
        let resp = resp_with(&[(127, 126, 3), (69, 48, 1000)]);
        assert_eq!(csd_capacity_sectors(resp).0, 0);
    }
}
