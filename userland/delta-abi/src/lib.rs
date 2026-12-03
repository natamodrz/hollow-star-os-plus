#![no_std]

//! Shared Delta Kernel <-> EL0 Userspace ABI definitions.

pub mod gpu;
pub mod hid;
pub mod power;
pub mod sd;

/// Service name registered by the userspace UART driver server (`drv-uart`).
pub const SVC_UART: &str = "svc.uart";
/// Service name registered by the userspace SD/EMMC block driver (`drv-sd`).
pub const SVC_SD: &str = "svc.sd";
/// Service name registered by the userspace VFS server (`vfsd`).
pub const SVC_VFS: &str = "svc.vfs";
/// Service name registered by the userspace Framebuffer display server (`drv-fb`).
pub const SVC_FB: &str = "svc.fb";
/// Service name registered by the userspace Real-Time audio server (`drv-audio`).
pub const SVC_AUDIO: &str = "svc.audio";
/// Service name registered by the userspace USB HID keyboard driver (`drv-kbd`).
pub const SVC_KBD: &str = "svc.kbd";
/// Service name registered by the modular EL0 Desktop Window Compositor (`compositor`).
pub const SVC_DESKTOP: &str = "svc.desktop";
/// Service name registered by the UPS / battery fuel-gauge server (`drv-power`).
pub const SVC_POWER: &str = "svc.power";
/// Service name registered by the VideoCore IV GPU server (`drv-v3d`).
pub const SVC_GPU: &str = "svc.gpu";

/// IPC message tag asking `drv-uart` to write payload bytes to the serial console.
pub const MSG_UART_WRITE: u64 = 1;
/// IPC reply tag acknowledging bytes written by `drv-uart`.
pub const MSG_UART_ACK: u64 = 2;
/// IPC tag asking `drv-uart` to read available input byte(s) without blocking.
pub const MSG_UART_READ: u64 = 3;

/// Kernel-injected IRQ forwarding notification delivered to a bound driver port.
pub const MSG_IRQ_NOTIFY: u64 = 0x100;

/// SD block driver IPC opcodes (`svc.sd`).
pub const MSG_SD_INFO: u64 = 0x200;
pub const MSG_SD_READ: u64 = 0x201;
pub const MSG_SD_WRITE: u64 = 0x202;
pub const MSG_SD_ACK: u64 = 0x2FF;

/// VFS server IPC opcodes (`svc.vfs`).
pub const MSG_VFS_READ_FILE: u64 = 0x301;
pub const MSG_VFS_WRITE_FILE: u64 = 0x302;
pub const MSG_VFS_READDIR: u64 = 0x303;
pub const MSG_VFS_STAT: u64 = 0x304;
pub const MSG_VFS_MKDIR: u64 = 0x305;
pub const MSG_VFS_REMOVE: u64 = 0x306;
pub const MSG_VFS_STATFS: u64 = 0x307;
pub const MSG_VFS_EXPAND_USER: u64 = 0x308;
/// `/user` growth query. Reply: `offset` = SD card size in sectors, `shm_id` = end LBA
/// (exclusive) of the `/user` partition (`0` if not mounted).
pub const MSG_VFS_USER_GROW_INFO: u64 = 0x309;
/// Whole-card layout for diagnostics: request is a [`VfsPacket`], reply an [`SdLayoutPacket`].
pub const MSG_VFS_SD_LAYOUT: u64 = 0x30A;
pub const MSG_VFS_ACK: u64 = 0x3FF;

/// Display server IPC opcodes (`svc.fb`).
pub const MSG_FB_GET_INFO: u64 = 0x401;
pub const MSG_FB_PRESENT: u64 = 0x402;
pub const MSG_FB_SET_MODE: u64 = 0x403;
/// Powers the V3D GPU block on through the firmware mailbox (`drv-v3d` -> `drv-fb`). Reply:
/// `status` `0` = powered, negative = not available; `width` = V3D clock in MHz (`0` = unknown).
pub const MSG_FB_V3D_POWER: u64 = 0x404;
/// Allocates and locks contiguous VideoCore memory for the GPU (`drv-v3d` -> `drv-fb`, firmware
/// tags `MEM_ALLOC 0x3000C` + `MEM_LOCK 0x3000D`). Request: `shm_bytes` = size, `pitch` =
/// alignment. Reply: `status` `0` = ok, `shm_id` = firmware handle, `width` = bus address
/// (`0xC000_0000` uncached alias; physical = `bus & 0x3FFF_FFFF`), `shm_bytes` = size (TBA-2.2).
pub const MSG_FB_GPU_MEM_ALLOC: u64 = 0x405;
/// Where the GPU must draw to be on screen (`drv-v3d` -> `drv-fb`). Reply: `status` `0` = ok,
/// `width` / `height` / `pitch`, `shm_id` = framebuffer bus address, `shm_bytes` = offset that
/// turns an ARM physical address into a VideoCore bus address (TBA-2.3b).
pub const MSG_FB_GPU_TARGET: u64 = 0x406;
/// Largest region `SyscallId::MapGpuMem` maps (4 MiB).
pub const GPU_MEM_MAP_MAX: usize = 4 * 1024 * 1024;
pub const MSG_FB_ACK: u64 = 0x4FF;

/// Audio server IPC opcodes (`svc.audio`).
pub const MSG_AUDIO_PLAY_TONE: u64 = 0x501;
pub const MSG_AUDIO_SET_VOL: u64 = 0x502;
pub const MSG_AUDIO_SET_ROUTE: u64 = 0x503;
pub const MSG_AUDIO_STOP: u64 = 0x504;
pub const MSG_AUDIO_STATUS: u64 = 0x505;
pub const MSG_AUDIO_PLAY_PCM_SHM: u64 = 0x506;
pub const MSG_AUDIO_ACK: u64 = 0x5FF;

/// USB HID keyboard server IPC opcodes (`svc.kbd`).
pub const MSG_KBD_READ: u64 = 0x601;
/// Reads one accumulated USB HID pointer (mouse / tablet) report from `svc.kbd` (reply: [`PointerPacket`]).
pub const MSG_KBD_POINTER: u64 = 0x602;
/// Reads one line of the `drv-kbd` USB enumeration log (request/reply: [`KbdDiagPacket`]).
pub const MSG_KBD_DIAG: u64 = 0x603;
pub const MSG_KBD_ACK: u64 = 0x6FF;

/// Desktop Compositor IPC opcodes (`svc.desktop`).
pub const MSG_DESKTOP_CONNECT: u64 = 0x701;
pub const MSG_DESKTOP_PRESENT: u64 = 0x702;
pub const MSG_DESKTOP_POLL_KEY: u64 = 0x703;
pub const MSG_DESKTOP_LAUNCH: u64 = 0x704;
pub const MSG_DESKTOP_EXIT_TO_SHELL: u64 = 0x705;
pub const MSG_DESKTOP_REFRESH_CFG: u64 = 0x706;
pub const MSG_DESKTOP_SET_MODE: u64 = 0x707;
pub const MSG_DESKTOP_POWER: u64 = 0x708;
pub const MSG_DESKTOP_SET_MENU: u64 = 0x709;
pub const MSG_DESKTOP_OPEN_MENU: u64 = 0x70A;
/// Writes one chunk of the system clipboard (`arg` = byte offset, `width` = total length,
/// `text[..text_len]` = chunk). Offset `0` starts a new clip.
pub const MSG_DESKTOP_CLIP_SET: u64 = 0x70B;
/// Reads one chunk of the system clipboard (`arg` = byte offset). Reply: `width` = total length,
/// `text[..text_len]` = chunk at `arg`.
pub const MSG_DESKTOP_CLIP_GET: u64 = 0x70C;
/// Maximum clipboard size held by the compositor.
pub const CLIPBOARD_MAX: usize = 1024;
pub const MSG_DESKTOP_ACK: u64 = 0x7FF;

/// Power management sub-commands passed to [`SyscallId::PowerControl`] and [`MSG_DESKTOP_POWER`].
pub const POWER_CMD_REBOOT: usize = 1;
pub const POWER_CMD_SHUTDOWN: usize = 2;

/// Maximum inline payload size inside [`IpcMessage`].
pub const IPC_MAX_DATA: usize = 96;

/// Maximum VFS path bytes carried inside [`VfsPacket`].
pub const VFS_MAX_PATH: usize = 64;

/// System call numbers passed in register `x8` on AArch64 `svc #0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum SyscallId {
    Exit = 0,
    Yield = 1,
    GetPid = 2,
    SpawnElf = 3,
    WaitPid = 4,
    GetSysCaps = 5,
    PowerControl = 6,
    PortCreate = 10,
    PortSend = 11,
    PortRecv = 12,
    PortCall = 13,
    PortReply = 14,
    ServiceRegister = 20,
    ServiceLookup = 21,
    GetUartMmioInfo = 30,
    GetSdMmioInfo = 31,
    IrqBind = 32,
    IrqAck = 33,
    GetFbMmioInfo = 34,
    MapFbPhys = 35,
    AllocDmaPage = 36,
    GetAudioMmioInfo = 37,
    GetUsbMmioInfo = 38,
    GetI2cMmioInfo = 39,
    ShmCreate = 40,
    ShmAllowPort = 41,
    ShmMap = 42,
    ShmUnmap = 43,
    GetV3dMmioInfo = 44,
    /// Maps firmware-allocated VideoCore memory (`MSG_FB_GPU_MEM_ALLOC`) into `drv-v3d`:
    /// `x0 = phys_addr, x1 = size_bytes`; returns the user VA. Bounded to the VideoCore RAM
    /// window, at most `GPU_MEM_MAP_MAX` bytes, once per process (TBA-2.2).
    MapGpuMem = 45,
    /// Physical base of a shared surface for the GPU: `x0 = shm_id, x1 = bytes needed`. Only
    /// for `drv-v3d`, only for regions it was authorised on, only when physically contiguous
    /// (TBA-2.3b).
    GpuShmPhys = 46,
    /// Mach-like dynamic virtual page allocator (`mach_vm_allocate`): `x0 = num_pages`.
    VmAllocate = 50,
    /// Mach-like W^X page protection updater (`mach_vm_protect`): `x0 = va, x1 = pages, x2 = vm_prot`.
    VmProtect = 51,
}

impl SyscallId {
    /// Converts a raw `x8` syscall number into [`SyscallId`].
    pub const fn from_raw(raw: usize) -> Option<Self> {
        match raw {
            0 => Some(Self::Exit),
            1 => Some(Self::Yield),
            2 => Some(Self::GetPid),
            3 => Some(Self::SpawnElf),
            4 => Some(Self::WaitPid),
            5 => Some(Self::GetSysCaps),
            6 => Some(Self::PowerControl),
            10 => Some(Self::PortCreate),
            11 => Some(Self::PortSend),
            12 => Some(Self::PortRecv),
            13 => Some(Self::PortCall),
            14 => Some(Self::PortReply),
            20 => Some(Self::ServiceRegister),
            21 => Some(Self::ServiceLookup),
            30 => Some(Self::GetUartMmioInfo),
            31 => Some(Self::GetSdMmioInfo),
            32 => Some(Self::IrqBind),
            33 => Some(Self::IrqAck),
            34 => Some(Self::GetFbMmioInfo),
            35 => Some(Self::MapFbPhys),
            36 => Some(Self::AllocDmaPage),
            37 => Some(Self::GetAudioMmioInfo),
            38 => Some(Self::GetUsbMmioInfo),
            39 => Some(Self::GetI2cMmioInfo),
            44 => Some(Self::GetV3dMmioInfo),
            45 => Some(Self::MapGpuMem),
            46 => Some(Self::GpuShmPhys),
            40 => Some(Self::ShmCreate),
            41 => Some(Self::ShmAllowPort),
            42 => Some(Self::ShmMap),
            43 => Some(Self::ShmUnmap),
            50 => Some(Self::VmAllocate),
            51 => Some(Self::VmProtect),
            _ => None,
        }
    }
}

/// Page protection bitflags for [`SyscallId::VmProtect`] (W^X enforced: WRITE | EXEC is invalid).
pub mod vm_prot {
    pub const READ: usize = 1 << 0;
    pub const WRITE: usize = 1 << 1;
    pub const EXEC: usize = 1 << 2;
    pub const RO: usize = READ;
    pub const RW: usize = READ | WRITE;
    pub const RX: usize = READ | EXEC;
}

/// Negative POSIX-aligned error codes returned in `x0`.
pub mod errno {
    pub const EPERM: isize = -1;
    pub const ENOENT: isize = -2;
    pub const EIO: isize = -5;
    pub const EAGAIN: isize = -11;
    pub const ENOMEM: isize = -12;
    pub const EFAULT: isize = -14;
    /// Resource already in use (e.g. a one-shot mapping was already made).
    pub const EBUSY: isize = -16;
    /// No such device (e.g. GPU block not powered / not emulated).
    pub const ENODEV: isize = -19;
    pub const EINVAL: isize = -22;
    pub const ENOSYS: isize = -38;
}

/// Capability rights bitmask for IPC ports.
pub mod rights {
    pub const SEND: u32 = 1 << 0;
    pub const RECEIVE: u32 = 1 << 1;
    pub const MANAGE: u32 = 1 << 2;
    pub const ALL: u32 = SEND | RECEIVE | MANAGE;
}

/// Fixed 128-byte IPC message passed between EL0 ports.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct IpcMessage {
    /// User-defined operation code (`MSG_*`).
    pub tag: u64,
    /// Stamped by kernel on delivery with the sender's process ID (`0` for kernel IRQ notify).
    pub sender_pid: u64,
    /// Kernel-supplied one-shot reply port handle for synchronous `port_call`.
    pub reply_port: u64,
    /// Valid byte count inside `data` (`0..=96`).
    pub len: u32,
    /// Optional status / flags field.
    pub flags: u32,
    /// Inline message payload.
    pub data: [u8; IPC_MAX_DATA],
}

const _: () = assert!(core::mem::size_of::<IpcMessage>() == 128);

impl IpcMessage {
    /// Creates an empty zeroed [`IpcMessage`] with `tag`.
    pub const fn new(tag: u64) -> Self {
        Self {
            tag,
            sender_pid: 0,
            reply_port: 0,
            len: 0,
            flags: 0,
            data: [0; IPC_MAX_DATA],
        }
    }

    /// Creates an [`IpcMessage`] containing up to [`IPC_MAX_DATA`] bytes from `bytes`.
    pub fn from_bytes(tag: u64, bytes: &[u8]) -> Self {
        let mut msg = Self::new(tag);
        let copy_len = bytes.len().min(IPC_MAX_DATA);
        msg.data[..copy_len].copy_from_slice(&bytes[..copy_len]);
        msg.len = copy_len as u32;
        msg
    }

    /// Returns the valid payload slice.
    pub fn payload(&self) -> &[u8] {
        let len = (self.len as usize).min(IPC_MAX_DATA);
        &self.data[..len]
    }
}

/// UART controller variant exposed to `drv-uart` via [`SyscallId::GetUartMmioInfo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum UartKind {
    Pl011 = 0,
    MiniUart = 1,
}

/// Device MMIO capability metadata returned to the userspace UART driver server.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UartMmioInfo {
    /// Mapped EL0 virtual base address of the UART register page.
    pub virt_base: usize,
    /// Controller type (`0` = PL011, `1` = Mini-UART).
    pub kind: u32,
    pub _pad: u32,
}

/// Device MMIO + IRQ metadata returned to the userspace SD/EMMC driver (`drv-sd`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SdMmioInfo {
    /// Mapped EL0 virtual base address of the EMMC register page.
    pub virt_base: usize,
    /// Hardware GPU IRQ line number assigned to EMMC.
    pub irq_num: u32,
    pub _pad: u32,
}

/// System hardware, memory, and wireless capability snapshot (`GetSysCaps`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SysCaps {
    pub ram_total_bytes: u64,
    pub ram_free_bytes: u64,
    pub uptime_ms: u64,
    pub cpu_count: u8,
    pub has_wifi: u8,
    pub has_bluetooth: u8,
    pub board_name_len: u8,
    pub board_name: [u8; 32],
}

impl SysCaps {
    pub const fn empty() -> Self {
        Self {
            ram_total_bytes: 0,
            ram_free_bytes: 0,
            uptime_ms: 0,
            cpu_count: 0,
            has_wifi: 0,
            has_bluetooth: 0,
            board_name_len: 0,
            board_name: [0; 32],
        }
    }

    pub fn board_name_str(&self) -> &str {
        let len = (self.board_name_len as usize).min(32);
        core::str::from_utf8(&self.board_name[..len]).unwrap_or("Raspberry Pi")
    }
}

/// Mailbox MMIO capability returned to the userspace display driver (`drv-fb`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FbMmioInfo {
    pub mbox_virt_base: usize,
    pub vc_bus_offset: usize,
}

/// Non-cacheable DMA buffer descriptor returned by [`SyscallId::AllocDmaPage`].
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DmaPageInfo {
    pub phys_addr: usize,
    pub user_va: usize,
}

/// PWM/Audio MMIO capability returned to `drv-audio`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AudioMmioInfo {
    pub virt_base: usize,
}

/// USB Host (`DWC2`) MMIO + IRQ capability returned to `drv-kbd`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UsbMmioInfo {
    pub virt_base: usize,
    pub irq_num: u32,
    pub _pad: u32,
}

/// VideoCore IV V3D register page returned to `drv-v3d`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct V3dMmioInfo {
    pub virt_base: usize,
}

/// HAT I2C controller + GPIO block capability returned to `drv-power`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct I2cMmioInfo {
    pub bsc_virt_base: usize,
    pub gpio_virt_base: usize,
}

/// Normalized keyboard event code used across `drv-kbd`, `compositor`, and `.hsapp` clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum KeyCode {
    None = 0,
    Char = 1,
    Enter = 2,
    Backspace = 3,
    Tab = 4,
    Esc = 5,
    Up = 6,
    Down = 7,
    Left = 8,
    Right = 9,
    F1 = 10,
    F2 = 11,
    CtrlS = 12,
    CtrlQ = 13,
    CtrlC = 14,
    CtrlN = 15,
    CtrlF = 16,
    AltTab = 17,
    /// Action dispatched from a Topbar contextual app menu item (`ch = action_id`).
    MenuAction = 18,
    /// Pointer button press inside the app surface (`ch` = [`pointer_btn`] mask,
    /// screen coordinates packed in [`DesktopPacket::arg`], see [`DesktopPacket::pointer_xy`]).
    PointerClick = 19,
    /// Mouse wheel step (`ch` = signed `i8` delta as `u8`; positive = scroll up / away from user).
    Scroll = 20,
    /// Paste from clipboard.
    CtrlV = 21,
    /// Cut to clipboard.
    CtrlX = 22,
    /// Select all.
    CtrlA = 23,
    /// Pointer moved while a button pressed inside the app is held (`ch` = held [`pointer_btn`]
    /// bits, coordinates in [`DesktopPacket::arg`]). Only sent between `PointerClick` and
    /// `PointerRelease` of the same press.
    PointerDrag = 24,
    /// Button released after a `PointerClick` delivered to the app (`ch` = released bits).
    PointerRelease = 25,
    /// Compositor -> app: the session is over (system menu "Return to Desktop", Setup wizard,
    /// ...). The app must exit; `libdelta-ui` exits the process inside `poll_event`.
    SessionEnd = 26,
    /// The SUPER (Windows / GUI) key was pressed and released on its own: open Start.
    Super = 27,
}

impl KeyCode {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Char,
            2 => Self::Enter,
            3 => Self::Backspace,
            4 => Self::Tab,
            5 => Self::Esc,
            6 => Self::Up,
            7 => Self::Down,
            8 => Self::Left,
            9 => Self::Right,
            10 => Self::F1,
            11 => Self::F2,
            12 => Self::CtrlS,
            13 => Self::CtrlQ,
            14 => Self::CtrlC,
            15 => Self::CtrlN,
            16 => Self::CtrlF,
            17 => Self::AltTab,
            18 => Self::MenuAction,
            19 => Self::PointerClick,
            20 => Self::Scroll,
            21 => Self::CtrlV,
            22 => Self::CtrlX,
            23 => Self::CtrlA,
            24 => Self::PointerDrag,
            25 => Self::PointerRelease,
            26 => Self::SessionEnd,
            27 => Self::Super,
            _ => Self::None,
        }
    }
}

/// Single keyboard event packet returned by `svc.kbd` (`MSG_KBD_READ`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct KbdPacket {
    pub kind: u8,
    pub ch: u8,
    pub _pad: [u8; 2],
}

const _: () = assert!(core::mem::size_of::<KbdPacket>() <= IPC_MAX_DATA);

/// [`KbdDiagPacket::flags`]: a HID keyboard is bound.
pub const KBD_DIAG_KEYBOARD: u8 = 1 << 0;
/// [`KbdDiagPacket::flags`]: a HID pointing device is bound.
pub const KBD_DIAG_POINTER: u8 = 1 << 1;
/// [`KbdDiagPacket::flags`]: at least one enumeration pass has completed.
pub const KBD_DIAG_PROBED: u8 = 1 << 2;

/// One line of the USB enumeration diagnostic log (`MSG_KBD_DIAG`): the request sets `line`,
/// the reply carries `count` total lines, binding `flags` and the text of line `line`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct KbdDiagPacket {
    pub line: u8,
    pub count: u8,
    pub len: u8,
    pub flags: u8,
    pub text: [u8; 80],
}

impl KbdDiagPacket {
    pub const fn empty() -> Self {
        Self {
            line: 0,
            count: 0,
            len: 0,
            flags: 0,
            text: [0; 80],
        }
    }

    pub fn text_str(&self) -> &str {
        core::str::from_utf8(&self.text[..usize::from(self.len).min(80)]).unwrap_or("")
    }
}

const _: () = assert!(core::mem::size_of::<KbdDiagPacket>() <= IPC_MAX_DATA);

/// Role of an MBR slot reported in [`SdPartEntry::role`].
pub mod sd_role {
    pub const UNUSED: u8 = 0;
    pub const BOOT: u8 = 1;
    pub const SYSTEM: u8 = 2;
    pub const USER: u8 = 3;
    pub const EXT2: u8 = 4;
    /// A partition the VFS did not mount.
    pub const OTHER: u8 = 5;
}

/// One primary MBR slot (`sectors == 0` = empty slot).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SdPartEntry {
    pub start_lba: u32,
    pub sectors: u32,
    pub part_type: u8,
    pub role: u8,
    pub _pad: [u8; 2],
}

/// Reply to `MSG_VFS_SD_LAYOUT`: card size, `MSG_SD_INFO` flags (`sd::SD_INFO_*`) and MBR slots.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SdLayoutPacket {
    pub card_sectors: u64,
    pub card_flags: u32,
    pub status: i32,
    pub parts: [SdPartEntry; 4],
}

const _: () = assert!(core::mem::size_of::<SdLayoutPacket>() <= IPC_MAX_DATA);

/// Pointer button bits used by [`PointerPacket::buttons`] and [`KeyCode::PointerClick`].
pub mod pointer_btn {
    pub const LEFT: u8 = 1 << 0;
    pub const RIGHT: u8 = 1 << 1;
    pub const MIDDLE: u8 = 1 << 2;
}

/// [`PointerPacket::flags`]: a pointing device is enumerated and bound.
pub const POINTER_FLAG_PRESENT: u8 = 1 << 0;
/// [`PointerPacket::flags`]: `x`/`y` are absolute (`0..=POINTER_ABS_MAX`, e.g. QEMU `usb-tablet`).
pub const POINTER_FLAG_ABSOLUTE: u8 = 1 << 1;
/// [`PointerPacket::flags`]: this packet carries a fresh HID report (otherwise it is an idle status reply).
pub const POINTER_FLAG_REPORT: u8 = 1 << 2;
/// Normalized absolute coordinate range delivered by `svc.kbd` for absolute pointing devices.
pub const POINTER_ABS_MAX: i32 = 0x7FFF;

/// One USB HID pointer report returned by `svc.kbd` (`MSG_KBD_POINTER`).
///
/// Relative devices (HID Boot Mouse) report deltas in `x`/`y`; absolute devices
/// (tablets / touch) report positions normalized to `0..=POINTER_ABS_MAX`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerPacket {
    pub x: i16,
    pub y: i16,
    /// Vertical wheel delta (positive = away from the user / scroll up).
    pub wheel: i8,
    /// Currently held [`pointer_btn`] bits.
    pub buttons: u8,
    /// `POINTER_FLAG_*` bits.
    pub flags: u8,
    pub _pad: u8,
}

const _: () = assert!(core::mem::size_of::<PointerPacket>() <= IPC_MAX_DATA);

/// Desktop Compositor IPC request/reply payload (`svc.desktop`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DesktopPacket {
    pub shm_id: u64,
    pub arg: u64,
    pub width: u32,
    pub height: u32,
    pub key_kind: u8,
    pub key_ch: u8,
    pub text_len: u8,
    pub reserved: u8,
    pub status: i32,
    pub text: [u8; 64],
}

const _: () = assert!(core::mem::size_of::<DesktopPacket>() <= IPC_MAX_DATA);

impl DesktopPacket {
    pub fn empty() -> Self {
        Self {
            shm_id: 0,
            arg: 0,
            width: 0,
            height: 0,
            key_kind: 0,
            key_ch: 0,
            text_len: 0,
            reserved: 0,
            status: 0,
            text: [0; 64],
        }
    }

    pub fn with_text(s: &[u8]) -> Self {
        let mut p = Self::empty();
        let n = s.len().min(64);
        p.text[..n].copy_from_slice(&s[..n]);
        p.text_len = n as u8;
        p
    }

    pub fn text_str(&self) -> &str {
        let n = (self.text_len as usize).min(64);
        core::str::from_utf8(&self.text[..n]).unwrap_or("")
    }

    /// Packs pointer screen coordinates into `arg` (`x` in bits `0..32`, `y` in bits `32..64`).
    pub fn set_pointer_xy(&mut self, x: u32, y: u32) {
        self.arg = u64::from(x) | (u64::from(y) << 32);
    }

    /// Unpacks pointer screen coordinates packed by [`Self::set_pointer_xy`].
    pub fn pointer_xy(&self) -> (u32, u32) {
        (self.arg as u32, (self.arg >> 32) as u32)
    }

    /// `MSG_DESKTOP_PRESENT` damage rectangle: origin in `arg` (as [`Self::set_pointer_xy`]),
    /// size in `width` / `height`. A zero size (legacy `present()`) means the whole frame.
    pub fn set_damage(&mut self, x: u32, y: u32, w: u32, h: u32) {
        self.set_pointer_xy(x, y);
        self.width = w;
        self.height = h;
    }

    /// Damage rectangle `(x, y, w, h)` set by [`Self::set_damage`], if any.
    pub fn damage(&self) -> Option<(u32, u32, u32, u32)> {
        let (x, y) = self.pointer_xy();
        (self.width > 0 && self.height > 0).then_some((x, y, self.width, self.height))
    }
}

/// Display status/present payload packed into [`IpcMessage::data`] for `svc.fb`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FbPacket {
    pub shm_id: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub bpp: u32,
    pub shm_bytes: u32,
    pub soc_temp_mc: i32,
    pub brightness: u8,
    pub hw_active: u8,
    pub _pad: [u8; 2],
    pub status: i32,
    /// `MSG_FB_PRESENT` damage rectangle `[x, y, w, h]` in pixels; `w == 0 || h == 0` presents
    /// the whole frame. Appended in `v0.7.10-rc.3`: `drv-fb` zero-fills it for shorter (older) packets.
    pub dirty: [u16; 4],
}

const _: () = assert!(core::mem::size_of::<FbPacket>() <= IPC_MAX_DATA);

impl FbPacket {
    /// All-zero packet (`dirty` = whole frame).
    pub const fn empty() -> Self {
        Self {
            shm_id: 0,
            width: 0,
            height: 0,
            pitch: 0,
            bpp: 0,
            shm_bytes: 0,
            soc_temp_mc: 0,
            brightness: 100,
            hw_active: 0,
            _pad: [0; 2],
            status: 0,
            dirty: [0; 4],
        }
    }
}

/// Real-time audio command/status payload packed into [`IpcMessage::data`] for `svc.audio`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AudioPacket {
    pub shm_id: u64,
    pub frames_mixed: u64,
    pub sample_count: u32,
    pub freq_hz: u16,
    pub duration_ms: u16,
    pub volume: u8,
    /// `0` = Auto / Wired 3.5mm Jack, `1` = HDMI, `2` = BT (when enabled).
    pub route: u8,
    pub playing: u8,
    pub jack_plugged: u8,
    pub rt_priority: u8,
    pub _pad: [u8; 3],
    pub status: i32,
}

const _: () = assert!(core::mem::size_of::<AudioPacket>() <= IPC_MAX_DATA);

/// Mounted filesystem statistics returned inside `Shm` or IPC by `MSG_VFS_STATFS`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VfsPartitionStat {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub mount_len: u8,
    pub fs_len: u8,
    pub writable: u8,
    pub expandable: u8,
    pub mount: [u8; 16],
    pub fs_type: [u8; 12],
}

const _: () = assert!(core::mem::size_of::<VfsPartitionStat>() <= 64);

/// Block I/O request payload packed into [`IpcMessage::data`] for `svc.sd`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SdIoPacket {
    pub lba: u64,
    pub shm_id: u64,
    pub count: u32,
    pub status: i32,
}

const _: () = assert!(core::mem::size_of::<SdIoPacket>() <= IPC_MAX_DATA);

/// VFS request/reply payload packed into [`IpcMessage::data`] for `svc.vfs`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VfsPacket {
    pub shm_id: u64,
    pub offset: u64,
    pub size: u32,
    pub path_len: u16,
    pub is_dir: u8,
    pub _pad: u8,
    pub status: i32,
    pub path: [u8; VFS_MAX_PATH],
}

const _: () = assert!(core::mem::size_of::<VfsPacket>() <= IPC_MAX_DATA);

impl VfsPacket {
    /// Creates an empty [`VfsPacket`] for `path`.
    pub fn for_path(path_bytes: &[u8]) -> Self {
        let mut pkt = Self {
            shm_id: 0,
            offset: 0,
            size: 0,
            path_len: 0,
            is_dir: 0,
            _pad: 0,
            status: 0,
            path: [0; VFS_MAX_PATH],
        };
        let n = path_bytes.len().min(VFS_MAX_PATH);
        pkt.path[..n].copy_from_slice(&path_bytes[..n]);
        pkt.path_len = n as u16;
        pkt
    }

    /// Returns the path slice.
    pub fn path_bytes(&self) -> &[u8] {
        let n = (self.path_len as usize).min(VFS_MAX_PATH);
        &self.path[..n]
    }
}

/// Encodes a `Copy` packet struct into an [`IpcMessage`].
pub fn pack_msg<T: Copy>(tag: u64, pkt: &T) -> IpcMessage {
    let mut msg = IpcMessage::new(tag);
    let sz = core::mem::size_of::<T>().min(IPC_MAX_DATA);
    // SAFETY: `pkt` is a valid `T` value and `sz <= IPC_MAX_DATA`.
    let src = unsafe { core::slice::from_raw_parts((pkt as *const T).cast::<u8>(), sz) };
    msg.data[..sz].copy_from_slice(src);
    msg.len = sz as u32;
    msg
}

/// Decodes a `Copy` packet struct from an [`IpcMessage`].
pub fn unpack_msg<T: Copy>(msg: &IpcMessage) -> Option<T> {
    let sz = core::mem::size_of::<T>();
    if (msg.len as usize) < sz || sz > IPC_MAX_DATA {
        return None;
    }
    // SAFETY: `msg.data` holds at least `sz` initialized bytes; `read_unaligned` handles alignment.
    Some(unsafe { core::ptr::read_unaligned(msg.data.as_ptr().cast::<T>()) })
}
