<p align="center"><img src=".github/assets/en/01-banner.png" alt="Free MIT-licensed archive manager for Windows 10 and 11 x64, in English and Russian. No ads or telemetry. Goes online only to check for updates."></p>

<p align="center">
  <a href="https://github.com/Gidroponik/sunduk/releases/latest"><img src="https://img.shields.io/github/v/release/Gidroponik/sunduk?label=version&color=098265" alt="Latest release"></a>
  <a href="https://github.com/Gidroponik/sunduk/actions/workflows/release.yml"><img src="https://img.shields.io/github/actions/workflow/status/Gidroponik/sunduk/release.yml?branch=main&label=build" alt="build"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-105acb" alt="Windows 10, 11">
  <img src="https://img.shields.io/badge/Rust-GPUI-985319" alt="Rust, GPUI">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-098265" alt="MIT"></a>
</p>

<p align="center"><b>English</b> · <a href="README.ru.md">Русский</a></p>

**Sunduk** (Russian for "chest") opens, creates and changes archives on Windows. It looks familiar if you know WinRAR, is written in Rust and draws its window on the GPU.

## Download

| | |
| --- | --- |
| **[Installer](https://github.com/Gidroponik/sunduk/releases/latest/download/Sunduk-windows-x64-setup.exe)** | Adds the Start menu shortcut and the Explorer submenu, and opens archives on a double click. Needs no administrator rights. |
| **[Portable version](https://github.com/Gidroponik/sunduk/releases/latest/download/Sunduk-windows-x64-portable.zip)** | Unpack it anywhere and start `sunduk-desktop.exe`. Includes the command line. |

[All releases](https://github.com/Gidroponik/sunduk/releases) · [SHA-256 checksums](https://github.com/Gidroponik/sunduk/releases/latest/download/SHA256SUMS.txt)

> [!NOTE]
> The files are not signed, so Windows may show "Windows protected your PC". Choose **More info → Run anyway**, or check the SHA-256 first.

## What it does

- **Opens** ZIP, RAR, 7Z, TAR, TAR.GZ, TAR.ZST, GZ and ZST, and shows text, images and hex without extracting.
- **Changes** archives: add files to an existing one or delete them from it.
- **Drags and drops** files onto folders and archives, in from Explorer and back out.
- **Lives in Explorer**: a submenu with the name of the file you clicked.
- **Uses all processor cores** for ZIP, 7Z, GZ and ZST.
- **Protects** with AES-256 passwords and keeps extracted files inside the folder you chose.
- **Speaks** English and Russian.

<p align="center"><img src=".github/assets/en/02-window.png" alt="Website.zip open in the desktop app. Add or delete files and preview text, images or hex without extracting."></p>

## Speed

<p align="center"><img src=".github/assets/en/09-speed.png" alt="Sunduk 0.4.1 created ZIP archives 5.1× faster than RustyRAR 0.3.9 and 8.4× faster than WinRAR 7.11. All three extracted ZIP archives at about the same speed."></p>

<details>
<summary><b>All numbers and how they were measured</b></summary>

| Seconds, lower is better | Sunduk 0.4.1 | RustyRAR 0.3.9 | WinRAR 7.11 |
| --- | ---: | ---: | ---: |
| Create ZIP, source code | **0.52** | 1.81 | 5.12 |
| Create ZIP, programs | **0.35** | 2.68 | 2.19 |
| Create 7Z, source code | **7.44** | 53.6 | — |
| Create 7Z, programs | **17.2** | 98.2 | — |
| Extract ZIP, source code | 6.33 | 7.31 | **5.81** |
| Extract ZIP, programs | 0.48 | **0.43** | 1.57 |
| Extract 7Z, source code | **6.14** | 11.5 | 12.4 |
| Extract 7Z, programs | **2.04** | 4.20 | 2.23 |
| Extract RAR, source code | 6.73 | 11.3 | **6.54** |
| Extract RAR, programs | **0.67** | 0.78 | 1.02 |
| Test ZIP, source code | **0.18** | 0.29 | 1.20 |
| Test ZIP, programs | **0.31** | 0.45 | 1.12 |
| Test 7Z, source code | **0.47** | 2.55 | 1.65 |
| Test 7Z, programs | **1.93** | 3.88 | 2.40 |
| Test RAR, source code | **0.51** | 2.29 | 0.87 |
| Test RAR, programs | **0.57** | 0.73 | 0.76 |

The fastest time in each row is in bold. The picture shows both folders added together.

- **Files:** 9,316 small files with source code (171 MB) and two large programs (238 MB).
- **Computer:** Ryzen 7 9800X3D, NVMe SSD, Windows 11 with ordinary programs running in the background.
- **Method:** one run at the normal compression level, one program at a time. All three extract and test the same archive. Differences of up to 10–15% may be chance.
- **Archive size:** ZIP takes 124 MB in Sunduk and RustyRAR and 121 MB in WinRAR. 7Z takes 81 MB in Sunduk and 90 MB in RustyRAR.
- **WinRAR** does not create 7Z. For ZIP and 7Z it runs as `WinRAR.exe` in the background, so its time includes the start of its window. RAR is handled by `Rar.exe`.
- **RustyRAR** is built from its source code after version 0.3.9, with the last RAR speed-up of its author.

Extracting thousands of small files depends mostly on the disk and the antivirus, so the programs are close there.

</details>

## In Explorer

<p align="center"><img src=".github/assets/en/03-explorer.png" alt="Right-click Photos.zip to open, extract, test, compress or email it. On Windows 11 choose Show more options. RAR creation requires WinRAR."></p>

Turn the submenu on or off in **Options → Settings**. The portable version has it off until you turn it on.

## Drag and drop

<p align="center"><img src=".github/assets/en/04-drag.png" alt="Drop onto a folder to move or onto an archive to add. Drag files in and out of Explorer."></p>

## Formats

<p align="center"><img src=".github/assets/en/05-formats.png" alt="Browse, extract, test, preview and create ZIP, RAR, 7Z, TAR, TAR.GZ, TAR.ZST, GZ and ZST. Creating RAR requires WinRAR’s Rar.exe. ZIP, 7Z and RAR support AES-256 for creation and extraction."></p>

> [!IMPORTANT]
> RAR is a closed format. Sunduk reads `.rar` by itself, but creates and changes such files only through `Rar.exe` of a WinRAR you have installed.

<p align="center"><img src=".github/assets/en/06-create.png" alt="ZIP, 7Z, GZ and ZST use all cores for packing and unpacking. RAR alone supports volumes, solid archives, recovery records, self-extraction and locking."></p>

<p align="center"><img src=".github/assets/en/07-progress.png" alt="Pause, resume or cancel extraction and view speed and time left. Extraction paths stay inside the destination."></p>

## Command line

`sunduk.exe` is made for scripts and uses the same engine:

```powershell
sunduk.exe list bundle.zip
sunduk.exe create backup.zip .\folder --level maximum --password "secret"
sunduk.exe extract bundle.7z --to-folder
sunduk.exe extract bundle.rar --here
sunduk.exe test bundle.zip
```

<details>
<summary><b>Questions</b></summary>

**Does it go online?** Only to ask GitHub for a new version. **Install** then downloads and installs it. In the portable version the button opens the download page.

**Where are the settings?** In `%LOCALAPPDATA%\Sunduk`. This also goes for the portable version.

**How do archives open on a double click?** The installer turns this on, and there is a switch in **Options → Settings**. At the first double click on an archive Windows asks which program to use: choose Sunduk and press **Always**. It asks once for each file type, and never gives archives to a new program without that.

**Where is the submenu on Windows 11?** Under **Show more options**, or right-click with <kbd>Shift</kbd>.

**I had RustyRAR. What happens to it?** Sunduk takes over its language, recent archives and favorites. An installed RustyRAR stays until you remove it.

</details>

## How it is built

<p align="center"><img src=".github/assets/en/08-architecture.png" alt="The GPU-drawn desktop app, command line and Explorer menu use the Rust archive engine."></p>

| Folder | What is in it |
| --- | --- |
| `crates/sunduk-core` | Archive engine |
| `crates/sunduk-native` | Desktop app, `sunduk-desktop.exe` |
| `crates/sunduk-cli` | Command line, `sunduk.exe` |
| `crates/sunduk-shell` | Explorer submenu, `sunduk_shell.dll` |
| `scripts` | Installer |
| `design` | Source of the icon and of these pictures |

<details>
<summary><b>Building it yourself</b></summary>

You need Windows 10 or 11 and [rustup](https://rustup.rs), which installs the compiler version from `rust-toolchain.toml` by itself. The installer also needs NSIS 3.

```powershell
git clone https://github.com/Gidroponik/sunduk.git
cd sunduk
cargo test --workspace
cargo build --release -p sunduk-cli -p sunduk-native -p sunduk-shell
makensis scripts\installer.nsi
```

Keep `sunduk_shell.dll` next to the program: it makes the submenu. Without it there is a simpler one.

Builds with the GNU toolchain may need `libwinpthread-1.dll`. The installer script detects this and takes the DLL from `target\release` or from a path you give:

```powershell
makensis "/DWINPTHREAD_DLL=C:\msys64\ucrt64\bin\libwinpthread-1.dll" scripts\installer.nsi
```

`node design/src/build.cjs` draws the pictures again.

</details>

## Credits and license

Sunduk is based on [RustyRAR](https://github.com/Sujalx77/Rustyrar) by [Sujalx7](https://github.com/Sujalx77) and is published under the same [MIT license](LICENSE). RAR files are read with the UnRAR code by Alexander Roshal under [its own license](licenses/UnRAR.txt). Sunduk is not connected with WinRAR or RARLAB.
