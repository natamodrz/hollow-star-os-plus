#!/usr/bin/env python3
"""Cross-platform (macOS / Linux) SD card detector and interactive image flasher
for Hollow Star OS Deck test images built by `build-test-image.sh`.
"""

from __future__ import annotations

import argparse
import json
import platform
import plistlib
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path


@dataclass
class DiskEntry:
    dev: str          # e.g. /dev/disk4 or /dev/sdb
    raw_dev: str      # e.g. /dev/rdisk4 or /dev/sdb
    disk_id: str      # e.g. disk4 or sdb
    size_bytes: int
    model: str
    transport: str
    removable: bool
    virtual: bool
    is_system: bool
    mountpoints: str

    def human_size(self) -> str:
        if self.size_bytes <= 0:
            return "0 B"
        gb = self.size_bytes / 1_000_000_000
        if gb >= 1.0:
            return f"{gb:.1f} GB"
        mb = self.size_bytes / 1_000_000
        return f"{mb:.0f} MB"

    def is_safe_target(self) -> bool:
        return not self.virtual and not self.is_system and self.removable


def detect_os() -> str:
    sys_name = platform.system()
    if sys_name == "Darwin":
        return "macos"
    if sys_name == "Linux":
        return "linux"
    print(f"[flash] Nieobsługiwany system operacyjny: {sys_name} (wymagany macOS lub Linux).", file=sys.stderr)
    raise SystemExit(1)


def list_disks_macos() -> list[DiskEntry]:
    raw_list = subprocess.check_output(["diskutil", "list", "-plist"])
    pl = plistlib.loads(raw_list)

    # Identify the physical whole disk backing `/` so we never touch the OS drive.
    system_whole_disks: set[str] = set()
    try:
        root_info = plistlib.loads(subprocess.check_output(["diskutil", "info", "-plist", "/"]))
        parent = root_info.get("ParentWholeDisk")
        if parent:
            system_whole_disks.add(parent)
        for store in root_info.get("APFSPhysicalStores", []):
            ps = store.get("APFSPhysicalStore", "")
            m = re.match(r"^(disk\d+)", ps)
            if m:
                system_whole_disks.add(m.group(1))
    except Exception:
        system_whole_disks.add("disk0")

    # Collect mountpoints per whole disk from `AllDisksAndPartitions`.
    mounts_by_disk: dict[str, list[str]] = {}
    for disk_obj in pl.get("AllDisksAndPartitions", []):
        did = disk_obj.get("DeviceIdentifier", "")
        mps: list[str] = []
        if disk_obj.get("MountPoint"):
            mps.append(disk_obj["MountPoint"])
        for part in disk_obj.get("Partitions", []) + disk_obj.get("APFSVolumes", []):
            if part.get("MountPoint"):
                mps.append(part["MountPoint"])
        if did:
            mounts_by_disk[did] = mps

    entries: list[DiskEntry] = []
    for d in pl.get("WholeDisks", []):
        try:
            info = plistlib.loads(subprocess.check_output(["diskutil", "info", "-plist", d]))
        except Exception:
            continue
        virtual = info.get("VirtualOrPhysical") == "Virtual"
        internal = bool(info.get("Internal", False))
        ext_or_rm = bool(info.get("RemovableMediaOrExternalDevice", False) or info.get("RemovableMedia", False))
        mps = mounts_by_disk.get(d, [])
        is_sys = (d in system_whole_disks) or (internal and not ext_or_rm) or ("/" in mps)
        entries.append(
            DiskEntry(
                dev=f"/dev/{d}",
                raw_dev=f"/dev/r{d}",
                disk_id=d,
                size_bytes=int(info.get("TotalSize", 0)),
                model=str(info.get("MediaName") or info.get("IORegistryEntryName") or "Disk").strip(),
                transport=str(info.get("BusProtocol") or ("External" if not internal else "Internal")),
                removable=ext_or_rm or not internal,
                virtual=virtual,
                is_system=is_sys,
                mountpoints=", ".join(mps) if mps else "-",
            )
        )
    return entries


def _collect_linux_mounts(node: dict) -> list[str]:
    mps: list[str] = []
    mp = node.get("mountpoint")
    if mp:
        mps.append(str(mp))
    for m in node.get("mountpoints") or []:
        if m and str(m) not in mps:
            mps.append(str(m))
    for child in node.get("children") or []:
        for cmp in _collect_linux_mounts(child):
            if cmp not in mps:
                mps.append(cmp)
    return mps


def list_disks_linux() -> list[DiskEntry]:
    cols = "NAME,PATH,SIZE,TYPE,RM,TRAN,MODEL,MOUNTPOINTS"
    try:
        raw = subprocess.check_output(["lsblk", "--json", "-b", "-o", cols], stderr=subprocess.DEVNULL)
    except subprocess.CalledProcessError:
        raw = subprocess.check_output(["lsblk", "--json", "-b", "-o", "NAME,PATH,SIZE,TYPE,RM,TRAN,MODEL,MOUNTPOINT"])
    data = json.loads(raw.decode("utf-8", errors="replace"))

    entries: list[DiskEntry] = []
    for dev in data.get("blockdevices", []):
        if dev.get("type") != "disk":
            continue
        name = str(dev.get("name", ""))
        path = str(dev.get("path") or f"/dev/{name}")
        if name.startswith(("loop", "ram", "zram")):
            continue
        mps = _collect_linux_mounts(dev)
        rm = bool(dev.get("rm", False))
        tran = str(dev.get("tran") or "").lower()
        is_sys = any(m in ("/", "/boot", "/boot/efi", "/home", "/usr", "/var") for m in mps)
        is_removable = rm or tran in ("usb", "mmc") or name.startswith("mmcblk")
        entries.append(
            DiskEntry(
                dev=path,
                raw_dev=path,
                disk_id=name,
                size_bytes=int(dev.get("size") or 0),
                model=str(dev.get("model") or "Block Device").strip(),
                transport=tran.upper() if tran else "DISK",
                removable=is_removable and not is_sys,
                virtual=False,
                is_system=is_sys,
                mountpoints=", ".join(mps) if mps else "-",
            )
        )
    return entries


def list_disks(os_kind: str) -> list[DiskEntry]:
    return list_disks_macos() if os_kind == "macos" else list_disks_linux()


def print_disks(os_kind: str, disks: list[DiskEntry]) -> None:
    os_label = "macOS (Darwin)" if os_kind == "macos" else "Linux"
    print("")
    print(f"[flash] Wykryty system operacyjny: {os_label}")
    print("[flash] Wykryte dyski:")
    if not disks:
        print("  (brak wykrytych dysków)")
        return
    for idx, d in enumerate(disks, start=1):
        if d.virtual:
            tag = "WIRTUALNY (zablokowany)"
        elif d.is_system:
            tag = "SYSTEMOWY (zablokowany)"
        elif d.removable:
            tag = "ZEWNĘTRZNY / microSD / USB (DOSTĘPNY)"
        else:
            tag = "WEWNĘTRZNY (wymaga ostrożności)"
        print(
            f"  [{idx}] {d.dev:<14} {d.human_size():>8} | {d.transport:<12} | {d.model:<24} | {tag} | mount: {d.mountpoints}"
        )


def unmount_and_flash(os_kind: str, disk: DiskEntry, image_path: Path) -> None:
    print("")
    if os_kind == "macos":
        print(f"[flash] Odmontowuję {disk.dev}...")
        subprocess.run(["diskutil", "unmountDisk", disk.dev], check=True)
        print(f"[flash] Zapisuję {image_path} -> {disk.raw_dev} (sudo może poprosić o hasło)...")
        subprocess.run(
            ["sudo", "dd", f"if={image_path}", f"of={disk.raw_dev}", "bs=4m", "status=progress"],
            check=True,
        )
        subprocess.run(["sync"], check=True)
        print(f"[flash] Wysuwam bezpiecznie {disk.dev}...")
        subprocess.run(["diskutil", "eject", disk.dev], check=True)
    else:
        print(f"[flash] Odmontowuję partycje na {disk.dev}...")
        out = subprocess.check_output(["lsblk", "-ln", "-o", "PATH", disk.dev]).decode()
        for part_path in out.splitlines():
            p = part_path.strip()
            if p and p != disk.dev:
                subprocess.run(["sudo", "umount", p], stderr=subprocess.DEVNULL, check=False)
        print(f"[flash] Zapisuję {image_path} -> {disk.dev} (sudo może poprosić o hasło)...")
        subprocess.run(
            [
                "sudo",
                "dd",
                f"if={image_path}",
                f"of={disk.dev}",
                "bs=4M",
                "status=progress",
                "conv=fsync",
            ],
            check=True,
        )
        subprocess.run(["sync"], check=True)
        subprocess.run(["sudo", "partprobe", disk.dev], stderr=subprocess.DEVNULL, check=False)
        subprocess.run(["sudo", "eject", disk.dev], stderr=subprocess.DEVNULL, check=False)

    print("")
    print(f"[flash] GOTOWE! Obraz zapisano na {disk.dev}. Możesz bezpiecznie wyjąć kartę microSD.")


def resolve_selection(choice: str, disks: list[DiskEntry]) -> DiskEntry | None:
    c = choice.strip()
    if c.isdigit():
        idx = int(c)
        if 1 <= idx <= len(disks):
            return disks[idx - 1]
        return None
    for d in disks:
        if c in (d.dev, d.raw_dev, d.disk_id):
            return d
    return None


REPO_ROOT = Path(__file__).resolve().parent.parent

SUPPORTED_BOARDS = [
    ("raspi3b", "Raspberry Pi 3B (BCM2837, 4x Cortex-A53, 1 GB RAM)"),
    ("raspi02w", "Raspberry Pi Zero 2 W (RP3A0 / BCM2837, 4x Cortex-A53, 512 MB RAM)"),
]

UART_MODES = [
    ("pl011", "PL011 / UART0 (GPIO 14/15 — zalecany)"),
    ("mini", "Mini-UART / UART1 (GPIO 14/15)"),
]


def find_existing_hw_images() -> list[Path]:
    target_dir = REPO_ROOT / "target"
    if not target_dir.exists():
        return []
    # hollow-star-os-plus-*: images built before the project was renamed (v0.8.3).
    return [
        img
        for name in ("deck", "plus")
        for img in sorted(target_dir.glob(f"hollow-star-os-{name}-*-hw-test.img"))
    ]


def ask_reuse_or_rebuild(candidates: list[Path]) -> Path | None:
    """Asks whether to delete existing built image(s) and build a fresh one.

    Returns the existing image `Path` to reuse, or `None` when existing image(s)
    were deleted / should be rebuilt.
    """
    if not candidates or not sys.stdin.isatty():
        return None

    print("")
    if len(candidates) == 1:
        mb = candidates[0].stat().st_size / (1024 * 1024)
        print(f"[flash] Znaleziono zbudowany obraz: {candidates[0].relative_to(REPO_ROOT)} ({mb:.0f} MiB)")
    else:
        print("[flash] Znaleziono zbudowane obrazy testowe:")
        for idx, img in enumerate(candidates, start=1):
            mb = img.stat().st_size / (1024 * 1024)
            print(f"  [{idx}] {img.relative_to(REPO_ROOT)} ({mb:.0f} MiB)")

    try:
        ans = input("Czy chcesz usunąć zbudowany obraz i zrobić nowy? [t/N]: ").strip().lower()
    except EOFError:
        return None

    if ans in ("t", "tak", "y", "yes"):
        for img in candidates:
            try:
                img.unlink()
                print(f"[flash] Usunięto stary obraz: {img.relative_to(REPO_ROOT)}")
            except OSError as exc:
                print(f"[flash] Ostrzeżenie: nie udało się usunąć {img}: {exc}", file=sys.stderr)
        return None

    if len(candidates) == 1:
        print(f"[flash] Pomijam budowanie — używam istniejącego obrazu: {candidates[0].name}")
        return candidates[0]

    while True:
        try:
            pick = input(f"Którego obrazu użyć? [1-{len(candidates)}]: ").strip()
        except EOFError:
            return candidates[0]
        if pick.isdigit() and 1 <= int(pick) <= len(candidates):
            chosen = candidates[int(pick) - 1]
            print(f"[flash] Wybrano istniejący obraz: {chosen.name}")
            return chosen
        print("[flash] Podaj poprawny numer obrazu z listy.")


def select_device_and_build(
    board_arg: str,
    uart_arg: str,
    *,
    skip_fw_download: bool,
    no_build: bool,
) -> Path:
    board = board_arg
    uart = uart_arg

    if not board:
        if not sys.stdin.isatty():
            board = "raspi3b"
        else:
            print("")
            print("==================================================================")
            print("  Etap 1/2: Wybór urządzenia docelowego Hollow Star OS Deck")
            print("==================================================================")
            for idx, (slug, desc) in enumerate(SUPPORTED_BOARDS, start=1):
                default_tag = " [domyślna]" if idx == 1 else ""
                print(f"  [{idx}] {desc} ({slug}){default_tag}")
            try:
                ans = input("Wybierz urządzenie [1]: ").strip()
            except EOFError:
                ans = "1"
            if ans in ("2", "raspi02w", "zero2w"):
                board = "raspi02w"
            else:
                board = "raspi3b"

    if not uart:
        if not sys.stdin.isatty():
            uart = "pl011"
        else:
            print("")
            print("Wybierz tryb konsoli UART (GPIO 14/15):")
            for idx, (slug, desc) in enumerate(UART_MODES, start=1):
                print(f"  [{idx}] {desc} ({slug})")
            try:
                u_ans = input("Wybór UART [1]: ").strip()
            except EOFError:
                u_ans = "1"
            uart = "mini" if u_ans in ("2", "mini") else "pl011"

    out_img = REPO_ROOT / "target" / f"hollow-star-os-deck-{board}-{uart}-hw-test.img"
    old_img = out_img.with_name(out_img.name.replace("-deck-", "-plus-", 1))
    existing = [img for img in (out_img, old_img) if img.exists()]
    if existing:
        if no_build:
            print(f"[flash] Używam istniejącego obrazu (--no-build): {existing[0]}")
            return existing[0]
        reused = ask_reuse_or_rebuild(existing)
        if reused is not None:
            return reused

    builder = REPO_ROOT / "build-test-image.sh"
    if not builder.exists():
        print(f"[flash] Brak skryptu budującego: {builder}", file=sys.stderr)
        raise SystemExit(1)

    cmd = [
        str(builder),
        "--board",
        board,
        "--uart",
        uart,
        "--out",
        str(out_img),
        "--no-flash",
    ]
    if skip_fw_download:
        cmd.append("--skip-firmware-download")

    print("")
    print(f"[flash] Buduję Hollow Star OS Deck dla '{board}' (UART={uart})...")
    subprocess.run(cmd, cwd=REPO_ROOT, check=True)
    return out_img


def main() -> int:
    examples = """\
Przykłady użycia / Usage examples:
  1) Pełny kreator (Etap 1: wybór urządzenia + budowanie -> Etap 2: flashowanie SD):
     python3 tools/flash_sd.py

  2) Wskazanie urządzenia z linii poleceń + interaktywne flashowanie:
     python3 tools/flash_sd.py --board raspi3b --uart pl011
     python3 tools/flash_sd.py --board raspi02w --uart mini --disk /dev/disk4

  3) Wgranie gotowego obrazu .img (pomija Etap 1):
     python3 tools/flash_sd.py --image target/hollow-star-os-deck-raspi3b-pl011-hw-test.img

  4) Tylko lista wykrytych dysków:
     python3 tools/flash_sd.py --list
"""
    parser = argparse.ArgumentParser(
        description="Select target device, build Hollow Star OS Deck hardware image, and flash SD card.",
        epilog=examples,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--list", action="store_true", help="Only list detected disks and exit")
    parser.add_argument(
        "--board",
        choices=["raspi3b", "raspi02w"],
        default="",
        help="Target device to build for when --image is not provided",
    )
    parser.add_argument(
        "--uart",
        choices=["pl011", "mini"],
        default="",
        help="Serial console UART mode (default: pl011)",
    )
    parser.add_argument(
        "--skip-firmware-download",
        action="store_true",
        help="Pass --skip-firmware-download when building image",
    )
    parser.add_argument(
        "--no-build",
        action="store_true",
        help="Reuse existing target/<board>-<uart> image if present instead of rebuilding",
    )
    parser.add_argument("--image", type=Path, help="Path to already built .img file (skips Stage 1)")
    parser.add_argument("--disk", type=str, default="", help="Pre-selected target disk (e.g. /dev/disk4 or /dev/sdb)")
    parser.add_argument("--yes", action="store_true", help="Skip confirmation prompt when --disk is given")
    args = parser.parse_args()

    os_kind = detect_os()
    if args.list:
        disks = list_disks(os_kind)
        print_disks(os_kind, disks)
        return 0

    image_path = args.image
    if image_path is None and not args.board and not args.no_build:
        existing = find_existing_hw_images()
        if existing:
            image_path = ask_reuse_or_rebuild(existing)

    if image_path is None:
        try:
            image_path = select_device_and_build(
                args.board,
                args.uart,
                skip_fw_download=args.skip_firmware_download,
                no_build=args.no_build,
            )
        except subprocess.CalledProcessError as exc:
            print(f"[flash] Błąd podczas budowania obrazu: {exc}", file=sys.stderr)
            return 1

    if not image_path.exists():
        print(f"[flash] Brak pliku obrazu: {image_path}", file=sys.stderr)
        return 1

    print("")
    print("==================================================================")
    print("  Etap 2/2: Wykrywanie dysków i zapis na kartę microSD")
    print("==================================================================")
    disks = list_disks(os_kind)
    print_disks(os_kind, disks)

    target: DiskEntry | None = None
    if args.disk:
        target = resolve_selection(args.disk, disks)
        if target is None:
            print(f"[flash] Nie znaleziono dysku: {args.disk}", file=sys.stderr)
            return 1
        if not target.is_safe_target():
            print(
                f"[flash] BLOKADA BEZPIECZEŃSTWA: {target.dev} wygląda na dysk systemowy lub wirtualny.",
                file=sys.stderr,
            )
            return 1
    else:
        if not sys.stdin.isatty():
            print("[flash] Tryb nieinteraktywny — pomijam nagrywanie na kartę SD.")
            return 0
        while True:
            print("")
            try:
                ans = input(
                    "Wybierz numer dysku do zapisu (lub wpisz np. /dev/disk4; Enter lub 0 = pomiń): "
                ).strip()
            except EOFError:
                return 0
            if ans == "" or ans == "0" or ans.lower() in ("q", "quit", "exit"):
                print(f"[flash] Pominięto nagrywanie. Obraz zapisano lokalnie w: {image_path}")
                return 0
            cand = resolve_selection(ans, disks)
            if cand is None:
                print("[flash] Nieprawidłowy wybór. Podaj numer z listy lub poprawną ścieżkę urządzenia.")
                continue
            if cand.virtual or cand.is_system:
                print(
                    f"[flash] BLOKADA BEZPIECZEŃSTWA: {cand.dev} ({cand.model}) to dysk systemowy/wirtualny! Wybierz zewnętrzną kartę microSD/USB."
                )
                continue
            if not cand.removable:
                confirm_int = input(
                    f"[flash] UWAGA: {cand.dev} nie jest oznaczony jako wymienny. Wpisz nazwę '{cand.disk_id}' aby kontynuować (lub Enter aby anulować): "
                ).strip()
                if confirm_int != cand.disk_id:
                    continue
            target = cand
            break

    img_mb = image_path.stat().st_size / (1024 * 1024)
    if not args.yes:
        try:
            conf = input(
                f"Czy NA PEWNO nadpisać {target.dev} ({target.human_size()}, {target.model}) obrazem {image_path.name} ({img_mb:.0f} MiB)? [tak/N]: "
            ).strip()
        except EOFError:
            return 0
        if conf.lower() not in ("tak", "t", "yes", "y"):
            print("[flash] Anulowano zapis na kartę.")
            return 0

    try:
        unmount_and_flash(os_kind, target, image_path)
    except subprocess.CalledProcessError as exc:
        print(f"[flash] Błąd podczas zapisu na {target.dev}: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
