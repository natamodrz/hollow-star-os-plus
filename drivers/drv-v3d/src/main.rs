#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Userspace (`EL0`) VideoCore IV GPU server (`svc.gpu`) — TBA-2 stages 1–2.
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
//! 4. TBA-2.3: draws a textured quad through an NV shader state with the QPU fragment
//!    shaders [`qpu::BLIT`] (opaque) and [`qpu::BLEND`] (premultiplied alpha over the frame
//!    loaded into the tile buffer), sampling a 64 × 64 RGBA32R texture with TMU0, and checks
//!    every pixel against the CPU reference.
//! 5. Serves `MSG_GPU_INFO`. Frames are still composed by the CPU ([`RENDERER_CPU`]) until
//!    surfaces live in GPU memory (TBA-2.3b). QEMU `raspi3b` has no V3D, so it reports
//!    `present = 0` there and never allocates GPU memory.

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};

use libdelta::delta_abi::gpu::{
    GPU_TEST_CL_ERROR, GPU_TEST_MISMATCH, GPU_TEST_NO_MEMORY, GPU_TEST_NOT_RUN, GPU_TEST_OK,
    GPU_TEST_TIMEOUT, GpuInfoPacket, MSG_GPU_ACK, MSG_GPU_INFO, RENDERER_CPU, V3D_IDENT0,
    V3D_IDENT1, cl, decode_ident, nv, qpu, reg, test_status_name,
};
use libdelta::delta_abi::{
    FbPacket, IpcMessage, MSG_FB_ACK, MSG_FB_GPU_MEM_ALLOC, MSG_FB_V3D_POWER, SVC_FB, SVC_GPU,
    pack_msg, unpack_msg,
};

/// GPU memory pool layout (offsets into one contiguous firmware allocation).
const POOL_BYTES: u32 = 256 * 1024;
const BIN_CL: u32 = 0x0_0000;
const RENDER_CL: u32 = 0x0_1000;
/// Rendering control-list slot (the 12-tile compose list is 239 bytes).
const RENDER_CL_BYTES: usize = 1024;
/// Fragment shader code (8-byte aligned), its uniforms (TMU `P0`, `P1`), the NV shader
/// state record (16-byte aligned) and the shaded vertices.
const SHADER: u32 = 0x0_1400;
const SHADER_BYTES: u32 = 0x200;
const UNIFORMS: u32 = 0x0_1600;
const NV_RECORD: u32 = 0x0_1680;
const VERTICES: u32 = 0x0_1700;
const TILE_STATE: u32 = 0x0_3000;
const TILE_ALLOC: u32 = 0x0_4000;
const TILE_ALLOC_BYTES: u32 = 0x4000;
const OVERFLOW: u32 = 0x0_8000;
const OVERFLOW_BYTES: u32 = 0x4000;
/// Source texture for the blit tests (4 KiB aligned, 64 × 64 RGBA32R).
const TEXTURE: u32 = 0x0_C000;
const TEX_SIDE: u32 = 64;
/// Where the textured quad lands in the test frame (spans 2 × 2 tiles).
const QUAD_X: u32 = 40;
const QUAD_Y: u32 = 30;
const SURFACE: u32 = 0x1_0000;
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

const _: () = assert!(SURFACE + SURFACE_W * SURFACE_H * 4 <= POOL_BYTES);
const _: () = assert!(OVERFLOW + OVERFLOW_BYTES <= TEXTURE);
const _: () = assert!(TEXTURE + TEX_SIDE * TEX_SIDE * 4 <= SURFACE);
const _: () = assert!(SHADER + SHADER_BYTES <= UNIFORMS);
const _: () = assert!((qpu::BLEND.len() * 8) as u32 <= SHADER_BYTES);
const _: () = assert!(VERTICES + 6 * nv::VERTEX_STRIDE as u32 <= TILE_STATE);
const _: () = assert!(QUAD_X + TEX_SIDE <= TEST_W && QUAD_Y + TEX_SIDE <= TEST_H);
const _: () = assert!(RENDER_CL + RENDER_CL_BYTES as u32 <= SHADER);
const _: () = assert!(cl::bin_sizes(SURFACE_W, SURFACE_H).0 <= TILE_ALLOC - TILE_STATE);
const _: () = assert!(cl::bin_sizes(SURFACE_W, SURFACE_H).1 <= TILE_ALLOC_BYTES);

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
    /// (rendering) and waits for its flush / frame counter. Returns a `GPU_TEST_*` status.
    fn run(&self, thread: usize, start: u32, end: u32) -> u8 {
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
                return GPU_TEST_OK;
            }
            if self.read(cs) & reg::CTCS_ERR != 0 {
                self.reset_thread(cs);
                return GPU_TEST_CL_ERROR;
            }
            if libdelta::uptime_ms() > deadline {
                self.reset_thread(cs);
                return GPU_TEST_TIMEOUT;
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
/// it branch into binned tile lists.
fn gpu_fill(gpu: &V3d, pool: &Pool, w: u32, h: u32, color: u32, tile_lists: Option<u32>) -> u8 {
    let mut buf = [0u8; RENDER_CL_BYTES];
    let Some(len) = cl::render_fill(&mut buf, pool.bus(SURFACE), w, h, color, tile_lists) else {
        return GPU_TEST_CL_ERROR;
    };
    pool.put(RENDER_CL, &buf[..len]);
    gpu.run(1, pool.bus(RENDER_CL), pool.bus(RENDER_CL) + len as u32)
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
    pool.put(BIN_CL, &buf[..len]);
    gpu.write(reg::BPOA, pool.bus(OVERFLOW));
    gpu.write(reg::BPOS, OVERFLOW_BYTES);
    let status = gpu.run(0, pool.bus(BIN_CL), pool.bus(BIN_CL) + len as u32);
    if status != GPU_TEST_OK {
        return status;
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

/// Source texel `(i, j)` of the blit tests: opaque gradient, or premultiplied alpha that
/// rises left to right (`a = 4 * i`, colour channels never above `a`).
fn texel(i: u32, j: u32, blend: bool) -> u32 {
    if blend {
        let a = 4 * i;
        (a << 24) | (a << 16) | ((a / 2) << 8) | (a * j / TEX_SIDE)
    } else {
        0xFF00_0000 | ((4 * i) << 16) | ((4 * j) << 8) | ((2 * (i + j)) & 0xFF)
    }
}

/// Frame pixel `(x, y)` before the blit tests.
fn backdrop(x: u32, y: u32) -> u32 {
    0xFF00_0040 | ((x & 0xFF) << 16) | ((y & 0xFF) << 8)
}

/// Draws the 64 × 64 textured quad over the test frame with [`qpu::BLIT`] or
/// [`qpu::BLEND`] (bin → render with tile loads) and compares the whole frame with the CPU.
fn quad_test(gpu: &V3d, pool: &Pool, blend: bool) -> u8 {
    for j in 0..TEX_SIDE {
        for i in 0..TEX_SIDE {
            pool.set_word(TEXTURE, (j * TEX_SIDE + i) as usize, texel(i, j, blend));
        }
    }
    pool.surface_fill(GUARD, SURFACE_WORDS);
    for y in 0..TEST_H {
        for x in 0..TEST_W {
            pool.set_word(SURFACE, (y * TEST_W + x) as usize, backdrop(x, y));
        }
    }

    let prog: &[u64] = if blend { &qpu::BLEND } else { &qpu::BLIT };
    for (k, inst) in prog.iter().enumerate() {
        pool.set_word(SHADER, 2 * k, *inst as u32);
        pool.set_word(SHADER, 2 * k + 1, (*inst >> 32) as u32);
    }
    let Some((p0, p1)) = nv::tex_params(pool.bus(TEXTURE), TEX_SIDE, TEX_SIDE) else {
        return GPU_TEST_CL_ERROR;
    };
    pool.set_word(UNIFORMS, 0, p0);
    pool.set_word(UNIFORMS, 1, p1);
    pool.put(
        NV_RECORD,
        &nv::record(pool.bus(SHADER), pool.bus(UNIFORMS), pool.bus(VERTICES)),
    );
    let quad = nv::quad(
        QUAD_X as i32,
        QUAD_Y as i32,
        TEX_SIDE as i32,
        TEX_SIDE as i32,
    );
    for (k, v) in quad.iter().enumerate() {
        pool.put(VERTICES + (k * nv::VERTEX_STRIDE) as u32, v);
    }

    let mut buf = [0u8; 128];
    let Some(len) = cl::bin_draw(
        &mut buf,
        TEST_W,
        TEST_H,
        &bin_memory(pool),
        pool.bus(NV_RECORD),
        quad.len() as u32,
    ) else {
        return GPU_TEST_CL_ERROR;
    };
    pool.put(BIN_CL, &buf[..len]);
    gpu.write(reg::BPOA, pool.bus(OVERFLOW));
    gpu.write(reg::BPOS, OVERFLOW_BYTES);
    dsb();
    let status = gpu.run(0, pool.bus(BIN_CL), pool.bus(BIN_CL) + len as u32);
    if status != GPU_TEST_OK {
        return status;
    }

    let mut rbuf = [0u8; RENDER_CL_BYTES];
    let Some(len) = cl::render_compose(
        &mut rbuf,
        pool.bus(SURFACE),
        TEST_W,
        TEST_H,
        pool.bus(TILE_ALLOC),
    ) else {
        return GPU_TEST_CL_ERROR;
    };
    pool.put(RENDER_CL, &rbuf[..len]);
    let status = gpu.run(1, pool.bus(RENDER_CL), pool.bus(RENDER_CL) + len as u32);
    if status != GPU_TEST_OK {
        return status;
    }

    let tol = u32::from(blend);
    for y in 0..TEST_H {
        for x in 0..TEST_W {
            let dst = backdrop(x, y);
            let inside = (QUAD_X..QUAD_X + TEX_SIDE).contains(&x)
                && (QUAD_Y..QUAD_Y + TEX_SIDE).contains(&y);
            let want = if !inside {
                dst
            } else {
                let src = texel(x - QUAD_X, y - QUAD_Y, blend);
                if blend { qpu::blend_ref(src, dst) } else { src }
            };
            let got = pool.surface_word((y * TEST_W + x) as usize);
            let ok = if inside {
                qpu::close(got, want, tol)
            } else {
                got == want
            };
            if !ok {
                return GPU_TEST_MISMATCH;
            }
        }
    }
    let frame = (TEST_W * TEST_H) as usize;
    if (frame..SURFACE_WORDS).all(|i| pool.surface_word(i) == GUARD) {
        GPU_TEST_OK
    } else {
        GPU_TEST_MISMATCH
    }
}

fn self_test(gpu: &V3d, fb: usize, info: &mut GpuInfoPacket) {
    gpu.write(reg::INTDIS, 0xF);
    gpu.write(reg::INTCTL, 0xF);
    let Some(pool) = alloc_pool(fb) else {
        info.fill_status = GPU_TEST_NO_MEMORY;
        return;
    };
    info.gpu_mem_kib = POOL_BYTES / 1024;
    let (status, gpu_us, cpu_us) = fill_test(gpu, &pool);
    info.fill_status = status;
    info.fill_us = gpu_us;
    info.cpu_fill_us = cpu_us;
    if status == GPU_TEST_OK {
        info.pipeline_status = pipeline_test(gpu, &pool);
    }
    if info.pipeline_status == GPU_TEST_OK {
        info.blit_status = quad_test(gpu, &pool, false);
        info.blend_status = quad_test(gpu, &pool, true);
    }
    // ERRSTAT is informative only; a failing stage already carries its status.
    let _ = gpu.read(reg::ERRSTAT);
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
    push(&mut buf, &mut n, b"; renderer: CPU until TBA-2.3b\n");
    print(&buf[..n]);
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
    if info.present != 0 {
        self_test(&gpu, fb, &mut info);
    }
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
        if msg.tag == MSG_GPU_INFO && msg.reply_port != 0 {
            let reply = pack_msg(MSG_GPU_ACK, &info);
            let _ = libdelta::port_reply(msg.reply_port as usize, &reply);
        }
    }
}
