# Planowane funkcje (`TBA`) — Hollow Star OS+ (Delta Kernel)

Dokument definiuje szczegółową mapę drogową nowych funkcji UI/UX oraz podsystemów jądra/userlandu zaplanowanych do wdrożenia w kolejnych kamieniach milowych **`Hollow Star OS Plus`** (po `v0.6.0-rc.2`), w formacie analogicznym do [MILESTONES.md](MILESTONES.md).

> Zasada nadrzędna pozostaje bez zmian: zero hardcodowanych adresów MMIO w `kernel/`, pełna izolacja EL0/capabilities, brak regresji w `./delta.sh ci` (QEMU `raspi3b` + testy hosta) oraz spójność kanonicznego `delta-abi` z `hollow-star-os` (Standard).

---

## Przegląd planowanych kamieni milowych (`TBA`)

| Etap | Nazwa | Status | Kluczowy cel |
| :--- | :--- | :--- | :--- |
| **TBA-1** | Nowy Pulpit, Topbar, Dock & Mini-Launcher | Planowany | Pulpit zegar+data, Topbar (menu po prawej, statusy po lewej, brak `CYBERDECK`), Dock LD róg (`3×3` + przypięte), okienkowy Launcher na środku, tryb 1 aplikacji fullscreen, blur i animacje |
| **TBA-2** | DWM & Renderowanie GPU (`V3D`) | Planowany | Desktop Window Manager (`dwm`) z akceleracją sprzętową VideoCore IV (`drv-v3d`), sprzętowym blurem, kompozycją i animacjami 60 FPS (z fallbackiem CPU pod QEMU) |
| **TBA-3** | System Multiuser (`root` & Użytkownicy) | Planowany | Konta `root` (`UID 0`) i użytkowników (`UID >= 1000`), ekran logowania, izolacja `/user/<user>` i uprawnień `Process`/`IPC`/`DeltaFS` |
| **TBA-4** | iOS-Style App Lifecycle (Pauza & Paging na dysk) | Planowany | Automatyczne zamrażanie (`Suspend`) aplikacji w tle po przejściu w tło + zrzucanie stron pamięci (`TTBR0` swap/page-out) na kartę SD (`DeltaFS` / swap) oraz szybkie wznawianie (`Page-in`) |

---

## Szczegóły planowanych etapów

### TBA-1 — Nowy Pulpit, Topbar, Dock & Mini-Launcher *(Planowany)*
Przeprojektowanie powłoki graficznej (`apps/compositor`, `apps/launcher`, `userland/libdelta-ui`) z dotychczasowego trybu `CYBERDECK` na nowoczesny, czysty interfejs inspirowany desktopem i iOS-owym skupieniem na jednej aplikacji, z dopracowanym efektem **frosted blur** i płynnymi **animacjami**:

- **Pulpit (Desktop):**
  - Czyste, uporządkowane tło (rozjaśniony motyw slate `#131926` / `#1B2336`, akcenty Golden Yellow `#F4B41A` / `#FFD166`), bez przeładowania widżetami.
  - **Wyłącznie duży zegar** wyśrodkowany prawie na samej górze ekranu oraz **data bezpośrednio pod zegarem**.
- **Topbar (widoczny wyłącznie na Pulpicie i przy otwartym Launcherze):**
  - **Usunięcie napisu `CYBERDECK`** z paska górnego oraz interfejsu.
  - **Strona prawa Topbara — menu systemowe:** w stylu klasycznego paska desktopowego (`Logo Hollow Star`, `Plik`, `Edycja`, itd. w wersji `EN`/`PL` — otwierane rozwijane menu z animacją i blurem).
  - **Strona lewa Topbara — ikony statusu:** czas i data, poziom naładowania baterii, stan sieci **Wi-Fi / Ethernet (`<..>`)** oraz **Bluetooth** (z zachowaniem wykrywania możliwości sprzętowych przez `GetSysCaps`, aby sterowniki bez sprzętu raportowały stan czysto bez blokowania bootowania).
- **Dock (lewy dolny róg Pulpitu):**
  - Zakotwiczony w **lewym dolnym rogu** ekranu z półprzezroczystym tłem i efektem **frosted blur** oraz subtelnymi zaokrągleniami (bez wcięć w narożnikach).
  - Pierwszy przycisk: **ikona Launchera w formie siatki `3×3` oddzielonych od siebie kostek/kwadratów**.
  - Obok ikony Launchera: **`{przypięte aplikacje}`** (ikony przypiętych `.hsapp` z efektem powiększenia/podświetlenia fokusu przy nawigacji).
- **Okno Launchera:**
  - Zamiast pełnoekranowego ekranu, Launcher otwiera się **po środku ekranu w małym, eleganckim okienku** z zaokrąglonymi narożnikami, rozmytym tłem (**blur**) oraz płynną **animacją** pojawienia się/skali.
  - Umożliwia szybkie uruchamianie i przypinanie/odpinanie aplikacji `.hsapp`.
- **Tryb aplikacji — Jedna aplikacja na pełnym ekranie:**
  - Jednocześnie widoczna i aktywna na ekranie może być **tylko 1 aplikacja**.
  - Uruchomiona aplikacja **zakrywa cały ekran** — **ukrywa zarówno Topbar, jak i Dock** (płynne przejście animacją z okna/docka do trybu fullscreen).
  - Dedykowany skrót systemowy (np. `Super`/`Home` lub określona kombinacja w `svc.desktop`) płynnie zwija aplikację z powrotem na Pulpit (przekazując ją do mechanizmu tła z **TBA-4**).
- **Kryterium akceptacji:**
  - `./delta.sh ci` + zrzuty QEMU (`screendump`) potwierdzające: brak napisu `CYBERDECK`, właściwy układ Topbara (menu po prawej, statusy po lewej), duży zegar + data na środku góry Pulpitu, Dock w lewym dolnym rogu (`3×3` kostki + przypięte appki), wyśrodkowane małe okno Launchera z blurem oraz pełnoekranowe uruchomienie aplikacji ukrywające Topbar i Dock.

---

### TBA-2 — DWM (Desktop Window Manager) & Grafika renderowana przez GPU *(Planowany)*
Wprowadzenie pełnoprawnego **DWM** oraz sprzętowego potoku renderowania GPU dla uzyskania maksymalnej płynności animacji i rozmyć:

- **Serwer GPU (`drivers/drv-v3d`):**
  - Sterownik układu **VideoCore IV (`V3D`)** w EL0 (Raspberry Pi 3B / Zero 2 W) z izolowanym mapowaniem rejestrów V3D przez `hal-core` i DTB, kolejką zadań (CL/binning/rendering) oraz współdzielonymi buforami `Shm` / DMA.
  - Warstwa abstrakcji renderera umożliwiająca bezbłędne działanie w **QEMU `raspi3b`** (automatyczny fallback na szybki renderer programowy NEON/CPU, gdy V3D nie jest w pełni emulowane).
- **Architektura DWM (`apps/dwm` / ewolucja `svc.desktop`):**
  - Przeniesienie kompozycji warstw (tapeta, duży zegar Pulpitu, Topbar, Dock, okno Launchera, pełnoekranowa powierzchnia aplikacji, modale `F1` i przejścia) do akcelerowanego potoku **DWM**.
  - Sprzętowe lub hybrydowe **efekty blur (Kawase/box blur)**, alfa-blending, cienie pod mini-oknem Launchera i Dockiem oraz **animacje 60 FPS** (otwieranie Launchera, rozwijanie menu `Plik`/`Edycja`, płynne przejście do trybu fullscreen aplikacji).
  - Integracja z harmonogramem czasu rzeczywistego/Display (`Priority::DISPLAY = 15..25`) zsynchronizowana z `VSync` (`drv-fb`).
- **Kryterium akceptacji:**
  - DWM uruchamia się i przechodzi `./delta.sh ci` w trybie fallback w QEMU `raspi3b`, a na fizycznym Raspberry Pi 3B wykonuje kompozycję i blur za pośrednictwem `drv-v3d` bez rwania klatek przy animacjach.

---

### TBA-3 — System Multiuser (`root` i standardowi użytkownicy) *(Planowany)*
Wprowadzenie pełnego modelu wielu użytkowników od mikrojądra po VFS i warstwę graficzną:

- **Tożsamość i uprawnienia w Delta Kernel (`kernel/` & `delta-abi`):**
  - Pola `uid: u32`, `gid: u32`, `euid: u32` przypisane do procesów (`Process` / `ThreadControlBlock`) oraz przekazywane w metadanych wiadomości IPC (`IpcMessage` / `SenderInfo`), aby serwery EL0 (`vfsd`, `dwm`, `init`) mogły niezawodnie weryfikować tożsamość klienta bez ufania deklaracjom procesu.
  - Nowe wywołania systemowe ABI (np. `GetUid`, `SetUid` wyłącznie dla `euid == 0`) zsynchronizowane w `PROJECT_PLUS.md` i z zachowaniem kompatybilności wstecznej dla `hollow-star-os` (Standard).
- **Konta, sesje i przechowywanie danych (`DeltaFS` + `userland`):**
  - Konto **`root` (`UID 0`)** do zadań administracyjnych oraz **konta użytkowników (`UID >= 1000`)** z własnymi katalogami domowymi (`/user/home/<nazwa>/`, własne ustawienia Docka, notatki, config).
  - Lekka baza kont i skrótów haseł (np. `/system/etc/users.db` lub plik konfiguracyjny w DeltaFS) oraz narzędzia zarządzania kontami w `Terminal.hsapp` / `Settings` (`adduser`, `passwd`, `su`, `whoami`, `id`).
  - **Ekran logowania (Login UI):** po `1st Setup` lub wylogowaniu / przełączeniu użytkownika w menu `Logo -> Wyloguj / Zmień użytkownika`, okno wyboru profilu i wpisania hasła w spójnej stylistyce Golden Yellow + blur.
- **Kryterium akceptacji:**
  - Proces zwykłego użytkownika nie może zapisać do `/system` ani do katalogu innego użytkownika bez autoryzacji, logowanie przełącza profil i przypięte aplikacje, a `root` może administrować systemem i ładować `.dkex`.

---

### TBA-4 — Multitasking w stylu iOS: Pauzowanie aplikacji i Paging na dysk *(Planowany)*
Ponieważ użytkownik korzysta z **jednej aplikacji fullscreen naraz**, zarządzanie wieloma otwartymi w tle aplikacjami ma działać jak w systemie mobilnym (iOS): maksymalna oszczędność CPU i RAM przy zachowaniu stanu aplikacji:

- **Cykl życia aplikacji (`Active` -> `Suspended` -> `PagedOut` -> `Resumed`):**
  - Gdy użytkownik wraca na Pulpit lub uruchamia inną aplikację, dotychczasowa aplikacja wchodzi w stan **`Suspended`**: jądro zawiesza planowanie jej wątków w schedulerze BeOS (`ThreadState::Suspended`), uwalniając 100% czasu CPU dla nowej aplikacji i DWM.
  - Wyjątek dla krytycznych usług systemowych (`drv-*`, `vfsd`, `dwm`) oraz opcjonalnie oznaczonych zadań audio w tle (`drv-audio` RT), które nigdy nie są zamrażane.
- **Paging pamięci na dysk (`VMM Swap` + `DeltaFS` / partycja swap):**
  - Nowy moduł w VMM jądra (`kernel/src/mm/`) śledzący prywatne strony anonimowe `TTBR0` procesów w stanie `Suspended` (oraz strony mało używane przy niskim poziomie wolnego RAM — kluczowe zwłaszcza na **Raspberry Pi Zero 2 W z 512 MiB RAM**).
  - Zapisywanie (page-out) stron zawieszonych aplikacji na kartę SD przez dedykowany kanał IPC do `drv-sd` / `vfsd` (plik wymiany `/user/.swap/pages.bin` lub dedykowana strefa wymiany).
  - Wpisy PTE dla przeniesionych stron oznaczane jako nieobecne z identyfikatorem slotu swap; przy wznowieniu aplikacji (**`Resume`**) aktywny prefetch albo obsługa `Data/Instruction Abort` w `VBAR_EL1` ładuje strony z powrotem do fizycznego RAM (page-in).
- **Wskaźnik i przełączanie w Docku / Launcherze:**
  - Zamrożone / spage'owane aplikacje zachowują swój stan (otwarte notatki, pozycję w terminalu, wynik gry) i wyświetlają w Docku kropkę/wskaźnik zawieszonej sesji; kliknięcie natychmiast przywraca proces do `Foreground`.
- **Kryterium akceptacji:**
  - Uruchomienie wielu ciężkich aplikacji po kolei na limicie RAM (test QEMU z wymuszonym niskim limitem RAM symulującym 512 MiB / Zero 2 W) bez OOM: aplikacje w tle mają `0%` CPU, ich prywatne strony zwalniają fizyczne ramki PMM na dysk i po powrocie z Docka wznawiają się w dokładnie tym samym stanie.
