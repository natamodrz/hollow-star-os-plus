# Planowane funkcje (`TBA`) — Hollow Star OS Deck (Delta Kernel)

Dokument definiuje szczegółową mapę drogową poprawek i nowych funkcji UI/UX oraz podsystemów jądra/userlandu zaplanowanych do wdrożenia w kolejnych etapach **`Hollow Star OS Deck`** (aktualna wersja: `v0.8.3-rc.8`), w formacie analogicznym do [MILESTONES.md](MILESTONES.md).

> Zasada nadrzędna pozostaje bez zmian: zero hardcodowanych adresów MMIO w `kernel/`, pełna izolacja EL0/capabilities, brak regresji w `./delta.sh ci` (QEMU `raspi3b` + testy hosta) oraz spójność kanonicznego `delta-abi` z `hollow-star-os` (Standard).
>
> **Reguła wersjonowania (`X.Y.Z-rc.N`):**
> - **Wdrożenie etapu `TBA-*`:** zwiększamy numer **RC (`N`)** o `+1` (np. `v0.6.0-rc.2` → `v0.6.0-rc.3`).
> - **Mniejsza zmiana, korekta UI lub bugfix** (np. naprawa klawiatury `bug-no3`, poprawki graficzne/stosów): zwiększamy **`PATCH` (`Z`)** o `+1` (np. `v0.6.0-rc.3` → `v0.6.1-rc.3`, albo `X.Y.Z` → `X.Y.(Z+1)` po wydaniu pełnej wersji — spójnie w `Cargo.toml`, `tools/mk_sdcard.py`, kodzie/UI oraz `memory/PROJECT_PLUS.md`).
>
> **Reguła prac wieloetapowych:** jeżeli danego zadania lub funkcji nie da się w całości zaimplementować w jednym prompcie, brakującą część należy dopisać tutaj w `docs/features_tba.md` (w strukturze milestone'ów) i zsynchronizować `memory/PROJECT_PLUS.md`.

---

## Przegląd planowanych kamieni milowych (`TBA`)

| Etap | Nazwa | Status | Kluczowy cel |
| :--- | :--- | :--- | :--- |
| **TBA-0** | Naprawa klawiatury (`bug-no3`) & Myszka USB HID | W toku *(mysz w QEMU + w aplikacjach + przeciąganie, `v0.7.2-rc.3`; HW niezweryfikowany)* | Działająca klawiatura USB na fizycznym RPi 3B (`drv-kbd` / DWC2) + pełna obsługa myszki (kursor, klikanie, scroll, drag) |
| **TBA-1** | Boot Logo, Wybór Rozdzielczości, Pulpit, Stały Topbar z menu aplikacji, Dock Start, Ubuntu & Zasilanie | Wdrożony *(QEMU zweryfikowany)* | **Boot logo** podczas startu, **wybór rozdzielczości**, czcionka proporcjonalna inspirowana **Ubuntu**, Pulpit (zegar+data), **stały Topbar** (po **lewej**: `★` z Reset/Wyłącz + menu kontekstowe otwartej aplikacji; po **prawej**: czas/data, bateria, Wi-Fi/Ethernet `<..>`, Bluetooth; brak `CYBERDECK`), Dock LD róg bliżej krawędzi (`3×3` z nazwą `Start` + przypięte), okienko Start na środku, tryb 1 aplikacji ukrywający Dock (z Topbarem), liczniki `.hsapp`/`.dkex` w `Sys Info`, blur, animacje i kolorowe ikony z głębią |
| **TBA-1.5** | **Automatyczne powiększanie `/user` na Raspberry Pi** | Wdrożony (`v0.7.12-rc.4`) | Przy pierwszym starcie na RPi z wolnym miejscem na karcie SD (≥ 64 MiB) partycja `/user` rośnie do końca karty z paskiem postępu na ekranie startowym, po czym system się restartuje; DeltaFS v2 z grupami bitmap (brak limitu 1 GiB) |
| **TBA-2** | DWM & Renderowanie GPU (`V3D`) | W toku *(etap 2.1 `v0.7.18-rc.5`: wykrywanie V3D + animacje DWM; etap 2.2 `v0.8.0-rc.6`: control lists V3D + sprzętowe wypełnianie; etap 2.3 `v0.8.1-rc.7`: shadery QPU + tekstury TMU + alfa; etap 2.3b `v0.8.2-rc.8`: kompozycja pulpitu na GPU, HW niezweryfikowane; 2.3c–2.5 planowane)* | Desktop Window Manager (`dwm`) z akceleracją sprzętową VideoCore IV (`drv-v3d`), sprzętowym blurem, kursorem, kompozycją i animacjami 60 FPS (z fallbackiem CPU pod QEMU) |
| **TBA-3** | Framework **Neutron** (z **CSS-podobnym** stylowaniem UI) | Planowany | Wysokopoziomowy framework aplikacyjny i obiektowy runtime UI dla `.hsapp` (`libneutron.dylib`), w tym projektowanie wyglądu zbliżone do stron WWW (**CSS** layout/kolory/blur/animacje) |
| **TBA-4** | System Multiuser (`root` & Użytkownicy) + **Ekran logowania** | Planowany | Konta `root` (`UID 0`) i użytkowników (`UID >= 1000`), pełny graficzny **ekran logowania** po Boot Logo, izolacja `/user/home/<user>` i uprawnień `Process`/`IPC`/`DeltaFS` |
| **TBA-5** | **Sandboxing** aplikacji i izolacja zasobów | Planowany | Capability-based sandbox dla `.hsapp`: uprawnienia z manifestu (`Info.plist`), izolowane kontenery danych, kontrola dostępu do FS/IPC/sieci/urządzeń |
| **TBA-6** | iOS-Style App Lifecycle (Pauza & Paging na dysk) | Planowany | Automatyczne zamrażanie (`Suspend`) aplikacji w tle po przejściu w tło + zrzucanie stron pamięci (`TTBR0` swap/page-out) na kartę SD (`DeltaFS` / swap) oraz szybkie wznawianie (`Page-in`) |
| **TBA-7** | **Łatwe portowanie z Linuksa** + **BusyBox/Toybox & Bash** | Planowany | Rozszerzona warstwa `libc`/POSIX (`libdelta-posix`), port standardowych narzędzi **POSIX (`BusyBox`/`Toybox`, `Bash`)** oraz adaptery UI + szablony CMake/Cargo dla `.hsapp` |
| **TBA-8** | **Receptury kompilowania projektu** (`recipes/` & Build System) | Planowany | Deklaratywne i powtarzalne receptury budowania OS, jądra, bibliotek `.dylib`/`.dkex`, paczek `.hsapp` i portowanych programów na macOS/Linux (jedna komenda od źródeł do gotowego obrazu/paczki) |
| **TBA-9** | **Guardian** (Firewall, Podpisy `.dkex` & Lekki Antywirus) | Planowany | Ochrona systemu: weryfikacja podpisów kryptograficznych `.dkex`/`.hsapp`, firewall sieciowy spięty z sandboxem oraz lekki skaner antywirusowy i integralności |
| **TBA-10** | **SDK & Chroniony Hasłem Debugger przez Ethernet (macOS/Linux)** | Planowany | Tworzenie, zdalne wdrażanie i debugowanie aplikacji w układzie `Host SDK (Linux/macOS) <--Ethernet--> Hollow Star OS`, z **logowaniem hasłem administratora** i podglądem procesów/`.dkex`/`.dylib`/RAM/CPU/dysku |
| **TBA-11** | **Human-Readable & Maintainable Legacy Refactor** | Planowany | Refaktoryzacja jądra i userlandu pod czytelność dla człowieka (moduły, docstrings, diagramy, eliminacja długich plików i magicznych stałych) dla wieloletniego utrzymania bez AI |
| **TBA-12** | **Aktualizacje OTA** *(Over-The-Air)* | Planowany | Bezpieczne aktualizacje jądra, `/system` i aplikacji przez sieć (Wi-Fi/Ethernet) z podpisami **Guardian** i atomowym rollbackiem w razie błędu rozruchu |
| **TBA-13** | **Kompozycje systemu** *(motywy jak w Windows 7)* | Planowany | Pakiety `.hstheme` (tapeta, schemat akcentu, kolory paneli, rozmycie, kursor, dźwięki) wybierane w Personalizacji z podglądem; fundament: schematy kolorów i kolor kursora z `v0.7.12-rc.3` |

---

## Szczegóły planowanych etapów

### TBA-0 — Naprawa klawiatury na realnym RPi 3B (`bug-no3`) & Myszka USB HID *(W toku)*
Użytkownik potwierdził (`2026-11-28`), że po dotychczasowych zmianach **klawiatura USB na fizycznym Raspberry Pi 3B nadal nie działa** (`bugs/hollow-star-os-plus/bug-no3.*`). Ten etap zamyka obsługę urządzeń wejściowych USB HID na realnym sprzęcie oraz dodaje myszkę:

- **Naprawa klawiatury USB HID (`drivers/drv-kbd` / DWC2):**
  - Pełna diagnostyka sprzętowa DWC2 na realnym BCM2837 + hubie LAN9514 (m.in. timing `SSPLIT`/`CSPLIT` względem ramek microframe `HFNUM`, obsługa błędów `NYET`/`NAK`/`STALL`, poprawna enumeracja deskryptorów HID Boot & Report Protocol dla klawiatur wielointerfejsowych jak Redragon, odczyt przez przerwania / czyste resetowanie kanałów DMA).
  - Dodanie czytelnej telemetrii / ekranu diagnostycznego HID pozwalającego szybko zweryfikować wykryte urządzenia USB na realnym ekranie HDMI bez podpiętego UART.
- **Obsługa myszki USB HID (`svc.mouse` / rozszerzenie `drv-kbd` -> `drv-hid`):**
  - Parsowanie raportów HID Boot Mouse / Report Mouse (przyciski lewy/prawy/środkowy, względne `dx`/`dy`, rolka scrolla) przez DWC2 na tym samym hubie LAN9514 i w QEMU (`-device usb-mouse` / `-device usb-tablet`).
  - Nowe lub rozszerzone pakiety IPC w `delta-abi` dla zdarzeń wskaźnika (`PointerEvent`: pozycja/delta, stan przycisków, kółko myszy).
  - Integracja sprzętowego/programowego kursora w kompozytorze / DWM: klikanie ikony Launchera `3×3`, przypiętych aplikacji w Docku, menu `Logo`/`Plik`/`Edycja` w Topbarze oraz interakcja z aplikacjami.
- **Postęp `v0.7.0-rc.3` (`2026-12-01`, decyzja użytkownika: część myszy wydana jako podbicie `MINOR`):**
  - ✅ `drv-kbd` enumeruje wszystkie urządzenia za hubem (zamiast kończyć na pierwszej klawiaturze) i wiąże jedną klawiaturę + jedno urządzenie wskazujące, także oba interfejsy jednego odbiornika combo.
  - ✅ Mysz HID Boot Protocol oraz wskaźniki Report Protocol (parser HID Report Descriptor `delta_abi::hid`, osie względne i bezwzględne, Report ID, kółko) + `MSG_KBD_POINTER = 0x602` / `PointerPacket`.
  - ✅ Programowy kursor w kompozytorze (save-under), klik w Topbar / dropdown / nakładki, przekazywanie `KeyCode::PointerClick = 19` i `KeyCode::Scroll = 20` do aplikacji (`DesktopClient::poll_event`), klikalny Dock i okno Start w Launcherze (PPM = przypnij).
  - ✅ QEMU: `-device usb-tablet` w `delta.sh`, `run-gui.sh`, `test-rc1.sh` + test E2E (kursor widoczny, klik otwiera Start).
- **Postęp `v0.7.1-rc.3` (`2026-12-01`, poprawka `PATCH`):**
  - ✅ Mysz w aplikacjach: `Setup` (karty języka, pola zegara/daty z `-`/`+`, przyciski Wstecz/Dalej), `Terminal` (PPM = wklej, kółko = historia), `Apps.hsapp` (przyciski Sys Info, linie + pasek narzędzi Notatek, lista/przyciski Plików, karty Media/Gier, klawiatura ekranowa Kalkulatora, suwaki i `<`/`>` w Ustawieniach), `Hello` (klik = powrót).
  - ✅ **Schowek systemowy** w kompozytorze (`MSG_DESKTOP_CLIP_SET = 0x70B` / `MSG_DESKTOP_CLIP_GET = 0x70C`, do `CLIPBOARD_MAX = 1024` B, porcje po 64 B), `KeyCode::CtrlV = 21`, `CtrlX = 22`, `CtrlA = 23`; Notatki (zaznacz wszystko / linię kliknięciem, wytnij, kopiuj, wklej), Kalkulator (kopiuj wynik, wklej), Pliki (kopiuj ścieżkę), Terminal (wklej, kopiuj prompt / ostatni wynik).
  - ✅ **Blur w aplikacjach** regulowany suwakiem w Ustawieniach (`os.cfg` `blur=0..8`, domyślnie `4`, `0` = wyłączony): `Canvas::frost_box` + `DesktopClient::set_frost`, tapeta `draw_wallpaper` pod panelami, Topbar/Dock/Start/okna kompozytora używają tej samej siły; box blur przepisany na przesuwne okno O(1)/piksel.
- **Postęp `v0.7.2-rc.3` (`2026-12-01`, poprawka `PATCH`):**
  - ✅ Zdarzenia przeciągania: `KeyCode::PointerDrag = 24` i `PointerRelease = 25` (`InputEvent::Drag` / `Release`) wysyłane do aplikacji tylko między kliknięciem a puszczeniem tego samego przycisku.
  - ✅ Notatki: migający **kursor tekstowy**, edycja w miejscu kursora (strzałki, Backspace, Enter, wklejanie), **zaznaczanie myszą przeciąganiem** co do znaku (z autoprzewijaniem), przewijanie kółkiem, wskaźnik `Wiersz/Kol` — wspólny silnik `libdelta_ui::TextEdit` z testami hosta.
  - ✅ Suwaki w Ustawieniach można przeciągać (zapis do `os.cfg` po puszczeniu przycisku).
  - ⏳ **Pozostało:** weryfikacja klawiatury i myszy na fizycznym RPi 3B (LAN9514 + split transactions); hover (zdarzenia ruchu bez wciśniętego przycisku); zaznaczanie klawiaturą `Shift+strzałki` oraz `Home`/`End`/`Delete` (wymaga przekazywania modyfikatorów z `drv-kbd`); podwójny klik = zaznacz słowo; zawijanie długich linii w Notatkach; ekran diagnostyczny HID na HDMI; pełny DWM z dirty-rect dla wszystkich aplikacji (TBA-2).
- **Postęp `v0.7.4-rc.3` (`2026-12-01`, poprawka `PATCH`, zgłoszenie `bug-no4`):**
  - ✅ `drv-kbd`: deskryptor urządzenia głównego czytany najpierw w 8 bajtach (wcześniej żądanie 18 B w pakietach 8 B powodowało *babble* na hubie High-Speed LAN9514 i przerywało całą enumerację na RPi 3B), poprawny `HFIR` dla High-Speed (7500 / 3750 zamiast 60000), alias DMA `0xC000_0000` jako pierwszy, a `0` tylko przy błędzie DMA.
  - ✅ **Diagnostyka USB na ekranie:** `MSG_KBD_DIAG = 0x603` (`KbdDiagPacket`) — log enumeracji (prędkość portu, VID:PID na portach huba, interfejsy HID, błędy z `HCINT`) wyświetlany przez kompozytor, gdy nie wykryto klawiatury ani myszy; polecenie `usbdiag` w Terminalu.
  - ✅ Ikona sieci w Topbarze: stan „rozłączona” (wyszarzona + przekreślenie), wyśrodkowany symbol `<..>`.
  - ⏳ Potwierdzenie na fizycznym RPi 3B (zdjęcie panelu diagnostyki USB, jeśli wejście nadal nie działa).
- **Postęp `v0.7.6-rc.3` (`2026-12-01`, poprawka `PATCH`, zdjęcia logu USB z RPi 3B):**
  - ✅ Log z RPi 3B potwierdził poprawkę *babble*: root HS, hub LAN9514 `0424:9514` (`mps0=64`) odczytany z aliasem `0xC000_0000`; następny błąd: `SET_CONFIGURATION` huba (timeout / `XACTERR`).
  - ✅ Przepisana obsługa kanału DWC2 jak w Linux `dwc2`: limity czasu w ms (zamiast liczników pętli), czekanie na `CHHLTD`, NAK nie przerywa transferów kontrolnych (kontroler ponawia sam), 3 ponowienia przy `XACTERR`/timeout, `OddFrm` dla transferów okresowych, burst INCR4, poprawiona maszyna stanów SSPLIT/CSPLIT; log dekoduje przyczyny (`timeout`, `XACTERR`, `STALL`, …).
  - ✅ Zdjęcia z `v0.7.6`: hub skonfigurowany (`5 ports HS`, `p1` = Ethernet `0424:EC00`), urządzenie FS na `p5` (split) odpowiada na deskryptor 8 B, ale `GET_CONFIG` kończył się NAK → `v0.7.7-rc.3`: NAK w transferach kontrolnych przez split ponawiany przez 500 ms (co mikroramkę) zamiast 64 szybkich prób.
  - ✅ Zdjęcia z `v0.7.7`: urządzenie na `p5` w pełni rozpoznane — `3151:3020` (odbiornik 2,4 GHz YiChip, `mps0=64`), ale `GET_CONFIG` (256 B) stale kończył się NAK → `v0.7.8-rc.3`: deskryptor konfiguracji czytany dwuetapowo (9 B nagłówka, potem dokładnie `wTotalLength`, jak Linux/Windows); log pokazuje etap (`@setup`/`@dataN`/`@status`) i fazę split (`/ss`/`/cs`).
  - ✅ Wideo `bug-no5` z `v0.7.8`: enumeracja na RPi 3B działa (mysz się porusza i klika), ale ruch w poziomie trafiał w oś Y, a klawiatura milczała → `v0.7.9-rc.3`:
    - każdy interfejs HID z czytelnym HID Report Descriptor zostaje w Report Protocol i jest dekodowany według deskryptora (jak Linux `usbhid`); odbiornik combo wysyłał raporty `[ReportID, …]` mimo `SET_PROTOCOL(Boot)`, więc dekodowanie Boot przesuwało pola;
    - nowy parser `delta_abi::hid::KeyboardLayout` (modyfikatory, tablica klawiszy, bitmapa NKRO, Report ID) obok `MouseLayout`; wspólny walker deskryptora z obsługą `Push`/`Pop`;
    - jeden endpoint może nieść klawiaturę i mysz (multipleksowanie po Report ID), do 8 związanych interfejsów naraz;
    - skanowanie portów huba nie kończy się po pierwszej parze klawiatura + mysz (interfejs „makr” odbiornika myszy nie ukrywa już przewodowej klawiatury na kolejnym porcie);
    - log: `-> ifN kbd id=… / mouse id=… x16@8` oraz pierwsze 2 surowe raporty z każdego interfejsu; nakładka diagnostyczna pojawia się także, gdy brakuje samej klawiatury (zamykana kliknięciem), i jest dostępna z menu `★` → *Diagnostyka USB*.
  - ✅ `bug-no6` (`v0.7.9`): mysz działa na RPi 3B. Log pokazał, że przewodowa klawiatura Redragon w ogóle nie pojawia się na portach huba (zgłosiła połączenie później niż skan startowy 120 ms); kursor zacinał się przy mruganiu kursora tekstowego, system zawieszał się po czasie → `v0.7.10-rc.3`:
    - **hot-plug USB bez resetu kontrolera:** co 1 s `GET_PORT_STATUS` wszystkich portów znanych hubów; nowe urządzenia są enumerowane (do 3 prób), odłączone tracą powiązania; log `empty: pN … (hot-plug polled)`, `hot-plug: hub@1 pN`, `unplug: …` (sprawdzone w QEMU przez QMP `device_add`/`device_del`);
    - **dirty-rect:** `FbPacket.dirty` + szybka jasność (Q8 zamiast 3 dzieleń na piksel), ruch myszy odświeża tylko prostokąt kursora, mruganie kursora tekstowego w Terminalu/Notatkach wysyła tylko jego prostokąt (`DesktopClient::present_rect`);
    - **zawieszanie:** jądro dopisywało nową capability przy każdym `ServiceLookup` (każde `libdelta::print`) i nie zwalniało zasobów IPC zakończonych procesów, więc tablica 384 wpisów zapełniała się i IPC gubiło wiadomości; teraz wyszukanie zwraca istniejący uchwyt, a `Exit` zwalnia capabilities/porty/usługi/IRQ procesu (w QEMU liczba zajętych wpisów stoi na ~29 przy wielu przełączeniach aplikacji).
  - ✅ **Potwierdzone na RPi 3B (`v0.7.10`):** klawiatura Redragon (kabel) i mysz 2,4 GHz działają — `bug-no3`, `bug-no4`, `bug-no5` przeniesione do `resolved/`.
  - ✅ `bug-no7` (`v0.7.10`): Brick Breaker zacinał system, a `★` → *Wróć na Pulpit* w trakcie gry zawieszał go → `v0.7.11-rc.3`:
    - **deadlock przy zmianie sesji:** kompozytor kończył sesję (`SwitchApp`) i czekał w `wait_pid`, nie informując aplikacji, która dalej wysyłała do niego żądania; teraz odpowiedź `POLL_KEY` niesie `KeyCode::SessionEnd = 26`, a `libdelta-ui` zwalnia bufory i kończy proces w `poll_event` (dotyczyło każdej aplikacji, nie tylko gry);
    - **wyciek pamięci współdzielonej:** zakończony proces nie zwalniał regionów `shm` (tablica 24 regionów) — `shm::release_process` przy `Exit`;
    - **gra:** klatki gry prezentują tylko obszar aplikacji (`present_rect`), bez rozmytego Topbara i pełnej klatki co 24 ms.
    - Sprawdzone w QEMU: 3× gra → `F2` → *Return to Desktop* → pulpit i kolejne aplikacje działają.
  - ✅ **Potwierdzone na RPi 3B (`v0.7.11`):** płynność i brak zawieszeń — `bug-no6`, `bug-no7` przeniesione do `resolved/`.
- **Postęp `v0.7.12-rc.3` (`2026-12-01`, zmiana `PATCH`, prośba użytkownika):**
  - ✅ Kursor rysowany kolorem systemu zamiast stałego bursztynu/czerwieni; w Ustawieniach są dwa nowe wiersze: **Kolorystyka systemu** (6 schematów akcentu) i **Kolor kursora** (kolor systemu / biały / czarny / turkusowy), z próbką koloru, zapisywane w `os.cfg` (`accent=`, `cursor=`).
  - ✅ `libdelta_ui::theme`: podmiana `ACCENT_YELLOW` / `ACCENT_AMBER` / `ACCENT_GOLD_DIM` w prymitywach `Canvas` (bez zmian w aplikacjach); kompozytor przeładowuje kolor kursora po zmianie ustawień.
  - ⏳ Pełne kompozycje w stylu Windows 7 → **TBA-13**.
- **Postęp `v0.7.13-rc.4` (`2026-12-01`, zmiana `PATCH`, prośby użytkownika):**
  - ✅ Kursor: domyślnie znów biała strzałka z ciemnym obrysem; kolor systemu ma tylko akcentowy czubek (dawniej bursztynowy, na monitorze wyglądał na czerwony). Wypełnienie kolorem systemu to teraz druga opcja w Ustawieniach.
  - ✅ **Eksplorator plików naprawiony i przebudowany w stylu Windows** (`apps/hollow-star/src/files.rs`). Pliki nie były widoczne, bo z linii `[DIR]  user/` brano nazwę `"[DIR]"`, więc nie dało się wejść do żadnego folderu. Teraz jest pasek narzędzi z historią, okruszki adresu, panel nawigacji, widok szczegółów z ikonami, panel podglądu i pasek stanu. Dwuklik otwiera foldery, aplikacje `.hsapp` i pliki tekstowe (w Notatkach, które obsługują teraz dowolną ścieżkę pliku).
  - ✅ `./delta.sh smoke` / `ci` i `./test-rc1.sh --auto` usuwają `target/sdcard.img` po testach (`KEEP_SD_IMG=1` zostawia obraz).
- **Postęp `v0.7.14-rc.4` (`2026-12-01`, zmiana `PATCH`, prośby użytkownika):**
  - ✅ Ikona Bluetooth w Topbarze w tym samym stylu co Ethernet: pudełko 22×14, czerwone przekreślenie, gdy wyłączona, a kolor systemu, gdy włączona. Ethernet po połączeniu też ma kolor systemu zamiast zielonego.
  - ✅ Kursor „Biały + akcent”: kolor systemu ma dolny pas i „ogonek” strzałki zamiast 3 pikseli przy czubku.
  - ✅ **Klawisz SUPER (Win) otwiera Start.** `drv-kbd` wysyła `KeyCode::Super = 27` po puszczeniu samego klawisza GUI (bez innych klawiszy, jak w Windows). Na pulpicie przełącza okno Start, a w aplikacji kończy sesję i uruchamia Launcher od razu z otwartym Start (argument `1`).
  - ✅ **Ustawienia → Diagnostyka systemu**: zakładki Przegląd (dawne Sys Info), Urządzenia USB (log `drv-kbd`), Pamięć masowa (paski zajętości, układ karty SD) i Jądro (`/proc`). `Esc` wraca do Ustawień. Sys Info zniknęło z Launchera i Docka (przypięcia migrują przez `pins_v=2` w `os.cfg`), a „Diagnostyka USB” z menu `★`. Panel USB nadal pojawia się sam, gdy nie wykryto klawiatury.
- **Postęp `v0.7.15-rc.4` (`2026-12-02`, zmiana `PATCH`, prośba użytkownika):**
  - ✅ Kursor z cieniowaniem: wnętrze strzałki przechodzi ukośnie (9 odcieni, od `row + col > 12`) od koloru wypełnienia (biały) do koloru akcentu, aż do pełnego koloru na „ogonku”. Rampa liczy się raz w `CursorSprite::set_colors`, więc rysowanie kosztuje tyle samo co wcześniej. Dotyczy wszystkich 4 stylów kursora (wypełnienie → kolor czubka).
- **Postęp `v0.7.16-rc.4` (`2026-12-02`, zmiana `PATCH`, prośba użytkownika):**
  - ✅ Usunięto zakładkę „Zasilanie / Power” z menu aplikacji w Topbarze (Hollow Star, Terminal, Setup, Hello). Uruchom ponownie, Wyłącz i Wróć na Pulpit są tylko w menu `★`, żeby nie dublować opcji.
- **Postęp `v0.7.17-rc.4` (`2026-12-02`, zmiana `PATCH`, zgłoszenie użytkownika — `/user` nie rozszerzał się na RPi):**
  - ✅ **Przyczyna:** `drv-sd` źle czytał `C_SIZE` z CSD v2 (karty SDHC/SDXC, czyli każda > 2 GB). Kontroler SDHCI obcina bajt CRC z odpowiedzi 136-bit, a kod brał bity przesunięte o 8, więc karta wyglądała na ~256× mniejszą niż `/user` i rozszerzanie było pomijane. W QEMU testy przechodziły, bo obraz ≤ 2 GiB jest emulowany jako SDSC (CSD v1, liczony poprawnie). Dekoder przeniesiony do `delta_abi::sd::csd_capacity_sectors` z testami hosta (SDSC 2 GB, SDHC 32 GB, SDXC). Zweryfikowane w QEMU na obrazie 4 GiB (SDHC): 61 MiB → cała karta, restart, drugi start „no growth needed”.
  - ✅ `drv-sd` loguje pojemność karty, a kompozytor przy każdym starcie na RPi loguje decyzję („SD card N MiB, /user ends at M MiB -> growing / no growth needed”).
  - ✅ **Diagnostyka → zakładka „Karta SD” (klawisz `4`):** werdykt (OK / nie rozszerzony / DeltaFS mniejszy niż partycja / brak CSD), zapis ostatniego rozszerzenia (`os.cfg`: `grow_st`, `grow_from`, `grow_to`), typ karty (SDSC / SDHC-SDXC, wersja CSD), proporcjonalna mapa całej karty oraz tabela partycji (początek, rozmiar, zajętość systemu plików) z wierszem „Nieprzydzielone”. Nowy komunikat ABI `MSG_VFS_SD_LAYOUT = 0x30A` (`SdLayoutPacket`, `SdPartEntry`, `sd_role`), wyłącznie addytywny.
- **Postęp `v0.7.18-rc.4` (`2026-12-02`, zmiana `PATCH`, prośba użytkownika):**
  - ✅ **Bateria w Topbarze tylko z UPS / czujnikiem baterii.** Nowy sterownik EL0 `drv-power` (`svc.power`) szuka na magistrali I2C złącza HAT (GPIO2/3) układów MAX1704x, BQ27441, CW2015, PiSugar 3 i INA219. Bez nich ikona baterii znika, a zegar przesuwa się w prawo; z nimi pokazuje prawdziwy procent (`+` = ładowanie). Zamiast stałego `94%`. Diagnostyka → Przegląd pokazuje „Zasilanie: UPS <układ> @0x.. N%” albo „brak UPS”. Addytywne ABI: `SyscallId::GetI2cMmioInfo = 39`, `I2cMmioInfo`, `SVC_POWER`, `MSG_POWER_STATUS = 0x801`, `PowerStatusPacket`; `Board::i2c_mmio_regions()` w HAL. Zweryfikowane w QEMU (brak UPS → ikona ukryta); wykrywania prawdziwego UPS nie sprawdzono na sprzęcie.
- **Postęp `v0.7.18-rc.5` (`2026-12-02`, zmiana `RC` — TBA-2.1):** wykrywanie GPU VideoCore IV (`drv-v3d`, `svc.gpu`) i animacje DWM taktowane czasem; szczegóły w sekcji TBA-2.
- **Postęp `v0.8.1-rc.6` (`2026-12-02`, zmiana `PATCH`, prośba użytkownika):** `shell.elf` przy starcie nie wypisuje już `ls /` ani pierwszej linii `/user/notes/welcome.md`; zostaje tylko test zapisu WAL DeltaFS i uruchomienie `Hello.hsapp` + kompozytora.
- **Kryterium akceptacji:**
  - Potwierdzone przez użytkownika działanie fizycznej klawiatury USB (Redragon i standardowe HID) oraz myszki USB na prawdziwym Raspberry Pi 3B + przejście `./delta.sh ci` i testów HID w QEMU (oraz podbicie ostatniej liczby wersji o `+1` zgodnie z regułą poprawek).

---

### TBA-1 — Boot Logo, Wybór Rozdzielczości, Pulpit, Stały Topbar, Dock Start, Czcionka Ubuntu & Wyłącz/Reset *(Wdrożony)*
Odświeżenie startu systemu, elastyczności wyświetlania oraz przeprojektowanie powłoki graficznej (`apps/compositor`, `apps/launcher`, `drivers/drv-fb`, `userland/libdelta-ui`) na nowoczesny, czysty interfejs z efektem **frosted blur**, płynnymi **animacjami** i czcionką **Ubuntu**:

- **Boot Logo (ekran startowy):**
  - Natychmiast po uruchomieniu `drv-fb` wyświetlenie eleganckiego **Boot Logo** (5-ramienna wklęsło-łukowa gwiazda Hollow Star w kolorze `#F4B41A` / `#FFD166` na tle `#131926`, delikatna animacja rozjaśniania / pasek postępu inicjalizacji usług `init`/`vfsd`/`drv-kbd`) zamiast surowych logów tekstowych, z płynnym przejściem do ekranu logowania / `1st Setup` / Pulpitu.
- **Wybór rozdzielczości ekranu:**
  - Dynamiczne przełączanie rozdzielczości w `drv-fb` (poprzez VideoCore IV Mailbox `SET_PHYSICAL_DISPLAY` / `SET_VIRTUAL_BUFFER` + realokacja współdzielonego bufora `Shm`) oraz integracja w **Settings -> Display** i DWM.
  - Predefiniowane tryby (`640×480`, `800×480` cyberdeck/PDA, `800×600`, `1024×600`, `1280×720`) + automatyczne skalowanie/układ elementów UI oraz zapis wybranej rozdzielczości w `/user/config/os.cfg` (z bezpiecznym fallbackiem przy starcie).
- **Pulpit (Desktop) i oprawa wizualna (Czcionka Ubuntu, Kolor, Głębia i Realizm):**
  - **Czcionka inspirowana Ubuntu (`userland/libdelta-ui/src/ubuntu.rs`):** proporcjonalna czcionka UI `14px` z pełnym zakresem ASCII i polskimi znakami (oraz `8x14` Monospace w Terminalu).
  - **Koniec ze zbyt minimalistycznym wyglądem:** ikony aplikacji i systemu zyskują **więcej koloru, głębi (depth), wielowarstwowych gradientów, miękkich cieni i realizmu**.
  - **Pipeline autorskich assetów (`assets/` -> `.hsapp` / `/system/media/`):** natywne wczytywanie ikon PNG/tapet/efektów `.wav` zaplanowane w **TBA-11** bez ręcznego kodowania pikseli.
  - **Wyłącznie duży zegar** wyśrodkowany prawie na samej górze ekranu oraz **data bezpośrednio pod zegarem** na czystej tapecie.
- **Stały Topbar (widoczny na Pulpicie oraz wewnątrz otwartych aplikacji, ukryty tylko podczas Boot Logo):**
  - **Usunięcie napisu `CYBERDECK`** z paska górnego oraz interfejsu.
  - **Strona lewa Topbara — menu systemowe i kontekstowe aplikacji:** `[★ Logo]` (w tym **Reboot / Reset** oraz **Shut Down / Wyłącz** przez `SyscallId::PowerControl = 6` i rejestr watchdog `BCM2837 PM`) + dynamiczne zakładki menu kontekstowego aktywnej aplikacji (`MSG_DESKTOP_SET_MENU = 0x709` -> `KeyCode::MenuAction = 18`, otwierane skrótem `[F2]` z dowolnego miejsca).
  - **Strona prawa Topbara — ikony statusu:** czas i data, poziom naładowania baterii, stan sieci **Wi-Fi / Ethernet (`<..>`)** oraz **Bluetooth** (z zachowaniem wykrywania możliwości sprzętowych przez `GetSysCaps`).
- **Dock (lewy dolny róg Pulpitu):**
  - Zakotwiczony blisko krawędzi **lewego dolnego rogu** ekranu (`6 px` marginesu) z półprzezroczystym tłem, efektem **frosted blur** i subtelnymi zaokrągleniami.
  - Pierwszy przycisk: ikona `3×3` oddzielonych kostek o nazwie **`Start`** + `{przypięte aplikacje}` obok separatora.
- **Okno Start & Telemetria w System Info:**
  - Okno **Start** otwiera się **po środku ekranu** w małym okienku z zaokrąglonymi narożnikami, rozmytym tłem (**blur**) oraz płynną **animacją** pojawienia się.
  - Liczniki paczek `.hsapp`, rozszerzeń `.dkex` oraz bibliotek `.dylib` zostały przeniesione z Launchera bezpośrednio do aplikacji **`Sys Info`**.
- **Tryb aplikacji — Jedna aplikacja + stały Topbar (bez Docka):**
  - Jednocześnie widoczna i aktywna może być **tylko 1 aplikacja**, wypełniając cały obszar poniżej stałego **Topbara** (który pozostaje widoczny dla jej menu kontekstowych), całkowicie ukrywając **Dock**.
  - W menu `★`, w menu kontekstowym aplikacji, w `Ustawieniach` oraz w `Terminalu` (`reboot`/`shutdown`) dostępne są opcje **wyłączenia i resetu** systemu.
- **Kryterium akceptacji:**
  - `./delta.sh ci` + zrzuty QEMU (`screendump`) potwierdzające: widoczne Boot Logo przy starcie, możliwość zmiany rozdzielczości z zapisem do konfiguracji, brak napisu `CYBERDECK`, czcionkę Ubuntu, właściwy układ stałego Topbara (po lewej `★` z Reset/Wyłącz + menu kontekstowe aplikacji, po prawej statusy), duży zegar + data na środku góry Pulpitu, Dock blisko lewego dolnego rogu (`3×3` nazwany `Start` + przypięte appki), wyśrodkowane małe okno Start z blurem oraz liczniki `.hsapp`/`.dkex`/`.dylib` przeniesione do `Sys Info`.

---

### TBA-1.5 — Automatyczne powiększanie partycji `/user` na Raspberry Pi *(Wdrożony, `v0.7.12-rc.4`)*
Obraz karty SD (`tools/mk_sdcard.py`, 64 MiB) nagrany na większą kartę zostawiał resztę karty nieużywaną, a ręczne `expand` w Terminalu było ograniczone do 1 GiB przez wstępnie zaalokowaną bitmapę DeltaFS.

- **Wykrywanie (kompozytor, zaraz po logo startowym):**
  - `SysCaps.board_name` zawiera „Raspberry Pi” i `MSG_VFS_USER_GROW_INFO = 0x309` (odpowiedź: `offset` = rozmiar karty w sektorach z CSD `drv-sd`, `shm_id` = koniec partycji `/user`) pokazuje ≥ 64 MiB nieprzydzielonego miejsca za `/user`.
  - Próg chroni obrazy testowe 64 MiB (3 MiB wolnego ogona), więc QEMU i CI startują bez zmian.
- **Ekran postępu:**
  - Logo, pasek postępu w kolorze systemu, `"/user: X MiB -> Y MiB  N%"` i komunikat „nie wyłączaj zasilania” (EN/PL).
  - 20 kroków przyrostowych `MSG_VFS_EXPAND_USER`, potem „Gotowe – ponowne uruchamianie…” i reset.
  - Przy błędzie system zostawia obecny rozmiar i startuje dalej.
- **DeltaFS v2 — grupy bitmap:**
  - Bloki poza zasięgiem bitmapy głównej (`bitmap_blocks × 32768`) tworzą grupy po 32768 bloków (128 MiB). Pierwszy blok każdej grupy to jej bitmapa, oznaczona jako zajęta w sobie samej (jak grupy bloków w ext2).
  - Bloki bitmap grup są zapisywane przed zapisem superbloku przez dziennik, więc awaria w trakcie zostawia stary rozmiar.
  - Wolumen z grupami ma wersję superbloku `2`, więc czytniki tylko v1 odmawiają montowania, zamiast źle czytać bitmapę. Bez grup pozostaje `1`, w pełni zgodny wstecz.
- **Weryfikacja:**
  - Test hosta: karta 1,5 GiB, alokacja za 1 GiB przez bitmapę grupy, remount v2.
  - QEMU: obraz 256 MiB → `/user` ≈ 215 MiB; obraz 2 GiB → `/user` ≈ 2 GiB, z restartem i zapisem pliku po restarcie.
- ⏳ Potwierdzenie na fizycznym RPi 3B z kartą microSD ≥ 8 GB.

---

### TBA-2 — DWM (Desktop Window Manager) & Grafika renderowana przez GPU *(W toku)*
Wprowadzenie pełnoprawnego **DWM** oraz sprzętowego potoku renderowania GPU dla uzyskania maksymalnej płynności animacji, kursora i rozmyć:

- **Serwer GPU (`drivers/drv-v3d`):**
  - Sterownik układu **VideoCore IV (`V3D`)** w EL0 (Raspberry Pi 3B / Zero 2 W) z izolowanym mapowaniem rejestrów V3D przez `hal-core` i DTB, kolejką zadań (CL/binning/rendering) oraz współdzielonymi buforami `Shm` / DMA.
  - Warstwa abstrakcji renderera umożliwiająca bezbłędne działanie w **QEMU `raspi3b`** (automatyczny fallback na szybki renderer programowy NEON/CPU, gdy V3D nie jest w pełni emulowane).
- **Architektura DWM (`apps/dwm` / ewolucja `svc.desktop`):**
  - Przeniesienie kompozycji warstw (Boot Logo, ekran logowania, tapeta, duży zegar Pulpitu, Topbar, Dock, okno Launchera, pełnoekranowa powierzchnia aplikacji, modale `F1`, kursor myszy i przejścia) do akcelerowanego potoku **DWM**.
  - Sprzętowe lub hybrydowe **efekty blur (Kawase/box blur)**, alfa-blending, cienie pod mini-oknem Launchera i Dockiem oraz **animacje 60 FPS** (otwieranie Launchera, rozwijanie menu `Plik`/`Edycja`, płynne przejście do trybu fullscreen aplikacji).
  - Integracja z harmonogramem czasu rzeczywistego/Display (`Priority::DISPLAY = 15..25`) zsynchronizowana z `VSync` (`drv-fb`).
- **Kryterium akceptacji:**
  - DWM uruchamia się i przechodzi `./delta.sh ci` w trybie fallback w QEMU `raspi3b`, a na fizycznym Raspberry Pi 3B wykonuje kompozycję i blur za pośrednictwem `drv-v3d` bez rwania klatek przy animacjach.
- **Podział na etapy (reguła wielu promptów):**
  - ✅ **TBA-2.1 — Wykrywanie GPU + fundament animacji DWM (`v0.7.18-rc.5`, `2026-12-02`):**
    - Nowy sterownik EL0 `drivers/drv-v3d` (`svc.gpu`, `Priority::DISPLAY`) z mapowaniem rejestrów V3D przez `Board::gpu_mmio_region()` (adres tylko w crate płytki). Blok jest włączany przez firmware (`drv-fb`: `MSG_FB_V3D_POWER`, tagi `ENABLE_QPU` + `GET_CLOCK_RATE`), a `V3D_IDENT0/1` są czytane dopiero po potwierdzeniu. Wynik: wersja, slice'y × QPU, TMU, VPM, zegar.
    - Wybór renderera: `RENDERER_CPU` (QEMU zawsze, RPi do czasu etapu 2.2). Log kompozytora `DWM renderer: ...` i linia „GPU” w Diagnostyce → Przegląd.
    - `libdelta_ui::anim`: `Tween`, `Easing`, `FrameClock` (16 ms, bez nadrabiania spóźnionych klatek), `animate()`; testy hosta.
    - DWM w kompozytorze: rozwijanie menu z Topbara (140 ms), rosnące modale About / `F1` (170 ms), miękkie cienie pod menu i modalami; każda klatka prezentuje tylko prostokąt animacji.
    - Zweryfikowane w QEMU (CPU fallback, zrzuty klatek pośrednich). Wykrywanie V3D potwierdzone na RPi 3B (2026-12-03: 3×4 QPU, 250 MHz).
  - ✅ **TBA-2.2 — Pierwsze zadania V3D (control lists) (`v0.8.0-rc.6`, `2026-12-02`, po podbiciu `MINOR` do `v0.8.0-rc.5` z decyzji użytkownika):**
    - Pamięć GPU z firmware: `drv-fb` obsługuje `MSG_FB_GPU_MEM_ALLOC = 0x405` (`MEM_ALLOC 0x3000C` z flagami `DIRECT | ZERO`, `MEM_LOCK 0x3000D`, zwolnienie `0x3000F` przy błędzie blokady), a jądro mapuje ją w `drv-v3d` nowym `SyscallId::MapGpuMem = 45` (tylko okno RAM VideoCore, maks. 4 MiB, jednorazowo; nowy `errno::EBUSY`).
    - Koder control list `delta_abi::gpu::cl` (`render_fill`, `bin_empty`, `tiles`, `bin_sizes`, `frame_ok`) z testami hosta oraz rejestry `delta_abi::gpu::reg` (`CTnCS/CA/EA`, `BFC`/`RFC`, `L2CACTL`/`SLCACTL`, `BPOA`/`BPOS`, `ERRSTAT`).
    - `drv-v3d`: pula 256 KiB, uruchamianie list na wątkach `CT0` (binning) i `CT1` (renderowanie), czekanie na `BFC`/`RFC` z limitem 100 ms, reset wątku przy `CTERR`/timeoucie. Samotest: sprzętowe wypełnienie ramki 208×150 porównane z CPU (piksele + wzorzec ochronny za ramką), pomiar czasu GPU vs CPU dla 256×192, pusty binning + renderowanie z `BRANCH_TO_SUB_LIST` do list kafelków.
    - `GpuInfoPacket` rozszerzony (`fill_status`, `pipeline_status`, `fill_us`, `cpu_fill_us`, `gpu_mem_kib`; statusy `GPU_TEST_*`), log `[el0/drv-v3d] GPU fill …`, linia „GPU fill / bin+render” w Diagnostyce → Przegląd, log kompozytora pokazuje wynik.
    - Renderer pozostaje `RENDERER_CPU` (kompozycja na GPU = etap 2.3). QEMU nie emuluje V3D, więc samotest nie jest tam uruchamiany. Potwierdzone na RPi 3B (2026-12-03): wypełnianie OK (GPU 78 µs, CPU 250 µs), `bin+render: OK`.
  - ✅ **TBA-2.3 — Shadery QPU, tekstury i alfa na GPU (`v0.8.1-rc.7`, `2026-12-02`):**
    - `delta_abi::gpu::qpu`: koder 64-bitowych instrukcji QPU (ALU, `ldi`, sygnały), sprawdzony testami hosta na znanych słowach z shaderów bare-metal dla RPi (`nop`, `thrend`, `sbdone`, `ldi tlb_colour_all`, `fadd r0, r0, r5 ; mov r1, vary ; sbwait`). Dwa shadery fragmentów: `BLIT` (interpolacja `s`/`t`, odczyt TMU0, zapis do `tlb_color_all`) i `BLEND` (premultiplied alpha „over”: `src + dst × (255 − src.a) / 255` przez `v8muld` + nasycające `v8adds`, `dst` z bufora kafelków przez `loadc`); referencja CPU `blend_ref` (tolerancja ±1 na kanał).
    - `delta_abi::gpu::nv`: rekord stanu NV shader (jednowątkowy shader fragmentów, 2 varyings), wierzchołki NV (Xs/Ys 12.4, Zs, 1/Wc, `s`, `t`), quad z 2 trójkątów, parametry tekstury TMU `P0`/`P1` (`RGBA32R` w układzie rastrowym, filtr nearest, clamp).
    - `delta_abi::gpu::cl`: `bin_draw` (`PRIMITIVE_LIST_FORMAT`, `CLIP_WINDOW`, `CONFIGURATION_BITS` z testem głębi `ALWAYS`, `VIEWPORT_OFFSET`, `NV_SHADER_STATE`, `GL_ARRAY_PRIMITIVE`) i `render_compose` (na każdym kafelku `LOAD_TILE_BUFFER_GENERAL` z ramki, ponowne `TILE_COORDINATES`, gałąź do listy kafelka, zapis), `BinMemory` dla pamięci binningu.
    - `drv-v3d`: samotest quada 64×64 z teksturą na ramce 208×150 — nieprzezroczysty blit (wynik dokładny) i mieszanie alfa (±1), porównanie całej ramki z CPU (poza quadem tło bez zmian, wzorzec ochronny za ramką). `GpuInfoPacket` ma `blit_status` i `blend_status` (28 → 32 B); wyniki w logu `drv-v3d`, logu kompozytora i w Diagnostyce → Przegląd („QPU blit | mieszanie alfa”).
    - **Na RPi 3B test nie przeszedł** (2026-12-03: blit i alfa = timeout). Poprawki w etapie 2.3b.
  - 🟡 **TBA-2.3b — Kompozycja pulpitu na GPU (`v0.8.2-rc.8`, `2026-12-03`, na RPi 3B niezweryfikowane):**
    - Prawdopodobne przyczyny timeoutu z 2.3, usunięte po porównaniu z Linux `vc4` i przykładem bare-metal: współrzędne kafelka przed `LOAD_TILE_BUFFER_GENERAL` bez zapisu pomiędzy (ładowanie kafelka usunięte), pamięć GPU przydzielana z flagą cache L2 zamiast `DIRECT`, `PRIMITIVE_LIST_FORMAT` z typem „32-bit XY” (pakiet usunięty).
    - Samotesty shaderów po kolei: stały kolor → tekstura → alfa; pierwszy błąd (test, etap, rejestry) widać w Diagnostyce → Przegląd i w logu.
    - `MSG_GPU_COMPOSE`, ciągłe `Shm`, `GpuShmPhys`, `MSG_FB_GPU_TARGET`; kompozytor przełącza się na `RENDERER_V3D` po udanych samotestach i wraca na CPU po błędzie.
    - Kryterium: `QPU blit: OK | mieszanie alfa: OK` i `Renderer: V3D` w Diagnostyce oraz poprawny obraz na RPi 3B.
  - **TBA-2.3c — Aplikacja i kursor jako osobne warstwy GPU:** kompozytor wysyła dziś jedną warstwę (gotową klatkę złożoną przez CPU); powierzchnia aplikacji, Topbar / menu i kursor jako osobne warstwy usuną kopiowanie klatki aplikacji przez CPU.
  - **TBA-2.4 — Blur i cienie na GPU:** wieloprzebiegowy blur Kawase (TMU), cienie i frosted panele bez obciążania CPU.
  - **TBA-2.5 — VSync i 60 FPS wszędzie:** podwójne buforowanie przez przesunięcie wirtualnego bufora (`SET_VIRTUAL_OFFSET`) zsynchronizowane z odświeżaniem, animacje okna Start / Docka w Launcherze i przejścia do pełnego ekranu aplikacji na `libdelta_ui::anim`.

---

### TBA-3 — Framework **Neutron** *(Planowany)*
Stworzenie spójnego, wysokopoziomowego frameworka aplikacyjnego **`Neutron`** (`NeutronKit`), zbudowanego na już wdrożonej architekturze Mach (`.dylib`, `dyld`, `.dkex`, `Shm`, `DWM`):

- **Biblioteka współdzielona `libneutron.dylib` (`NeutronKit.dylib`) w `/system/lib/`:**
  - Dostarcza gotowe prymitywy interfejsu dla aplikacji `.hsapp`: cykl życia aplikacji (`NeutronApp` — pętla zdarzeń podłączona pod klawiaturę, myszkę i DWM), widoki/warstwy (`NeutronView`), kontrolki (przyciski, listy, pola tekstowe, karty, okna dialogowe z automatycznym **blur** i **animacjami**), zarządzanie menu w Topbarze (`Plik`, `Edycja`, itd.) oraz obsługę schowka/motywów Golden Yellow + Calibri.
  - Zamiast duplikować ręczne rysowanie pikseli w każdej aplikacji `.hsapp`, aplikacje linkują się dynamicznie z `/system/lib/libneutron.dylib` przez `dyld`.
- **Projektowanie aplikacji w stylu WWW / CSS (`Neutron StyleSheets`):**
  - Możliwość deklaratywnego tworzenia i stylowania interfejsu aplikacji `.hsapp` podobnie jak stron internetowych: arkusze stylów inspirowane **CSS** (`display: flex/grid`, `padding`, `margin`, `gap`, `background` z gradientami, `color`, `border-radius`, `box-shadow`, `backdrop-filter: blur(...)`, `:hover`/`:focus`, `transition` / animacje) oraz lekkie szablony struktury widoków w `Assets/`.
  - Pozwala błyskawicznie budować spójne, bogate wizualnie aplikacje bez ręcznego liczenia współrzędnych pikseli w Ruście/C.
- **Integracja z zasobami `.hsapp` i `Standard Edition`:**
  - Spójny kontrakt ABI/IPC z `delta-abi` i `DWM`, pozwalający docelowo uruchamiać aplikacje Neutron także na `hollow-star-os` (Standard Edition).
- **Kryterium akceptacji:**
  - Co najmniej jedna aplikacja systemowa (np. `Launcher.hsapp` lub `Apps.hsapp`) zmigrowana na `libneutron.dylib` z obsługą zdarzeń myszy, klawiatury, animowanych przejść oraz integracją z menu Topbara.

---

### TBA-4 — System Multiuser (`root` i standardowi użytkownicy) + **Ekran logowania** *(Planowany)*
Wprowadzenie pełnego modelu wielu użytkowników od mikrojądra po VFS i warstwę graficzną wraz z dedykowanym ekranem logowania:

- **Tożsamość i uprawnienia w Delta Kernel (`kernel/` & `delta-abi`):**
  - Pola `uid: u32`, `gid: u32`, `euid: u32` przypisane do procesów (`Process` / `ThreadControlBlock`) oraz przekazywane w metadanych wiadomości IPC (`IpcMessage` / `SenderInfo`), aby serwery EL0 (`vfsd`, `dwm`, `init`) mogły niezawodnie weryfikować tożsamość klienta bez ufania deklaracjom procesu.
  - Nowe wywołania systemowe ABI (np. `GetUid`, `SetUid` wyłącznie dla `euid == 0`) zsynchronizowane w `PROJECT_PLUS.md` i z zachowaniem kompatybilności wstecznej dla `hollow-star-os` (Standard).
- **Konta, sesje i przechowywanie danych (`DeltaFS` + `userland`):**
  - Konto **`root` (`UID 0`)** do zadań administracyjnych oraz **konta użytkowników (`UID >= 1000`)** z własnymi katalogami domowymi (`/user/home/<nazwa>/`, własne ustawienia Docka, notatki, config).
  - Lekka baza kont i skrótów haseł (np. `/system/etc/users.db` lub plik konfiguracyjny w DeltaFS) oraz narzędzia zarządzania kontami w `Terminal.hsapp` / `Settings` (`adduser`, `passwd`, `su`, `whoami`, `id`).
- **Ekran logowania (`Login.hsapp` / `dwm` greeter):**
  - Wyświetlany płynnym przejściem po **Boot Logo** (lub po kliknięciu `Logo -> Wyloguj / Zmień użytkownika`), gdy skonfigurowano konta użytkowników.
  - Karty/lista profili użytkowników (`root` + standardowi użytkownicy), maskowane pole hasła, obsługa klawiatury i myszki, informacja o błędnym haśle, przyciski zasilania/restartu oraz spójne wykończenie Golden Yellow + **frosted blur** + **animacje** (Neutron).
- **Kryterium akceptacji:**
  - Proces zwykłego użytkownika nie może zapisać do `/system` ani do katalogu innego użytkownika bez autoryzacji, ekran logowania uwierzytelnia użytkownika i ładuje jego profil/Dock, a `root` może administrować systemem i ładować `.dkex`.

---

### TBA-5 — **Sandboxing** aplikacji i izolacja zasobów *(Planowany)*
Wzmocnienie bezpieczeństwa mikrojądra przez ścisłe piaskownice (**sandboxing**) dla każdej uruchamianej aplikacji `.hsapp`:

- **Deklaratywne uprawnienia w `.hsapp` (`Info.plist` / `Capabilities`):**
  - Każda paczka `.hsapp` deklaruje wymagane uprawnienia (np. `fs.self`, `fs.user_docs`, `fs.system_ro`, `audio`, `network`, `usb`, `spawn`, `admin`).
  - Domyślnie aplikacje nie mają dostępu do plików innych aplikacji, surowych urządzeń (`svc.sd`, `svc.kbd` raw) ani konfiguracji systemowej — otrzymują wyłącznie własny izolowany katalog danych (np. `/user/home/<user>/.apps/<AppId>/`).
- **Wymuszanie w mikrojądrze i serwerach (`kernel`, `vfsd`, `dwm`):**
  - Walidacja capability maski procesu podczas `ServiceLookup`, `PortCall` oraz operacji w `vfsd` (weryfikacja ścieżek po stronie serwera VFS względem `pid`/`uid`/sandbox policy procesu wywołującego).
  - Monity o zgodę użytkownika w UI (np. jednorazowe pytanie DWM z blurem, gdy aplikacja prosi o dostęp do wybranego pliku spoza piaskownicy lub sieci).
- **Kryterium akceptacji:**
  - Zsandboxowana testowa aplikacja `.hsapp` nie może odczytać prywatnych plików innej aplikacji ani zapisać poza własny kontener, a próba nieautoryzowanego `ServiceLookup` / dostępu VFS jest blokowana z kodem odmowy.

---

### TBA-6 — Multitasking w stylu iOS: Pauzowanie aplikacji i Paging na dysk *(Planowany)*
Ponieważ użytkownik korzysta z **jednej aplikacji fullscreen naraz**, zarządzanie wieloma otwartymi w tle aplikacjami ma działać jak w systemie mobilnym (iOS): maksymalna oszczędność CPU i RAM przy zachowaniu stanu aplikacji:

- **Cykl życia aplikacji (`Active` -> `Suspended` -> `PagedOut` -> `Resumed`):**
  - Gdy użytkownik wraca na Pulpit lub uruchamia inną aplikację, dotychczasowa aplikacja wchodzi w stan **`Suspended`**: jądro zawiesza planowanie jej wątków w schedulerze BeOS (`ThreadState::Suspended`), uwalniając 100% czasu CPU dla nowej aplikacji i DWM.
  - Wyjątek dla krytycznych usług systemowych (`drv-*`, `vfsd`, `dwm`) oraz opcjonalnie oznaczonych zadań audio w tle (`drv-audio` RT), które nigdy nie są zamrażane.
- **Paging pamięci na dysk (`VMM Swap` + `DeltaFS` / partycja swap):**
  - Nowy moduł w VMM jądra (`kernel/src/mm/`) śledzący prywatne strony anonimowe `TTBR0` procesów w stanie `Suspended` (oraz strony mało używane przy niskim poziomie wolnego RAM — kluczowe zwłaszcza na **Raspberry Pi Zero 2 W z 512 MiB RAM**).
  - Zapisywanie (page-out) stron zawieszonych aplikacji na kartę SD przez dedykowany kanał IPC do `drv-sd` / `vfsd` (plik wymiany `/user/.swap/pages.bin` lub dedykowana strefa wymiany).
  - Wpisy PTE dla przeniesionych stron oznaczane jako nieobecne z identyfikatorem slotu swap; przy wznowieniu aplikacji (**`Resume`**) aktywny prefetch albo obsługa `Data/Instruction Abort` w `VBAR_EL1` ładuje strony z powrotem do fizycznego RAM (page-in).
- **Wskaźnik i przełączanie w Docku / Launcherze:**
  - Zamrożone / spage'owane aplikacje zachowują swój stan (otwarte notatki, pozycję w terminalu, wynik gry) i wyświetlają w Docku kropkę/wskaźnik zawieszonej sesji; kliknięcie myszką lub wybór klawiaturą natychmiast przywraca proces do `Foreground`.
- **Kryterium akceptacji:**
  - Uruchomienie wielu ciężkich aplikacji po kolei na limicie RAM (test QEMU z wymuszonym niskim limitem RAM symulującym 512 MiB / Zero 2 W) bez OOM: aplikacje w tle mają `0%` CPU, ich prywatne strony zwalniają fizyczne ramki PMM na dysk i po powrocie z Docka wznawiają się w dokładnie tym samym stanie.

---

### TBA-7 — **Łatwe portowanie aplikacji z Linuksa** & **Port BusyBox / Toybox + Bash** (`POSIX / Linux Compat`) *(Planowany)*
Ułatwienie przenoszenia istniejących programów, bibliotek oraz gier open-source z Linuksa (`aarch64-unknown-linux-*` / kod źródłowy C, C++, Rust) do natywnych paczek `.hsapp` oraz dostarczenie standardowych narzędzi uniksowych w powłoce:

- **Rozbudowana warstwa POSIX / `libc` (`userland/libdelta-posix` / `liblibc.dylib`):**
  - Standaryzacja deskryptorów plików (`open`, `read`, `write`, `close`, `lseek`, `stat`, `readdir`, potoki `pipe`/`dup2`), strumieni `stdio`, alokatora `malloc`/`mmap` (opartego o `VmAllocate`/`VmProtect`), zmiennych środowiskowych, argumentów `argc/argv` i podstawowych wątków/muteksów (`pthread`-compat na wątkach Delta) oraz podstawowego ABI gniazd (`socket`/`connect`/`send`/`recv` po dojściu warstwy sieciowej).
- **Port `BusyBox` / `Toybox` oraz `Bash` (standardowe narzędzia POSIX):**
  - Przeportowanie **`BusyBox`** lub **`Toybox`** (zestaw klasycznych narzędzi POSIX: `ls`, `cp`, `mv`, `rm`, `cat`, `grep`, `sed`, `awk`, `find`, `tar`, `ps`, `top`, `chmod`, `chown`, `kill`, `echo`, itp.) oraz powłoki **`Bash`** (`sh`/`bash` z obsługą potoków, przekierowań i skryptów `.sh`) na warstwę `libdelta-posix`.
  - Dostępność bezpośrednio w `Terminal.hsapp` oraz dla receptur i skryptów systemowych.
- **Adaptery multimedialne (SDL-lite / Wayland-FB bridge pod DWM & Neutron):**
  - Cienka biblioteka zgodności (np. warstwa w stylu mini-SDL2 / bufor pikseli + audio RT + zdarzenia klawiatury i myszki przekładane wprost na `Shm` DWM i `svc.audio`), dzięki której proste gry i programy graficzne z Linuksa można przeportować bez pisania całego UI od zera w `libdelta`.
- **Narzędzia i poradnik portowania (`docs/PORTING_LINUX.md` + szablon builda):**
  - Gotowy skrypt/konfiguracja cross-kompilacji (Cargo target / CMake toolchain file + pakowarka tworząca strukturę `<App>.hsapp/{Assets,exec,icon.png}` oraz domyślny profil sandboxa).
- **Kryterium akceptacji:**
  - Działająca powłoka `bash` i podstawowe narzędzia `busybox`/`toybox` w `Terminal.hsapp` (potoki, skrypty, operacje na VFS) oraz przeportowanie wybranego programu/gry CLI i GUI z Linuksa jako `.hsapp` na Hollow Star OS Deck przy pełnej zgodności z `build-test-image.sh`.

---

### TBA-8 — **Receptury kompilowania projektu** (`recipes/` & Reproducible Build Recipes) *(Planowany)*
Ujednolicenie i automatyzacja procesu kompilacji całego systemu operacyjnego, jego komponentów oraz portowanych aplikacji przy pomocy powtarzalnych **receptur budowania**:

- **Receptury systemowe (`recipes/system/` / kontener + skrypty wieloplatformowe):**
  - Gotowe instrukcje/receptury konfiguracji środowiska i kompilacji całego `Hollow Star OS Deck` na **macOS** i **Linux (Arch/CachyOS, Ubuntu/Debian)** — w tym instalacja zależności, toolchaina Rust `aarch64-unknown-none`, budowa jądra, `init`/`vfsd`/`dwm`, `.dylib`, `.dkex` oraz obrazów pod **Raspberry Pi 3B** i **Zero 2 W** (z opcją powtarzalnego środowiska w kontenerze lub skryptem bootstrapu).
- **Deklaratywne receptury paczek `.hsapp`, `.dylib`, `.dkex` i portów (`recipes/apps/*.toml` lub `recipe.hs`):**
  - Lekki system receptur (np. opis źródła/repozytorium, zależności, flagi cross-kompilacji Cargo/CMake/Meson, łatki oraz reguły pakowania do `<App>.hsapp/{Assets,exec,icon.png}` i `Info.plist` sandboxa).
  - Jedna komenda narzędziowa (np. `./tools/build_recipe.py <nazwa>` albo subkomenda w `./delta.sh`), która pobiera/buduje wybraną aplikację lub port z Linuksa (współpracując bezpośrednio z **TBA-7**) i od razu umieszcza paczkę w obrazie systemu.
- **Kryterium akceptacji:**
  - Czyste środowisko Linux/macOS potrafi z pojedynczej receptury zbudować zarówno kompletny obraz testowy `Hollow Star OS Deck`, jak i co najmniej dwie osobne aplikacje/porty `.hsapp` w pełni powtarzalnie.

---

### TBA-9 — **Guardian** (Firewall, Weryfikator podpisów `.dkex` & Lekki Antywirus) *(Planowany)*
Lekki, zintegrowany z mikrojądrem podsystem bezpieczeństwa **Guardian**, chroniący urządzenie SBC bez odczuwalnego narzutu na wydajność:

- **Weryfikator podpisów `.dkex` (i `.dylib`/`.hsapp`):**
  - Kryptograficzne podpisywanie (np. `Ed25519` w `no_std`) rozszerzeń jądra `/system/Library/Extensions/*.dkex/` oraz opcjonalnie bibliotek `.dylib` i paczek `.hsapp`.
  - Przed załadowaniem `.dkex` przez `init` / kernel Guardian sprawdza podpis względem klucza zaufanego systemu; niepodpisane lub zmodyfikowane `.dkex` są blokowane (z opcjonalnym trybem deweloperskim dla `root`).
- **Firewall (`Guardian NetFilter`):**
  - Po wdrożeniu stosu sieciowego (Ethernet/Wi-Fi): reguły filtrowania ruchu przychodzącego i wychodzącego per aplikacja `.hsapp` / port / protokół, powiązane bezpośrednio z uprawnieniami **Sandboxa (TBA-5)** oraz podglądem w Settings.
- **Lekki antywirus i skaner integralności:**
  - Skanowanie nowo instalowanych paczek `.hsapp`, plików wrzucanych na `/user` oraz okresowa weryfikacja sum kontrolnych krytycznych plików `/system` (lekkie reguły sygnaturowe + heurystyka podejrzanych uprawnień, działające w tle na niskim priorytecie bez zakłócania UI i audio RT).
- **Kryterium akceptacji:**
  - Zmodyfikowany plik `.dkex` zostaje odrzucony przed uruchomieniem, firewall blokuje nieautoryzowany ruch sieciowy aplikacji bez uprawnienia `network`, a skaner Guardiana wykrywa testową sygnaturę/naruszenie integralności.

---

### TBA-10 — **SDK (tworzenie + zdalne debugowanie aplikacji) & Chroniony Hasłem Kernel Debugger przez Ethernet (macOS/Linux)** *(Planowany)*
Kompletny warsztat programistyczny w topologii **`Komputer Host z SDK (Linux / macOS) <=== Ethernet ===> Urządzenie z Hollow Star OS (Plus SBC / Standard PC)`**:

- **SDK dla aplikacji hand-made & zdalny workflow po Ethernecie (`sdk/` + `docs/DEVELOPER_GUIDE.md`):**
  - Zestaw `delta-sdk`: przejrzyste crate'y/nagłówki dla `libdelta`, `Neutron` (w tym arkusze stylów CSS), zasobów `Assets/`, narzędzie pakujące/walidujące `<App>.hsapp`, gotowe szablony projektów (apka Neutron, gra, narzędzie POSIX/CLI, sterownik `.dkex`) oraz czytelna dokumentacja dla ludzi.
  - **Tworzenie i debugowanie aplikacji bezpośrednio z SDK przez Ethernet:** po skompilowaniu `.hsapp` na hoście (Linux/macOS), SDK wysyła paczkę przez Ethernet prosto na podpięte urządzenie z Hollow Star OS, uruchamia ją w izolowanym trybie deweloperskim i strumieniuje na hosta logi `stdout`/`stderr`, ślady wywołań IPC/syscalli, błędy stron/wyjątki i użycie pamięci testowanej aplikacji.
- **Graficzny Kernel Debugger na macOS i Linux przez Ethernet z logowaniem administratora (`tools/kdbg-gui` + agent `kdbg` w OS):**
  - **Obowiązkowe zabezpieczenie hasłem administratora:** dostęp do agenta `kdbg` / zdalnego wdrażania SDK wymaga **zalogowania się hasłem ustalonym przez administratora systemu (`root`/admin)** na urządzeniu docelowym (uwierzytelnianie wyzwaniem kryptograficznym / szyfrowana sesja, z możliwością całkowitego wyłączenia zdalnego debuggera w Settings i pod nadzorem `Guardian`). Niezalogowane połączenia po Ethernecie są odrzucane natychmiast.
  - **Natywna aplikacja graficzna na macOS i Linux** po zalogowaniu wyświetla na żywo:
    - aktywne **procesy i wątki** (PID, UID, stan `Active`/`Suspended`/`PagedOut`, priorytet BeOS `1..=120`),
    - załadowane rozszerzenia jądra **`.dkex`** oraz biblioteki współdzielone **`.dylib`**,
    - żywe metryki i wykresy: **zużycie RAM**, **obciążenie CPU** (per rdzeń), **zużycie dysku / I/O (`DeltaFS`, FAT32, swap)**, logi jądra oraz panel uruchamiania/zatrzymywania/debugowania aplikacji z SDK.
- **Kryterium akceptacji:**
  - Bez poprawnego hasła administratora połączenie z hosta zostaje odrzucone; po zalogowaniu w aplikacji graficznej na macOS/Linuksie host przez Ethernet wysyła i uruchamia aplikację `.hsapp` z SDK, odbiera jej logi debugowe oraz wyświetla na żywo procesy, `.dkex`, `.dylib` i metryki RAM/CPU/dysku.

---

### TBA-11 — **Human-Readable & Maintainable Legacy Refactor** *(Planowany)*
Świadoma refaktoryzacja bazy kodu przed/po ustabilizowaniu funkcji, aby projekt mógł być samodzielnie utrzymywany i rozwijany przez ludzi na lata (niezależnie od dostępności AI):

- **Czytelna struktura i modularność:**
  - Rozbicie dużych plików na krótkie, jednozadaniowe moduły o oczywistych nazwach i płaskim zagnieżdżeniu; eliminacja powtórzonej logiki i nieudokumentowanych „magicznych liczb”.
- **Dokumentacja w kodzie i przewodniki utrzymania (`docs/`):**
  - Przejrzyste `///` docstrings dla każdego publicznego API, komentarze wyjaśniające nieoczywiste decyzje sprzętowe (`// Dlaczego:`), aktualne diagramy przepływu IPC, pamięci i grafiki oraz checklista testowania i debugowania dla ludzkiego opiekuna projektu.
- **Kryterium akceptacji:**
  - Brak przerośniętych modułów bez dokumentacji, 100% przejścia `clippy -D warnings` + testów jednostkowych i QEMU `raspi3b`, oraz kompletna mapa kodu umożliwiająca nowemu programiście zrozumienie ścieżki boot -> kernel -> DWM -> Neutron w jednym przeglądzie dokumentacji.

---

### TBA-12 — **Aktualizacje OTA** *(Over-The-Air System & App Updates)* *(Planowany)*
Mechanizm bezpiecznych aktualizacji systemu i aplikacji przez sieć (Ethernet / Wi-Fi) bez wyjmowania karty microSD:

- **Klient OTA i kanały aktualizacji (`apps/updater` / Settings -> System Update):**
  - Sprawdzanie manifestu nowej wersji (`vX.Y.Z`, `testing` vs `main`) ze skonfigurowanego źródła (np. GitHub Releases lub własny serwer OTA) oraz pobieranie paczki delta/pełnej przez sieć.
- **Weryfikacja Guardian + Atomowa aktualizacja z Rollbackiem:**
  - Każda pobrana paczka OTA (`kernel8.img`, `/system` z `.dylib`/`.dkex`/systemowymi `.hsapp`) musi przejść weryfikację podpisu kryptograficznego **Guardian (TBA-9)** przed zapisem.
  - Atomowa podmiana plików (kopia zapasowa poprzedniego jądra `kernel8.bak` / migawka lub slot A/B na `/boot` i `/system`) z automatycznym powrotem (rollback) do poprzedniej wersji, jeśli nowy system nie przejdzie self-checku po restarcie.
- **Kryterium akceptacji:**
  - System pobiera podpisaną testową aktualizację OTA po sieci, weryfikuje podpis w Guardianie, aktualizuje wersję z zachowaniem danych w `/user`, a niepodpisana paczka jest odrzucana bez modyfikacji `/boot` ani `/system`.

---

### TBA-13 — **Kompozycje systemu** (motywy w stylu Windows 7) *(Planowany)*
Pełne kompozycje wizualne nad schematami kolorów z `v0.7.12-rc.3`. Kompozycja to zapisany zestaw: tapeta, schemat akcentu, przezroczystość/rozmycie, kursor i dźwięki. Użytkownik wybiera go jednym kliknięciem, jak w panelu „Personalizacja” Windows 7.

- **Już wdrożone (fundament, `v0.7.12-rc.3`):**
  - Schematy kolorów akcentu (`libdelta_ui::theme::SCHEMES`: Bursztyn, Niebieski, Szmaragd, Karmazyn, Fiolet, Morski), podmieniane w prymitywach `Canvas` bez zmian w aplikacjach (`os.cfg` `accent=`).
  - Kolor kursora: kolor systemu / biały / czarny / turkusowy (`os.cfg` `cursor=`).
- **Format kompozycji (`.hstheme`):**
  - Katalog `/system/Themes/<Nazwa>.hstheme/` (systemowe) i `/user/Themes/` (własne) z plikiem `theme.cfg`, w którym są: nazwa (EN/PL), schemat akcentu lub własne kolory `primary/light/dim`, kolory paneli (`PANEL`, `PANEL_ALT`, `BORDER`, `BG`), siła rozmycia, styl kursora i opcjonalna tapeta (BMP/raw z `DeltaFS`).
  - Wbudowane kompozycje, np. *Hollow Star* (domyślna), *Aero Blue*, *Midnight*, *Forest*, *High Contrast* (dostępność).
- **Personalizacja (nowa karta w Ustawieniach lub osobna `Personalize.hsapp`):**
  - Siatka miniatur kompozycji z podglądem na żywo, a pod nią szybkie skróty: tapeta, kolor (z suwakiem intensywności / przezroczystości jak w Windows 7), kursor, dźwięki.
  - „Zapisz jako kompozycję” zapisuje bieżące ustawienia do `/user/Themes/`.
- **Rozszerzenie palety w runtime:**
  - Mapowanie w `theme::map` rozszerzone z akcentu na kolory paneli i tła; tapeta wczytywana przez `draw_wallpaper` z pliku kompozycji (z cache w `shm`).
  - Zestawy kursorów (kształt + kolory) oraz dźwięki systemowe przez `svc.audio`.
- **Kryterium akceptacji:**
  - Przełączenie kompozycji w Personalizacji zmienia od razu Topbar, Dock, Start, wszystkie `.hsapp` i kursor; kompozycja zapisana przez użytkownika przetrwa restart; `./delta.sh ci` i `test-rc1.sh` przechodzą (zrzuty dwóch różnych kompozycji).
