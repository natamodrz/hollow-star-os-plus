#![no_std]
#![no_main]

//! Boot Session Supervisor (`/system/bin/shell.elf`) loaded from DeltaFS System partition.
//!
//! Runs DeltaFS WAL & `.hsapp` sanity checks (quietly: no `ls /` or `welcome.md` dump on the
//! boot log since `v0.8.1`), and keeps the graphical Cyberdeck Desktop (`/system/bin/compositor.elf`)
//! active without exposing a raw interactive UART console.

use libdelta::delta_abi::{SVC_UART, SVC_VFS};

#[unsafe(no_mangle)]
fn delta_main() -> usize {
    let uart = libdelta::wait_for_service(SVC_UART);
    let vfs = libdelta::wait_for_service(SVC_VFS);

    libdelta::print_via(
        uart,
        "[el0/shell] Loaded /system/bin/shell.elf from DeltaFS System partition!\n",
    );

    if run_storage_and_compositor(uart, vfs).is_err() {
        libdelta::print_via(uart, "[el0/shell] Storage verification FAILED!\n");
        return 1;
    }

    0
}

fn run_storage_and_compositor(uart: usize, vfs: usize) -> Result<(), isize> {
    let mut buf = [0u8; 2048];

    // 1. Write & read back test file via DeltaFS write-ahead journal on /user
    let payload = b"DeltaFS WAL journal write/read verified!\n";
    let written = libdelta::vfs_write_file(vfs, "/user/M6_TEST.TXT", payload)?;
    if written != payload.len() {
        return Err(-5);
    }
    let read_back = libdelta::vfs_read_file(vfs, "/user/M6_TEST.TXT", &mut buf)?;
    if &buf[..read_back] != payload {
        return Err(-5);
    }
    libdelta::print_via(
        uart,
        "[el0/shell] DeltaFS WAL write & read-back (/user/M6_TEST.TXT) OK\n",
    );

    // 2. Launch sample .hsapp bundle from /system
    let hello_pid = libdelta::spawn_from_vfs("hello", "/system/apps/Hello.hsapp/exec")?;
    if libdelta::wait_pid(hello_pid)? != 0 {
        return Err(-5);
    }

    // 3. Launch Modular Cyberdeck Compositor (`/system/bin/compositor.elf`) persistently
    loop {
        let gui_pid = libdelta::spawn_from_vfs("compositor", "/system/bin/compositor.elf")?;
        let _ = libdelta::wait_pid(gui_pid);
        libdelta::yield_now();
    }
}
