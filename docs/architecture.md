# Architektura Hollow Star OS+ (Delta Microkernel)

## 1. Wizja i zasady projektowe

**Hollow Star OS+** to modularny, uniksopodobny system operacyjny napisany w języku **Rust** (`no_std` dla jądra i warstwy HAL, modularne serwery w przestrzeni użytkownika).

- **Jądro:** **Delta Kernel** — ścisłe mikrojądro działające w trybie uprzywilejowanym **EL1** (AArch64).
- **Minimalne TCB (Trusted Computing Base):** w EL1 pozostaje wyłącznie to, co niezbędne do izolacji pamięci, komunikacji międzyprocesowej (IPC), przełączania wątków oraz dystrybucji przerwań sprzętowych.
- **Przenośność przede wszystkim:** kod w `kernel/` nie może zawierać zaszytych na stałe adresów MMIO specyficznych dla danego SoC. Dostęp do sprzętu odbywa się poprzez cechy w `hal/hal-core/`, implementacje płytek (`hal/board-raspi3b/`, docelowo `hal/board-raspi02w/`) oraz parsowanie Device Tree Blob (DTB).

---

## 2. Podział warstwowy systemu

```
+-----------------------------------------------------------------------+
|  apps/       Aplikacje systemowe i użytkownika (Shell, Editor, Media) |
+-----------------------------------------------------------------------+
|  userland/   libdelta (Rust API + warstwa kompatybilności POSIX/Unix) |
|              init, powłoka, usługi systemowe (/dev, /proc)            |
+-----------------------------------------------------------------------+
|  drivers/ & fs/   Serwery w przestrzeni użytkownika (EL0)             |
| drv-uart|drv-fb|drv-sd|drv-audio|drv-kbd|drv-power|drv-v3d|VFS/DeltaFS|
+=======================================================================+
|              Granica wywołań systemowych (SVC EL0 -> EL1)             |
+=======================================================================+
|  kernel/     Delta Kernel (EL1)                                       |
|              - Zarządzanie pamięcią fizyczną i wirtualną (MMU 4 KiB)  |
|              - Planista SMP inspirowany BeOS (wątki + priorytety RT)  |
|              - IPC oparte na portach i capabilities (seL4 / BeOS)     |
|              - Routing przerwań (IRQ) do serwerów EL0                 |
+-----------------------------------------------------------------------+
|  hal/        hal-core (cechy: SerialConsole, Board, InterruptController,  |
|              Timer, MemoryRegion, Dtb) + board-raspi3b (BCM2837 MMIO)|
+-----------------------------------------------------------------------+
|  Sprzęt      Raspberry Pi 3B (BCM2837) / QEMU raspi3b / RPi Zero 2 W  |
+-----------------------------------------------------------------------+
```

---

## 3. Model pamięci i wyjątków (M2 + M4 higher-half)

- **Rozmiar strony:** 4 KiB (`ARMv8-A` 4-poziomowe tablice stron, 48-bitowa przestrzeń VA, `T0SZ=16`, `T1SZ=16`, dynamiczny `IPS` z `ID_AA64MMFR0_EL1`).
- **Podział przestrzeni adresowej (aktywny od M4):**
  - `TTBR1_EL1` (górna połowa `0xFFFF_0000_0000_0000 + phys`): pełna przestrzeń jądra Delta Kernel (EL1) — kod (`0xFFFF_0000_0008_0000+`), stosy jądra, `VBAR_EL1`, physmap oraz MMIO (`AP` tylko EL1, `UXN=1`).
  - `TTBR0_EL1` (dolna połowa `0x0000_0000_0000_0000 .. 0x0000_8000_0000_0000`): w pełni izolowana przestrzeń adresowa aktywnego procesu użytkownika (EL0), przełączana przy zmianie kontekstu (`switch_ttbr0`), pusta w wątkach samego jądra. Wszystkie strony EL0 mają ustawiony bit `PXN=1`.
- **Polityka W^X oraz atrybuty `MAIR_EL1`:**
  - `.text` (`__text_start..__text_end`): `RO + X` (`Normal WB/WA`, `UXN=1`, `PXN=0`).
  - `.rodata` (`__rodata_start..__rodata_end`) oraz obszar poniżej `0x80000`: `RO + XN` (`PXN=1`, `UXN=1`).
  - `.data`, `.bss`, `.stack` (`__rw_start..__kernel_end`) oraz wolny RAM: `RW + XN` (`PXN=1`, `UXN=1`).
  - Regiony MMIO (`MemoryKind::DeviceMmio`, np. BCM2837 `0x3F00_0000..0x4000_0000` oraz ARM Local `0x4000_0000..0x4002_0000`): `Device-nGnRnE` (`RW + XN`).
- **Fizyczny alokator ramek (PMM):** bitmapowy alokator ramek `4 KiB` (`kernel/src/mem/pmm.rs`) chroniony przez `IrqSpinLock`, automatycznie rezerwujący obszar firmware (`0..0x80000`), obraz jądra, opcjonalny DTB oraz MMIO.
- **Wyjątki i zegar systemowy (`VBAR_EL1`):** 2 KiB-wyrównana tablica 16 wektorów w `kernel/src/arch/aarch64/vectors.S` zapisująca pełny `TrapFrame` (`x0..x30`, `ELR_EL1`, `SPSR_EL1`, `ESR_EL1`, `FAR_EL1`), obsługująca przerwania `CNTPNSIRQ` (ARM Generic Timer `100 Hz` przez `hal_core::InterruptController` i `hal_core::Timer`).

---

## 4. Model IPC, Capabilities, Shm, IRQ Forwarding i Syscalle (M4–M6 zaimplementowane)

Komunikacja między serwerami sterowników, systemami plików i aplikacjami opiera się na **portach komunikatów** (inspirowanych portami BeOS) połączonych z **prawami dostępu (capabilities)** (inspirowanymi seL4/Mach):

1. **ABI wywołań systemowych (`userland/delta-abi`, `svc #0`):**
   - `x8` = numer wywołania (`Exit=0`, `Yield=1`, `GetPid=2`, `SpawnElf=3`, `WaitPid=4`, `GetSysCaps=5`, `PowerControl=6` (`1=Reboot`, `2=Shutdown`), `PortCreate=10`, `PortSend=11`, `PortRecv=12`, `PortCall=13`, `PortReply=14`, `ServiceRegister=20`, `ServiceLookup=21`, `GetUartMmioInfo=30`, `GetSdMmioInfo=31`, `IrqBind=32`, `IrqAck=33`, `GetFbMmioInfo=34`, `MapFbPhys=35`, `AllocDmaPage=36`, `GetAudioMmioInfo=37`, `GetUsbMmioInfo=38`, `ShmCreate=40`, `ShmAllowPort=41`, `ShmMap=42`, `ShmUnmap=43`, `GetV3dMmioInfo=44`, `MapGpuMem=45`, `VmAllocate=50`, `VmProtect=51`), `x0..x5` = argumenty, `x0` = wynik / `-errno`.
   - Jądro bezpiecznie waliduje wskaźniki z EL0 (`copy_from_user` / `copy_to_user`) w tablicach `TTBR0_EL1` przed dostępem z EL1 oraz egzekwuje politykę W^X przy dynamicznym przełączaniu ochrony stron (`VmProtect` dla `dyld`).
2. **Porty, Capabilities, Priority Inheritance i Pamięć Współdzielona (`kernel/src/ipc/`, `kernel/src/shm.rs`):**
   - Stałe 128-bajtowe komunikaty `IpcMessage` (`tag`, `sender_pid` nadawany przez jądro, `reply_port`, `len`, `data[96]`).
   - `PortCall` tworzy jednorazowy port odpowiedzi i automatycznie przekazuje jednorazową capability `SEND` odbiorcy w `PortRecv`, podnosząc priorytet serwera (Priority Inheritance) na czas obsługi żądania.
   - Rejestr nazw usług (`svc.uart`, `svc.sd`, `svc.vfs`, `svc.fb`, `svc.audio`, `svc.kbd`, `svc.desktop`) wydaje klientom wyłącznie capability `SEND`; ponowny `ServiceLookup` tego samego procesu zwraca istniejący uchwyt (bez nowych wpisów w tablicy `MAX_CAPS_TOTAL = 384`).
   - Zakończenie procesu (`Exit`) zwalnia jego capabilities, porty (wraz z cudzymi capabilities do nich), rejestracje usług i powiązania IRQ (`ipc::release_process`) oraz mapowania pamięci współdzielonej (`shm::release_process`; region bez mapowań wraca do puli) — wcześniej każde uruchomienie aplikacji i każde `libdelta::print` zostawiało wpisy, aż IPC przestawało działać (zawieszenie systemu).
   - Obiekty pamięci współdzielonej `Shm` (do `8 MiB` na bufor) pozwalają na transfer dużych buforów blokowych, plików oraz dynamicznych klatek ekranu do `1280x720`/`1920x1080` (`32bpp`) między kompozytorem a aplikacjami EL0 (z ochroną `PXN`/`UXN` i stronami strażniczymi).
3. **Izolacja sterowników urządzeń w EL0 (`drv-uart`, `drv-sd`, `drv-fb`, `drv-audio`, `drv-kbd`, `drv-power`, `drv-v3d`):**
   - `drv-uart` otrzymuje wyłącznie 4 KiB stronę MMIO UART (`Board::uart_mmio_region()`).
   - `drv-sd` otrzymuje 4 KiB stronę MMIO kontrolera Arasan EMMC + IRQ 62 (`Board::sd_mmio_region()`), obsługując odczyt rozmiaru karty (`CMD9` CSD).
   - `drv-fb` (`Priority::DISPLAY = 15`) otrzymuje stronę MMIO VideoCore Mailbox (`Board::mailbox_mmio_region()`), stronę DMA (`NormalNc`) oraz ograniczone okno VRAM (`Board::framebuffer_phys_window()`), udostępniając dynamiczne tryby rozdzielczości (`640x480`..`1280x720@32bpp` przez `MSG_FB_SET_MODE = 0x403`) oraz odczyt temperatury SoC.
   - `drv-audio` działa na priorytecie **Real-Time (`Priority 110`)**, mieszając próbki audio bez przycięć pod obciążeniem UI i obsługując routing Jack 3.5 mm / HDMI (`Board::audio_mmio_region()`).
   - `drv-kbd` otrzymuje wielostronicowe okno MMIO kontrolera Synopsys DWC2 USB Host (`Board::usb_mmio_region()`) oraz stronę DMA (`NormalNc`), enumerując **wszystkie** urządzenia za portem głównym i hubami USB (np. LAN9514 na Raspberry Pi 3B; QEMU `-device usb-kbd`/`usb-tablet`, RPi Zero 2 W OTG). Wiąże do 8 interfejsów HID — **klawiatury** (`MSG_KBD_READ = 0x601` -> `KbdPacket`) i **urządzenia wskazujące** (`MSG_KBD_POINTER = 0x602` -> `PointerPacket { x, y, wheel, buttons, flags }`; log enumeracji przez `MSG_KBD_DIAG = 0x603` -> `KbdDiagPacket`, wyświetlany przez kompozytor na ekranie, gdy nie powiązano klawiatury, w Ustawieniach → Diagnostyka systemu → Urządzenia USB oraz przez `usbdiag` w Terminalu). Jak Linux `usbhid`, każdy interfejs z czytelnym HID Report Descriptor pozostaje w **Report Protocol** i jest dekodowany parserami `delta_abi::hid::KeyboardLayout` (modyfikatory, tablica klawiszy lub bitmapa NKRO) i `MouseLayout` (przyciski/X/Y/kółko, osie względne lub bezwzględne `0..=0x7FFF`) z obsługą Report ID — jeden endpoint odbiornika combo może nieść klawiaturę i mysz; Boot Protocol (`[mods, 0, k1..k6]` / `[buttons, dx, dy, wheel]`) to tylko fallback bez deskryptora (testy jednostkowe na hoście). Raporty myszy odczytane przy dowolnym odpytaniu są sumowane i oddawane przy `MSG_KBD_POINTER`. **Hot-plug za hubem** (RPi 3B LAN9514, QEMU): co 1 s odczyt `GET_PORT_STATUS` wszystkich portów znanych hubów — nowe urządzenie jest enumerowane bez resetu rdzenia (maks. 3 próby na podłączenie), odłączone traci swoje powiązania (`unplug`). Pełna ponowna enumeracja z resetem rdzenia DWC2 zostaje tylko dla urządzeń bez huba: co 2 s gdy nic nie jest podłączone, maks. 3 próby co 10 s gdy brakuje tylko klawiatury albo myszy.
4. **Serwer VFS i separacja 3 partycji (`fs/`, `vfsd`, `svc.vfs`):**
   - Partycja 1 (`0x0C` **FAT32/VFAT**) -> **`/boot`** (pliki startowe RPi: `bootcode.bin`, `start.elf`, `fixup.dat`, DTBs z długimi nazwami LFN, `config.txt`, `kernel8.img`).
   - Partycja 2 (`0xDF` **DeltaFS**, `ROLE_SYSTEM`) -> **`/system`** (`/system/bin/{shell,compositor}.elf`, `/system/lib/libdelta_kit.dylib`, `/system/Library/Extensions/*.dkex/` (`Info.plist` + `exec`), `/system/apps/{Setup,Launcher,Terminal,Apps,Hello}.hsapp/`).
   - Partycja 3 (`0xDF` **DeltaFS**, `ROLE_USER`) -> **`/user`** (`/user/config/os.cfg`, `/user/notes/`, `/user/media/`, `/user/apps/`), z dziennikowaniem write-ahead log (**WAL**) oraz możliwością dynamicznego rozszerzania partycji do końca karty SD (`MSG_VFS_EXPAND_USER`, zapytanie `MSG_VFS_USER_GROW_INFO = 0x309`). Pełny układ karty zwraca `MSG_VFS_SD_LAYOUT = 0x30A` (odpowiedź `SdLayoutPacket`: rozmiar karty, flagi `SD_INFO_*` z `drv-sd` i 4 sloty MBR z rolą `sd_role`). `drv-sd` liczy pojemność z rejestru CSD przez `delta_abi::sd::csd_capacity_sectors` (kontroler SDHCI obcina bajt CRC, więc `RESP0..3 = CSD[127:8] >> 8`), a w odpowiedzi `MSG_SD_INFO` przekazuje flagi w polu `shm_id`.
     - **Automatyczne powiększanie (TBA-1.5):** przy starcie na Raspberry Pi kompozytor powiększa `/user` do końca karty, jeśli zostało ≥ 64 MiB nieprzydzielonego miejsca. Pokazuje pasek postępu na ekranie startowym, a potem restartuje system.
     - **DeltaFS v2 (grupy bitmap):** bloki poza zasięgiem bitmapy głównej (`bitmap_blocks × 32768`) tworzą grupy po 128 MiB, a pierwszy blok każdej grupy to jej bitmapa. Superblok wolumenu z grupami ma wersję `2`, więc czytniki v1 go nie zamontują.
   - Przestrzenie wirtualne `/dev` (`uart0`, `sd0`, `fb0`, `audio0`) oraz `/proc` (`/proc/version`, `/proc/mounts`, `/proc/partitions`).

---

## 5. Modularny Kompozytor Desktop (`svc.desktop`) i format paczek `.hsapp`

Zgodnie z architekturą mikrojądrową, warstwa graficzna została rozdzielona na niezależne procesy EL0 komunikujące się przez wspólną bibliotekę `userland/libdelta-ui` (czcionka proporcjonalna inspirowana **Ubuntu** w `ubuntu.rs` z polskimi znakami, czcionka **Monospace `8x14`**, zaokrąglony blur `blur_rounded_panel`, cienie oraz wielowarstwowe ikony z głębią) i protokół `svc.desktop`:
- **Kompozytor (`apps/compositor` -> `/system/bin/compositor.elf`):** prezentuje animowane **Boot Logo** przy starcie, zarządza `svc.fb` wraz z dynamiczną zmianą rozdzielczości (`MSG_DESKTOP_SET_MODE = 0x707`), renderuje **stały Topbar** (po **lewej**: `[★ Logo]` z opcjami `Wyłącz`/`Reset` (jedyne miejsce opcji zasilania — aplikacje nie rejestrują zakładki „Zasilanie”) + kontekstowymi menu aktywnej aplikacji przez `MSG_DESKTOP_SET_MENU = 0x709` -> `KeyCode::MenuAction = 18`; po **prawej**: czas/data, bateria, Wi-Fi/Ethernet `<..>`, Bluetooth), obsługuje skróty `F1` (pomoc) i `F2` (menu górnego paska) oraz bezpieczne wyłączenie i restart (`MSG_DESKTOP_POWER = 0x708` -> `SyscallId::PowerControl`).
- **Mysz / kursor (kompozytor):** przy każdym `MSG_DESKTOP_POLL_KEY` kompozytor odpytuje `svc.kbd` (`MSG_KBD_POINTER`), przelicza pozycję (`libdelta_ui::PointerTracker`: delta z akceleracją albo skalowanie osi bezwzględnych) i rysuje **programowy kursor** z buforem save-under (`libdelta_ui::CursorSprite`, ukryty do pierwszego raportu myszy). Lewy klik na Topbarze otwiera/przełącza menu `★`/aplikacji, klik w dropdown aktywuje pozycję, klik poza nim lub na nakładce `F1`/About zamyka ją. Pozostałe kliknięcia trafiają do aplikacji jako `KeyCode::PointerClick = 19`, a dopóki ten sam przycisk jest wciśnięty — ruch jako `KeyCode::PointerDrag = 24` i puszczenie jako `KeyCode::PointerRelease = 25` (`InputEvent::Drag` / `Release`; stan przeciągania jest zerowany przy zmianie aplikacji) (`key_ch` = bity `pointer_btn`, współrzędne ekranu w `DesktopPacket::arg` przez `set_pointer_xy`/`pointer_xy`), a kółko jako `KeyCode::Scroll = 20` (`key_ch` = `i8`). `DesktopClient::poll_event()` zwraca `InputEvent::{Key, Click, Scroll}`; starsze `poll_key()` pomija kliknięcia i zamienia kółko na `Up`/`Down`. Aplikacje o stałym układzie `640` px przeliczają współrzędne przez `libdelta_ui::to_app_local`.
- **Koniec sesji aplikacji:** gdy kompozytor sam kończy sesję (`★` → *Return to Desktop*, kreator Setup), odpowiedź na `MSG_DESKTOP_POLL_KEY` niesie `KeyCode::SessionEnd = 26`; `DesktopClient::poll_event` zwalnia bufory `shm` i kończy proces, a kompozytor czeka na niego w `wait_pid`.
- **Częściowe odświeżanie (dirty-rect):** `FbPacket.dirty = [x, y, w, h]` (dopisane na końcu; `w == 0` = cała klatka, `drv-fb` dopełnia zerami krótsze pakiety starszych binarek) ogranicza kopiowanie do VRAM; jasność liczona mnożnikiem Q8 zamiast dzielenia na piksel. Kompozytor przy ruchu myszy wysyła tylko prostokąt starej i nowej pozycji kursora, a `MSG_DESKTOP_PRESENT` z prostokątem (`DesktopPacket::set_damage`, `DesktopClient::present_rect`) kopiuje z bufora aplikacji tylko ten fragment (mruganie kursora tekstowego w Terminalu i Notatkach); pakiet bez rozmiaru oznacza pełną klatkę.
- **GPU i DWM (TBA-2, etap 2.1):** `drv-v3d` (`Priority::DISPLAY`) dostaje stronę rejestrów V3D z `Board::gpu_mmio_region()` (`SyscallId::GetV3dMmioInfo = 44` -> `V3dMmioInfo`). Najpierw prosi `drv-fb` (jedynego właściciela mailboxa) o włączenie bloku: `MSG_FB_V3D_POWER = 0x404` wysyła tagi firmware `ENABLE_QPU 0x00030012` i `GET_CLOCK_RATE` (zegar `5` = V3D) i odpowiada `status = 0` tylko wtedy, gdy firmware odpowiedziało na tag (QEMU go nie obsługuje -> `ENODEV`). Dopiero wtedy `drv-v3d` czyta `V3D_IDENT0/1` (`IDSTR 'V3D'`, slice'y, QPU, TMU, VPM — `delta_abi::gpu::decode_ident`) i udostępnia `svc.gpu` (`MSG_GPU_INFO = 0x901` -> `GpuInfoPacket`). Rejestry nie są czytane, gdy blok może być wyłączony. Klatki składa na razie CPU (`RENDERER_CPU`); kompozytor loguje wybrany renderer, a Diagnostyka → Przegląd pokazuje GPU. **Animacje DWM** (`libdelta_ui::anim`): `Tween` (czas, easing `OutCubic`/`InOutQuad`), `FrameClock` (16 ms, pomija spóźnione klatki) i `animate()`; kompozytor rozwija menu z Topbara (140 ms) i otwiera modale About / `F1` (170 ms), prezentując tylko prostokąt animacji (`flush_fb_rect`), z miękkim cieniem (`draw_soft_shadow`) pod menu i modalami.
- **GPU — pierwsze zadania V3D (TBA-2, etap 2.2):** `drv-v3d` prosi `drv-fb` o ciągłą pamięć VideoCore (`MSG_FB_GPU_MEM_ALLOC = 0x405`: tagi firmware `MEM_ALLOC 0x3000C` z flagami `DIRECT | ZERO` + `MEM_LOCK 0x3000D`; odpowiedź: `shm_id` = uchwyt, `width` = adres szyny `0xC…`) i mapuje ją przez `SyscallId::MapGpuMem = 45` (tylko proces z capability V3D, tylko w oknie RAM VideoCore — nigdy RAM ARM zarządzany przez PMM — maks. `GPU_MEM_MAP_MAX = 4 MiB`, jednorazowo, VA `0x0000_3100_0000`, Normal Non-Cacheable). Pula 256 KiB: lista binningu, lista renderowania, tablica stanu kafelków (48 B/kafelek), alokacja kafelków (32 B/kafelek), pamięć przepełnienia binera (`BPOA`/`BPOS`) i powierzchnia testowa 256×192 RGBA8888. Listy koduje `delta_abi::gpu::cl` (`CLEAR_COLORS`, `TILE_RENDERING_MODE_CONFIG`, zapis „None” czyszczący bufor kafelków jak w Linux `vc4_rcl.c`, `TILE_COORDINATES` + `STORE_MS_TILE_BUFFER(_AND_EOF)`, opcjonalnie `BRANCH_TO_SUB_LIST`; binning: `TILE_BINNING_MODE_CONFIG` + `START_TILE_BINNING` + `FLUSH`). Zadanie: reset wątku (`CTnCS`), wyczyszczenie cache L2/slice, `CTnCA` → `CTnEA` (start), czekanie na licznik `BFC`/`RFC` z limitem 100 ms; `CTERR` lub timeout resetuje wątek. Samotest przy starcie: wypełnienie ramki 208×150 (przycinanej w obu osiach) porównane piksel po pikselu z oczekiwanym kolorem i z nienaruszonym wzorcem ochronnym, pomiar czasu GPU vs CPU, potem pusty binning + renderowanie przez listy kafelków. Wynik (`fill_status`, `pipeline_status`, `fill_us`, `cpu_fill_us`, `gpu_mem_kib` w `GpuInfoPacket`) trafia do logu i do Diagnostyki → Przegląd. Klatki dalej składa CPU do etapu 2.3b.
- **GPU — shadery QPU i tekstury (TBA-2, etap 2.3):** `delta_abi::gpu::qpu` koduje instrukcje QPU i zawiera dwa shadery fragmentów: `BLIT` (varyings `s`/`t` = `vary + r5`, zapis `t`, potem `s` do `tmu0_*`, sygnał `ldtmu0`, `r4` → `tlb_color_all`) i `BLEND` (premultiplied alpha przez `loadc` + `v8muld` + `v8adds`); kończą się `thrend`, dwoma slotami opóźnienia i `sbdone`. TMU czyta konfigurację tekstury (`P0` = adres | typ, `P1` = bit typu 4 | rozmiar | nearest | clamp; typ `RGBA32R` = rastrowy 32-bit) ze strumienia uniformów shadera. Rysowanie: rekord NV (`delta_abi::gpu::nv`, 16 B, wyrównany do 16), wierzchołki 20 B, lista binningu `bin_draw`, lista renderowania `render_compose` (ładowanie ramki do bufora kafelków przed gałęzią do listy kafelka, więc mieszanie widzi poprzednią zawartość). Pula `drv-v3d`: shader `0x1400`, uniformy `0x1600`, rekord `0x1680`, wierzchołki `0x1700`, przepełnienie binera 16 KiB, tekstura 64×64 pod `0xC000`, powierzchnia pod `0x10000`.
- **UPS / bateria (`drv-power`, `svc.power`):** uruchamiany tylko, gdy płytka zwraca `Board::i2c_mmio_regions()` (strona kontrolera BSC1 + strona GPIO, mapowane przez `SyscallId::GetI2cMmioInfo = 39` -> `I2cMmioInfo`; adresy wyłącznie w crate płytki). Ustawia GPIO2/3 na ALT0 (SDA1/SCL1, złącze HAT) i szuka znanych układów fuel gauge: MAX1704x `0x36`, BQ27441 `0x55`, CW2015 `0x62`, PiSugar 3 `0x57`, INA219 `0x40..=0x45` (procent z napięcia 1S/2S). `MSG_POWER_STATUS = 0x801` zwraca `PowerStatusPacket { present, gauge, percent, flags, millivolts, i2c_addr }`. Odczyt co 5 s; gdy nic nie odpowiada, ponowne szukanie co 30 s. Kompozytor pyta co 5 s i **rysuje baterię w Topbarze tylko przy `present = 1`** (w QEMU i na RPi bez UPS ikona jest ukryta); Diagnostyka → Przegląd pokazuje wykryty układ.
- **Schowek systemowy (kompozytor):** bufor do `CLIPBOARD_MAX = 1024` B wspólny dla wszystkich sesji `.hsapp`, zapisywany/odczytywany porcjami po 64 B (`MSG_DESKTOP_CLIP_SET = 0x70B`: `arg` = offset, `width` = długość całkowita; `MSG_DESKTOP_CLIP_GET = 0x70C`: odpowiedź `width` = długość, `text` = porcja) przez `DesktopClient::clipboard_set` / `clipboard_get`. Skróty `KeyCode::CtrlV = 21`, `CtrlX = 22`, `CtrlA = 23` (`drv-kbd`), `CtrlC = 14` pozostaje przerwaniem w Terminalu.
- **Blur (frosted glass):** siła rozmycia `os.cfg` `blur=0..8` (suwak w Ustawieniach, `0` = wyłączony) steruje Topbarem, dropdownami i nakładkami kompozytora, Dockiem i oknem Start oraz panelami aplikacji (`Canvas::frost_box` z prywatnym buforem `Shm` z `DesktopClient::set_frost`, tło `draw_wallpaper`). `box_blur_region` używa przesuwnego okna (koszt niezależny od promienia).
- **`1st Setup` (`apps/setup` -> `/system/apps/Setup.hsapp/`):** osobny kreator startowy (`EN`/`PL` → zegar i data → podsumowanie sprzętu) działający pod stałym Topbarem.
- **Desktop & Start (`apps/launcher` -> `/system/apps/Launcher.hsapp/`):** Pulpit z dużym zegarem i datą na środku góry ekranu, Dock blisko lewego dolnego rogu (`3×3` z nazwą `Start` + przypięte aplikacje) oraz wyśrodkowane małe okno **Start** z blurem i przypinaniem (`[P]` lub prawy klik kafelka). Ikony Docka i kafelki Start są klikalne myszą; klik poza oknem Start zamyka je. Aplikacje uruchamiają się pojedynczo pod stałym Topbarem, ukrywając Dock.
- **Diagnostyka systemu (`apps/hollow-star/src/diag.rs`, Ustawienia → Diagnostyka systemu):** zakładki Przegląd (płytka, RAM, temperatura SoC, czas pracy, pakiety), Urządzenia USB (log enumeracji `MSG_KBD_DIAG` i stan klawiatury/wskaźnika), Pamięć masowa (`MSG_VFS_STATFS` z paskami zajętości), Karta SD (`MSG_VFS_SD_LAYOUT`: werdykt rozszerzenia `/user`, zapis ostatniego rozszerzenia z `os.cfg` `grow_st`/`grow_from`/`grow_to`, mapa całej karty i tabela partycji) i Jądro (`/proc/version`, `/proc/mounts`, `/proc/partitions`). Kompozytor pokazuje panel USB sam tylko wtedy, gdy nie powiązano klawiatury.
- **Klawisz SUPER:** `KeyCode::Super = 27`, emitowany przez `drv-kbd` po naciśnięciu i puszczeniu samego modyfikatora GUI. Kompozytor na pulpicie przełącza okno Start Launchera (`DESKTOP_START_ACTION`), a w aplikacji kończy sesję i uruchamia Launcher z argumentem `1` (Start otwarty od razu).
- **Eksplorator plików (`apps/hollow-star/src/files.rs`, tryb Files w `Apps.hsapp`):** układ w stylu Windows: Wstecz / Dalej / W górę, pasek adresu z okruszkami, pasek poleceń (Otwórz, Kopiuj ścieżkę, Odśwież), panel nawigacji (Ulubione: Folder domowy, Notatki, Aplikacje; Komputer: Boot, System, Użytkownik, Urządzenia, `/proc`), widok szczegółów (Nazwa / Typ / Rozmiar z ikonami, foldery najpierw, przewijanie kółkiem), panel podglądu (tekst i `/proc`) i pasek stanu. Linie `MSG_VFS_READDIR` (`[DIR]  nazwa/`, `[FILE] nazwa (N B)`, `[DEV]`, `[PROC]`) są parsowane do rekordów. Dwuklik albo Enter: folder → wejście, `.hsapp` → uruchomienie `exec`, plik tekstowy (`.md`, `.txt`, `.cfg`, …, ≤ 512 B) → otwarcie w Notatkach.
- **Terminal Emulator (`apps/terminal` -> `/system/apps/Terminal.hsapp/`):** okienkowy emulator terminala z czcionką `8x14` monospace, historią poleceń i komendami VFS/Mach (`ls`, `cat`, `write`, `df`, `sysinfo`, `dkexstat`, `dylibs`, `expand`, `run`, `reboot`, `shutdown`, `exit`).
- **Rozszerzenia `.dkex` i biblioteki `.dylib` (inspirowane OS X / Mach):** rozszerzenia sterowników w `/system/Library/Extensions/<Nazwa>.dkex/` (`Info.plist` + `exec`, w tym dynamicznie ładowany z DeltaFS `DeltaDiag.dkex`) oraz współdzielone obiekty `ET_DYN` ELF64 w `/system/lib/libdelta_kit.dylib` ładowane dynamicznie w EL0 przez `libdelta::dyld::Dylib` (`VmAllocate` + relokacje `R_AARCH64_RELATIVE` + `VmProtect` W^X).
- **Zestaw Narzędzi (`apps/hollow-star` -> `/system/apps/Apps.hsapp/`):** `Sys Info` (wraz z licznikami `.hsapp`, `.dkex` i `.dylib`), `Markdown Notes`, `File Explorer`, `Media Player RT`, `Calculator`, `Games`, `Settings`.

Paczki aplikacji zachowują strukturę katalogową inspirowaną macOS:

```text
<AppName>.hsapp/
├── Assets/       # Biblioteki, ikony wewnętrzne, tekstury, dźwięki i zasoby aplikacji
├── exec          # Główny plik wykonywalny programu (binarka ELF AArch64 dla EL0)
└── icon.png      # Ikona aplikacji wyświetlana przez launcher i eksplorator plików
```

---

## 6. Ścieżka rozwojowa (Milestones)

Szczegółowy opis wszystkich kamieni milowych znajduje się w [docs/MILESTONES.md](MILESTONES.md):

- **M1 (Boot & Serial) — ukończony:** szkielet workspace, abstrakcja `hal-core` + `board-raspi3b`, zejście `EL2 -> EL1`, UART (PL011 / Mini-UART), parser DTB, smoke test w QEMU `raspi3b`.
- **M2 (Memory & Exceptions) — ukończony:** wektory wyjątków `VBAR_EL1`, ARM Generic Timer IRQ (`100 Hz`), PMM `4 KiB`, MMU `TTBR0`/`TTBR1` (wyższa połowa + W^X).
- **M3 (Delta Scheduler & SMP) — ukończony:** przełączanie kontekstu AArch64 (`CpuContext`), wybudzenie wszystkich 4 rdzeni Cortex-A53 (`_start_secondary` + spin-table), kolejki priorytetowe `1..=120` z warstwą Real-Time i dziedziczeniem priorytetów.
- **M4 (EL0 & IPC) — ukończony:** pełny higher-half kernel w `TTBR1_EL1`, izolowane przestrzenie `TTBR0_EL1` ładowane przez loader ELF64, ABI `svc #0`, porty IPC z capabilities i PI, proces `init` komunikujący się z serwerem `drv-uart` w EL0.
- **M5 (Storage & VFS) — ukończony:** pamięć współdzielona `Shm`, IRQ forwarding do EL0, serwer SD/eMMC (`drv-sd`), serwer VFS (`fs/vfsd`), `SpawnElf`/`WaitPid`, interaktywna powłoka i pierwsza paczka `.hsapp`.
- **M6 (Multimedia, DeltaFS & UI) — ukończony (`v0.6.0-rc.2`):** własny system plików **DeltaFS**, układ **3 partycji**, `hal/board-raspi02w`, sterowniki EL0 `drv-fb` (naprawiony offset ekranu + macOS Cocoa `zoom-to-fit=on`), `drv-audio` (`RT 110`), `drv-kbd` (USB HID `DWC2` + obsługa hubów), modularny podział `compositor` / `Setup.hsapp` / `Launcher.hsapp` / `Terminal.hsapp` / `Apps.hsapp` z czcionką w stylu Calibri oraz lokalny builder obrazów sprzętowych `./build-test-image.sh` (`target/`).
- **v1.0.0 — następny etap:** poradnik flashowania karty SD, scalenie `testing -> main`, tag `v1.0.0` i publikacja obrazów przez GitHub Releases.
