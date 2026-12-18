# SoundLink ASIO — Development Plan

> **Pengganti modern ASIO Link Pro yang dibangun dengan Rust.**  
> Dirancang agar gitaris & kreator dapat menjalankan **DAW / Amp Sim (ultra-low latency)** bersamaan dengan **YouTube / Browser / OBS** pada soundcard USB (seperti **Dolphin Sound MK3**), **100% lolos Windows 11 Memory Integrity (HVCI)** tanpa *unsigned kernel driver*, dengan UI studio modern yang jauh lebih mudah digunakan.

---

## 1. Latar Belakang & Masalah yang Diselesaikan

1. **ASIO4ALL Exclusive Lock:** Saat bermain gitar lewat DAW / Amp Sim menggunakan ASIO4ALL untuk mengejar *latency* rendah (~2–5 ms), soundcard dikunci secara eksklusif sehingga YouTube/Chrome tidak bisa memutar *backing track*.
2. **ASIO Link Pro Diblokir Windows 11:** ASIO Link Pro asli mengandalkan *kernel driver* lama (`ASIOVADPro.sys`, 2017) yang diblokir oleh fitur keamanan **Windows 11 Memory Integrity / Core Isolation** (`CM_PROB_UNSIGNED_DRIVER`).
3. **UI ASIO Link Pro Rumit & Jadul:** Pengguna pemula sering bingung menarik kabel-kabel kecil di matriks pin 16×16 hanya untuk sekadar main gitar sambil putar YouTube.

### Tujuan Utama (Goals)
- **Zero-Delay Guitar Path:** Jalur input gitar → DAW/Amp Sim → Output headphone tetap berjalan di dalam *real-time ASIO callback* (target buffer 64–128 samples, ~1.3–2.7 ms @ 48 kHz).
- **100% User-Mode (Aman di Windows 11):** Tidak memerlukan *kernel driver* `.sys` buatan sendiri. Tetap bekerja mulus saat *Memory Integrity* aktif.
- **Capture Mode Fleksibel untuk PC Audio (Default: `All PC Audio`):**
  - **Default — `All PC Audio (VB-Cable)`:** Integrasi otomatis dengan **VB-Cable** (*WHQL-signed* resmi Microsoft) agar **seluruh suara PC** (YouTube di browser apa pun, Spotify, VLC, dll.) masuk ke headphone tanpa bocor ke speaker laptop dan tanpa perlu pilih aplikasi satu per satu.
  - **Fallback Zero-Install — `All PC Audio (System Loopback)`:** Menangkap seluruh audio sistem Windows lewat WASAPI Loopback standar tanpa install driver tambahan.
  - **Opsional — Per-Application Loopback:** Filter khusus 1 aplikasi (misal hanya `chrome.exe` atau `spotify.exe`) lewat Windows 11 Application Process Loopback API.
- **UI Modern & 1-Click Presets:** Mixer bergaya studio modern (VU meter real-time, fader dB, Mute/Solo) + visual routing sederhana + preset 1 klik (*Guitar + YouTube*, *Recording Only*, *Live Stream OBS*).

### Non-Goals (Di Luar Scope v1.0)
- Tidak membangun *kernel-mode virtual audio driver* (`.sys`) sendiri.
- Tidak menyertakan *ASIO over LAN/Network* pada v1.0 (dapat dipertimbangkan di v2.0).
- Tidak mendukung macOS/Linux (fokus penuh pada ekosistem Windows 10/11 ASIO + WASAPI).

---

## 2. Referensi UI & Pengalaman Pengguna (UI/UX Reference)

### Mockup Visual UI
![SoundLink ASIO UI Reference](./ui-reference.svg)

> **Interactive Prototype:** Buka [ui-reference.html](./ui-reference.html) di browser untuk mencoba fader interaktif, VU meter live, dropdown buffer size, dan tombol *1-Click Routing Presets*.

### Prinsip Desain UI (Clean & Minimalist Studio Utility)
| Aspek | ASIO Link Pro (Lama) | SoundLink ASIO (Versi Kita) |
| :--- | :--- | :--- |
| **Routing** | Puluhan pin & kabel kecil 16×16 yang membingungkan | **Routing Matrix 3×3 bersih** (cukup klik centang Sumber × Tujuan) + **Segmented Presets** (`Guitar + YT`, `Record`, `Stream`) |
| **Kontrol Volume** | Tidak ada fader mixer visual yang jelas | **4 Channel Strip Minimalis** (*Guitar/DAW*, *YouTube/PC*, *Stream Mix*, *Master*) dengan meter tipis & angka dB monospace |
| **Info Hardware** | Tersembunyi di menu pengaturan | **Single-line Header** yang tenang (`Dolphin Sound MK3 / 48 kHz / 128 smp / 2.7 ms`) |
| **Kompatibilitas Win 11** | Error `CM_PROB_UNSIGNED_DRIVER` jika *Memory Integrity* aktif | **100% User-Mode** — langsung jalan tanpa ubah pengaturan keamanan Windows |

### Tema & Palet Warna (Matte Neutral Minimalist — Tanpa Neon / Tanpa Glow)
- **Background & Surface:** Matte neutral dark `#111113` (canvas), `#161619` (panel), border hairline `1px #232327` (tanpa gradient berlebihan, tanpa efek glow).
- **Single Accent Color:** Warm studio orange `#F97316` khusus untuk elemen aktif (toggle routing & fader track), sisanya monokrom `#F4F4F5` / `#A1A1AA` / `#71717A`.
- **Semantic Colors (Minimal):** Hijau `#22C55E` hanya untuk status perangkat aktif & meter Master; merah `#EF4444` hanya untuk Mute/Clip.
- **Tipografi:** `Inter` / `Segoe UI` untuk label, `JetBrains Mono` (`tabular-nums`) untuk angka `dB`, `kHz`, `ms`, dan `XRuns`.

---

## 3. Arsitektur Sistem (Rust Workspace)

```mermaid
flowchart LR
    YT["YouTube / Browser / PC"] --> CAP["Capture Engine\n(Win11 Process Loopback\natau VB-Cable)"]
    CAP -->|"Lock-Free RingBuffer\n(Shared Memory IPC)"| MIX["Real-Time Mixer\n(Inside ASIO Callback)"]
    DAW["DAW / Amp Sim\n(Neural DSP, Guitar Rig, FL Studio)"] <-->|"COM IASIO Interface"| DLL["soundlink-asio-driver\n(User-Mode .dll)"]
    DLL <--> MIX
    MIX -->|"Exclusive Low-Latency\n(ASIO4ALL Proxy / WASAPI Excl)"| HW["Dolphin Sound MK3\n(Headphones & Guitar In)"]
    MIX -.->|"Optional Stream Bus"| OBS["OBS / Discord"]
    APP["soundlink-app\n(egui Studio UI)"] <-->|"Shared Memory Control\n(Gain, Mute, VU, Routing)"| MIX
```

### Struktur Cargo Workspace
```text
soundlink-asio/
├── Cargo.toml                      # Workspace root
├── README.md
├── docs/
│   ├── DEVELOPMENT_PLAN.md         # Dokumen ini
│   ├── ui-reference.svg            # Mockup UI statis (renders di GitHub)
│   └── ui-reference.html           # Prototipe UI interaktif (buka di browser)
├── crates/
│   ├── soundlink-core/             # Shared types, Lock-Free RingBuffer, Shared Memory IPC, DSP (Gain/Pan/Soft-Limiter)
│   ├── soundlink-asio-driver/      # cdylib -> soundlink_asio.dll (Windows COM IASIO Proxy Driver + Registry installer)
│   ├── soundlink-capture/          # Windows 11 Process Loopback + WASAPI / VB-Cable audio capture engine
│   └── soundlink-app/              # Native GUI app (eframe / egui) + System Tray + Preset manager
└── scripts/
    ├── register-driver.ps1         # Daftarkan COM DLL ke HKLM\SOFTWARE\ASIO\SoundLink ASIO
    └── unregister-driver.ps1       # Hapus registrasi COM DLL dengan bersih
```

### Tech Stack Rust
- **Language:** Rust (Edition 2021/2024, `rustc 1.99+`)
- **Windows API:** `windows` crate (resmi Microsoft — COM, WASAPI, `ActivateAudioInterfaceAsync` untuk Process Loopback, MMCSS `AvSetMmThreadCharacteristicsW` untuk *Pro Audio* thread priority)
- **Lock-Free Audio IPC:** Custom *Single-Producer Single-Consumer (SPSC) Ring Buffer* di atas Windows Named Shared Memory (`CreateFileMappingW` + `MapViewOfFile`) dengan `std::sync::atomic` (nol *heap allocation* & nol *mutex lock* di dalam audio callback!)
- **Resampling (jika YouTube 44.1 kHz & ASIO 48 kHz):** `rubato` atau linear/cubic *low-latency resampler* di thread capture (bukan di thread ASIO)
- **UI Framework:** `eframe` + `egui` (native GPU-accelerated, ringan < 30 MB RAM, 60 FPS VU meter tanpa overhead Electron)
- **Config & Presets:** `serde` + `toml` (`%APPDATA%\SoundLinkASIO\config.toml`)

---

## 4. Roadmap & Tahapan Pengembangan (Phased Plan)

### Phase 1 — Foundation & Shared Memory Core (`soundlink-core`) ✅
- [x] Inisialisasi Cargo Workspace & struktur crate.
- [x] Implementasi struktur *Shared Memory IPC* (`ControlBlock`: gain fader, mute/solo, VU peak meter atomic, routing bitmask, status latency & XRun counter).
- [x] Implementasi *Lock-Free SPSC Ring Buffer* stereo `f32` di *Shared Memory* untuk transfer audio YouTube → ASIO Engine.
- [x] Unit test *ring buffer* (overflow, underrun, concurrency stress test) + *soft limiter* (`tanh` / soft-clipping ceiling `-0.1 dB` agar campuran gitar + YouTube tidak pecah).

### Phase 2 — Audio Backend & User-Mode ASIO Driver (`soundlink-asio-driver`)
- [ ] Implementasi COM Server (`DllGetClassObject`, `DllCanUnloadNow`, `DllRegisterServer`) dan interface `IASIO` (64-bit).
- [ ] Implementasi **Backend Bridge** (pilih salah satu / dukung keduanya):
  - **Backend 1 (ASIO Proxy):** Membungkus driver ASIO yang sudah ada (`ASIO4ALL v2` atau driver hardware ASIO) persis seperti ASIO Link Pro.
  - **Backend 2 (Direct WASAPI Exclusive):** Komunikasi langsung ke Dolphin Sound MK3 via WASAPI Exclusive Event-Driven + MMCSS *Pro Audio* priority.
- [ ] Campurkan buffer *Ring Buffer* (YouTube) langsung ke output buffer di dalam callback `bufferSwitch` tanpa *lock* dan tanpa *allocation*.
- [ ] Script PowerShell `register-driver.ps1` & `unregister-driver.ps1`.
- [ ] **Verifikasi Phase 2:** Driver `SoundLink ASIO` muncul di DAW (Reaper / FL Studio / Neural DSP / Guitar Rig) dan suara gitar keluar tanpa *delay*.

### Phase 3 — YouTube / PC Audio Capture Engine (`soundlink-capture`)
- [ ] Implementasi **Mode VB-Cable / WASAPI Capture** (ambil audio dari `CABLE Output` atau device loopback standar).
- [ ] Implementasi **Mode Windows 11 Process Loopback** (enumerasi proses audio aktif seperti `chrome.exe`, `msedge.exe`, `spotify.exe`, tangkap audio per-PID).
- [ ] Auto sample-rate matching (resample otomatis jika stream browser berbeda dari sample rate ASIO).
- [ ] **Verifikasi Phase 3:** Main gitar di DAW sambil putar video backing track di YouTube bersamaan di headphone Dolphin Sound MK3 dengan 0 XRuns.

### Phase 4 — Modern Studio UI (`soundlink-app`)
- [ ] Implementasi tampilan persis mengacu pada [ui-reference.svg](./ui-reference.svg) menggunakan `eframe` / `egui`.
- [ ] Header bar live status (*Device Name*, *Sample Rate*, *Buffer Size*, *Latency ms*, *XRun indicator*).
- [ ] 4 Channel Strip interaktif (VU Meter stereo 60 FPS dengan *peak hold*, fader dB logaritmik, tombol Mute/Solo, Soft Limiter toggle).
- [ ] Visual Quick-Routing panel (node bezier interaktif + **1-Click Presets**: *Guitar + YouTube*, *Recording Only*, *Live Stream OBS*).
- [ ] System Tray minimize + auto-save konfigurasi & preset.

### Phase 5 — Multi-Client, Polish & Packaging
- [ ] Dukungan *Multi-Client ASIO* (buka 2 DAW/Amp Sim sekaligus).
- [ ] Installer Windows siap pakai (Inno Setup / WiX) yang otomatis menyalin `soundlink_asio.dll`, mendaftarkan registry ASIO, dan membuat shortcut `SoundLink ASIO`.
- [ ] Dokumentasi pengguna akhir & panduan setup khusus **Dolphin Sound MK3**.

---

## 5. Kriteria Sukses & Pengujian
1. **Latency:** Gitar lewat `SoundLink ASIO` pada buffer `128 samples @ 48 kHz` memiliki *round-trip latency* setara ASIO4ALL murni (~2.7 ms nominal buffer) tanpa *crackle/pop*.
2. **Simultaneous Playback:** YouTube di Chrome berjalan mulus bersamaan dengan DAW/Amp Sim selama minimal 30 menit tanpa *audio drift* atau *underrun*.
3. **Windows 11 Security:** Berjalan normal dengan **Core Isolation / Memory Integrity = ON**.
4. **Usability:** Pengguna baru bisa langsung main gitar + YouTube hanya dalam **1 klik preset** tanpa perlu memahami routing matriks yang rumit.
