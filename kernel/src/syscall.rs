//! EL0 -> EL1 system call dispatcher (`SVC #0`).

use core::mem::size_of;
use core::sync::atomic::{AtomicU64, Ordering};

use delta_abi::{
    AudioMmioInfo, FbMmioInfo, I2cMmioInfo, IpcMessage, POWER_CMD_REBOOT, POWER_CMD_SHUTDOWN,
    SdMmioInfo, SysCaps, SyscallId, UartMmioInfo, UsbMmioInfo, V3dMmioInfo, errno,
};
use hal_core::{InterruptController, PAGE_SIZE, Timer};

use crate::arch::exceptions::TrapFrame;
use crate::mem::pmm;
use crate::{board, ipc, proc, sched, shm};

static BOOT_CNT_START: AtomicU64 = AtomicU64::new(0);

/// Records the ARM Generic Timer counter baseline at kernel boot for 1 ms `uptime_ms`.
pub fn init_boot_counter() {
    BOOT_CNT_START.store(board::timer_handle().counter(), Ordering::Release);
}

/// Dispatches an AArch64 `svc #0` call from EL0 using `x8` as syscall ID
/// and `x0..x5` as arguments, returning the result value for `x0`.
pub fn dispatch(tf: &TrapFrame) -> isize {
    let Some(id) = SyscallId::from_raw(tf.x[8] as usize) else {
        return errno::ENOSYS;
    };

    let (tid, pid, ttbr0) = sched::current_thread_info();
    let a0 = tf.x[0] as usize;
    let a1 = tf.x[1] as usize;
    let a2 = tf.x[2] as usize;
    let a3 = tf.x[3] as usize;

    match id {
        SyscallId::Exit => proc::exit_current(a0),
        SyscallId::Yield => {
            sched::yield_now();
            0
        }
        SyscallId::GetPid => pid as isize,
        SyscallId::SpawnElf => {
            if a1 == 0 || a1 > 64 {
                return errno::EINVAL;
            }
            let mut name_buf = [0u8; 64];
            if let Err(e) = proc::copy_from_user(ttbr0, a0, &mut name_buf[..a1]) {
                return e;
            }
            match proc::spawn_elf_from_user(ttbr0, a2, a3) {
                Ok(child_pid) => child_pid as isize,
                Err(e) => e,
            }
        }
        SyscallId::WaitPid => match proc::wait_pid(tid, a0 as u64) {
            Ok(code) => code as isize,
            Err(e) => e,
        },
        SyscallId::GetSysCaps => {
            let mut caps = SysCaps::empty();
            let pmm_stats = pmm::stats();
            caps.ram_total_bytes = (pmm_stats.total_ram_frames * PAGE_SIZE) as u64;
            caps.ram_free_bytes = (pmm_stats.free_frames * PAGE_SIZE) as u64;
            let timer = board::timer_handle();
            let freq = timer.frequency_hz().max(1);
            let elapsed = timer
                .counter()
                .saturating_sub(BOOT_CNT_START.load(Ordering::Acquire));
            caps.uptime_ms = ((u128::from(elapsed) * 1000) / u128::from(freq)) as u64;
            if let Some(info) = board::info() {
                caps.cpu_count = info.cpu_count as u8;
                caps.has_wifi = u8::from(info.has_wifi);
                caps.has_bluetooth = u8::from(info.has_bluetooth);
                let name_bytes = info.name.as_bytes();
                let n = name_bytes.len().min(caps.board_name.len());
                caps.board_name[..n].copy_from_slice(&name_bytes[..n]);
                caps.board_name_len = n as u8;
            }
            match copy_struct_to_user::<SysCaps>(ttbr0, a0, &caps) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::PowerControl => match a0 {
            POWER_CMD_REBOOT => board::reboot(),
            POWER_CMD_SHUTDOWN => board::shutdown(),
            _ => errno::EINVAL,
        },
        SyscallId::PortCreate => match ipc::port_create(pid, tid, a0) {
            Ok(cap) => cap as isize,
            Err(e) => e,
        },
        SyscallId::PortSend => {
            let mut msg = IpcMessage::new(0);
            if let Err(e) = copy_struct_from_user(ttbr0, a1, &mut msg) {
                return e;
            }
            match ipc::port_send(pid, tid, a0, msg) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::PortRecv => match ipc::port_recv(pid, tid, a0) {
            Ok(msg) => match copy_struct_to_user(ttbr0, a1, &msg) {
                Ok(()) => 0,
                Err(e) => e,
            },
            Err(e) => e,
        },
        SyscallId::PortCall => {
            let mut req = IpcMessage::new(0);
            if let Err(e) = copy_struct_from_user(ttbr0, a1, &mut req) {
                return e;
            }
            match ipc::port_call(pid, tid, a0, req) {
                Ok(reply) => match copy_struct_to_user(ttbr0, a2, &reply) {
                    Ok(()) => 0,
                    Err(e) => e,
                },
                Err(e) => e,
            }
        }
        SyscallId::PortReply => {
            let mut reply = IpcMessage::new(0);
            if let Err(e) = copy_struct_from_user(ttbr0, a1, &mut reply) {
                return e;
            }
            match ipc::port_reply(pid, a0, reply) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::ServiceRegister => {
            if a1 == 0 || a1 > 32 {
                return errno::EINVAL;
            }
            let mut name_buf = [0u8; 32];
            if let Err(e) = proc::copy_from_user(ttbr0, a0, &mut name_buf[..a1]) {
                return e;
            }
            match ipc::service_register(pid, &name_buf[..a1], a2) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::ServiceLookup => {
            if a1 == 0 || a1 > 32 {
                return errno::EINVAL;
            }
            let mut name_buf = [0u8; 32];
            if let Err(e) = proc::copy_from_user(ttbr0, a0, &mut name_buf[..a1]) {
                return e;
            }
            match ipc::service_lookup(pid, &name_buf[..a1]) {
                Ok(cap) => cap as isize,
                Err(e) => e,
            }
        }
        SyscallId::GetUartMmioInfo => {
            let Some(info) = proc::uart_mmio_info(pid) else {
                return errno::EPERM;
            };
            match copy_struct_to_user::<UartMmioInfo>(ttbr0, a0, &info) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::GetSdMmioInfo => {
            let Some(info) = proc::sd_mmio_info(pid) else {
                return errno::EPERM;
            };
            match copy_struct_to_user::<SdMmioInfo>(ttbr0, a0, &info) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::IrqBind => match ipc::irq_bind(pid, a0, a1 as u32) {
            Ok(()) => 0,
            Err(e) => e,
        },
        SyscallId::IrqAck => {
            let irq_num = a0 as u32;
            if !proc::has_irq_cap(pid, irq_num) {
                return errno::EPERM;
            }
            board::irq_handle().enable_peripheral_irq(irq_num);
            0
        }
        SyscallId::GetFbMmioInfo => {
            let Some(info) = proc::fb_mmio_info(pid) else {
                return errno::EPERM;
            };
            match copy_struct_to_user::<FbMmioInfo>(ttbr0, a0, &info) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::MapFbPhys => match proc::map_fb_phys(pid, ttbr0, a0, a1) {
            Ok(va) => va as isize,
            Err(e) => e,
        },
        SyscallId::MapGpuMem => match proc::map_gpu_mem(pid, ttbr0, a0, a1) {
            Ok(va) => va as isize,
            Err(e) => e,
        },
        SyscallId::GpuShmPhys => match shm::gpu_phys(pid, a0 as u64, a1) {
            Ok(pa) => pa as isize,
            Err(e) => e,
        },
        SyscallId::AllocDmaPage => match proc::alloc_dma_page(pid, ttbr0) {
            Ok(info) => match copy_struct_to_user(ttbr0, a0, &info) {
                Ok(()) => 0,
                Err(e) => e,
            },
            Err(e) => e,
        },
        SyscallId::GetAudioMmioInfo => {
            let Some(info) = proc::audio_mmio_info(pid) else {
                return errno::EPERM;
            };
            match copy_struct_to_user::<AudioMmioInfo>(ttbr0, a0, &info) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::GetUsbMmioInfo => {
            let Some(info) = proc::usb_mmio_info(pid) else {
                return errno::EPERM;
            };
            match copy_struct_to_user::<UsbMmioInfo>(ttbr0, a0, &info) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::GetV3dMmioInfo => {
            let Some(info) = proc::v3d_mmio_info(pid) else {
                return errno::EPERM;
            };
            match copy_struct_to_user::<V3dMmioInfo>(ttbr0, a0, &info) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::GetI2cMmioInfo => {
            let Some(info) = proc::i2c_mmio_info(pid) else {
                return errno::EPERM;
            };
            match copy_struct_to_user::<I2cMmioInfo>(ttbr0, a0, &info) {
                Ok(()) => 0,
                Err(e) => e,
            }
        }
        SyscallId::ShmCreate => match shm::create(pid, ttbr0, a0) {
            Ok((shm_id, va)) => match copy_struct_to_user::<usize>(ttbr0, a1, &va) {
                Ok(()) => shm_id as isize,
                Err(e) => {
                    let _ = shm::unmap(pid, shm_id);
                    e
                }
            },
            Err(e) => e,
        },
        SyscallId::ShmAllowPort => match ipc::port_owner_pid(pid, a1) {
            Ok(target_pid) => match shm::allow_pid(pid, a0 as u64, target_pid) {
                Ok(()) => 0,
                Err(e) => e,
            },
            Err(e) => e,
        },
        SyscallId::ShmMap => match shm::map(pid, ttbr0, a0 as u64) {
            Ok((va, size)) => match copy_struct_to_user::<usize>(ttbr0, a1, &va) {
                Ok(()) => size as isize,
                Err(e) => {
                    let _ = shm::unmap(pid, a0 as u64);
                    e
                }
            },
            Err(e) => e,
        },
        SyscallId::ShmUnmap => match shm::unmap(pid, a0 as u64) {
            Ok(()) => 0,
            Err(e) => e,
        },
        SyscallId::VmAllocate => match proc::vm_allocate(pid, ttbr0, a0) {
            Ok(va) => va as isize,
            Err(e) => e,
        },
        SyscallId::VmProtect => match proc::vm_protect(pid, ttbr0, a0, a1, a2) {
            Ok(()) => 0,
            Err(e) => e,
        },
    }
}

fn copy_struct_from_user<T: Copy>(
    ttbr0: hal_core::PhysAddr,
    user_ptr: usize,
    dst: &mut T,
) -> Result<(), isize> {
    let dst_bytes =
        // SAFETY: `dst` is a valid mutable stack value of `size_of::<T>()` bytes.
        unsafe { core::slice::from_raw_parts_mut((dst as *mut T).cast::<u8>(), size_of::<T>()) };
    proc::copy_from_user(ttbr0, user_ptr, dst_bytes)
}

fn copy_struct_to_user<T: Copy>(
    ttbr0: hal_core::PhysAddr,
    user_ptr: usize,
    src: &T,
) -> Result<(), isize> {
    let src_bytes =
        // SAFETY: `src` is a valid stack value of `size_of::<T>()` bytes.
        unsafe { core::slice::from_raw_parts((src as *const T).cast::<u8>(), size_of::<T>()) };
    proc::copy_to_user(ttbr0, user_ptr, src_bytes)
}
