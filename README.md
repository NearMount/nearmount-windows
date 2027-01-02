# <img src="docs/assets/nearmount-icon.png" alt="NearMount icon" width="32" /> NearMount — Windows

**Cross-device drive access.** Mount a connected device's storage as a drive on a computer on the same local network. Windows is supported today; Linux and macOS support is planned.

- **Source repository:** `NearMount/nearmount-windows`
- **Android app:** [NearMount/nearmount-android](https://github.com/NearMount/nearmount-android)
- **Releases:** [GitHub Releases](https://github.com/NearMount/nearmount-windows/releases)

## Screenshots

<p align="center">
  <img src="docs/screenshots/windows.png" alt="NearMount on Windows" width="640" />
  <img src="docs/screenshots/main.png" alt="NearMount main window" width="640" />
  <img src="docs/screenshots/disks.png" alt="NearMount disks view" width="640" />
  <img src="docs/screenshots/in-explorer.png" alt="NearMount in Explorer" width="640" />
</p>

## Features

- Native Windows client built with Rust, `windows-rs` and Direct2D/DirectWrite
- Dokan 2 driver bridge with offline installer and separate license acceptance
- Built-in local-network device discovery; background mode keeps discovery and notifications running while the window is closed
- Quick and secure pairing; in secure mode the QR code is shown on this computer's screen only
- Interface language: **English** (default) and **Turkish** (Settings → Language)

## Installation

Download `NearMount-Setup-<version>.exe` from Releases and run it. The official Dokan 2 package is embedded in the installer and verified by SHA-256 and Authenticode signature. Verify the installer with `SHA256SUMS.txt`:

```powershell
Get-FileHash .\NearMount-Setup-0.1.2.exe -Algorithm SHA256
```

The app checks this repository's GitHub Releases feed for updates.

## Building from source

Requirements: Rust MSVC (`stable-x86_64-pc-windows-msvc`), LLVM (`LIBCLANG_PATH`), Inno Setup 6.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-windows-release.ps1 -Version 0.1.2
```

Output: `dist/windows/NearMount-Setup-0.1.2.exe`

Target directories and tool paths can be overridden with `*_TARGET_DIR`, `NEARMOUNT_ISCC` and `LIBCLANG_PATH`.

## License

NearMount is distributed under the MIT License — `Copyright (c) 2026 Metin Altıkardeş`. See [LICENSE](LICENSE).

Dokan 2 is distributed under LGPL-3.0 / MIT; its license texts are presented during setup and installed under `licenses/`.

