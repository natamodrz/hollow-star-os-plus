#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

//! Userspace (`EL0`) VideoCore IV GPU server (`svc.gpu`) — TBA-2 stage 1.
//!
//! 1. Asks `drv-fb` (owner of the firmware mailbox) to power and clock the V3D block
//!    (`MSG_FB_V3D_POWER`).
//! 2. Only if the firmware confirmed it, reads `V3D_IDENT0..1` and decodes the GPU layout
//!    (slices, QPUs, TMUs, VPM) with [`delta_abi::gpu::decode_ident`]. Registers are never
//!    touched while the block may be powered off.
//! 3. Serves `MSG_GPU_INFO`. Frames are still composed by the CPU ([`RENDERER_CPU`]); the V3D
//!    control-list path is the next TBA-2 stage. QEMU `raspi3b` has no V3D, so it reports
//!    `present = 0` there and the DWM keeps its CPU renderer.

use core::ptr::read_volatile;

use libdelta::delta_abi::gpu::{
    GpuInfoPacket, MSG_GPU_ACK, MSG_GPU_INFO, RENDERER_CPU, V3D_IDENT0, V3D_IDENT1, decode_ident,
};
use libdelta::delta_abi::{
    FbPacket, IpcMessage, MSG_FB_ACK, MSG_FB_V3D_POWER, SVC_FB, SVC_GPU, pack_msg, unpack_msg,
};

fn read_reg(base: usize, off: usize) -> u32 {
    // SAFETY: `base` is this process's private Device-nGnRnE mapping of the 4 KiB V3D register
    // page (granted via `GetV3dMmioInfo`); callers only read after the firmware powered V3D on.
    unsafe { read_volatile((base + off) as *const u32) }
}

/// Requests V3D power from `drv-fb`; `Some(clock_mhz)` when the firmware turned it on.
fn power_on(fb: usize) -> Option<u16> {
    let req = pack_msg(MSG_FB_V3D_POWER, &FbPacket::empty());
    let mut reply = IpcMessage::new(0);
    libdelta::port_call(fb, &req, &mut reply).ok()?;
    if reply.tag != MSG_FB_ACK {
        return None;
    }
    let pkt = unpack_msg::<FbPacket>(&reply)?;
    (pkt.status == 0).then(|| pkt.width.min(u32::from(u16::MAX)) as u16)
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

fn log_info(info: &GpuInfoPacket) {
    let mut buf = [0u8; 128];
    let mut n = 0;
    if info.present == 0 {
        push(
            &mut buf,
            &mut n,
            b"[el0/drv-v3d] V3D not available - DWM uses the CPU renderer\n",
        );
    } else {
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
        push(&mut buf, &mut n, b" MHz (renderer: CPU until TBA-2.2)\n");
    }
    libdelta::print(core::str::from_utf8(&buf[..n]).unwrap_or("[el0/drv-v3d] ?\n"));
}

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let Ok(mmio) = libdelta::v3d_mmio_info() else {
        return 1;
    };
    let fb = libdelta::wait_for_service(SVC_FB);

    let info = match power_on(fb) {
        Some(clock_mhz) => {
            let ident0 = read_reg(mmio.virt_base, V3D_IDENT0);
            let ident1 = read_reg(mmio.virt_base, V3D_IDENT1);
            decode_ident(ident0, ident1)
                .map(|mut i| {
                    i.clock_mhz = clock_mhz;
                    i
                })
                .unwrap_or_default()
        }
        None => GpuInfoPacket::default(),
    };
    let info = GpuInfoPacket {
        renderer: RENDERER_CPU,
        ..info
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
        if msg.tag == MSG_GPU_INFO && msg.reply_port != 0 {
            let reply = pack_msg(MSG_GPU_ACK, &info);
            let _ = libdelta::port_reply(msg.reply_port as usize, &reply);
        }
    }
}
