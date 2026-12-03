//! GPU (`svc.gpu`, served by `drv-v3d`) ABI and VideoCore IV V3D identification decoding.
//!
//! TBA-2.1: `drv-v3d` asks `drv-fb` to power the V3D block through the firmware mailbox
//! (`MSG_FB_V3D_POWER`), reads the `V3D_IDENT0..2` registers and reports what it found.
//!
//! TBA-2.2: `drv-v3d` gets contiguous VideoCore memory (`MSG_FB_GPU_MEM_ALLOC`), builds
//! binning / rendering control lists with [`cl`] and runs a hardware rectangle fill
//! ("clear + store tile buffer") plus an empty binning pass, checking the result against the
//! CPU.
//!
//! TBA-2.3: QPU fragment shaders ([`qpu::BLIT`], [`qpu::BLEND`]) run through an NV shader
//! state ([`nv`]) and sample the source with TMU0.
//!
//! TBA-2.3b: [`MSG_GPU_COMPOSE`] draws a list of shared-memory surfaces ([`GpuLayer`]) into the
//! display framebuffer. `drv-v3d` only offers it ([`RENDERER_V3D`]) after every self-test
//! matched the CPU; QEMU `raspi3b` does not emulate V3D, so it always reports `present = 0`.

/// Request / reply: GPU identification and active renderer ([`GpuInfoPacket`]).
pub const MSG_GPU_INFO: u64 = 0x901;
/// Draws surfaces into the display framebuffer ([`GpuComposePacket`], reply: same packet with
/// `status`). The caller must have authorised `svc.gpu` on every surface (`ShmAllowPort`) and
/// cleaned the CPU cache over the pixels it changed (`libdelta::cache_clean_rect`).
pub const MSG_GPU_COMPOSE: u64 = 0x902;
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
    /// Pipeline control & status (bit 8: binner out of memory).
    pub const PCS: usize = 0x130;
    /// PSE error flags.
    pub const DBGE: usize = 0xF00;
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
    /// TBA-2.3 textured quad (NV shader + QPU + TMU) opaque blit result (`GPU_TEST_*`).
    pub blit_status: u8,
    /// Average GPU fill time of the self-test surface in microseconds (`0` = not measured).
    pub fill_us: u32,
    /// CPU fill time of the same surface in microseconds, for comparison.
    pub cpu_fill_us: u32,
    /// VideoCore memory held by `drv-v3d` in KiB.
    pub gpu_mem_kib: u32,
    /// TBA-2.3 premultiplied-alpha blend of a textured quad over the frame (`GPU_TEST_*`).
    pub blend_status: u8,
    /// Which shader test failed first (`FAULT_TEST_*`, `0` = none).
    pub fault_test: u8,
    /// Where it failed (`FAULT_STAGE_*`).
    pub fault_stage: u8,
    pub _pad: u8,
    /// Bin / render faults: `CTnCS`, control-list offset reached, `PCS`, `ERRSTAT`, `DBGE`.
    /// Pixel faults: `x | y << 16`, value read, value expected.
    pub fault: [u32; 5],
}

pub const FAULT_TEST_FLAT: u8 = 1;
pub const FAULT_TEST_BLIT: u8 = 2;
pub const FAULT_TEST_BLEND: u8 = 3;
/// A frame composed for the desktop failed after the self-tests had passed.
pub const FAULT_TEST_COMPOSE: u8 = 4;
pub const FAULT_STAGE_BIN: u8 = 1;
pub const FAULT_STAGE_RENDER: u8 = 2;
pub const FAULT_STAGE_PIXELS: u8 = 3;

/// Short name of a `FAULT_TEST_*` value.
pub fn fault_test_name(test: u8) -> &'static str {
    match test {
        FAULT_TEST_FLAT => "flat",
        FAULT_TEST_BLIT => "blit",
        FAULT_TEST_BLEND => "blend",
        FAULT_TEST_COMPOSE => "compose",
        _ => "none",
    }
}

/// Short name of a `FAULT_STAGE_*` value.
pub fn fault_stage_name(stage: u8) -> &'static str {
    match stage {
        FAULT_STAGE_BIN => "bin",
        FAULT_STAGE_RENDER => "render",
        FAULT_STAGE_PIXELS => "pixels",
        _ => "-",
    }
}

/// Most surfaces one [`MSG_GPU_COMPOSE`] request draws.
pub const GPU_MAX_LAYERS: usize = 4;
/// [`GpuLayer::flags`]: premultiplied-alpha blending (otherwise the layer is opaque).
pub const GPU_LAYER_BLEND: u8 = 1;

/// One surface (tightly packed 32-bit pixels, `w` × `h`) drawn 1:1 at `(x, y)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuLayer {
    pub shm_id: u32,
    pub x: i16,
    pub y: i16,
    pub w: u16,
    pub h: u16,
    /// `255` = fully visible (only used with [`GPU_LAYER_BLEND`]).
    pub opacity: u8,
    pub flags: u8,
    pub _pad: u16,
}

/// [`MSG_GPU_COMPOSE`] request: layers are drawn bottom to top over black.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuComposePacket {
    /// Frame size the caller expects (must match the display mode).
    pub width: u16,
    pub height: u16,
    /// Damage `[x, y, w, h]`, grown to whole tiles ([`cl::TileRect::covering`]); empty = all.
    pub dirty: [u16; 4],
    /// Percent, as `FbPacket::brightness`.
    pub brightness: u8,
    pub count: u8,
    /// Reply: `0` or a negative errno.
    pub status: i16,
    pub layers: [GpuLayer; GPU_MAX_LAYERS],
}

/// Colour multiplier of a layer ([`qpu`] uniform): brightness on R/G/B, opacity on all.
pub const fn modulate(brightness: u8, opacity: u8) -> u32 {
    let pct = if brightness < 20 {
        20
    } else if brightness > 100 {
        100
    } else {
        brightness as u32
    };
    let a = opacity as u32;
    let c = (pct * a + 50) / 100;
    (a << 24) | (c << 16) | (c << 8) | c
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
    pub const GL_ARRAY_PRIMITIVE: u8 = 33;
    pub const NV_SHADER_STATE: u8 = 65;
    pub const CONFIGURATION_BITS: u8 = 96;
    pub const CLIP_WINDOW: u8 = 102;
    pub const VIEWPORT_OFFSET: u8 = 103;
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
    /// `GL_ARRAY_PRIMITIVE` mode: independent triangles.
    pub const PRIM_TRIANGLES: u8 = 4;
    /// `CONFIGURATION_BITS` byte 0: draw forward- and reverse-facing primitives.
    pub const CFG_BOTH_FACES: u8 = 0x03;
    /// `CONFIGURATION_BITS` byte 1: depth test function `ALWAYS` (no depth buffer in use).
    pub const CFG_DEPTH_ALWAYS: u8 = 7 << 4;

    /// GPU memory a binning pass writes: per-tile lists (`tile_alloc_*`) and the tile
    /// state data array (`TILE_STATE_BYTES` per tile).
    #[derive(Clone, Copy, Debug)]
    pub struct BinMemory {
        pub tile_alloc_bus: u32,
        pub tile_alloc_size: u32,
        pub tile_state_bus: u32,
    }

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

    /// Half-open range of tiles.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct TileRect {
        pub x0: u32,
        pub y0: u32,
        pub x1: u32,
        pub y1: u32,
    }

    impl TileRect {
        /// Every tile of a `width` × `height` frame.
        pub const fn full(width: u32, height: u32) -> Self {
            let (x1, y1) = tiles(width, height);
            Self {
                x0: 0,
                y0: 0,
                x1,
                y1,
            }
        }

        /// Tiles touched by the pixel rectangle `[x, y, w, h]`; the whole frame when it is
        /// empty, `None` when it lies outside the frame.
        pub fn covering(dirty: [u16; 4], width: u32, height: u32) -> Option<Self> {
            let [x, y, w, h] = dirty.map(u32::from);
            if w == 0 || h == 0 {
                return Some(Self::full(width, height));
            }
            if x >= width || y >= height {
                return None;
            }
            Some(Self {
                x0: x / TILE_SIZE,
                y0: y / TILE_SIZE,
                x1: (x + w).min(width).div_ceil(TILE_SIZE),
                y1: (y + h).min(height).div_ceil(TILE_SIZE),
            })
        }
    }

    /// [`render_tiles`] over the whole frame.
    pub fn render_fill(
        buf: &mut [u8],
        frame_bus: u32,
        width: u32,
        height: u32,
        color: u32,
        tile_lists: Option<u32>,
    ) -> Option<usize> {
        let all = TileRect::full(width, height);
        render_tiles(buf, frame_bus, width, height, color, tile_lists, all)
    }

    /// Rendering control list filling a linear RGBA8888 `width` × `height` frame at bus
    /// address `frame_bus` with `color`.
    ///
    /// With `tile_lists = Some(bus)` every tile first branches into the per-tile list a binning
    /// pass left at `bus + tile_index * 32` (the full bin → render pipeline); with `None` it is
    /// a render-only clear. Only tiles in `area` are written. Returns the list length, or `None` if `buf` is too small or the
    /// frame is not [`frame_ok`].
    pub fn render_tiles(
        buf: &mut [u8],
        frame_bus: u32,
        width: u32,
        height: u32,
        color: u32,
        tile_lists: Option<u32>,
        area: TileRect,
    ) -> Option<usize> {
        let (tx, ty) = tiles(width, height);
        if !frame_ok(width, height)
            || area.x0 >= area.x1
            || area.y0 >= area.y1
            || area.x1 > tx
            || area.y1 > ty
        {
            return None;
        }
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
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                w.u8(TILE_COORDINATES);
                w.u8(x as u8);
                w.u8(y as u8);
                if let Some(lists) = tile_lists {
                    w.u8(BRANCH_TO_SUB_LIST);
                    w.u32(lists + (y * tx + x) * TILE_ALLOC_BLOCK);
                }
                let last = x + 1 == area.x1 && y + 1 == area.y1;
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
    /// flushes, leaving an empty (return-only) list per tile at `mem.tile_alloc_bus`.
    pub fn bin_empty(buf: &mut [u8], width: u32, height: u32, mem: &BinMemory) -> Option<usize> {
        if !frame_ok(width, height) {
            return None;
        }
        let mut w = Writer::new(buf);
        bin_header(&mut w, width, height, mem);
        w.u8(FLUSH);
        w.finish()
    }

    fn bin_header(w: &mut Writer<'_>, width: u32, height: u32, mem: &BinMemory) {
        let (tx, ty) = tiles(width, height);
        w.u8(TILE_BINNING_MODE_CONFIG);
        w.u32(mem.tile_alloc_bus);
        w.u32(mem.tile_alloc_size);
        w.u32(mem.tile_state_bus);
        w.u8(tx as u8);
        w.u8(ty as u8);
        w.u8(BIN_AUTO_INIT_TSDA);
        w.u8(START_TILE_BINNING);
    }

    /// Binning control list drawing `quads` textured quads ([`super::nv::quad`], 6 vertices
    /// each) in order, with consecutive 16-byte shader state records from `records_bus`.
    /// Clip window = whole frame, both faces, depth test `ALWAYS`, no viewport offset.
    pub fn bin_quads(
        buf: &mut [u8],
        width: u32,
        height: u32,
        mem: &BinMemory,
        records_bus: u32,
        quads: u32,
    ) -> Option<usize> {
        if !frame_ok(width, height) || !records_bus.is_multiple_of(16) || quads == 0 {
            return None;
        }
        let mut w = Writer::new(buf);
        bin_header(&mut w, width, height, mem);
        w.u8(CLIP_WINDOW);
        w.u16(0);
        w.u16(0);
        w.u16(width as u16);
        w.u16(height as u16);
        w.u8(CONFIGURATION_BITS);
        w.u8(CFG_BOTH_FACES);
        w.u8(CFG_DEPTH_ALWAYS);
        w.u8(0);
        w.u8(VIEWPORT_OFFSET);
        w.u16(0);
        w.u16(0);
        for i in 0..quads {
            w.u8(NV_SHADER_STATE);
            w.u32(records_bus + i * super::nv::RECORD_BYTES as u32);
            w.u8(GL_ARRAY_PRIMITIVE);
            w.u8(PRIM_TRIANGLES);
            w.u32(6);
            w.u32(0);
        }
        w.u8(FLUSH);
        w.finish()
    }
}

/// NV ("no vertex shading") shader state, shaded vertices and TMU texture parameters.
pub mod nv {
    /// Shader state record flag: the fragment shader does no thread switches.
    pub const FS_SINGLE_THREADED: u8 = 1 << 0;
    /// Bytes per NV shaded vertex with two varyings (`s`, `t`): Xs, Ys (12.4 fixed),
    /// Zs, 1/Wc, s, t (f32).
    pub const VERTEX_STRIDE: usize = 20;
    /// Size of a shader state record.
    pub const RECORD_BYTES: usize = 16;

    /// NV shader state record (`NV_SHADER_STATE` points at it; 16-byte aligned). `varyings`
    /// is how many the fragment shader reads.
    pub fn record(
        shader_bus: u32,
        uniforms_bus: u32,
        vertices_bus: u32,
        varyings: u8,
    ) -> [u8; RECORD_BYTES] {
        let mut r = [0u8; RECORD_BYTES];
        r[0] = FS_SINGLE_THREADED;
        r[1] = VERTEX_STRIDE as u8;
        r[2] = 0; // number of uniforms (unused by the hardware)
        r[3] = varyings;
        r[4..8].copy_from_slice(&shader_bus.to_le_bytes());
        r[8..12].copy_from_slice(&uniforms_bus.to_le_bytes());
        r[12..16].copy_from_slice(&vertices_bus.to_le_bytes());
        r
    }

    /// One shaded vertex at pixel `(x, y)` with texture coordinates `(s, t)`.
    pub fn vertex(x: i32, y: i32, s: f32, t: f32) -> [u8; VERTEX_STRIDE] {
        let mut v = [0u8; VERTEX_STRIDE];
        v[0..2].copy_from_slice(&((x * 16) as i16).to_le_bytes());
        v[2..4].copy_from_slice(&((y * 16) as i16).to_le_bytes());
        v[4..8].copy_from_slice(&1.0f32.to_le_bytes()); // Zs
        v[8..12].copy_from_slice(&1.0f32.to_le_bytes()); // 1/Wc
        v[12..16].copy_from_slice(&s.to_le_bytes());
        v[16..20].copy_from_slice(&t.to_le_bytes());
        v
    }

    /// Two triangles covering the `w` × `h` rectangle at `(x, y)`, texture `(0,0)..(1,1)`.
    pub fn quad(x: i32, y: i32, w: i32, h: i32) -> [[u8; VERTEX_STRIDE]; 6] {
        let (x1, y1) = (x + w, y + h);
        [
            vertex(x, y, 0.0, 0.0),
            vertex(x1, y, 1.0, 0.0),
            vertex(x1, y1, 1.0, 1.0),
            vertex(x, y, 0.0, 0.0),
            vertex(x1, y1, 1.0, 1.0),
            vertex(x, y1, 0.0, 1.0),
        ]
    }

    /// Texture type `RGBA32R`: 32-bit pixels in raster (linear) order, level 0 only.
    pub const TEX_TYPE_RGBA32R: u32 = 16;

    /// TMU config uniforms `(P0, P1)` for a `width` × `height` RGBA32R texture at `bus`
    /// (4 KiB aligned), nearest filtering, clamp-to-edge.
    pub fn tex_params(bus: u32, width: u32, height: u32) -> Option<(u32, u32)> {
        if !bus.is_multiple_of(4096) || width == 0 || height == 0 || width > 2048 || height > 2048 {
            return None;
        }
        let p0 = bus | ((TEX_TYPE_RGBA32R & 0xF) << 4);
        let p1 = ((TEX_TYPE_RGBA32R >> 4) << 31)
            | ((height & 0x7FF) << 20)
            | ((width & 0x7FF) << 8)
            | (1 << 7) // MAGFILT nearest
            | (1 << 4) // MINFILT nearest
            | (1 << 2) // WRAP_T clamp
            | 1; // WRAP_S clamp
        Some((p0, p1))
    }
}

/// VideoCore IV QPU instruction encoder and the DWM fragment shaders.
///
/// 64-bit instructions (QPU reference, "Instruction Encoding"): `sig[63:60] unpack[59:57]
/// pm[56] pack[55:52] cond_add[51:49] cond_mul[48:46] sf[45] ws[44] waddr_add[43:38]
/// waddr_mul[37:32] op_mul[31:29] op_add[28:24] raddr_a[23:18] raddr_b[17:12] add_a[11:9]
/// add_b[8:6] mul_a[5:3] mul_b[2:0]`; load-immediate keeps the upper half and puts the
/// value in `[31:0]`.
pub mod qpu {
    // Signals.
    pub const SIG_NONE: u64 = 1;
    pub const SIG_THREAD_END: u64 = 3;
    pub const SIG_WAIT_SCOREBOARD: u64 = 4;
    pub const SIG_SCOREBOARD_UNLOCK: u64 = 5;
    pub const SIG_COLOR_LOAD: u64 = 8;
    pub const SIG_LOAD_TMU0: u64 = 10;
    pub const SIG_LOAD_IMM: u64 = 14;

    // Add-pipe ops.
    pub const A_NOP: u64 = 0;
    pub const A_FADD: u64 = 1;
    pub const A_SHR: u64 = 14;
    pub const A_SHL: u64 = 17;
    pub const A_OR: u64 = 21;
    pub const A_NOT: u64 = 23;
    pub const A_V8ADDS: u64 = 30;
    // Mul-pipe ops.
    pub const M_NOP: u64 = 0;
    pub const M_MUL24: u64 = 2;
    pub const M_V8MULD: u64 = 3;
    /// `v8min x, x` = move.
    pub const M_V8MIN: u64 = 4;

    // Input muxes.
    pub const R0: u64 = 0;
    pub const R1: u64 = 1;
    pub const R2: u64 = 2;
    pub const R3: u64 = 3;
    pub const R4: u64 = 4;
    pub const R5: u64 = 5;
    /// Register file A (`raddr_a`).
    pub const RA: u64 = 6;

    // Write addresses.
    pub const W_R0: u64 = 32;
    pub const W_R1: u64 = 33;
    pub const W_R2: u64 = 34;
    pub const W_R3: u64 = 35;
    pub const W_NOP: u64 = 39;
    pub const W_TLB_COLOR_ALL: u64 = 46;
    pub const W_TMU0_S: u64 = 56;
    pub const W_TMU0_T: u64 = 57;

    // Read addresses.
    pub const RD_UNIFORM: u64 = 32;
    pub const RD_VARYING: u64 = 35;
    pub const RD_NOP: u64 = 39;

    const COND_NEVER: u64 = 0;
    const COND_ALWAYS: u64 = 1;

    /// One ALU half: `(op, waddr, mux_a, mux_b)`.
    #[derive(Clone, Copy)]
    pub struct Op {
        pub op: u64,
        pub waddr: u64,
        pub a: u64,
        pub b: u64,
    }

    pub const NOP_OP: Op = Op {
        op: 0,
        waddr: W_NOP,
        a: 0,
        b: 0,
    };

    pub const fn op(op: u64, waddr: u64, a: u64, b: u64) -> Op {
        Op { op, waddr, a, b }
    }

    /// Full ALU instruction: add half, mul half, signal and register-file A read address.
    pub const fn alu(sig: u64, add: Op, mul: Op, raddr_a: u64) -> u64 {
        let cond_add = if add.op == 0 { COND_NEVER } else { COND_ALWAYS };
        let cond_mul = if mul.op == 0 { COND_NEVER } else { COND_ALWAYS };
        (sig << 60)
            | (cond_add << 49)
            | (cond_mul << 46)
            | (add.waddr << 38)
            | (mul.waddr << 32)
            | (mul.op << 29)
            | (add.op << 24)
            | (raddr_a << 18)
            | (RD_NOP << 12)
            | (add.a << 9)
            | (add.b << 6)
            | (mul.a << 3)
            | mul.b
    }

    /// `nop` carrying signal `sig`.
    pub const fn nop(sig: u64) -> u64 {
        alu(sig, NOP_OP, NOP_OP, RD_NOP)
    }

    /// Add-pipe only instruction.
    pub const fn add(sig: u64, op: u64, waddr: u64, a: u64, b: u64, raddr_a: u64) -> u64 {
        alu(sig, Op { op, waddr, a, b }, NOP_OP, raddr_a)
    }

    /// `ldi waddr, value` (add-pipe write, always).
    pub const fn ldi(waddr: u64, value: u32) -> u64 {
        (SIG_LOAD_IMM << 60)
            | (COND_ALWAYS << 49)
            | (COND_NEVER << 46)
            | (waddr << 38)
            | (W_NOP << 32)
            | value as u64
    }

    /// Shared prologue: interpolate `s` (`r0`) and `t` (`r1`) and issue the TMU0 lookup
    /// (`t` first, writing `s` starts it); the TMU reads its `P0`/`P1` config from the
    /// uniform stream. The scoreboard wait is issued early, as in the Raspberry Pi
    /// bare-metal reference shaders.
    const PROLOGUE: [u64; 5] = [
        // or r0, vary, vary
        add(SIG_NONE, A_OR, W_R0, RA, RA, RD_VARYING),
        // fadd r0, r0, r5 ; mov r1, vary
        alu(
            SIG_NONE,
            op(A_FADD, W_R0, R0, R5),
            op(M_V8MIN, W_R1, RA, RA),
            RD_VARYING,
        ),
        // fadd r1, r1, r5 ; sbwait
        add(SIG_WAIT_SCOREBOARD, A_FADD, W_R1, R1, R5, RD_NOP),
        add(SIG_NONE, A_OR, W_TMU0_T, R1, R1, RD_NOP),
        add(SIG_NONE, A_OR, W_TMU0_S, R0, R0, RD_NOP),
    ];

    /// Thread end: `thrend`, two delay slots, scoreboard unlock on the last one.
    const EPILOGUE: [u64; 2] = [nop(SIG_NONE), nop(SIG_SCOREBOARD_UNLOCK)];

    /// `r2` = layer colour multiplier (third uniform, after the TMU's `P0` / `P1`).
    const LOAD_MODULATE: u64 = add(SIG_NONE, A_OR, W_R2, RA, RA, RD_UNIFORM);
    /// `r0` = texel * multiplier.
    const MODULATE: u64 = alu(SIG_NONE, NOP_OP, op(M_V8MULD, W_R0, R4, R2), RD_NOP);

    /// Colour written by [`FLAT`].
    pub const FLAT_COLOR: u32 = 0xFF3C_A55A;

    /// Constant colour, no varyings, uniforms or TMU: tells "QPUs do not run" apart from a
    /// texture problem.
    pub const FLAT: [u64; 6] = [
        nop(SIG_NONE),
        nop(SIG_NONE),
        ldi(W_TLB_COLOR_ALL, FLAT_COLOR),
        nop(SIG_THREAD_END),
        EPILOGUE[0],
        EPILOGUE[1],
    ];

    /// Opaque blit: tile colour = texel * multiplier.
    pub const BLIT: [u64; 11] = [
        PROLOGUE[0],
        PROLOGUE[1],
        PROLOGUE[2],
        PROLOGUE[3],
        PROLOGUE[4],
        LOAD_MODULATE,
        nop(SIG_LOAD_TMU0),
        MODULATE,
        // or tlb_color_all, r0, r0 ; thrend
        add(SIG_THREAD_END, A_OR, W_TLB_COLOR_ALL, R0, R0, RD_NOP),
        EPILOGUE[0],
        EPILOGUE[1],
    ];

    /// Premultiplied-alpha "over" of `src` = texel * multiplier:
    /// `out = src + dst * (255 - src.a) / 255` per byte (`v8muld`, saturating `v8adds`),
    /// `dst` read from the tile buffer (`loadc`).
    pub const BLEND: [u64; 18] = [
        PROLOGUE[0],
        PROLOGUE[1],
        PROLOGUE[2],
        PROLOGUE[3],
        PROLOGUE[4],
        LOAD_MODULATE,
        ldi(W_R3, 24),
        nop(SIG_LOAD_TMU0),
        MODULATE,
        ldi(W_R2, 0x0001_0101),
        // r1 = src.a
        add(SIG_NONE, A_SHR, W_R1, R0, R3, RD_NOP),
        // r3 = a << 24 ; r1 = a * 0x010101
        alu(
            SIG_NONE,
            op(A_SHL, W_R3, R1, R3),
            op(M_MUL24, W_R1, R1, R2),
            RD_NOP,
        ),
        // r1 = a replicated to all four bytes
        add(SIG_NONE, A_OR, W_R1, R1, R3, RD_NOP),
        // r1 = 255 - a per byte ; loadc (r4 = dst)
        add(SIG_COLOR_LOAD, A_NOT, W_R1, R1, R1, RD_NOP),
        // r1 = dst * (255 - a) / 255
        alu(SIG_NONE, NOP_OP, op(M_V8MULD, W_R1, R4, R1), RD_NOP),
        // tlb_color_all = src + r1 (saturating) ; thrend
        add(SIG_THREAD_END, A_V8ADDS, W_TLB_COLOR_ALL, R0, R1, RD_NOP),
        EPILOGUE[0],
        EPILOGUE[1],
    ];

    /// CPU reference for one [`BLEND`] pixel (rounding of `v8muld` may differ by 1).
    pub fn blend_ref(src: u32, dst: u32) -> u32 {
        let inv = 255 - (src >> 24);
        let mut out = 0u32;
        for shift in [0, 8, 16, 24] {
            let s = (src >> shift) & 0xFF;
            let d = (dst >> shift) & 0xFF;
            let v = (s + (d * inv + 127) / 255).min(255);
            out |= v << shift;
        }
        out
    }

    /// `true` when every byte of `a` and `b` differs by at most `tol`.
    pub fn close(a: u32, b: u32, tol: u32) -> bool {
        [0, 8, 16, 24]
            .iter()
            .all(|s| ((a >> s) & 0xFF).abs_diff((b >> s) & 0xFF) <= tol)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEM: cl::BinMemory = cl::BinMemory {
        tile_alloc_bus: 0xC000_4000,
        tile_alloc_size: 0x4000,
        tile_state_bus: 0xC000_3000,
    };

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
        let n = cl::bin_empty(&mut buf, 208, 150, &MEM).unwrap();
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
        assert!(cl::bin_empty(&mut tiny[..10], 64, 64, &MEM).is_none());
    }

    #[test]
    fn qpu_matches_reference_encodings() {
        // Raspberry Pi bare-metal reference words (high, low).
        let w = |hi: u64, lo: u64| (hi << 32) | lo;
        assert_eq!(qpu::nop(qpu::SIG_NONE), w(0x1000_09E7, 0x009E_7000));
        assert_eq!(qpu::nop(qpu::SIG_THREAD_END), w(0x3000_09E7, 0x009E_7000));
        assert_eq!(
            qpu::nop(qpu::SIG_SCOREBOARD_UNLOCK),
            w(0x5000_09E7, 0x009E_7000)
        );
        // ldi tlb_colour_all, 0xFFFFFFFF
        assert_eq!(
            qpu::ldi(qpu::W_TLB_COLOR_ALL, 0xFFFF_FFFF),
            w(0xE002_0BA7, 0xFFFF_FFFF)
        );
        // fadd r0, r0, r5 ; mov r1, vary ; sbwait  -> high 0x4002_4821, low 0x818E_7176
        // (the reference reads the varying through raddr_a with v8min in the mul pipe; this
        // is PROLOGUE[1] plus the scoreboard-wait signal).
        let inst = qpu::alu(
            qpu::SIG_WAIT_SCOREBOARD,
            qpu::op(qpu::A_FADD, qpu::W_R0, qpu::R0, qpu::R5),
            qpu::op(qpu::M_V8MIN, qpu::W_R1, qpu::RA, qpu::RA),
            qpu::RD_VARYING,
        );
        assert_eq!(inst >> 32, 0x4002_4821);
        assert_eq!(inst & 0xFFFF_FFFF, 0x818E_7176);
    }

    #[test]
    fn shaders_end_correctly() {
        for prog in [&qpu::BLIT[..], &qpu::BLEND[..]] {
            let n = prog.len();
            assert_eq!(prog[n - 3] >> 60, qpu::SIG_THREAD_END);
            assert_eq!(prog[n - 2], qpu::nop(qpu::SIG_NONE));
            assert_eq!(prog[n - 1], qpu::nop(qpu::SIG_SCOREBOARD_UNLOCK));
            // Exactly one thread end; the only scoreboard wait is not in the first two.
            assert!(prog[..2].iter().all(|i| *i >> 60 != 4));
            assert_eq!(prog.iter().filter(|i| *i >> 60 == 3).count(), 1);
            assert_eq!(prog.iter().filter(|i| *i >> 60 == 4).count(), 1);
        }
    }

    #[test]
    fn blend_reference() {
        // Opaque source wins, transparent source keeps destination.
        assert_eq!(qpu::blend_ref(0xFF10_2030, 0xFFAA_BBCC), 0xFF10_2030);
        assert_eq!(qpu::blend_ref(0, 0xFFAA_BBCC), 0xFFAA_BBCC);
        // 50% premultiplied white over black-opaque.
        assert_eq!(qpu::blend_ref(0x8080_8080, 0xFF00_0000), 0xFF80_8080);
        assert!(qpu::close(0x0102_0304, 0x0203_0405, 1));
        assert!(!qpu::close(0x0102_0304, 0x0102_0306, 1));
    }

    #[test]
    fn nv_record_vertex_and_texture() {
        let r = nv::record(0xC000_1800, 0xC000_1900, 0xC000_1A00, 2);
        assert_eq!(&r[..4], &[nv::FS_SINGLE_THREADED, 20, 0, 2]);
        assert_eq!(&r[4..8], &0xC000_1800u32.to_le_bytes());
        let v = nv::vertex(40, 30, 1.0, 0.5);
        assert_eq!(&v[0..2], &640i16.to_le_bytes());
        assert_eq!(&v[2..4], &480i16.to_le_bytes());
        assert_eq!(&v[12..16], &1.0f32.to_le_bytes());
        assert_eq!(&v[16..20], &0.5f32.to_le_bytes());
        let (p0, p1) = nv::tex_params(0xC000_C000, 64, 32).unwrap();
        assert_eq!(p0, 0xC000_C000);
        assert_eq!(p1, (1 << 31) | (32 << 20) | (64 << 8) | 0x95);
        assert!(nv::tex_params(0xC000_C100, 64, 64).is_none());
    }

    #[test]
    fn bin_quads_layout() {
        let mut buf = [0u8; 256];
        let n = cl::bin_quads(&mut buf, 208, 150, &MEM, 0xC000_1980, 2).unwrap();
        assert_eq!(buf[17], cl::CLIP_WINDOW);
        assert_eq!(&buf[22..26], &[208, 0, 150, 0]);
        assert_eq!(&buf[26..30], &[cl::CONFIGURATION_BITS, 0x03, 0x70, 0]);
        assert_eq!(buf[30], cl::VIEWPORT_OFFSET);
        for (i, at) in [35usize, 50].into_iter().enumerate() {
            assert_eq!(buf[at], cl::NV_SHADER_STATE);
            let rec = 0xC000_1980u32 + 16 * i as u32;
            assert_eq!(&buf[at + 1..at + 5], &rec.to_le_bytes());
            assert_eq!(&buf[at + 5..at + 7], &[cl::GL_ARRAY_PRIMITIVE, 4]);
            assert_eq!(&buf[at + 7..at + 11], &6u32.to_le_bytes());
        }
        assert_eq!(buf[n - 1], cl::FLUSH);
        assert_eq!(n, 35 + 2 * 15 + 1);
        assert!(cl::bin_quads(&mut buf, 208, 150, &MEM, 0xC000_1988, 1).is_none());
    }

    #[test]
    fn damage_renders_only_its_tiles() {
        use cl::TileRect;
        let rect = |x0, y0, x1, y1| TileRect { x0, y0, x1, y1 };
        assert_eq!(TileRect::full(640, 480), rect(0, 0, 10, 8));
        let cover = |d| TileRect::covering(d, 640, 480);
        assert_eq!(cover([0, 0, 0, 0]), Some(rect(0, 0, 10, 8)));
        assert_eq!(cover([63, 64, 2, 64]), Some(rect(0, 1, 2, 2)));
        assert_eq!(cover([600, 470, 500, 500]), Some(rect(9, 7, 10, 8)));
        assert_eq!(cover([640, 0, 8, 8]), None);

        let mut buf = [0u8; 256];
        let area = rect(1, 2, 3, 3);
        let n = cl::render_tiles(&mut buf, 0, 640, 480, 0, Some(0x1000), area).unwrap();
        assert_eq!(n, 35 + 2 * 9);
        assert_eq!(&buf[35..38], &[cl::TILE_COORDINATES, 1, 2]);
        // Tile lists are indexed by the position in the whole frame.
        assert_eq!(&buf[39..43], &(0x1000u32 + 21 * 32).to_le_bytes());
        assert_eq!(buf[n - 1], cl::STORE_MS_TILE_BUFFER_AND_EOF);
        let outside = rect(0, 0, 11, 1);
        assert!(cl::render_tiles(&mut buf, 0, 640, 480, 0, None, outside).is_none());
    }

    #[test]
    fn modulate_scales_colour_and_alpha() {
        assert_eq!(modulate(100, 255), 0xFFFF_FFFF);
        assert_eq!(modulate(50, 255), 0xFF80_8080);
        assert_eq!(modulate(0, 255), modulate(20, 255));
        assert_eq!(modulate(100, 128), 0x8080_8080);
    }

    #[test]
    fn packet_fits_ipc() {
        assert!(core::mem::size_of::<GpuInfoPacket>() <= crate::IPC_MAX_DATA);
        assert!(core::mem::size_of::<GpuComposePacket>() <= crate::IPC_MAX_DATA);
        assert_eq!(core::mem::size_of::<GpuLayer>(), 16);
    }
}
