//! GPU (`svc.gpu`, served by `drv-v3d`) ABI and VideoCore IV V3D identification decoding.
//!
//! TBA-2.1: `drv-v3d` asks `drv-fb` to power the V3D block through the firmware mailbox
//! (`MSG_FB_V3D_POWER`), reads the `V3D_IDENT0..2` registers and reports what it found.
//! Composition still runs on the CPU ([`RENDERER_CPU`]) until the V3D control-list path lands
//! (TBA-2.2); QEMU `raspi3b` does not emulate V3D, so it always reports `present = 0`.

/// Request / reply: GPU identification and active renderer ([`GpuInfoPacket`]).
pub const MSG_GPU_INFO: u64 = 0x901;
/// Reply tag from `drv-v3d`.
pub const MSG_GPU_ACK: u64 = 0x9FF;

/// [`GpuInfoPacket::renderer`]: frames are composed by the CPU (NEON-friendly software path).
pub const RENDERER_CPU: u8 = 0;
/// [`GpuInfoPacket::renderer`]: frames are composed by the V3D GPU.
pub const RENDERER_V3D: u8 = 1;

/// `V3D_IDENT0` register offset.
pub const V3D_IDENT0: usize = 0x000;
/// `V3D_IDENT1` register offset.
pub const V3D_IDENT1: usize = 0x004;
/// `V3D_IDENT2` register offset.
pub const V3D_IDENT2: usize = 0x008;
/// `IDSTR` field of `V3D_IDENT0` (bytes `'V' '3' 'D'`, little-endian).
pub const V3D_IDSTR: u32 = 0x0044_3356;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuInfoPacket {
    /// `1` when a V3D block answered with the expected `IDENT0`.
    pub present: u8,
    /// V3D technology version (`2` = VideoCore IV).
    pub tech_version: u8,
    /// V3D revision.
    pub revision: u8,
    pub slices: u8,
    pub qpus_per_slice: u8,
    pub tmus_per_slice: u8,
    pub semaphores: u8,
    /// `1` when the tile buffer supports HDR (64-bit colour).
    pub hdr: u8,
    /// Vertex pipe memory in KiB.
    pub vpm_kib: u16,
    /// V3D clock in MHz (`0` = unknown).
    pub clock_mhz: u16,
    /// Which path composes frames (`RENDERER_*`).
    pub renderer: u8,
    pub _pad: [u8; 3],
}

impl GpuInfoPacket {
    /// Total QPU (shader core) count.
    pub fn qpus(&self) -> u32 {
        u32::from(self.slices) * u32::from(self.qpus_per_slice)
    }
}

/// Decodes `V3D_IDENT0` / `V3D_IDENT1`; `None` if `IDENT0` is not a V3D block (powered off,
/// not emulated, or another device).
pub fn decode_ident(ident0: u32, ident1: u32) -> Option<GpuInfoPacket> {
    if ident0 & 0x00FF_FFFF != V3D_IDSTR {
        return None;
    }
    let field = |shift: u32| ((ident1 >> shift) & 0xF) as u8;
    // VPMSZ counts KiB in 1 KiB units with 0 meaning 16 KiB (VideoCore IV 3D reference, IDENT1).
    let vpm = u16::from(field(28));
    Some(GpuInfoPacket {
        present: 1,
        tech_version: (ident0 >> 24) as u8,
        revision: field(0),
        slices: field(4),
        qpus_per_slice: field(8),
        tmus_per_slice: field(12),
        semaphores: ((ident1 >> 16) & 0xFF) as u8,
        hdr: field(24) & 1,
        vpm_kib: if vpm == 0 { 16 } else { vpm },
        clock_mhz: 0,
        renderer: RENDERER_CPU,
        _pad: [0; 3],
    })
}

/// Short renderer name for logs and diagnostics.
pub fn renderer_name(renderer: u8) -> &'static str {
    match renderer {
        RENDERER_V3D => "V3D",
        _ => "CPU",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_videocore_iv() {
        // Tech version 2, rev 1, 3 slices x 4 QPUs, 2 TMUs/slice, 16 semaphores, VPM 12 KiB.
        let ident1 = (12 << 28) | (16 << 16) | (2 << 12) | (4 << 8) | (3 << 4) | 1;
        let info = decode_ident(0x0244_3356, ident1).expect("V3D");
        assert_eq!(info.tech_version, 2);
        assert_eq!((info.slices, info.qpus_per_slice, info.qpus()), (3, 4, 12));
        assert_eq!((info.tmus_per_slice, info.semaphores), (2, 16));
        assert_eq!((info.revision, info.vpm_kib, info.hdr), (1, 12, 0));
        assert_eq!(info.renderer, RENDERER_CPU);
    }

    #[test]
    fn vpm_zero_means_16k() {
        let info = decode_ident(0x0244_3356, 0).unwrap();
        assert_eq!(info.vpm_kib, 16);
    }

    #[test]
    fn rejects_unpowered_or_missing_block() {
        assert!(decode_ident(0, 0).is_none());
        assert!(decode_ident(0xDEAD_BEEF, 0x1234).is_none());
    }

    #[test]
    fn packet_fits_ipc() {
        assert!(core::mem::size_of::<GpuInfoPacket>() <= crate::IPC_MAX_DATA);
    }
}
