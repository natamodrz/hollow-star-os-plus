#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Userspace (`EL0`) VideoCore Mailbox Framebuffer & thermal sensor driver (`svc.fb`).

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};

use libdelta::delta_abi::{
    FbPacket, IpcMessage, MSG_FB_ACK, MSG_FB_GET_INFO, MSG_FB_GPU_MEM_ALLOC, MSG_FB_GPU_TARGET,
    MSG_FB_PRESENT, MSG_FB_SET_MODE, MSG_FB_V3D_POWER, SVC_FB, errno, pack_msg, unpack_msg,
};

const FB_WIDTH: u32 = 640;
const FB_HEIGHT: u32 = 480;
const FB_BPP: u32 = 32;
const MAX_FB_SHM_BYTES: usize = 8 * 1024 * 1024;

const SUPPORTED_MODES: [(u32, u32); 5] =
    [(640, 480), (800, 480), (800, 600), (1024, 600), (1280, 720)];

const MBOX_READ: usize = 0x00;
const MBOX_STATUS: usize = 0x18;
const MBOX_WRITE: usize = 0x20;
const MBOX_FULL: u32 = 1 << 31;
const MBOX_EMPTY: u32 = 1 << 30;
const MBOX_CH_PROP: u32 = 8;

const TAG_SET_PHYS_WH: u32 = 0x0004_8003;
const TAG_SET_VIRT_WH: u32 = 0x0004_8004;
const TAG_SET_DEPTH: u32 = 0x0004_8005;
const TAG_SET_PIXEL_ORDER: u32 = 0x0004_8006;
const TAG_SET_VIRTUAL_OFFSET: u32 = 0x0004_8009;
const TAG_ALLOC_BUFFER: u32 = 0x0004_0001;
const TAG_GET_PITCH: u32 = 0x0004_0008;
const TAG_GET_TEMP: u32 = 0x0003_0006;
const TAG_SET_POWER_STATE: u32 = 0x0002_8001;
/// Firmware "enable QPU" tag: powers and clocks the V3D block (value `1` = on).
const TAG_ENABLE_QPU: u32 = 0x0003_0012;
const TAG_GET_CLOCK_RATE: u32 = 0x0003_0002;
const CLOCK_ID_V3D: u32 = 5;
/// Firmware VideoCore memory tags (allocate / lock / release).
const TAG_MEM_ALLOC: u32 = 0x0003_000C;
const TAG_MEM_LOCK: u32 = 0x0003_000D;
const TAG_MEM_RELEASE: u32 = 0x0003_000F;
/// `MEM_ALLOC` flags: `DIRECT` (`0xC000_0000` uncached alias, coherent with the ARM's
/// non-cacheable mapping) | `ZERO`.
const MEM_FLAGS_DIRECT_ZERO: u32 = (1 << 2) | (1 << 4);
/// Largest single GPU memory allocation `drv-fb` hands out.
const GPU_MEM_MAX: u32 = 4 * 1024 * 1024;
/// Tag response marker in the value-length word.
const TAG_RESPONSE: u32 = 1 << 31;

struct MailboxFb {
    mbox_va: usize,
    vc_bus_offset: usize,
    dma_pa: usize,
    dma_va: usize,
    fb_va: usize,
    /// Framebuffer address as the GPU sees it (uncached alias).
    fb_bus: usize,
    width: u32,
    height: u32,
    pitch: u32,
    fb_bytes: usize,
    hw_active: bool,
    cached_shm_id: u64,
    cached_shm_va: usize,
    cached_shm_size: usize,
}

impl MailboxFb {
    fn mbox_read(&self, off: usize) -> u32 {
        // SAFETY: `self.mbox_va` is our isolated 4 KiB Device-nGnRnE Mailbox page.
        unsafe { read_volatile((self.mbox_va + off) as *const u32) }
    }

    fn mbox_write(&self, off: usize, val: u32) {
        // SAFETY: `self.mbox_va` is our isolated 4 KiB Device-nGnRnE Mailbox page.
        unsafe { write_volatile((self.mbox_va + off) as *mut u32, val) }
    }

    fn call_property(&mut self, words_len: usize) -> bool {
        fence(Ordering::SeqCst);
        let dma_words = self.dma_va as *mut u32;
        // SAFETY: `dma_va` is a mapped 4 KiB Non-Cacheable DMA page.
        unsafe {
            write_volatile(dma_words.add(0), (words_len * 4) as u32);
            write_volatile(dma_words.add(1), 0); // request
        }
        fence(Ordering::SeqCst);
        #[cfg(target_arch = "aarch64")]
        // SAFETY: Ensure NormalNc stores reach SDRAM before triggering VideoCore Mailbox MMIO.
        unsafe {
            core::arch::asm!("dsb sy", options(nostack, preserves_flags));
        }

        let bus_addr = (self.dma_pa.wrapping_add(self.vc_bus_offset) as u32) & !0xF;
        let msg = bus_addr | MBOX_CH_PROP;

        for _ in 0..500_000 {
            if (self.mbox_read(MBOX_STATUS) & MBOX_FULL) == 0 {
                break;
            }
            core::hint::spin_loop();
        }
        self.mbox_write(MBOX_WRITE, msg);

        for _ in 0..500_000 {
            for _ in 0..500_000 {
                if (self.mbox_read(MBOX_STATUS) & MBOX_EMPTY) == 0 {
                    break;
                }
                core::hint::spin_loop();
            }
            let resp = self.mbox_read(MBOX_READ);
            if resp == msg {
                #[cfg(target_arch = "aarch64")]
                // SAFETY: Order subsequent reads from `dma_va` after Mailbox MMIO response.
                unsafe {
                    core::arch::asm!("dsb sy", options(nostack, preserves_flags));
                }
                fence(Ordering::SeqCst);
                // SAFETY: `dma_va` holds the property response status word at index 1.
                let code = unsafe { read_volatile(dma_words.add(1)) };
                return code == 0x8000_0000;
            }
        }
        false
    }

    fn init_framebuffer(&mut self, req_w: u32, req_h: u32) -> bool {
        let dma = self.dma_va as *mut u32;
        let mut idx = 2usize;
        let put = |pos: &mut usize, v: u32| {
            // SAFETY: `*pos < 1024` inside our 4 KiB DMA buffer.
            unsafe {
                write_volatile(dma.add(*pos), v);
            }
            *pos += 1;
        };
        // Set Phys WH
        put(&mut idx, TAG_SET_PHYS_WH);
        put(&mut idx, 8);
        put(&mut idx, 8);
        put(&mut idx, req_w);
        put(&mut idx, req_h);
        // Set Virt WH
        put(&mut idx, TAG_SET_VIRT_WH);
        put(&mut idx, 8);
        put(&mut idx, 8);
        put(&mut idx, req_w);
        put(&mut idx, req_h);
        // Set Virtual Offset (0, 0) for clean scanout origin
        put(&mut idx, TAG_SET_VIRTUAL_OFFSET);
        put(&mut idx, 8);
        put(&mut idx, 8);
        put(&mut idx, 0);
        put(&mut idx, 0);
        // Set Depth
        put(&mut idx, TAG_SET_DEPTH);
        put(&mut idx, 4);
        put(&mut idx, 4);
        put(&mut idx, FB_BPP);
        // Set Pixel Order (0 = BGR -> little-endian 0x00RRGGBB in XRGB8888 VRAM)
        put(&mut idx, TAG_SET_PIXEL_ORDER);
        put(&mut idx, 4);
        put(&mut idx, 4);
        put(&mut idx, 0);
        // Alloc Buffer
        let alloc_val_idx = idx + 3;
        put(&mut idx, TAG_ALLOC_BUFFER);
        put(&mut idx, 8);
        put(&mut idx, 4);
        put(&mut idx, 4096);
        put(&mut idx, 0);
        // Get Pitch
        let pitch_val_idx = idx + 3;
        put(&mut idx, TAG_GET_PITCH);
        put(&mut idx, 4);
        put(&mut idx, 0);
        put(&mut idx, 0);
        // End tag
        put(&mut idx, 0);

        if !self.call_property(idx) {
            return false;
        }

        // SAFETY: Reading back VideoCore Mailbox response fields from our 4 KiB DMA page.
        let (bus_addr, fb_size, pitch) = unsafe {
            (
                read_volatile(dma.add(alloc_val_idx)),
                read_volatile(dma.add(alloc_val_idx + 1)),
                read_volatile(dma.add(pitch_val_idx)),
            )
        };
        let fb_pa = (bus_addr & 0x3FFF_FFFF) as usize;
        if fb_pa == 0 || fb_size == 0 || pitch == 0 {
            return false;
        }
        if let Ok(va) = libdelta::map_fb_phys(fb_pa, fb_size as usize) {
            self.fb_va = va;
            self.fb_bus = fb_pa + self.vc_bus_offset;
            self.width = req_w;
            self.height = req_h;
            self.pitch = pitch;
            self.fb_bytes = fb_size as usize;
            self.hw_active = true;
            return true;
        }
        false
    }

    fn set_mode(&mut self, req_w: u32, req_h: u32) -> i32 {
        if !SUPPORTED_MODES.contains(&(req_w, req_h)) {
            return errno::EINVAL as i32;
        }
        let needed = (req_w as usize) * (req_h as usize) * 4;
        if needed == 0 || needed > MAX_FB_SHM_BYTES {
            return errno::EINVAL as i32;
        }
        if req_w == self.width && req_h == self.height {
            return 0;
        }
        if self.hw_active {
            if self.init_framebuffer(req_w, req_h) {
                0
            } else {
                errno::EIO as i32
            }
        } else {
            self.width = req_w;
            self.height = req_h;
            self.pitch = req_w * 4;
            self.fb_bytes = needed;
            0
        }
    }

    fn init_usb_power(&mut self) {
        let dma = self.dma_va as *mut u32;
        // SAFETY: `dma` maps a 4 KiB Non-Cacheable DMA page.
        unsafe {
            write_volatile(dma.add(2), TAG_SET_POWER_STATE);
            write_volatile(dma.add(3), 8);
            write_volatile(dma.add(4), 8);
            write_volatile(dma.add(5), 3); // Device ID 3 = USB HCD
            write_volatile(dma.add(6), 3); // Bit 0 = On, Bit 1 = Wait until powered
            write_volatile(dma.add(7), 0);
        }
        let _ = self.call_property(8);
    }

    fn read_soc_temp_mc(&mut self) -> i32 {
        let dma = self.dma_va as *mut u32;
        // SAFETY: `dma` maps a 4 KiB DMA page.
        unsafe {
            write_volatile(dma.add(2), TAG_GET_TEMP);
            write_volatile(dma.add(3), 8);
            write_volatile(dma.add(4), 4);
            write_volatile(dma.add(5), 0); // domain id 0
            write_volatile(dma.add(6), 0);
            write_volatile(dma.add(7), 0);
        }
        if self.call_property(8) {
            // SAFETY: Reading response word 6 from DMA page.
            let t = unsafe { read_volatile(dma.add(6)) } as i32;
            if t > 0 {
                return t;
            }
        }
        42_000
    }

    /// Powers V3D on (`TAG_ENABLE_QPU`) and reads its clock. Returns `Some(clock_mhz)` only when
    /// the firmware answered the enable tag with a response and status `0` (QEMU leaves the tag
    /// unanswered, so V3D stays "not available" there).
    fn power_on_v3d(&mut self) -> Option<u32> {
        if !self.hw_active {
            return None;
        }
        let dma = self.dma_va as *mut u32;
        // SAFETY: `dma` maps a 4 KiB DMA page; indices 2..=14 are inside it.
        unsafe {
            write_volatile(dma.add(2), TAG_ENABLE_QPU);
            write_volatile(dma.add(3), 4);
            write_volatile(dma.add(4), 4);
            write_volatile(dma.add(5), 1);
            write_volatile(dma.add(6), TAG_GET_CLOCK_RATE);
            write_volatile(dma.add(7), 8);
            write_volatile(dma.add(8), 4);
            write_volatile(dma.add(9), CLOCK_ID_V3D);
            write_volatile(dma.add(10), 0);
            write_volatile(dma.add(11), 0);
        }
        if !self.call_property(12) {
            return None;
        }
        // SAFETY: reading the response words of the two tags written above.
        let (enable_len, enable_status, clock_len, clock_hz) = unsafe {
            (
                read_volatile(dma.add(4)),
                read_volatile(dma.add(5)),
                read_volatile(dma.add(8)),
                read_volatile(dma.add(10)),
            )
        };
        let answered = enable_len & TAG_RESPONSE != 0 && enable_len & !TAG_RESPONSE >= 4;
        if !answered || enable_status != 0 {
            return None;
        }
        let mhz = if clock_len & TAG_RESPONSE != 0 {
            clock_hz / 1_000_000
        } else {
            0
        };
        Some(mhz)
    }

    /// Runs one firmware tag with a single request/response word list; returns the response
    /// value words when the tag was answered.
    fn one_tag(&mut self, tag: u32, req: &[u32]) -> Option<[u32; 3]> {
        let dma = self.dma_va as *mut u32;
        let n = req.len().min(3);
        // SAFETY: `dma` maps a 4 KiB DMA page; indices 2..=8 are inside it.
        unsafe {
            write_volatile(dma.add(2), tag);
            write_volatile(dma.add(3), 12);
            write_volatile(dma.add(4), (n * 4) as u32);
            for i in 0..3 {
                write_volatile(dma.add(5 + i), req.get(i).copied().unwrap_or(0));
            }
            write_volatile(dma.add(8), 0);
        }
        if !self.call_property(9) {
            return None;
        }
        // SAFETY: reading the response words of the tag written above.
        let (len, a, b, c) = unsafe {
            (
                read_volatile(dma.add(4)),
                read_volatile(dma.add(5)),
                read_volatile(dma.add(6)),
                read_volatile(dma.add(7)),
            )
        };
        (len & TAG_RESPONSE != 0).then_some([a, b, c])
    }

    /// Allocates and locks `size` bytes of contiguous VideoCore memory for `drv-v3d`.
    /// Returns `(firmware_handle, bus_addr)`.
    fn gpu_mem_alloc(&mut self, size: u32, align: u32) -> Option<(u32, u32)> {
        if !self.hw_active || size == 0 || size > GPU_MEM_MAX {
            return None;
        }
        let align = align.clamp(4096, 1 << 20).next_power_of_two();
        let handle = self.one_tag(TAG_MEM_ALLOC, &[size, align, MEM_FLAGS_DIRECT_ZERO])?[0];
        if handle == 0 {
            return None;
        }
        match self.one_tag(TAG_MEM_LOCK, &[handle]) {
            Some([bus, ..]) if bus != 0 => Some((handle, bus)),
            _ => {
                let _ = self.one_tag(TAG_MEM_RELEASE, &[handle]);
                None
            }
        }
    }

    fn present_shm(&mut self, shm_id: u64, brightness: u8, dirty: [u16; 4]) -> i32 {
        if self.cached_shm_id != shm_id {
            if self.cached_shm_id != 0 {
                let _ = libdelta::shm_unmap(self.cached_shm_id);
                self.cached_shm_id = 0;
            }
            let Ok((va, size)) = libdelta::shm_map(shm_id) else {
                return errno::EPERM as i32;
            };
            self.cached_shm_id = shm_id;
            self.cached_shm_va = va;
            self.cached_shm_size = size;
        }

        let needed = (self.width * self.height * 4) as usize;
        if self.cached_shm_size < needed {
            return errno::EINVAL as i32;
        }
        if !self.hw_active || self.fb_va == 0 {
            return 0;
        }

        // Damage rectangle (whole frame when empty), clipped to the mode.
        let (fw, fh) = (self.width as usize, self.height as usize);
        let [dx, dy, dw, dh] = dirty.map(usize::from);
        let (x0, y0, x1, y1) = if dw == 0 || dh == 0 {
            (0, 0, fw, fh)
        } else {
            (dx.min(fw), dy.min(fh), (dx + dw).min(fw), (dy + dh).min(fh))
        };
        if x0 >= x1 || y0 >= y1 {
            return 0;
        }
        // Brightness as a Q8 multiplier (no per-pixel division: 3 divides per pixel made every
        // cursor move a multi-ms full-frame job on a Cortex-A53).
        let scale_q8 = (u32::from(brightness.clamp(20, 100)) * 256 + 50) / 100;
        let row_pixels = fw;
        let dst_stride_u32 = (self.pitch as usize) / 4;
        let span = x1 - x0;
        // SAFETY: `cached_shm_va` maps at least `width * height * 4` bytes and `fb_va` maps
        // VideoCore VRAM of `pitch * height` bytes; `x0..x1` / `y0..y1` are clipped to the mode.
        unsafe {
            let src = self.cached_shm_va as *const u32;
            let dst = self.fb_va as *mut u32;
            for y in y0..y1 {
                let s_row = src.add(y * row_pixels + x0);
                let d_row = dst.add(y * dst_stride_u32 + x0);
                if scale_q8 >= 256 {
                    core::ptr::copy_nonoverlapping(s_row, d_row, span);
                } else {
                    for x in 0..span {
                        let px = *s_row.add(x);
                        let r = (((px >> 16) & 0xFF) * scale_q8) >> 8;
                        let g = (((px >> 8) & 0xFF) * scale_q8) >> 8;
                        let b = ((px & 0xFF) * scale_q8) >> 8;
                        write_volatile(d_row.add(x), (r << 16) | (g << 8) | b);
                    }
                }
            }
        }
        0
    }
}

/// Unpacks an [`FbPacket`], zero-filling fields missing from shorter packets sent by binaries
/// built before `dirty` was appended (backward compatible ABI).
fn unpack_fb_packet(msg: &IpcMessage) -> FbPacket {
    if let Some(p) = unpack_msg::<FbPacket>(msg) {
        return p;
    }
    let mut p = FbPacket::empty();
    let n = (msg.len as usize)
        .min(core::mem::size_of::<FbPacket>())
        .min(msg.data.len());
    if n < 40 {
        p.status = errno::EINVAL as i32;
        return p;
    }
    // SAFETY: `FbPacket` is `repr(C)` plain old data; `n <= size_of::<FbPacket>()` bytes of
    // initialized message payload are copied over its zero-initialized prefix.
    unsafe {
        core::ptr::copy_nonoverlapping(msg.data.as_ptr(), (&raw mut p).cast::<u8>(), n);
    }
    p
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let Ok(mmio) = libdelta::fb_mmio_info() else {
        return 1;
    };
    let Ok(dma) = libdelta::alloc_dma_page() else {
        return 2;
    };

    let mut fb = MailboxFb {
        mbox_va: mmio.mbox_virt_base,
        vc_bus_offset: mmio.vc_bus_offset,
        dma_pa: dma.phys_addr,
        dma_va: dma.user_va,
        fb_va: 0,
        fb_bus: 0,
        width: FB_WIDTH,
        height: FB_HEIGHT,
        pitch: FB_WIDTH * 4,
        fb_bytes: (FB_WIDTH * FB_HEIGHT * 4) as usize,
        hw_active: false,
        cached_shm_id: 0,
        cached_shm_va: 0,
        cached_shm_size: 0,
    };
    let _ = fb.init_framebuffer(FB_WIDTH, FB_HEIGHT);
    fb.init_usb_power();

    let Ok(port) = libdelta::port_create(16) else {
        return 3;
    };
    if libdelta::service_register(SVC_FB, port).is_err() {
        return 4;
    }

    if fb.hw_active {
        libdelta::print("[el0/drv-fb] Framebuffer 640x480@32bpp online (EL0, svc.fb)\n");
    } else {
        libdelta::print("[el0/drv-fb] Framebuffer fallback 640x480 online (EL0, svc.fb)\n");
    }

    let mut msg = IpcMessage::new(0);
    loop {
        if libdelta::port_recv(port, &mut msg).is_err() {
            libdelta::yield_now();
            continue;
        }

        let mut pkt = unpack_fb_packet(&msg);

        match msg.tag {
            MSG_FB_GET_INFO => {
                pkt.width = fb.width;
                pkt.height = fb.height;
                pkt.pitch = fb.pitch;
                pkt.bpp = FB_BPP;
                pkt.shm_bytes = fb.width * fb.height * 4;
                pkt.hw_active = u8::from(fb.hw_active);
                pkt.soc_temp_mc = fb.read_soc_temp_mc();
                pkt.status = 0;
            }
            MSG_FB_PRESENT => {
                pkt.status = fb.present_shm(pkt.shm_id, pkt.brightness, pkt.dirty);
            }
            MSG_FB_SET_MODE => {
                pkt.status = fb.set_mode(pkt.width, pkt.height);
                pkt.width = fb.width;
                pkt.height = fb.height;
                pkt.pitch = fb.pitch;
                pkt.bpp = FB_BPP;
                pkt.shm_bytes = fb.width * fb.height * 4;
                pkt.hw_active = u8::from(fb.hw_active);
            }
            MSG_FB_V3D_POWER => match fb.power_on_v3d() {
                Some(mhz) => {
                    pkt.width = mhz;
                    pkt.status = 0;
                }
                None => pkt.status = errno::ENODEV as i32,
            },
            MSG_FB_GPU_MEM_ALLOC => match fb.gpu_mem_alloc(pkt.shm_bytes, pkt.pitch) {
                Some((handle, bus)) => {
                    pkt.shm_id = u64::from(handle);
                    pkt.width = bus;
                    pkt.status = 0;
                }
                None => pkt.status = errno::ENOMEM as i32,
            },
            MSG_FB_GPU_TARGET if fb.hw_active => {
                pkt.width = fb.width;
                pkt.height = fb.height;
                pkt.pitch = fb.pitch;
                pkt.shm_id = fb.fb_bus as u64;
                pkt.shm_bytes = fb.vc_bus_offset as u32;
                pkt.status = 0;
            }
            MSG_FB_GPU_TARGET => pkt.status = errno::ENODEV as i32,
            _ => pkt.status = errno::ENOSYS as i32,
        }

        if msg.reply_port != 0 {
            let reply = pack_msg(MSG_FB_ACK, &pkt);
            let _ = libdelta::port_reply(msg.reply_port as usize, &reply);
        }
    }
}
