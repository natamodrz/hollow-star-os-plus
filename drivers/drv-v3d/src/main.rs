#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Userspace (`EL0`) VideoCore IV GPU server (`svc.gpu`) — TBA-2 stages 1–2.3b.
//!
//! 1. Asks `drv-fb` (owner of the firmware mailbox) to power and clock the V3D block
//!    (`MSG_FB_V3D_POWER`).
//! 2. Only if the firmware confirmed it, reads `V3D_IDENT0..1` and decodes the GPU layout
//!    (slices, QPUs, TMUs, VPM) with [`delta_abi::gpu::decode_ident`]. Registers are never
//!    touched while the block may be powered off.
//! 3. TBA-2.2: gets a contiguous VideoCore memory pool from the firmware
//!    (`MSG_FB_GPU_MEM_ALLOC`), maps it (`MapGpuMem`) and runs two self-tests built with
//!    [`delta_abi::gpu::cl`]:
//!    - **hardware fill:** a render-only control list ("clear + store tile buffer") fills a
//!      test surface; every pixel and the guard area behind it are checked against the CPU
//!      reference, then GPU and CPU fill times are measured;
//!    - **bin → render pipeline:** an empty binning pass (`CT0`, tile allocation + tile state
//!      memory) followed by a rendering pass that branches into the per-tile lists.
//! 4. TBA-2.3: draws quads through an NV shader state with the QPU fragment shaders
//!    [`qpu::FLAT`], [`qpu::BLIT`] and [`qpu::BLEND`] and checks every pixel against the CPU.
//!    The first failure is kept in [`GpuInfoPacket::fault`] for the Diagnostics screen.
//! 5. TBA-2.3b: if all of that matched, reports [`RENDERER_V3D`] and serves
//!    `MSG_GPU_COMPOSE`: shared surfaces are textures, the target is the `drv-fb` framebuffer.
//!    Any failed job switches back to [`RENDERER_CPU`] for good. QEMU `raspi3b` has no V3D, so
//!    it reports `present = 0` there and never allocates GPU memory.

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};

use libdelta::delta_abi::gpu::{
    FAULT_STAGE_BIN, FAULT_STAGE_PIXELS, FAULT_STAGE_RENDER, FAULT_TEST_BLEND, FAULT_TEST_BLIT,
    FAULT_TEST_COMPOSE, FAULT_TEST_FLAT, GPU_LAYER_BLEND, GPU_MAX_LAYERS, GPU_TEST_CL_ERROR,
    GPU_TEST_MISMATCH, GPU_TEST_NO_MEMORY, GPU_TEST_NOT_RUN, GPU_TEST_OK, GPU_TEST_TIMEOUT,
    GpuComposePacket, GpuInfoPacket, MSG_GPU_ACK, MSG_GPU_COMPOSE, MSG_GPU_INFO, RENDERER_CPU,
    RENDERER_V3D, V3D_IDENT0, V3D_IDENT1, cl, decode_ident, fault_stage_name, fault_test_name,
    modulate, nv, qpu, reg, renderer_name, test_status_name,
};
use libdelta::delta_abi::{
    FbPacket, IpcMessage, MSG_FB_ACK, MSG_FB_GPU_MEM_ALLOC, MSG_FB_GPU_TARGET, MSG_FB_V3D_POWER,
    SVC_FB, SVC_GPU, errno, pack_msg, unpack_msg,
};

/// GPU memory pool layout (offsets into one contiguous firmware allocation).
const POOL_BYTES: u32 = 0x5_4000;
const BIN_CL: u32 = 0x0_0000;
const RENDER_CL: u32 = 0x0_1000;
/// Rendering control-list slot (240 tiles of the largest mode take 2195 bytes).
const RENDER_CL_BYTES: usize = 0x1000;
/// Fragment shaders, one [`SHADER_SLOT`] each (8-byte aligned), in `SHADERS` order.
const SHADER: u32 = 0x0_2000;
const SHADER_SLOT: u32 = 0x100;
/// Per quad: uniforms (TMU `P0`, `P1`, colour multiplier), NV shader state record and vertices.
const UNIFORMS: u32 = 0x0_2400;
const NV_RECORDS: u32 = 0x0_2480;
const VERTICES: u32 = 0x0_2800;
const VERTICES_SLOT: u32 = 0x80;
const TILE_STATE: u32 = 0x0_3000;
const TILE_ALLOC: u32 = 0x0_6000;
const TILE_ALLOC_BYTES: u32 = 0x1_0000;
const OVERFLOW: u32 = 0x1_6000;
const OVERFLOW_BYTES: u32 = 0x8000;
/// Source texture for the shader tests (4 KiB aligned, 64 × 64 RGBA32R).
const TEXTURE: u32 = 0x1_E000;
const TEX_SIDE: u32 = 64;
/// Where the test quad lands in the test frame (spans 2 × 2 tiles).
const QUAD_X: u32 = 40;
const QUAD_Y: u32 = 30;
/// Frame colour around (and under) the test quad.
const BACKDROP: u32 = 0xFF20_4060;
const SURFACE: u32 = 0x2_2000;
/// Surface region: 256 × 192 RGBA8888 pixels.
const SURFACE_W: u32 = 256;
const SURFACE_H: u32 = 192;
const SURFACE_WORDS: usize = (SURFACE_W * SURFACE_H) as usize;
/// Self-test frame: clipped on both axes (not a multiple of the 64-pixel tile).
const TEST_W: u32 = 208;
const TEST_H: u32 = 150;
const GUARD: u32 = 0xDEAD_BEEF;
/// Control-list job time limit.
const JOB_TIMEOUT_MS: u64 = 100;
/// Repetitions for the GPU / CPU fill timing.
const GPU_TIMING_RUNS: u32 = 64;
const CPU_TIMING_RUNS: u32 = 8;
/// Largest display mode `drv-fb` offers.
const MAX_W: u32 = 1280;
const MAX_H: u32 = 720;

const SHADERS: [&[u64]; 3] = [&qpu::FLAT, &qpu::BLIT, &qpu::BLEND];
const SH_FLAT: usize = 0;
const SH_BLIT: usize = 1;
const SH_BLEND: usize = 2;

const _: () = assert!(SURFACE + SURFACE_W * SURFACE_H * 4 <= POOL_BYTES);
const _: () = assert!(OVERFLOW + OVERFLOW_BYTES <= TEXTURE);
const _: () = assert!(TEXTURE + TEX_SIDE * TEX_SIDE * 4 <= SURFACE);
const _: () = assert!((qpu::BLEND.len() * 8) as u32 <= SHADER_SLOT);
const _: () = assert!(SHADER + SHADERS.len() as u32 * SHADER_SLOT <= UNIFORMS);
const _: () = assert!(UNIFORMS + GPU_MAX_LAYERS as u32 * 16 <= NV_RECORDS);
const _: () = assert!(6 * nv::VERTEX_STRIDE as u32 <= VERTICES_SLOT);
const _: () = assert!(VERTICES + GPU_MAX_LAYERS as u32 * VERTICES_SLOT <= TILE_STATE);
const _: () = assert!(QUAD_X + TEX_SIDE <= TEST_W && QUAD_Y + TEX_SIDE <= TEST_H);
const _: () = assert!(RENDER_CL + RENDER_CL_BYTES as u32 <= SHADER);
const _: () = assert!(cl::bin_sizes(MAX_W, MAX_H).0 <= TILE_ALLOC - TILE_STATE);
const _: () = assert!(cl::bin_sizes(MAX_W, MAX_H).1 <= TILE_ALLOC_BYTES / 2);

/// What went wrong with a GPU job (see [`GpuInfoPacket::fault`]).
struct Fault {
    status: u8,
    stage: u8,
    detail: [u32; 5],
}

impl Fault {
    /// A request the encoders refuse (nothing was started).
    const BAD_LIST: Self = Self {
        status: GPU_TEST_CL_ERROR,
        stage: 0,
        detail: [0; 5],
    };

    fn record(&self, test: u8, info: &mut GpuInfoPacket) {
        info.fault_test = test;
        info.fault_stage = self.stage;
        info.fault = self.detail;
    }
}

/// One textured rectangle of a frame.
#[derive(Clone, Copy, Default)]
struct Quad {
    shader: usize,
    tex_bus: u32,
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    modulate: u32,
}

/// Where a frame is drawn.
struct Target {
    bus: u32,
    w: u32,
    h: u32,
    clear: u32,
    tiles: cl::TileRect,
}

struct V3d {
    regs: usize,
}

impl V3d {
    fn read(&self, off: usize) -> u32 {
        // SAFETY: `regs` is this process's private Device-nGnRnE mapping of the 4 KiB V3D
        // register page (granted via `GetV3dMmioInfo`); it is only used after the firmware
        // powered V3D on, and every offset used is below 4 KiB.
        unsafe { read_volatile((self.regs + off) as *const u32) }
    }

    fn write(&self, off: usize, val: u32) {
        // SAFETY: as in `read`.
        unsafe { write_volatile((self.regs + off) as *mut u32, val) }
    }

    fn reset_thread(&self, cs: usize) {
        self.write(cs, reg::CTCS_RESET);
    }

    /// Runs control list `[start, end)` (bus addresses) on thread `0` (binning) or `1`
    /// (rendering) and waits for its flush / frame counter.
    fn run(&self, thread: usize, start: u32, end: u32) -> Result<(), Fault> {
        let (cs, ca, ea, counter) = if thread == 0 {
            (reg::CT0CS, reg::CT0CA, reg::CT0EA, reg::BFC)
        } else {
            (reg::CT1CS, reg::CT1CA, reg::CT1EA, reg::RFC)
        };
        self.reset_thread(cs);
        self.write(counter, 1);
        let base = self.read(counter) & 0xFF;
        self.write(reg::L2CACTL, reg::L2CACTL_L2CCLR);
        self.write(reg::SLCACTL, reg::SLCACTL_CLEAR_ALL);
        dsb();
        self.write(ca, start);
        self.write(ea, end); // starts the thread

        let deadline = libdelta::uptime_ms() + JOB_TIMEOUT_MS;
        loop {
            if (self.read(counter).wrapping_sub(base)) & 0xFF != 0 {
                dsb();
                return Ok(());
            }
            let error = self.read(cs) & reg::CTCS_ERR != 0;
            if error || libdelta::uptime_ms() > deadline {
                let fault = Fault {
                    status: if error {
                        GPU_TEST_CL_ERROR
                    } else {
                        GPU_TEST_TIMEOUT
                    },
                    stage: if thread == 0 {
                        FAULT_STAGE_BIN
                    } else {
                        FAULT_STAGE_RENDER
                    },
                    detail: [
                        self.read(cs),
                        self.read(ca).wrapping_sub(start),
                        self.read(reg::PCS),
                        self.read(reg::ERRSTAT),
                        self.read(reg::DBGE),
                    ],
                };
                self.reset_thread(cs);
                return Err(fault);
            }
            core::hint::spin_loop();
        }
    }
}

/// Contiguous firmware-allocated VideoCore memory, mapped Non-Cacheable.
struct Pool {
    va: usize,
    bus: u32,
}

impl Pool {
    fn bus(&self, off: u32) -> u32 {
        self.bus + off
    }

    fn words(&self, off: u32) -> *mut u32 {
        (self.va + off as usize) as *mut u32
    }

    /// Copies a control list into the pool at `off`.
    fn put(&self, off: u32, bytes: &[u8]) {
        // SAFETY: callers keep `[off, off + bytes.len())` inside the mapped `POOL_BYTES`
        // (control-list slots are 4 KiB+ and lists are built into ≤ `RENDER_CL_BYTES` buffers).
        unsafe {
            core::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                (self.va + off as usize) as *mut u8,
                bytes.len(),
            );
        }
    }

    /// Writes word `i` of the region at `off` (callers keep it inside the pool).
    fn set_word(&self, off: u32, i: usize, value: u32) {
        debug_assert!(off as usize + i * 4 < POOL_BYTES as usize);
        // SAFETY: `off + 4 * i` lies inside the mapped `POOL_BYTES` pool (checked by the
        // callers' const layout asserts and loop bounds).
        unsafe { write_volatile(self.words(off).add(i), value) };
    }

    fn surface_fill(&self, value: u32, words: usize) {
        let p = self.words(SURFACE);
        for i in 0..words.min(SURFACE_WORDS) {
            // SAFETY: `i < SURFACE_WORDS`, inside the surface region of the mapped pool.
            unsafe { write_volatile(p.add(i), value) };
        }
    }

    fn surface_word(&self, i: usize) -> u32 {
        // SAFETY: callers pass `i < SURFACE_WORDS`, inside the mapped surface region.
        unsafe { read_volatile(self.words(SURFACE).add(i)) }
    }

    /// `true` when the `TEST_W` × `TEST_H` frame holds `color` and the rest of the surface
    /// region still holds the guard pattern (nothing written outside the clip).
    fn surface_matches(&self, color: u32) -> bool {
        let frame = (TEST_W * TEST_H) as usize;
        (0..frame).all(|i| self.surface_word(i) == color)
            && (frame..SURFACE_WORDS).all(|i| self.surface_word(i) == GUARD)
    }
}

fn dsb() {
    fence(Ordering::SeqCst);
    #[cfg(target_arch = "aarch64")]
    // SAFETY: a full-system barrier so Non-Cacheable control-list / surface stores reach SDRAM
    // before V3D register writes start a job (and job results are read after it ends).
    unsafe {
        core::arch::asm!("dsb sy", options(nostack, preserves_flags));
    }
}

fn fb_call(fb: usize, tag: u64, pkt: &FbPacket) -> Option<FbPacket> {
    let req = pack_msg(tag, pkt);
    let mut reply = IpcMessage::new(0);
    libdelta::port_call(fb, &req, &mut reply).ok()?;
    if reply.tag != MSG_FB_ACK {
        return None;
    }
    unpack_msg::<FbPacket>(&reply)
}

/// Requests V3D power from `drv-fb`; `Some(clock_mhz)` when the firmware turned it on.
fn power_on(fb: usize) -> Option<u16> {
    let pkt = fb_call(fb, MSG_FB_V3D_POWER, &FbPacket::empty())?;
    (pkt.status == 0).then(|| pkt.width.min(u32::from(u16::MAX)) as u16)
}

/// Allocates and maps the GPU memory pool.
fn alloc_pool(fb: usize) -> Option<Pool> {
    let mut req = FbPacket::empty();
    req.shm_bytes = POOL_BYTES;
    req.pitch = 4096;
    let pkt = fb_call(fb, MSG_FB_GPU_MEM_ALLOC, &req)?;
    if pkt.status != 0 || pkt.width == 0 {
        return None;
    }
    let bus = pkt.width;
    let phys = (bus & 0x3FFF_FFFF) as usize;
    let va = libdelta::map_gpu_mem(phys, POOL_BYTES as usize).ok()?;
    Some(Pool { va, bus })
}

fn bin_memory(pool: &Pool) -> cl::BinMemory {
    cl::BinMemory {
        tile_alloc_bus: pool.bus(TILE_ALLOC),
        tile_alloc_size: TILE_ALLOC_BYTES,
        tile_state_bus: pool.bus(TILE_STATE),
    }
}

/// Builds and runs a fill of the `width` × `height` frame at the surface; `tile_lists` makes
/// it branch into binned tile lists. Returns a `GPU_TEST_*` status.
fn gpu_fill(gpu: &V3d, pool: &Pool, w: u32, h: u32, color: u32, tile_lists: Option<u32>) -> u8 {
    let mut buf = [0u8; 256];
    let Some(len) = cl::render_fill(&mut buf, pool.bus(SURFACE), w, h, color, tile_lists) else {
        return GPU_TEST_CL_ERROR;
    };
    pool.put(RENDER_CL, &buf[..len]);
    gpu.run(1, pool.bus(RENDER_CL), pool.bus(RENDER_CL) + len as u32)
        .map_or_else(|f| f.status, |()| GPU_TEST_OK)
}

/// Runs the binning control list `list` (tile lists end up at `TILE_ALLOC`).
fn run_bin(gpu: &V3d, pool: &Pool, list: &[u8]) -> Result<(), Fault> {
    pool.put(BIN_CL, list);
    gpu.write(reg::BPOA, pool.bus(OVERFLOW));
    gpu.write(reg::BPOS, OVERFLOW_BYTES);
    gpu.run(0, pool.bus(BIN_CL), pool.bus(BIN_CL) + list.len() as u32)
}

/// Draws `quads` (at most [`GPU_MAX_LAYERS`]) bottom to top over the target's clear colour.
fn draw(gpu: &V3d, pool: &Pool, target: &Target, quads: &[Quad]) -> Result<(), Fault> {
    for (i, q) in quads.iter().enumerate() {
        let i = i as u32;
        let (uniforms, vertices) = (UNIFORMS + i * 16, VERTICES + i * VERTICES_SLOT);
        let mut varyings = 0;
        if q.shader != SH_FLAT {
            varyings = 2;
            let (p0, p1) = nv::tex_params(q.tex_bus, q.w, q.h).ok_or(Fault::BAD_LIST)?;
            pool.set_word(uniforms, 0, p0);
            pool.set_word(uniforms, 1, p1);
            pool.set_word(uniforms, 2, q.modulate);
        }
        pool.put(
            NV_RECORDS + i * nv::RECORD_BYTES as u32,
            &nv::record(
                pool.bus(SHADER + q.shader as u32 * SHADER_SLOT),
                pool.bus(uniforms),
                pool.bus(vertices),
                varyings,
            ),
        );
        let corners = nv::quad(q.x, q.y, q.w as i32, q.h as i32);
        for (k, v) in corners.iter().enumerate() {
            pool.put(vertices + (k * nv::VERTEX_STRIDE) as u32, v);
        }
    }

    let mut list = [0u8; RENDER_CL_BYTES];
    let (w, h) = (target.w, target.h);
    let records = pool.bus(NV_RECORDS);
    let n = cl::bin_quads(
        &mut list,
        w,
        h,
        &bin_memory(pool),
        records,
        quads.len() as u32,
    )
    .ok_or(Fault::BAD_LIST)?;
    run_bin(gpu, pool, &list[..n])?;

    let n = cl::render_tiles(
        &mut list,
        target.bus,
        w,
        h,
        target.clear,
        Some(pool.bus(TILE_ALLOC)),
        target.tiles,
    )
    .ok_or(Fault::BAD_LIST)?;
    pool.put(RENDER_CL, &list[..n]);
    gpu.run(1, pool.bus(RENDER_CL), pool.bus(RENDER_CL) + n as u32)
}

/// Hardware fill self-test + timing. Returns `(status, gpu_us, cpu_us)`.
fn fill_test(gpu: &V3d, pool: &Pool) -> (u8, u32, u32) {
    const COLOR: u32 = 0xFF2E_86C1;
    pool.surface_fill(GUARD, SURFACE_WORDS);
    dsb();
    let status = gpu_fill(gpu, pool, TEST_W, TEST_H, COLOR, None);
    if status != GPU_TEST_OK {
        return (status, 0, 0);
    }
    if !pool.surface_matches(COLOR) {
        return (GPU_TEST_MISMATCH, 0, 0);
    }

    // Timing over the whole surface region (12 tiles).
    let t0 = libdelta::uptime_ms();
    for i in 0..GPU_TIMING_RUNS {
        if gpu_fill(gpu, pool, SURFACE_W, SURFACE_H, 0xFF00_0000 | i, None) != GPU_TEST_OK {
            return (GPU_TEST_TIMEOUT, 0, 0);
        }
    }
    let gpu_ms = libdelta::uptime_ms() - t0;
    let t1 = libdelta::uptime_ms();
    for i in 0..CPU_TIMING_RUNS {
        pool.surface_fill(0xFF00_0000 | i, SURFACE_WORDS);
    }
    let cpu_ms = libdelta::uptime_ms() - t1;
    let per_run = |ms: u64, runs: u32| (ms * 1000 / u64::from(runs)).max(1) as u32;
    (
        GPU_TEST_OK,
        per_run(gpu_ms, GPU_TIMING_RUNS),
        per_run(cpu_ms, CPU_TIMING_RUNS),
    )
}

/// Empty binning pass followed by a rendering pass through the binned tile lists.
fn pipeline_test(gpu: &V3d, pool: &Pool) -> u8 {
    const COLOR: u32 = 0xFFF4_B41A;
    let mut buf = [0u8; 64];
    let Some(len) = cl::bin_empty(&mut buf, TEST_W, TEST_H, &bin_memory(pool)) else {
        return GPU_TEST_CL_ERROR;
    };
    if let Err(f) = run_bin(gpu, pool, &buf[..len]) {
        return f.status;
    }

    pool.surface_fill(GUARD, SURFACE_WORDS);
    dsb();
    let status = gpu_fill(gpu, pool, TEST_W, TEST_H, COLOR, Some(pool.bus(TILE_ALLOC)));
    if status != GPU_TEST_OK {
        return status;
    }
    if pool.surface_matches(COLOR) {
        GPU_TEST_OK
    } else {
        GPU_TEST_MISMATCH
    }
}

/// Source texel `(i, j)` of the shader tests: opaque gradient, or premultiplied alpha that
/// rises left to right (`a = 4 * i`, colour channels never above `a`).
fn texel(i: u32, j: u32, blend: bool) -> u32 {
    if blend {
        let a = 4 * i;
        (a << 24) | (a << 16) | ((a / 2) << 8) | (a * j / TEX_SIDE)
    } else {
        0xFF00_0000 | ((4 * i) << 16) | ((4 * j) << 8) | ((2 * (i + j)) & 0xFF)
    }
}

/// Draws the 64 × 64 test quad with `shader` and compares the whole frame with the CPU.
fn quad_test(gpu: &V3d, pool: &Pool, shader: usize) -> Result<(), Fault> {
    let blend = shader == SH_BLEND;
    for j in 0..TEX_SIDE {
        for i in 0..TEX_SIDE {
            pool.set_word(TEXTURE, (j * TEX_SIDE + i) as usize, texel(i, j, blend));
        }
    }
    pool.surface_fill(GUARD, SURFACE_WORDS);

    let target = Target {
        bus: pool.bus(SURFACE),
        w: TEST_W,
        h: TEST_H,
        clear: BACKDROP,
        tiles: cl::TileRect::full(TEST_W, TEST_H),
    };
    let quad = Quad {
        shader,
        tex_bus: pool.bus(TEXTURE),
        w: TEX_SIDE,
        h: TEX_SIDE,
        x: QUAD_X as i32,
        y: QUAD_Y as i32,
        modulate: modulate(100, 255),
    };
    draw(gpu, pool, &target, &[quad])?;

    for i in 0..SURFACE_WORDS {
        let (x, y) = (i as u32 % TEST_W, i as u32 / TEST_W);
        let inside =
            (QUAD_X..QUAD_X + TEX_SIDE).contains(&x) && (QUAD_Y..QUAD_Y + TEX_SIDE).contains(&y);
        let want = if y >= TEST_H {
            GUARD
        } else if !inside {
            BACKDROP
        } else if shader == SH_FLAT {
            qpu::FLAT_COLOR
        } else {
            let src = texel(x - QUAD_X, y - QUAD_Y, blend);
            if blend {
                qpu::blend_ref(src, BACKDROP)
            } else {
                src
            }
        };
        let got = pool.surface_word(i);
        if !qpu::close(got, want, u32::from(blend && inside)) {
            return Err(Fault {
                status: GPU_TEST_MISMATCH,
                stage: FAULT_STAGE_PIXELS,
                detail: [x | (y << 16), got, want, 0, 0],
            });
        }
    }
    Ok(())
}

/// Runs the shader tests in order of complexity; a hung GPU stays hung, so the first failure
/// ends them. Returns `true` when all of them matched.
fn shader_tests(gpu: &V3d, pool: &Pool, info: &mut GpuInfoPacket) -> bool {
    for (slot, prog) in SHADERS.iter().enumerate() {
        for (k, inst) in prog.iter().enumerate() {
            let off = SHADER + slot as u32 * SHADER_SLOT;
            pool.set_word(off, 2 * k, *inst as u32);
            pool.set_word(off, 2 * k + 1, (*inst >> 32) as u32);
        }
    }
    for (shader, test) in [
        (SH_FLAT, FAULT_TEST_FLAT),
        (SH_BLIT, FAULT_TEST_BLIT),
        (SH_BLEND, FAULT_TEST_BLEND),
    ] {
        let result = quad_test(gpu, pool, shader);
        let status = result.as_ref().map_or_else(|f| f.status, |()| GPU_TEST_OK);
        match shader {
            SH_BLEND => info.blend_status = status,
            // A failing flat quad is reported as the blit result (`fault_test` tells them apart).
            _ => info.blit_status = status,
        }
        if let Err(f) = result {
            f.record(test, info);
            return false;
        }
    }
    true
}

/// Runs every self-test; returns the memory pool when the GPU may compose the desktop.
fn self_test(gpu: &V3d, fb: usize, info: &mut GpuInfoPacket) -> Option<Pool> {
    gpu.write(reg::INTDIS, 0xF);
    gpu.write(reg::INTCTL, 0xF);
    let Some(pool) = alloc_pool(fb) else {
        info.fill_status = GPU_TEST_NO_MEMORY;
        return None;
    };
    info.gpu_mem_kib = POOL_BYTES / 1024;
    let (status, gpu_us, cpu_us) = fill_test(gpu, &pool);
    info.fill_status = status;
    info.fill_us = gpu_us;
    info.cpu_fill_us = cpu_us;
    if status != GPU_TEST_OK {
        return None;
    }
    info.pipeline_status = pipeline_test(gpu, &pool);
    if info.pipeline_status != GPU_TEST_OK || !shader_tests(gpu, &pool, info) {
        return None;
    }
    info.renderer = RENDERER_V3D;
    Some(pool)
}

/// Serves one `MSG_GPU_COMPOSE`; a failed GPU job disables GPU composition for good.
fn compose(
    gpu: &V3d,
    pool: &Pool,
    fb: usize,
    req: &GpuComposePacket,
    info: &mut GpuInfoPacket,
) -> Result<(), isize> {
    let count = usize::from(req.count);
    if count == 0 || count > GPU_MAX_LAYERS {
        return Err(errno::EINVAL);
    }
    // Asked every time: the framebuffer moves when the display mode changes.
    let out = fb_call(fb, MSG_FB_GPU_TARGET, &FbPacket::empty())
        .filter(|p| p.status == 0)
        .ok_or(errno::ENODEV)?;
    let (w, h) = (u32::from(req.width), u32::from(req.height));
    if (out.width, out.height) != (w, h) || out.pitch != w * 4 || w > MAX_W || h > MAX_H {
        return Err(errno::EINVAL);
    }
    let Some(tiles) = cl::TileRect::covering(req.dirty, w, h) else {
        return Ok(());
    };

    let mut quads = [Quad::default(); GPU_MAX_LAYERS];
    for (quad, layer) in quads.iter_mut().zip(&req.layers[..count]) {
        let (lw, lh) = (u32::from(layer.w), u32::from(layer.h));
        // Raster textures are read in 4-pixel units.
        if !lw.is_multiple_of(4) {
            return Err(errno::EINVAL);
        }
        let phys = libdelta::gpu_shm_phys(u64::from(layer.shm_id), (lw * lh * 4) as usize)?;
        let blend = layer.flags & GPU_LAYER_BLEND != 0;
        *quad = Quad {
            shader: if blend { SH_BLEND } else { SH_BLIT },
            tex_bus: phys as u32 + out.shm_bytes,
            w: lw,
            h: lh,
            x: i32::from(layer.x),
            y: i32::from(layer.y),
            modulate: modulate(req.brightness, if blend { layer.opacity } else { 255 }),
        };
    }
    let target = Target {
        bus: out.shm_id as u32,
        w,
        h,
        clear: 0xFF00_0000,
        tiles,
    };
    draw(gpu, pool, &target, &quads[..count]).map_err(|f| {
        if f.stage != 0 {
            f.record(FAULT_TEST_COMPOSE, info);
            info.renderer = RENDERER_CPU;
            libdelta::print("[el0/drv-v3d] GPU job failed - back to the CPU renderer\n");
        }
        errno::EIO
    })
}

fn push_dec(buf: &mut [u8], n: &mut usize, mut v: u32) {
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
    push(buf, n, &tmp[i..]);
}

fn push_hex(buf: &mut [u8], n: &mut usize, v: u32) {
    for shift in (0..8).rev() {
        push(
            buf,
            n,
            &[b"0123456789ABCDEF"[(v >> (shift * 4)) as usize & 0xF]],
        );
    }
}

fn push(buf: &mut [u8], n: &mut usize, bytes: &[u8]) {
    let k = bytes.len().min(buf.len() - *n);
    buf[*n..*n + k].copy_from_slice(&bytes[..k]);
    *n += k;
}

fn print(buf: &[u8]) {
    libdelta::print(core::str::from_utf8(buf).unwrap_or("[el0/drv-v3d] ?\n"));
}

fn log_info(info: &GpuInfoPacket) {
    let mut buf = [0u8; 160];
    let mut n = 0;
    if info.present == 0 {
        push(
            &mut buf,
            &mut n,
            b"[el0/drv-v3d] V3D not available - DWM uses the CPU renderer\n",
        );
        print(&buf[..n]);
        return;
    }
    push(&mut buf, &mut n, b"[el0/drv-v3d] VideoCore IV V3D v");
    push_dec(&mut buf, &mut n, u32::from(info.tech_version));
    push(&mut buf, &mut n, b".");
    push_dec(&mut buf, &mut n, u32::from(info.revision));
    push(&mut buf, &mut n, b": ");
    push_dec(&mut buf, &mut n, u32::from(info.slices));
    push(&mut buf, &mut n, b" slices x ");
    push_dec(&mut buf, &mut n, u32::from(info.qpus_per_slice));
    push(&mut buf, &mut n, b" QPUs, VPM ");
    push_dec(&mut buf, &mut n, u32::from(info.vpm_kib));
    push(&mut buf, &mut n, b" KiB, ");
    push_dec(&mut buf, &mut n, u32::from(info.clock_mhz));
    push(&mut buf, &mut n, b" MHz\n");
    print(&buf[..n]);

    n = 0;
    push(&mut buf, &mut n, b"[el0/drv-v3d] GPU fill ");
    push_dec(&mut buf, &mut n, TEST_W);
    push(&mut buf, &mut n, b"x");
    push_dec(&mut buf, &mut n, TEST_H);
    push(&mut buf, &mut n, b": ");
    push(
        &mut buf,
        &mut n,
        test_status_name(info.fill_status).as_bytes(),
    );
    if info.fill_us != 0 {
        push(&mut buf, &mut n, b" (");
        push_dec(&mut buf, &mut n, SURFACE_W);
        push(&mut buf, &mut n, b"x");
        push_dec(&mut buf, &mut n, SURFACE_H);
        push(&mut buf, &mut n, b": GPU ");
        push_dec(&mut buf, &mut n, info.fill_us);
        push(&mut buf, &mut n, b" us, CPU ");
        push_dec(&mut buf, &mut n, info.cpu_fill_us);
        push(&mut buf, &mut n, b" us)");
    }
    push(&mut buf, &mut n, b"; bin+render: ");
    push(
        &mut buf,
        &mut n,
        test_status_name(info.pipeline_status).as_bytes(),
    );
    push(&mut buf, &mut n, b"\n");
    print(&buf[..n]);

    n = 0;
    push(&mut buf, &mut n, b"[el0/drv-v3d] QPU textured quad: blit ");
    push(
        &mut buf,
        &mut n,
        test_status_name(info.blit_status).as_bytes(),
    );
    push(&mut buf, &mut n, b", alpha blend ");
    push(
        &mut buf,
        &mut n,
        test_status_name(info.blend_status).as_bytes(),
    );
    push(&mut buf, &mut n, b"; renderer: ");
    push(&mut buf, &mut n, renderer_name(info.renderer).as_bytes());
    push(&mut buf, &mut n, b"\n");
    print(&buf[..n]);

    if info.fault_test != 0 {
        n = 0;
        push(&mut buf, &mut n, b"[el0/drv-v3d] fault: ");
        push(
            &mut buf,
            &mut n,
            fault_test_name(info.fault_test).as_bytes(),
        );
        push(&mut buf, &mut n, b"/");
        push(
            &mut buf,
            &mut n,
            fault_stage_name(info.fault_stage).as_bytes(),
        );
        for v in info.fault {
            push(&mut buf, &mut n, b" ");
            push_hex(&mut buf, &mut n, v);
        }
        push(&mut buf, &mut n, b"\n");
        print(&buf[..n]);
    }
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let Ok(mmio) = libdelta::v3d_mmio_info() else {
        return 1;
    };
    let fb = libdelta::wait_for_service(SVC_FB);
    let gpu = V3d {
        regs: mmio.virt_base,
    };

    let mut info = match power_on(fb) {
        Some(clock_mhz) => decode_ident(gpu.read(V3D_IDENT0), gpu.read(V3D_IDENT1))
            .map(|mut i| {
                i.clock_mhz = clock_mhz;
                i
            })
            .unwrap_or_default(),
        None => GpuInfoPacket::default(),
    };
    info.renderer = RENDERER_CPU;
    info.fill_status = GPU_TEST_NOT_RUN;
    info.pipeline_status = GPU_TEST_NOT_RUN;
    info.blit_status = GPU_TEST_NOT_RUN;
    info.blend_status = GPU_TEST_NOT_RUN;
    let pool = if info.present != 0 {
        self_test(&gpu, fb, &mut info)
    } else {
        None
    };
    log_info(&info);

    let Ok(port) = libdelta::port_create(8) else {
        return 2;
    };
    if libdelta::service_register(SVC_GPU, port).is_err() {
        return 3;
    }

    let mut msg = IpcMessage::new(0);
    loop {
        if libdelta::port_recv(port, &mut msg).is_err() {
            libdelta::yield_now();
            continue;
        }
        if msg.reply_port == 0 {
            continue;
        }
        let reply = match msg.tag {
            MSG_GPU_COMPOSE => {
                let mut pkt = unpack_msg::<GpuComposePacket>(&msg).unwrap_or_default();
                let result = match &pool {
                    Some(pool) if info.renderer == RENDERER_V3D => {
                        compose(&gpu, pool, fb, &pkt, &mut info)
                    }
                    _ => Err(errno::ENODEV),
                };
                pkt.status = result.map_or_else(|e| e as i16, |()| 0);
                pack_msg(MSG_GPU_ACK, &pkt)
            }
            MSG_GPU_INFO => pack_msg(MSG_GPU_ACK, &info),
            _ => continue,
        };
        let _ = libdelta::port_reply(msg.reply_port as usize, &reply);
    }
}
