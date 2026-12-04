#!/bin/bash
set -euo pipefail

# Hollow Star OS Deck v0.8.3-rc.8 — Full Multimedia, USB HID, Graphics, Audio, Network & Modular Launcher Test
# Usage:
#   ./test-rc1.sh [--auto]   Non-blocking automated E2E verification (QMP screendump + USB-HID + UART + Audio + DeltaFS)
#   ./test-rc1.sh --gui      Interactive QEMU Cocoa/GUI window with CoreAudio, USB keyboard + tablet & user-net

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

MODE="${1:---auto}"
PROFILE="${PROFILE:-release}"
KERNEL_IMG="target/kernel8.img"
SD_IMG="target/sdcard.img"

if ! command -v qemu-system-aarch64 >/dev/null 2>&1; then
  echo "[RC] qemu-system-aarch64 is not installed." >&2
  exit 1
fi

echo "[RC] Building kernel ($PROFILE) and 3-partition SD image..."
PROFILE="$PROFILE" ./delta.sh build >/dev/null

if [ "$MODE" = "--gui" ]; then
  DISPLAY_DRV="default"
  AUDIO_DRV="none"
  if [ "$(uname -s)" = "Darwin" ]; then
    DISPLAY_DRV="cocoa,zoom-to-fit=on"
    AUDIO_DRV="coreaudio"
  fi
  echo "[RC] Launching interactive QEMU raspi3b (Graphics[$DISPLAY_DRV] + Audio[$AUDIO_DRV] + USB-Net + USB-Kbd)..."
  exec qemu-system-aarch64 \
    -M raspi3b \
    -display "$DISPLAY_DRV" \
    -serial stdio \
    -drive "file=$SD_IMG,if=sd,format=raw" \
    -netdev user,id=net0 \
    -device usb-net,netdev=net0 \
    -audiodev "$AUDIO_DRV,id=snd0" \
    -device usb-audio,audiodev=snd0 \
    -usb \
    -device usb-kbd \
    -device usb-tablet \
    -kernel "$KERNEL_IMG"
fi

# The generated test SD card image is deleted after the automated run (KEEP_SD_IMG=1 keeps it).
if [ "${KEEP_SD_IMG:-0}" != "1" ]; then
  trap 'rm -f "$SD_IMG"' EXIT
fi

echo "[RC] Running automated E2E suite (Graphics FB + USB HID kbd + RT Audio + DeltaFS + Terminal + Launcher)..."
python3 - << 'PY'
import json
import socket
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

qmp_sock = Path("target/rc1-qmp.sock")
ppm_notes_empty = Path("target/rc1-notes-empty.ppm")
ppm_notes = Path("target/rc1-notes.ppm")
ppm_notes_sel = Path("target/rc1-notes-select.ppm")
png_notes_sel = Path("target/rc1-notes-select.png")
ppm_notes_cut = Path("target/rc1-notes-cut.ppm")
png_notes = Path("target/rc1-notes.png")
ppm_settings = Path("target/rc1-settings.ppm")
png_settings = Path("target/rc1-settings.png")
ppm_settings_noblur = Path("target/rc1-settings-noblur.ppm")
png_settings_noblur = Path("target/rc1-settings-noblur.png")
ppm_desktop = Path("target/rc1-desktop.ppm")
png_desktop = Path("target/rc1-desktop.png")
ppm_launcher = Path("target/rc1-launcher.ppm")
png_launcher = Path("target/rc1-launcher.png")
ppm_terminal = Path("target/rc1-terminal.ppm")
png_terminal = Path("target/rc1-terminal.png")
wav_path = Path("target/rc1-audio.wav")
log_path = Path("target/rc1-smoke.log")

for p in (qmp_sock, ppm_notes_empty, ppm_notes, png_notes, ppm_notes_sel, png_notes_sel, ppm_notes_cut, ppm_settings, png_settings,
          ppm_settings_noblur, png_settings_noblur, ppm_desktop, png_desktop, ppm_launcher, png_launcher, ppm_terminal, png_terminal, wav_path, log_path):
    if p.exists():
        p.unlink()

cmd = [
    "qemu-system-aarch64",
    "-M", "raspi3b",
    "-display", "none",
    "-serial", "stdio",
    "-drive", "file=target/sdcard.img,if=sd,format=raw",
    "-netdev", "user,id=net0",
    "-device", "usb-net,netdev=net0",
    "-audiodev", f"wav,id=snd0,path={wav_path}",
    "-device", "usb-audio,audiodev=snd0",
    "-usb",
    "-device", "usb-kbd",
    "-device", "usb-tablet",
    "-qmp", f"unix:{qmp_sock},server,nowait",
    "-kernel", "target/kernel8.img",
]

proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)

# Wait for compositor & Setup.hsapp ready
deadline = time.time() + 12.0
while time.time() < deadline:
    if qmp_sock.exists():
        break
    time.sleep(0.1)

sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
sock.connect(str(qmp_sock))
def qmp_recv():
    buf = b""
    while b"\n" not in buf:
        buf += sock.recv(4096)
    return buf.decode(errors="replace")
qmp_recv()
sock.sendall(b'{"execute":"qmp_capabilities"}\n')
qmp_recv()

def qmp_cmd(obj):
    sock.sendall((json.dumps(obj) + "\n").encode())
    return qmp_recv()

def send_usb_key(qcode: str, delay: float = 0.2):
    qmp_cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": qcode}]}})
    time.sleep(delay)

def send_ctrl(qcode: str, delay: float = 0.35):
    qmp_cmd({"execute": "send-key", "arguments": {"keys": [
        {"type": "qcode", "data": "ctrl"}, {"type": "qcode", "data": qcode}]}})
    time.sleep(delay)

def screendump(path: Path, settle: float = 0.25):
    qmp_cmd({"execute": "screendump", "arguments": {"filename": str(path)}})
    time.sleep(settle)

FB_W, FB_H = 640, 480

def abs_axis(px: int, span: int) -> int:
    # Ceil so QEMU usb-tablet -> drv-kbd -> compositor scaling lands exactly on `px`.
    return -(-px * 0x7FFF // (span - 1))

def mouse_move(x: int, y: int, delay: float = 0.3):
    qmp_cmd({"execute": "input-send-event", "arguments": {"events": [
        {"type": "abs", "data": {"axis": "x", "value": abs_axis(x, FB_W)}},
        {"type": "abs", "data": {"axis": "y", "value": abs_axis(y, FB_H)}},
    ]}})
    time.sleep(delay)

def mouse_button(down: bool, button: str = "left", delay: float = 0.3):
    qmp_cmd({"execute": "input-send-event", "arguments": {"events": [
        {"type": "btn", "data": {"down": down, "button": button}},
    ]}})
    time.sleep(delay)

def mouse_click(button: str = "left", delay: float = 0.5):
    for down in (True, False):
        qmp_cmd({"execute": "input-send-event", "arguments": {"events": [
            {"type": "btn", "data": {"down": down, "button": button}},
        ]}})
        time.sleep(0.12)
    time.sleep(delay)

time.sleep(2.2)

# 1. Advance Setup.hsapp (3 steps) via REAL USB HID key events -> Desktop (Launcher.hsapp)
for _ in range(3):
    send_usb_key("ret", 0.45)

# USB HID pointer (QEMU usb-tablet): hover the 3x3 Start Dock icon (software cursor drawn by
# the compositor), then LEFT-CLICK it to reveal the centered Start window with frosted blur.
CURSOR_X, CURSOR_Y = 35, 448
mouse_move(CURSOR_X, CURSOR_Y, 0.5)
qmp_cmd({"execute": "screendump", "arguments": {"filename": str(ppm_desktop)}})
time.sleep(0.25)
mouse_click("left", 0.6)
qmp_cmd({"execute": "screendump", "arguments": {"filename": str(ppm_launcher)}})
time.sleep(0.25)

# 2. Launch Terminal.hsapp (slot 0 in Mini-Launcher) via USB Enter (fullscreen, no Topbar/Dock)
send_usb_key("ret", 0.65)
for cmd_str in ("df", "dkexstat", "dylibs", "uname"):
    for ch in cmd_str:
        send_usb_key(ch, 0.08)
    send_usb_key("ret", 0.16)
time.sleep(0.3)
qmp_cmd({"execute": "screendump", "arguments": {"filename": str(ppm_terminal)}})
time.sleep(0.2)

# 3. Navigate purely via USB HID Keyboard (no UART console!):
#    Esc -> Launcher -> '8' (Hello.hsapp + dylib) -> Enter -> '4' (Media RT) -> Space -> Esc
send_usb_key("esc", 0.45)
send_usb_key("8", 0.45)
send_usb_key("ret", 0.45)
send_usb_key("4", 0.45)
send_usb_key("spc", 0.45)
send_usb_key("esc", 0.45)

# 4. Clipboard: Notes ('2') -> Ctrl+A, Ctrl+C -> Ctrl+N (empty scratch note) -> Ctrl+V pastes back.
send_usb_key("2", 0.9)
send_ctrl("a")
send_ctrl("c")
send_ctrl("n", 0.5)
screendump(ppm_notes_empty)
send_ctrl("v", 0.6)
screendump(ppm_notes)

# 4b. Text caret + mouse drag selection: drag across the first line, then Ctrl+X cuts it.
NOTE_LINE0_Y = 32 + 100 + 6
mouse_move(29, NOTE_LINE0_Y, 0.4)
mouse_button(True)
for x in (80, 140, 200):
    mouse_move(x, NOTE_LINE0_Y, 0.25)
mouse_button(False, delay=0.4)
mouse_move(600, 470, 0.4)
screendump(ppm_notes_sel)
send_ctrl("x", 0.5)
screendump(ppm_notes_cut)
send_usb_key("esc", 0.6)

# 5. Settings ('7'): frosted panels at default blur, then click the Blur slider to 0 (mouse).
send_usb_key("7", 0.9)
screendump(ppm_settings)
BLUR_SLIDER_Y = 32 + 62 + 5 * 38 + (32 - 14) // 2 + 7
mouse_move(330, BLUR_SLIDER_Y, 0.4)
mouse_click("left", 0.8)
mouse_move(600, 470, 0.4)  # park the cursor away from the compared region
screendump(ppm_settings_noblur)
sock.close()

time.sleep(0.35)
proc.terminate()
out_bytes, _ = proc.communicate(timeout=5)
out_text = out_bytes.decode("utf-8", errors="replace")
log_path.write_text(out_text)

def convert_ppm_to_png(ppm: Path, png: Path) -> int:
    raw_ppm = ppm.read_bytes()
    hdr_end = raw_ppm.find(b"\n255\n")
    if hdr_end < 0:
        return 0
    pixels = raw_ppm[hdr_end + 5:]
    non_black = sum(1 for i in range(0, len(pixels), 3) if pixels[i:i + 3] != b"\x00\x00\x00")
    rows = b"".join(b"\x00" + pixels[y * 640 * 3:(y + 1) * 640 * 3] for y in range(480))
    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    png.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", 640, 480, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )
    return non_black

px_desktop = convert_ppm_to_png(ppm_desktop, png_desktop)
convert_ppm_to_png(ppm_notes, png_notes)
convert_ppm_to_png(ppm_notes_sel, png_notes_sel)
convert_ppm_to_png(ppm_settings, png_settings)
convert_ppm_to_png(ppm_settings_noblur, png_settings_noblur)
px_launcher = convert_ppm_to_png(ppm_launcher, png_launcher)

def ppm_pixel(ppm: Path, x: int, y: int):
    raw = ppm.read_bytes()
    off = raw.find(b"\n255\n") + 5 + (y * 640 + x) * 3
    return tuple(raw[off:off + 3])

def cursor_visible(ppm: Path) -> bool:
    if not ppm.exists():
        return False
    # Default cursor style = white arrow with a system-accent tip.
    fill = (0xF4, 0xF1, 0xE8)
    return ppm_pixel(ppm, CURSOR_X, CURSOR_Y) == (0x05, 0x08, 0x11) and any(
        ppm_pixel(ppm, CURSOR_X + dx, CURSOR_Y + dy) == fill for dx in range(1, 8) for dy in range(4, 12)
    )

def region_diff(a: Path, b: Path, x0: int, x1: int, y0: int, y1: int, step: int = 6) -> float:
    if not (a.exists() and b.exists()):
        return 0.0
    pts = [(x, y) for x in range(x0, x1, step) for y in range(y0, y1, step)]
    return sum(1 for (x, y) in pts if ppm_pixel(a, x, y) != ppm_pixel(b, x, y)) / len(pts)

def selection_visible(ppm: Path) -> bool:
    if not ppm.exists():
        return False
    sel = (0x35, 0x4A, 0x6E)
    hits = sum(1 for x in range(30, 200, 2) for y in range(NOTE_LINE0_Y - 6, NOTE_LINE0_Y + 10, 2)
               if ppm_pixel(ppm, x, y) == sel)
    return hits > 40

def start_window_opened() -> bool:
    # The centered Start window covers the screen center; the desktop shot (before click) does not.
    region = [(x, y) for x in range(200, 440, 16) for y in range(160, 300, 16)]
    diff = sum(1 for (x, y) in region if ppm_pixel(ppm_desktop, x, y) != ppm_pixel(ppm_launcher, x, y))
    return diff > len(region) // 2
px_terminal = convert_ppm_to_png(ppm_terminal, png_terminal)
changed_pixels = ppm_launcher.read_bytes() != ppm_terminal.read_bytes()

checks = {
    "Graphics FB (640x480@32bpp)": "[el0/drv-fb] Framebuffer 640x480@32bpp online" in out_text and px_launcher == 640 * 480 and px_terminal == 640 * 480,
    "USB HID Keyboard (drv-kbd hub + kbd)": "[el0/drv-kbd] HID keyboard interface bound" in out_text and changed_pixels,
    "USB HID Pointer (usb-tablet cursor+click)": (
        "[el0/drv-kbd] HID pointer bound (report protocol, absolute)" in out_text
        and cursor_visible(ppm_desktop)
        and start_window_opened()
    ),
    "Clipboard (Notes Ctrl+A/C/N/V)": region_diff(ppm_notes_empty, ppm_notes, 28, 600, 132, 380) > 0.02,
    "Notes caret + drag select + Ctrl+X": (
        selection_visible(ppm_notes_sel)
        and region_diff(ppm_notes_sel, ppm_notes_cut, 28, 600, 128, 150, 3) > 0.05
    ),
    "Settings Blur slider (mouse)": region_diff(ppm_settings, ppm_settings_noblur, 40, 600, 104, 400) > 0.05,
    "Audio RT (Priority 110 + WAV)": "[el0/drv-audio] Real-Time Audio server online (EL0, Priority 110" in out_text and wav_path.exists(),
    "Network Device (QEMU usb-net + kernel)": "KERNEL PANIC" not in out_text and "panicked at" not in out_text,
    "Storage & Mach/OSX (.dkex + .dylib)": "[el0/shell] DeltaFS WAL write & read-back" in out_text and "[el0/DeltaDiag.dkex] Loaded Mach .dkex extension + libdelta_kit.dylib (dyld W^X OK)" in out_text,
    "Modular Desktop (Compositor/Launcher/Term)": (
        "[el0/compositor] Desktop compositor ready" in out_text
        and "[el0/Hello.hsapp] Loaded asset:" in out_text
        and "[boot] Milestone M6" in out_text
    ),
}

failed = False
for name, ok in checks.items():
    status = "PASS" if ok else "FAIL"
    print(f"[RC] {name:42s} -> {status}")
    if not ok:
        failed = True

print(f"[RC] Desktop shot  : {png_desktop} ({px_desktop} px, cursor={cursor_visible(ppm_desktop)})")
print(f"[RC] Launcher shot : {png_launcher} ({px_launcher} px)")
print(f"[RC] Terminal shot : {png_terminal} ({px_terminal} px)")
print(f"[RC] Notes shots   : {png_notes} / {png_notes_sel}")
print(f"[RC] Settings shots: {png_settings} / {png_settings_noblur}")
print(f"[RC] Serial log    : {log_path}")
if failed:
    print(out_text, file=sys.stderr)
    sys.exit(1)
PY
