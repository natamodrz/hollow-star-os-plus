//! EL0 client wrapper for the Hollow Star OS Deck Desktop Compositor (`svc.desktop`).

use crate::delta_abi::{
    CLIPBOARD_MAX, DesktopPacket, IpcMessage, KeyCode, MSG_DESKTOP_ACK, MSG_DESKTOP_CLIP_GET,
    MSG_DESKTOP_CLIP_SET, MSG_DESKTOP_CONNECT, MSG_DESKTOP_EXIT_TO_SHELL, MSG_DESKTOP_LAUNCH,
    MSG_DESKTOP_OPEN_MENU, MSG_DESKTOP_POLL_KEY, MSG_DESKTOP_POWER, MSG_DESKTOP_PRESENT,
    MSG_DESKTOP_REFRESH_CFG, MSG_DESKTOP_SET_MENU, MSG_DESKTOP_SET_MODE, POWER_CMD_REBOOT,
    POWER_CMD_SHUTDOWN, SVC_DESKTOP, pack_msg, unpack_msg,
};
use crate::gfx::{Canvas, FB_H, FB_W};

/// Unified input event delivered by the compositor (`MSG_DESKTOP_POLL_KEY`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    /// Keyboard key / Topbar menu action (`KeyCode`, character or action id).
    Key(KeyCode, u8),
    /// Pointer button press at screen coordinates (`buttons` = `pointer_btn` bits that went down).
    Click { x: i32, y: i32, buttons: u8 },
    /// Mouse wheel step (positive = scroll up).
    Scroll(i8),
    /// Pointer moved while the button of a delivered `Click` is still held.
    Drag { x: i32, y: i32, buttons: u8 },
    /// Button of a delivered `Click` released.
    Release { x: i32, y: i32, buttons: u8 },
}

pub struct DesktopClient {
    port_cap: usize,
    shm_id: u64,
    pub canvas: Canvas,
    pub launch_arg: u64,
    /// Scratch `Shm` backing [`Canvas::frost_box`] (allocated by [`Self::set_frost`]).
    frost_shm: Option<(u64, usize)>,
    frost_radius: u8,
}

impl DesktopClient {
    /// Connects to `svc.desktop`, queries the active fullscreen surface geometry,
    /// allocates a `width * height * 4` `Shm` canvas, and retrieves the launch argument.
    pub fn connect() -> Result<Self, isize> {
        let port_cap = libdelta::wait_for_service(SVC_DESKTOP);
        let (shm_id, canvas, launch_arg) = Self::attach_surface(port_cap)?;
        Ok(Self {
            port_cap,
            shm_id,
            canvas,
            launch_arg,
            frost_shm: None,
            frost_radius: 0,
        })
    }

    fn attach_surface(port_cap: usize) -> Result<(u64, Canvas, u64), isize> {
        // Probe active resolution first (`shm_id == 0` returns current compositor `(width, height, arg)`).
        let probe_req = pack_msg(MSG_DESKTOP_CONNECT, &DesktopPacket::empty());
        let mut probe_reply = IpcMessage::new(0);
        let (w, h, launch_arg) = if libdelta::port_call(port_cap, &probe_req, &mut probe_reply)
            .is_ok()
            && probe_reply.tag == MSG_DESKTOP_ACK
            && let Some(p) = unpack_msg::<DesktopPacket>(&probe_reply)
            && p.width > 0
            && p.height > 0
        {
            (p.width as usize, p.height as usize, p.arg)
        } else {
            (FB_W, FB_H, 0)
        };

        let shm_bytes = w * h * 4;
        let (shm_id, shm_va) = libdelta::shm_create(shm_bytes)?;
        if let Err(e) = libdelta::shm_allow_port(shm_id, port_cap) {
            let _ = libdelta::shm_unmap(shm_id);
            return Err(e);
        }

        let mut req_pkt = DesktopPacket::empty();
        req_pkt.shm_id = shm_id;
        req_pkt.width = w as u32;
        req_pkt.height = h as u32;

        let req = pack_msg(MSG_DESKTOP_CONNECT, &req_pkt);
        let mut reply = IpcMessage::new(0);
        if let Err(e) = libdelta::port_call(port_cap, &req, &mut reply) {
            let _ = libdelta::shm_unmap(shm_id);
            return Err(e);
        }
        if reply.tag != MSG_DESKTOP_ACK {
            let _ = libdelta::shm_unmap(shm_id);
            return Err(-5);
        }
        let Some(pkt) = unpack_msg::<DesktopPacket>(&reply) else {
            let _ = libdelta::shm_unmap(shm_id);
            return Err(-5);
        };
        if pkt.status < 0 {
            let _ = libdelta::shm_unmap(shm_id);
            return Err(pkt.status as isize);
        }

        // SAFETY: `shm_va` maps `w * h * 4` bytes of writable client-owned `Shm`.
        let canvas = unsafe { Canvas::from_shm(shm_va, w, h) };
        Ok((shm_id, canvas, launch_arg.max(pkt.arg)))
    }

    /// Requests a live display resolution change and reallocates this app's surface `Shm`.
    pub fn set_resolution(&mut self, width: u32, height: u32) -> Result<(), isize> {
        let mut pkt = DesktopPacket::empty();
        pkt.width = width;
        pkt.height = height;
        let req = pack_msg(MSG_DESKTOP_SET_MODE, &pkt);
        let mut reply = IpcMessage::new(0);
        libdelta::port_call(self.port_cap, &req, &mut reply)?;
        if reply.tag != MSG_DESKTOP_ACK {
            return Err(-5);
        }
        if let Some(rep) = unpack_msg::<DesktopPacket>(&reply)
            && rep.status < 0
        {
            return Err(rep.status as isize);
        }
        let _ = libdelta::shm_unmap(self.shm_id);
        let (new_id, new_canvas, _) = Self::attach_surface(self.port_cap)?;
        self.shm_id = new_id;
        self.canvas = new_canvas;
        self.release_frost();
        self.set_frost(self.frost_radius);
        Ok(())
    }

    /// Enables frosted-glass panels ([`Canvas::frost_box`]) with blur `radius` (`0` = off),
    /// allocating a private full-surface scratch `Shm` on first use.
    pub fn set_frost(&mut self, radius: u8) {
        self.frost_radius = radius;
        if radius > 0 && self.frost_shm.is_none() {
            let bytes = self.canvas.width * self.canvas.height * 4;
            self.frost_shm = libdelta::shm_create(bytes).ok();
        }
        let scratch = match self.frost_shm {
            Some((_, va)) if radius > 0 => {
                // SAFETY: `frost_shm` is a private `width * height * 4`-byte `Shm` mapping owned by
                // this client for as long as it is attached to `canvas` (released before unmap).
                Some(unsafe {
                    core::slice::from_raw_parts_mut(
                        va as *mut u32,
                        self.canvas.width * self.canvas.height,
                    )
                })
            }
            _ => None,
        };
        self.canvas.set_frost(scratch, radius);
    }

    fn release_frost(&mut self) {
        self.canvas.set_frost(None, 0);
        if let Some((id, _)) = self.frost_shm.take() {
            let _ = libdelta::shm_unmap(id);
        }
    }

    /// Copies `data` (truncated to [`CLIPBOARD_MAX`]) into the system clipboard.
    pub fn clipboard_set(&self, data: &[u8]) {
        let data = &data[..data.len().min(CLIPBOARD_MAX)];
        let mut off = 0usize;
        loop {
            let end = (off + 64).min(data.len());
            let mut pkt = DesktopPacket::with_text(&data[off..end]);
            pkt.arg = off as u64;
            pkt.width = data.len() as u32;
            let req = pack_msg(MSG_DESKTOP_CLIP_SET, &pkt);
            let mut reply = IpcMessage::new(0);
            if libdelta::port_call(self.port_cap, &req, &mut reply).is_err() {
                return;
            }
            off = end;
            if off >= data.len() {
                return;
            }
        }
    }

    /// Reads the system clipboard into `out`; returns the number of bytes copied.
    pub fn clipboard_get(&self, out: &mut [u8]) -> usize {
        let mut off = 0usize;
        let mut total = usize::MAX;
        while off < out.len() && off < total {
            let mut pkt = DesktopPacket::empty();
            pkt.arg = off as u64;
            let req = pack_msg(MSG_DESKTOP_CLIP_GET, &pkt);
            let mut reply = IpcMessage::new(0);
            if libdelta::port_call(self.port_cap, &req, &mut reply).is_err()
                || reply.tag != MSG_DESKTOP_ACK
            {
                break;
            }
            let Some(rep) = unpack_msg::<DesktopPacket>(&reply) else {
                break;
            };
            total = rep.width as usize;
            let n = usize::from(rep.text_len)
                .min(64)
                .min(out.len() - off)
                .min(total.saturating_sub(off));
            if n == 0 {
                break;
            }
            out[off..off + n].copy_from_slice(&rep.text[..n]);
            off += n;
        }
        off
    }

    /// Tells the compositor to present the current fullscreen app surface.
    pub fn present(&self) {
        let mut pkt = DesktopPacket::empty();
        pkt.shm_id = self.shm_id;
        let req = pack_msg(MSG_DESKTOP_PRESENT, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Presents only the screen rectangle `(x, y, w, h)` (e.g. a blinking caret), so the
    /// compositor copies and flushes a few hundred pixels instead of the whole frame. The rest
    /// of the canvas must be unchanged since the last present.
    pub fn present_rect(&self, x: i32, y: i32, w: i32, h: i32) {
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = (x + w, y + h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let mut pkt = DesktopPacket::empty();
        pkt.shm_id = self.shm_id;
        pkt.set_damage(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
        let req = pack_msg(MSG_DESKTOP_PRESENT, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Polls one unified keyboard event (`svc.kbd`) from the compositor.
    ///
    /// Legacy keyboard-only API: mouse clicks are dropped and wheel steps are translated to
    /// [`KeyCode::Up`] / [`KeyCode::Down`] so list-based apps scroll without changes.
    /// Use [`Self::poll_event`] to receive pointer clicks with coordinates.
    pub fn poll_key(&self) -> Option<(KeyCode, u8)> {
        match self.poll_event()? {
            InputEvent::Key(code, ch) => Some((code, ch)),
            InputEvent::Scroll(d) if d > 0 => Some((KeyCode::Up, 0)),
            InputEvent::Scroll(d) if d < 0 => Some((KeyCode::Down, 0)),
            _ => None,
        }
    }

    /// Polls one unified input event (keyboard, pointer click or wheel) from the compositor.
    pub fn poll_event(&self) -> Option<InputEvent> {
        let req = pack_msg(MSG_DESKTOP_POLL_KEY, &DesktopPacket::empty());
        let mut reply = IpcMessage::new(0);
        libdelta::port_call(self.port_cap, &req, &mut reply).ok()?;
        if reply.tag != MSG_DESKTOP_ACK {
            return None;
        }
        let pkt = unpack_msg::<DesktopPacket>(&reply)?;
        match KeyCode::from_u8(pkt.key_kind) {
            KeyCode::None => None,
            KeyCode::SessionEnd => {
                // The compositor ended this session and waits for the process to exit: any
                // further request would deadlock it. Release our buffers and exit right away.
                if let Some((id, _)) = self.frost_shm {
                    let _ = libdelta::shm_unmap(id);
                }
                let _ = libdelta::shm_unmap(self.shm_id);
                libdelta::exit(0)
            }
            KeyCode::PointerClick => {
                let (x, y) = pkt.pointer_xy();
                Some(InputEvent::Click {
                    x: x as i32,
                    y: y as i32,
                    buttons: pkt.key_ch,
                })
            }
            KeyCode::Scroll => Some(InputEvent::Scroll(pkt.key_ch as i8)),
            KeyCode::PointerDrag => {
                let (x, y) = pkt.pointer_xy();
                Some(InputEvent::Drag {
                    x: x as i32,
                    y: y as i32,
                    buttons: pkt.key_ch,
                })
            }
            KeyCode::PointerRelease => {
                let (x, y) = pkt.pointer_xy();
                Some(InputEvent::Release {
                    x: x as i32,
                    y: y as i32,
                    buttons: pkt.key_ch,
                })
            }
            code => Some(InputEvent::Key(code, pkt.key_ch)),
        }
    }

    /// Asks the compositor to launch `exec_path` (e.g., `"/system/apps/Terminal.hsapp/exec"`)
    /// with an optional `arg` as soon as this application exits.
    pub fn request_launch(&self, exec_path: &str, arg: u64) {
        let mut pkt = DesktopPacket::with_text(exec_path.as_bytes());
        pkt.arg = arg;
        let req = pack_msg(MSG_DESKTOP_LAUNCH, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Notifies the compositor that `/user/config/os.cfg` changed (language, clock, volume).
    pub fn notify_config_updated(&self) {
        let req = pack_msg(MSG_DESKTOP_REFRESH_CFG, &DesktopPacket::empty());
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Asks the compositor to reset cleanly to the Desktop (`Launcher.hsapp`).
    pub fn request_exit_to_shell(&self) {
        let req = pack_msg(MSG_DESKTOP_EXIT_TO_SHELL, &DesktopPacket::empty());
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Clears all contextual Topbar menus registered by the current application.
    pub fn clear_menus(&self) {
        let pkt = DesktopPacket::empty();
        let req = pack_msg(MSG_DESKTOP_SET_MENU, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Registers a contextual Topbar menu tab (`slot` = `1..=3`) for the active application.
    pub fn add_menu(&self, slot: u8, title: &str) {
        let mut pkt = DesktopPacket::with_text(title.as_bytes());
        pkt.reserved = slot;
        pkt.key_kind = 1;
        let req = pack_msg(MSG_DESKTOP_SET_MENU, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Appends a clickable/selectable action item to contextual menu tab `slot` (`1..=3`).
    pub fn add_menu_item(&self, slot: u8, action_id: u8, label: &str) {
        let mut pkt = DesktopPacket::with_text(label.as_bytes());
        pkt.reserved = slot;
        pkt.key_kind = 0;
        pkt.arg = u64::from(action_id);
        let req = pack_msg(MSG_DESKTOP_SET_MENU, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Replaces all contextual Topbar menu tabs (`up to 3`) and their items atomically.
    pub fn set_contextual_menus(&self, menus: &[(&str, &[(u8, &str)])]) {
        self.clear_menus();
        for (idx, (title, items)) in menus.iter().take(3).enumerate() {
            let slot = (idx + 1) as u8;
            self.add_menu(slot, title);
            for &(action_id, label) in *items {
                self.add_menu_item(slot, action_id, label);
            }
        }
    }

    /// Opens the persistent Topbar menu dropdown from the active application (`[F2]` / `Tab`).
    pub fn open_topbar_menu(&self) {
        let req = pack_msg(MSG_DESKTOP_OPEN_MENU, &DesktopPacket::empty());
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Requests the compositor to reboot the system cleanly (`PowerControl::Reboot`).
    pub fn request_reboot(&self) {
        let mut pkt = DesktopPacket::empty();
        pkt.arg = POWER_CMD_REBOOT as u64;
        let req = pack_msg(MSG_DESKTOP_POWER, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }

    /// Requests the compositor to shut down / halt the system cleanly (`PowerControl::Shutdown`).
    pub fn request_shutdown(&self) {
        let mut pkt = DesktopPacket::empty();
        pkt.arg = POWER_CMD_SHUTDOWN as u64;
        let req = pack_msg(MSG_DESKTOP_POWER, &pkt);
        let mut reply = IpcMessage::new(0);
        let _ = libdelta::port_call(self.port_cap, &req, &mut reply);
    }
}

impl Drop for DesktopClient {
    fn drop(&mut self) {
        self.release_frost();
        let _ = libdelta::shm_unmap(self.shm_id);
    }
}
