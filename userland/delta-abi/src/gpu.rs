//! GPU (`svc.gpu`, served by `drv-v3d`) ABI and VideoCore IV V3D identification decoding.
//!
//! TBA-2.1: `drv-v3d` asks `drv-fb` to power the V3D block through the firmware mailbox
//! (`MSG_FB_V3D_POWER`), reads the `V3D_IDENT0..2` registers and reports what it found.
//!
//! TBA-2.2: `drv-v3d` gets contiguous VideoCore memory (`MSG_FB_GPU_MEM_ALLOC`), builds
//! binning / rendering control lists with [`cl`] and runs a hardware rectangle fill
//! ("clear + store tile buffer") plus an empty binning pass, checking the result against the
//! CPU. Composition still runs on the CPU ([`RENDERER_CPU`]) until GPU composition lands
//! (TBA-2.3); QEMU `raspi3b` does not emulate V3D, so it always reports `present = 0`.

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

/// V3D register offsets used by the control-list path (VideoCore IV 3D Architecture
/// Reference Guide; same names as Linux `vc4_regs.h`).
pub mod reg {
    /// L2 cache control; write [`L2CACTL_L2CCLR`] to clear it before a job.
    pub const L2CACTL: usize = 0x020;
    /// Slices cache control; write [`SLCACTL_CLEAR_ALL`] to clear the TMU/uniform/instr caches.
    pub const SLCACTL: usize = 0x024;
    /// Interrupt status (write 1 to clear).
    pub const INTCTL: usize = 0x030;
    /// Interrupt disable.
    pub const INTDIS: usize = 0x038;
    /// Control list executor thread 0 (binning) / 1 (rendering) control & status.
    pub const CT0CS: usize = 0x100;
    pub const CT1CS: usize = 0x104;
    /// End address; writing it starts the thread.
    pub const CT0EA: usize = 0x108;
    pub const CT1EA: usize = 0x10C;
    /// Current address; written first with the list start.
    pub const CT0CA: usize = 0x110;
    pub const CT1CA: usize = 0x114;
    /// Binning flush count / rendering frame count (write 1 to reset).
    pub const BFC: usize = 0x134;
    pub const RFC: usize = 0x138;
    /// Binner overflow memory address / size.
    pub const BPOA: usize = 0x308;
    pub const BPOS: usize = 0x30C;
    /// Error status.
    pub const ERRSTAT: usize = 0xF20;

    pub const L2CACTL_L2CCLR: u32 = 1 << 2;
    pub const SLCACTL_CLEAR_ALL: u32 = 0x0F0F_0F0F;
    /// `CTnCS`: reset the thread.
    pub const CTCS_RESET: u32 = 1 << 15;
    /// `CTnCS`: the thread is running.
    pub const CTCS_RUN: u32 = 1 << 5;
    /// `CTnCS`: the thread stopped on an error.
    pub const CTCS_ERR: u32 = 1 << 3;
}

/// Outcome of a GPU self-test stage ([`GpuInfoPacket::fill_status`] /
/// [`GpuInfoPacket::pipeline_status`]).
pub const GPU_TEST_NOT_RUN: u8 = 0;
pub const GPU_TEST_OK: u8 = 1;
/// Firmware could not allocate or the kernel could not map GPU memory.
pub const GPU_TEST_NO_MEMORY: u8 = 2;
/// The control-list thread did not finish in time (thread was reset).
pub const GPU_TEST_TIMEOUT: u8 = 3;
/// The control-list thread stopped with `CTERR`.
pub const GPU_TEST_CL_ERROR: u8 = 4;
/// The job finished but the memory does not match the CPU reference.
pub const GPU_TEST_MISMATCH: u8 = 5;

/// Short self-test outcome name for logs and diagnostics.
pub fn test_status_name(status: u8) -> &'static str {
    match status {
        GPU_TEST_OK => "OK",
        GPU_TEST_NO_MEMORY => "no GPU memory",
        GPU_TEST_TIMEOUT => "timeout",
        GPU_TEST_CL_ERROR => "control list error",
        GPU_TEST_MISMATCH => "mismatch vs CPU",
        _ => "not run",
    }
}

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
    /// TBA-2.2 hardware rectangle fill (render-only "clear + store") result (`GPU_TEST_*`).
    pub fill_status: u8,
    /// TBA-2.2 binning + rendering pass result (`GPU_TEST_*`).
    pub pipeline_status: u8,
    pub _pad: u8,
    /// Average GPU fill time of the self-test surface in microseconds (`0` = not measured).
    pub fill_us: u32,
    /// CPU fill time of the same surface in microseconds, for comparison.
    pub cpu_fill_us: u32,
    /// VideoCore memory held by `drv-v3d` in KiB.
    pub gpu_mem_kib: u32,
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
        ..GpuInfoPacket::default()
    })
}

/// Short renderer name for logs and diagnostics.
pub fn renderer_name(renderer: u8) -> &'static str {
    match renderer {
        RENDERER_V3D => "V3D",
        _ => "CPU",
    }
}

/// VideoCore IV control-list encoder (binning and rendering lists).
///
/// Packet numbers and layouts follow the VideoCore IV 3D Architecture Reference Guide (same
/// names as Linux `vc4_packet.h`). Every field is little-endian and unaligned.
pub mod cl {
    pub const HALT: u8 = 0;
    pub const NOP: u8 = 1;
    pub const FLUSH: u8 = 4;
    pub const START_TILE_BINNING: u8 = 6;
    pub const BRANCH_TO_SUB_LIST: u8 = 17;
    pub const STORE_MS_TILE_BUFFER: u8 = 24;
    pub const STORE_MS_TILE_BUFFER_AND_EOF: u8 = 25;
    pub const STORE_TILE_BUFFER_GENERAL: u8 = 28;
    pub const TILE_BINNING_MODE_CONFIG: u8 = 112;
    pub const TILE_RENDERING_MODE_CONFIG: u8 = 113;
    pub const CLEAR_COLORS: u8 = 114;
    pub const TILE_COORDINATES: u8 = 115;

    /// Non-multisampled tile size in pixels.
    pub const TILE_SIZE: u32 = 64;
    /// Bytes of tile state data per tile (`TILE_BINNING_MODE_CONFIG`).
    pub const TILE_STATE_BYTES: u32 = 48;
    /// Initial tile allocation block size per tile (block size field `0`).
    pub const TILE_ALLOC_BLOCK: u32 = 32;
    /// Raster rows must be a multiple of 16 pixels for linear stores.
    pub const WIDTH_ALIGN: u32 = 16;
    /// Largest frame side in tiles (8-bit tile coordinates; V3D limit is 2048 px).
    pub const MAX_TILES_SIDE: u32 = 32;

    /// `TILE_RENDERING_MODE_CONFIG` flags: frame buffer format RGBA8888 (32-bit pixels,
    /// stored as given in `CLEAR_COLORS`) in linear raster memory, no MSAA.
    pub const RENDER_FORMAT_RGBA8888: u16 = 1 << 2;
    /// `TILE_BINNING_MODE_CONFIG` flags: auto-initialise the tile state data array.
    pub const BIN_AUTO_INIT_TSDA: u8 = 1 << 2;

    /// Byte writer over a control-list buffer.
    pub struct Writer<'a> {
        buf: &'a mut [u8],
        len: usize,
        overflow: bool,
    }

    impl<'a> Writer<'a> {
        pub fn new(buf: &'a mut [u8]) -> Self {
            Self {
                buf,
                len: 0,
                overflow: false,
            }
        }

        fn bytes(&mut self, b: &[u8]) {
            if self.overflow || self.len + b.len() > self.buf.len() {
                self.overflow = true;
                return;
            }
            self.buf[self.len..self.len + b.len()].copy_from_slice(b);
            self.len += b.len();
        }

        pub fn u8(&mut self, v: u8) {
            self.bytes(&[v]);
        }

        pub fn u16(&mut self, v: u16) {
            self.bytes(&v.to_le_bytes());
        }

        pub fn u32(&mut self, v: u32) {
            self.bytes(&v.to_le_bytes());
        }

        /// Bytes written, or `None` if the buffer was too small.
        pub fn finish(self) -> Option<usize> {
            (!self.overflow).then_some(self.len)
        }
    }

    /// Tile grid `(tiles_x, tiles_y)` covering a `width` × `height` frame.
    pub const fn tiles(width: u32, height: u32) -> (u32, u32) {
        (width.div_ceil(TILE_SIZE), height.div_ceil(TILE_SIZE))
    }

    /// Checks a frame size the encoders accept (non-zero, width multiple of
    /// [`WIDTH_ALIGN`], at most [`MAX_TILES_SIDE`] tiles per side).
    pub const fn frame_ok(width: u32, height: u32) -> bool {
        width != 0
            && height != 0
            && width.is_multiple_of(WIDTH_ALIGN)
            && width <= MAX_TILES_SIDE * TILE_SIZE
            && height <= MAX_TILES_SIDE * TILE_SIZE
    }

    /// GPU memory a binning pass over a `width` × `height` frame needs.
    pub const fn bin_sizes(width: u32, height: u32) -> (u32, u32) {
        let (tx, ty) = tiles(width, height);
        // (tile state array, initial tile allocation)
        (tx * ty * TILE_STATE_BYTES, tx * ty * TILE_ALLOC_BLOCK)
    }

    /// Rendering control list filling a linear RGBA8888 `width` × `height` frame at bus
    /// address `frame_bus` with `color`.
    ///
    /// With `tile_lists = Some(bus)` every tile first branches into the per-tile list a binning
    /// pass left at `bus + tile_index * 32` (the full bin → render pipeline); with `None` it is
    /// a render-only clear. Returns the list length, or `None` if `buf` is too small or the
    /// frame is not [`frame_ok`].
    pub fn render_fill(
        buf: &mut [u8],
        frame_bus: u32,
        width: u32,
        height: u32,
        color: u32,
        tile_lists: Option<u32>,
    ) -> Option<usize> {
        if !frame_ok(width, height) {
            return None;
        }
        let (tx, ty) = tiles(width, height);
        let mut w = Writer::new(buf);
        w.u8(CLEAR_COLORS);
        w.u32(color);
        w.u32(color);
        w.u32(0x00FF_FFFF); // Z = far plane, VG mask 0
        w.u8(0); // stencil
        w.u8(TILE_RENDERING_MODE_CONFIG);
        w.u32(frame_bus);
        w.u16(width as u16);
        w.u16(height as u16);
        w.u16(RENDER_FORMAT_RGBA8888);
        // The tile buffer is cleared when the previous tile is stored, so a store in "None"
        // mode loads the new clear colour before the first real tile (as Linux `vc4_rcl.c`).
        w.u8(TILE_COORDINATES);
        w.u8(0);
        w.u8(0);
        w.u8(STORE_TILE_BUFFER_GENERAL);
        w.u16(0);
        w.u32(0);
        for y in 0..ty {
            for x in 0..tx {
                w.u8(TILE_COORDINATES);
                w.u8(x as u8);
                w.u8(y as u8);
                if let Some(lists) = tile_lists {
                    w.u8(BRANCH_TO_SUB_LIST);
                    w.u32(lists + (y * tx + x) * TILE_ALLOC_BLOCK);
                }
                let last = x + 1 == tx && y + 1 == ty;
                w.u8(if last {
                    STORE_MS_TILE_BUFFER_AND_EOF
                } else {
                    STORE_MS_TILE_BUFFER
                });
            }
        }
        w.finish()
    }

    /// Binning control list with no primitives: configures the tile grid, starts binning and
    /// flushes, leaving an empty (return-only) list per tile at `tile_alloc_bus`.
    pub fn bin_empty(
        buf: &mut [u8],
        width: u32,
        height: u32,
        tile_alloc_bus: u32,
        tile_alloc_size: u32,
        tile_state_bus: u32,
    ) -> Option<usize> {
        if !frame_ok(width, height) {
            return None;
        }
        let (tx, ty) = tiles(width, height);
        let mut w = Writer::new(buf);
        w.u8(TILE_BINNING_MODE_CONFIG);
        w.u32(tile_alloc_bus);
        w.u32(tile_alloc_size);
        w.u32(tile_state_bus);
        w.u8(tx as u8);
        w.u8(ty as u8);
        w.u8(BIN_AUTO_INIT_TSDA);
        w.u8(START_TILE_BINNING);
        w.u8(FLUSH);
        w.finish()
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
    fn render_fill_layout() {
        let mut buf = [0u8; 256];
        // 208 x 150 -> 4 x 3 tiles, clipped on both axes.
        let n = cl::render_fill(&mut buf, 0xC100_0000, 208, 150, 0xFF11_2233, None).unwrap();
        assert_eq!(buf[0], cl::CLEAR_COLORS);
        assert_eq!(&buf[1..5], &0xFF11_2233u32.to_le_bytes());
        assert_eq!(&buf[5..9], &0xFF11_2233u32.to_le_bytes());
        assert_eq!(buf[14], cl::TILE_RENDERING_MODE_CONFIG);
        assert_eq!(&buf[15..19], &0xC100_0000u32.to_le_bytes());
        assert_eq!(&buf[19..21], &208u16.to_le_bytes());
        assert_eq!(&buf[21..23], &150u16.to_le_bytes());
        assert_eq!(&buf[23..25], &cl::RENDER_FORMAT_RGBA8888.to_le_bytes());
        // Dummy "None" store, then 12 tiles of (coordinates + store) = 4 bytes each.
        assert_eq!(&buf[25..28], &[cl::TILE_COORDINATES, 0, 0]);
        assert_eq!(buf[28], cl::STORE_TILE_BUFFER_GENERAL);
        assert_eq!(n, 35 + 12 * 4);
        assert_eq!(
            &buf[35..39],
            &[cl::TILE_COORDINATES, 0, 0, cl::STORE_MS_TILE_BUFFER]
        );
        assert_eq!(
            &buf[n - 4..n],
            &[cl::TILE_COORDINATES, 3, 2, cl::STORE_MS_TILE_BUFFER_AND_EOF]
        );
    }

    #[test]
    fn render_fill_branches_into_tile_lists() {
        let mut buf = [0u8; 256];
        let n = cl::render_fill(&mut buf, 0, 128, 64, 0, Some(0xC200_0000)).unwrap();
        // 2 tiles of (coordinates 3 + branch 5 + store 1).
        assert_eq!(n, 35 + 2 * 9);
        assert_eq!(buf[38], cl::BRANCH_TO_SUB_LIST);
        assert_eq!(&buf[39..43], &0xC200_0000u32.to_le_bytes());
        assert_eq!(buf[47], cl::BRANCH_TO_SUB_LIST);
        assert_eq!(&buf[48..52], &(0xC200_0000u32 + 32).to_le_bytes());
        assert_eq!(buf[n - 1], cl::STORE_MS_TILE_BUFFER_AND_EOF);
    }

    #[test]
    fn bin_empty_layout() {
        let mut buf = [0u8; 32];
        let n = cl::bin_empty(&mut buf, 208, 150, 0xC000_4000, 0x4000, 0xC000_3000).unwrap();
        assert_eq!(n, 16 + 2);
        assert_eq!(buf[0], cl::TILE_BINNING_MODE_CONFIG);
        assert_eq!(&buf[1..5], &0xC000_4000u32.to_le_bytes());
        assert_eq!(&buf[5..9], &0x4000u32.to_le_bytes());
        assert_eq!(&buf[9..13], &0xC000_3000u32.to_le_bytes());
        assert_eq!(&buf[13..16], &[4, 3, cl::BIN_AUTO_INIT_TSDA]);
        assert_eq!(&buf[16..18], &[cl::START_TILE_BINNING, cl::FLUSH]);
        assert_eq!(cl::bin_sizes(208, 150), (12 * 48, 12 * 32));
    }

    #[test]
    fn rejects_bad_frames_and_small_buffers() {
        let mut buf = [0u8; 256];
        assert!(cl::render_fill(&mut buf, 0, 0, 10, 0, None).is_none());
        assert!(cl::render_fill(&mut buf, 0, 100, 10, 0, None).is_none()); // not 16-aligned
        assert!(cl::render_fill(&mut buf, 0, 4096, 64, 0, None).is_none());
        let mut tiny = [0u8; 20];
        assert!(cl::render_fill(&mut tiny, 0, 64, 64, 0, None).is_none());
        assert!(cl::bin_empty(&mut tiny[..10], 64, 64, 0, 0, 0).is_none());
    }

    #[test]
    fn packet_fits_ipc() {
        assert!(core::mem::size_of::<GpuInfoPacket>() <= crate::IPC_MAX_DATA);
    }
}
