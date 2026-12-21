# agents.md — Trinkets work log

Shared, model-agnostic log. Every entry starts with a timestamp and ends with a signature.
Read order for any agent: `updates.md` (if present) → this file → `handoff.md`.
Spec: `Project.md`.

---

## 2026-12-20 — Session 1 start

**State found:**
- No `updates.md` or prior `agents.md`, so this is the first session.
- `D:\Trinkets` contains: `Project.md.txt` (spec), `asprogrammer-dregmod-main/` (+zip), `CH341B-NeoProgramer-main/`, `minipro-master.zip` (not yet extracted), `XgproV1316_Setup.exe`, and an empty `T48 Dump/`.
- `D:\ghidra-master\ghidra-master` is Ghidra **source** (v12.3 DEV), not a release build. Dependencies are already fetched (`dependencies/`), and `.gradle/9.9.1` shows that a Gradle build was attempted before.
- Toolchain on this machine: no JDK, no Rust, no MSVC Build Tools. winget is available.
- Unrelated file `BM_BSP_2026_Q3_V2_A16.xml` is in the Ghidra source root. Left untouched.

**Plan for Stage 1 prerequisites:**
- Install Temurin JDK 25 (Ghidra 12.3 requires Java ≥ 25).
- Install VS 2022 Build Tools (C++ workload). The Ghidra native decompiler and Rust MSVC targets both need it.
- Install rustup (stable MSVC). This is needed for Stage 3 anyway.
- Build Ghidra with `gradlew buildGhidra` and unzip the result into `D:\ghidra` (the install location; can be changed).

— Claude (Opus 5.5)

---

## 2026-12-20 — Owner clarifications

- The spec file is now `Project.md` (the `.txt` was a Windows artifact).
- The owner's previous build environment broke in a Windows upgrade. Rebuilding the Rust toolchain (MSVC Build Tools + rustup) is authorized.
- Ghidra was built from source before, so building it from source is the intended path.
- `BM_BSP_2026_Q3_V2_A16.xml` in the Ghidra root is to be ignored.
- `minipro-master.zip` was extracted to `D:\Trinkets\minipro-master\minipro-master\`.

— Claude (Opus 5.5)

---

## 2026-12-20 — Build environment rebuilt

Installed via winget:
- Temurin JDK 25.0.5.1 at `C:\Program Files\Eclipse Adoptium\jdk-25.0.5.10002-hotspot`. JAVA_HOME is **not** set globally, so set it per shell.
- VS 2022 Build Tools 17.14 (VCTools workload + recommended, which includes the Windows SDK) at `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools`.
- Rustup 1.29.3, with the default toolchain `stable-x86_64-pc-windows-msvc` (rustc 1.100.1). Verified: a hello-world compiled, linked and ran.

Ghidra build started (`gradlew buildGhidra --no-daemon`). Log: session scratchpad `ghidra-build.log`.

— Claude (Opus 5.5)

---

## 2026-12-20 — Ghidra build attempt 1 failed; Python installed

- Failure: `gradle/hasPythonPackage.gradle:60` NPE, because no supported Python was found (Ghidra 12.3 needs Python 3.9–3.15 at build time).
- Installed Python 3.13.17 (winget, per-user, on PATH) at `%LOCALAPPDATA%\Programs\Python\Python313`.
- Restarted the build.

— Claude (Opus 5.5)

---

## 2026-12-20 — Stage 1: Xgpro installer unpacked

**Installer format:** `XgproV1316_Setup.exe` is a WinRAR SFX. The RAR5 payload starts at file offset `0x4E600` (the end of the PE sections). The SFX script installs to `D:\Xgpro` and then runs `UsbDriverIntall.exe`. Extraction used Windows' built-in `tar` (libarchive) on the carved RAR, so no extra tools are needed.

**Dump layout (`T48 Dump/`):**
- `installer/`: the full payload (556 files). Three entries with CJK filenames were skipped by tar.
- `installed-only/`: files from the existing install at `D:\Xgpro` that are missing from or differ from the installer: the three CJK-named files, plus runtime `config.dat`, `OtherCfg.dat`, `language.dat`. `Xgpro.exe` is byte-identical between the installer and the install.
- Deliberately **excluded**: `D:\Xgpro\UserData\ORIGINAL_TUNE.*`, which is the owner's personal data, not vendor material.

**Key facts for later stages:**
- USB: `VID_A466 & PID_0A53`, bound to stock **WinUSB** (`Xgprowinusb.inf`). DeviceInterfaceGUID `{E7E8BA13-2A81-446E-A11E-72398FBDA82F}`, class GUID `{305F914E-D119-4842-BB2D-F53760A221A7}`. There is no proprietary kernel driver, so a Rust userspace USB stack (WinUSB on Windows, libusb/IOKit elsewhere) can drive it directly.
- Main targets for Ghidra: `Xgpro.exe` (3.7 MB) and `InfoIC2Plus.dll` (7.6 MB, likely the device database).
- Firmware images: `UpdateT48.dat`, `updateT56.dat`, `updateII.dat` (TL866II+). Probably encrypted; the format is unknown so far.
- `algorithm/*.alg` (354 files): per-chip-family FPGA bitstreams/algorithms that the host uploads to the T48/T56. minipro handles these as well; cross-reference them in Stage 2.
- `Logic.lst`, `Serial25Index.dat`: chip/logic tables, worth parsing.
- Vendor-shipped source for the sample DLLs (`NandDLL/`, `Serialnumber/`, `ATMEGA8_LED/`) documents the plugin ABI for ECC and serial-number DLLs.

— Claude (Opus 5.5)

---

## 2026-12-20 — Hardware on the bench

- The owner has left a **T48 connected, with an SST27SF512** (64 KB 5 V flash EPROM, DIP-28) in the ZIF socket.
- Verified: it enumerates as `USB\VID_A466&PID_0A53\6&287AFFC&0&2`, class XGecuUSBDevices, service WinUSB, status OK.
- **Rule for all agents:** only non-destructive operations (identify, read, blank check) on this hardware unless the owner explicitly approves erase/write. The chip's contents may matter.
- Do not use Xgpro and our tool at the same time; WinUSB allows one opener.

— Claude (Opus 5.5)

---

## 2026-12-20 — Ghidra build attempt 2 failed (ATL); attempt 3 started

- Failure: `:PDB:win_x86_64PDBMake`. `atlcomcli.h` is missing because the VS Build Tools lack the **ATL** component.
- The fix is to add `Microsoft.VisualStudio.Component.VC.ATL`. A non-elevated modify returned 5007 (elevation required), and the elevated attempt's UAC prompt was cancelled or timed out. **Owner action:** see handoff/decisions.
- Workaround: build with `-x :PDB:win_x86_64PDBMake`. This only drops `pdb.exe`, the DIA-based MS-PDB helper. Ghidra's Java PDB parser still works, and Xgpro ships no PDBs.

— Claude (Opus 5.5)

---

## 2026-12-20 — Ghidra installed

- Attempt 3: BUILD SUCCESSFUL (5 min). Output: `build/dist/ghidra_12.3_DEV_20261220.zip`.
- Installed to `D:\ghidra\ghidra_12.3_DEV`. `support/launch.properties` → `JAVA_HOME_OVERRIDE=C:/Program Files/Eclipse Adoptium/jdk-25.0.5.10002-hotspot`, so `ghidraRun.bat` works without a global JAVA_HOME.
- Missing from this build: `pdb.exe` (see above). Rebuild after adding ATL to get it.
- Added `D:\Trinkets\tools\ghidra_scripts\TrinketsExport.java`, a headless post-script that writes `<bin>.decomp.c`, `.functions.tsv`, `.strings.tsv`, `.imports.txt` and `.exports.txt`.
- Headless analysis of `Xgpro.exe` + `InfoIC2Plus.dll` started. Project: `T48 Dump/ghidra/project`, output: `T48 Dump/ghidra/export`, log: `T48 Dump/ghidra/headless.log`.
- The first headless run failed: `analyzeHeadless.bat` needs `java` on PATH even with JAVA_HOME_OVERRIDE set. Added the `D:\Trinkets\tools\ghidra.cmd` wrapper (GUI, or `headless <args>`), which sets JAVA_HOME/PATH, and reran.

— Claude (Opus 5.5)

---

## 2026-12-20 — Firmware file check

| File | Version word | FW | Blocks ×0x114 +16 = size | CRC | Entropy |
|---|---|---|---|---|---|
| UpdateT48.dat | 0xF0480127 | 01.1.39 | yes (942 blocks) | match | 7.91 |
| updateT56.dat | 0x56000149 | 01.1.73 | **no** (different layout) | match | 7.99 |
| updateII.dat | n/a | n/a | different format (TL866II+) | no | 7.86 |

- CRC is CRC-32 (reflected, poly 0xEDB88320) with init 0xFFFFFFFF and **no final XOR**, matching minipro's `crc_32(..., 0xFFFFFFFF)`.
- Payload blocks are encrypted; the bootloader decrypts them on the device. The host only streams blocks, so **no decryption is needed** to support firmware updates.
- The T48 firmware in this installer (01.1.39) matches minipro's `T48_FIRMWARE_VERSION 0x127`.

— Claude (Opus 5.5)

---

## 2026-12-20 — Stage 1 complete (first pass)

Headless Ghidra results in `T48 Dump/ghidra/export/`:
- `Xgpro.exe`: 15,960 functions, all decompiled (16 MB of C). It uses WinUSB directly (`WinUsb_Initialize/ReadPipe/WritePipe/SetPipePolicy/FlushPipe/AbortPipe`) plus SetupDi enumeration. No other driver layer.
- `InfoIC2Plus.dll`: 1,936 functions (2 decompile failures). This is the **chip database** behind a tiny C++ API: `CInfoIC`, `GetDllInfo`, `GetIcList`, `GetIcMFC`, `GetIcStru`, `GetMfcStru`, `nInfoIC`. minipro's `infoic.xml` is derived from this DLL (see minipro `dumpic/`).
- The Ghidra project at `T48 Dump/ghidra/project/Xgpro.gpr` can be opened in the GUI for manual work.

Stage 2 groundwork already gathered (minipro `src/t48.c`, `minipro.c`, `usb_nix.c`):
- Endpoints: EP1 OUT/IN for commands; EP2 (+ EP3 for payloads over the limit) for bulk data, interleaved in 64-byte blocks.
- `0x00`: system info (80-byte reply; type at [6], T48=7; fw at [4..5]; serial, mfg date, VUSB, USB speed).
- `0x03` BEGIN_TRANS: 64-byte chip parameter block from the DB. `0x04` END_TRANS. `0x05` READID. `0x0D/0x0C` read/write code. `0x10/0x11` data. `0x0E` erase. `0x39` status/OVC. Bit-bang pin control is `0x2D–0x36`. The full table is in t48.c.

**Licensing facts (affects design):**
- minipro: **GPLv3**. NeoProgrammer repo: **GPLv3** (binary only). AsProgrammer: **MIT**.
- If Trinkets reuses minipro code or its `infoic.xml`/`logicic.xml` data, Trinkets must be GPLv3-compatible. → Owner decision D3.

— Claude (Opus 5.5)

---

## 2026-12-20 — Owner decisions recorded

- **D1 ATL:** approved. The elevated VS modify succeeded (exit 0); `atlcomcli.h` is present. A full Ghidra rebuild (with `pdb.exe`) is running and will replace `D:\ghidra\ghidra_12.3_DEV` when done.
- **D2 Chip writes:** **allowed.** The SST27SF512 contents don't matter, so erase/write/verify testing on it is OK. (This applies only to that chip. Still ask before writing anything else the owner inserts.)
- **D3 License:** **GPL** (GPLv3-or-later, matching minipro). Reusing minipro code and `infoic.xml`/`logicic.xml` is fine with attribution.
- **D4 GUI:** **egui / eframe.**

— Claude (Opus 5.5)

---

## 2026-12-20 — Ghidra full build; Rust workspace + first T48 hardware success

**Ghidra:** the full rebuild (with ATL) succeeded. Only `pdb.exe` was new, so it was copied into the existing install (`Ghidra/Features/PDB/os/win_x86_64/pdb.exe`) to keep the configured `launch.properties`. The install is now complete.

**Workspace:** `D:\Trinkets\trinkets\` (Cargo workspace, edition 2024, GPL-3.0-or-later)
- `crates/trinkets-core`
  - `xgecu/mod.rs`: USB link over `nusb` 0.2 (pure Rust: WinUSB / usbfs / IOKit, no libusb). EP1 = commands, EP2 = payload. IN requests are rounded up to the max packet size, which nusb requires. Also parses system info (cmd 0x00).
  - `xgecu/t48.rs`: BEGIN/END_TRANS, READID, READ/WRITE_CODE blocks, ERASE, REQUEST_STATUS (OVC + verify-while-write error), plus whole-chip read/write helpers. A unit test pins the BEGIN_TRANS layout for SST27SF512.
  - `chip.rs`: `ChipParams` (the INFOIC2PLUS fields). One built-in entry for now (SST27SF512@DIP28: proto 0x07, variant 0x3110, pin_map 0xc916, pkg 0x1c000000, flags 0x78).
- `crates/trinkets-cli` (binary `trinkets`): `info | id | read | blank | erase | write | verify`.

**Hardware results (T48 fw 01.1.39, high-speed, VUSB 5.00 V, SST27SF512):**
| Op | Result | Time |
|---|---|---|
| info | OK | — |
| id | 0xBFA4 type 1 (matches DB) | — |
| read ×2 | identical, 65536 B | 0.8 s |
| erase | OK | 0.7 s |
| blank | OK (all 0xFF) | 0.9 s |
| write pattern `(i ^ i>>8 ^ 0xA5)` | OK, device verify-while-write clean | 16.9 s |
| verify + independent readback hash | match | 0.9 s |
| restore original image + readback hash | match | — |

- The original chip image is backed up at `T48 Dump/sst27sf512_original_backup.bin`. It was restored afterwards, so the chip is unchanged.
- **Confirmed:** the T48 needs no algorithm/bitstream upload for this protocol. Its firmware has protocols built in; `.alg` files are T56/T76 only (minipro `get_algorithm` returns failure for T48).

**Known gaps / next:**
- Load the chip DB from `infoic.xml` (INFOIC2PLUS section) instead of the built-in entry.
- Detection: `list()` + `system_info()` already distinguish TL866II+/T56/T48 by the model byte. Add the TL866II+/T56 drivers and CH341A (VID 1A86/PID 5512) later.
- The mfg date string has no separator between the date and time fields (cosmetic).
- Progress output is a carriage-return ticker, which is noisy when piped. The GUI will replace it.

— Claude (Opus 5.5)

---

## 2026-12-20 — Session 1 end: git repo created

- Git was missing after the Windows upgrade. Installed Git for Windows 2.56.1 via winget.
- Created a local repo at `D:\Trinkets` (branch `main`) and made the initial commit. It contains:
  - the spec and logs (`Project.md`, `agents.md`, `handoff.md`, `GEMINI.md`)
  - `tools/`
  - the `trinkets/` Cargo workspace
- `.gitignore` excludes:
  - vendor/proprietary material (`XgproV1316_Setup.exe`, `T48 Dump/`)
  - the third-party reference sources
  - `*.bin` chip images
  - `target/`
- Removed the empty nested `.git` folders that `cargo new` had created inside each crate, plus a stale per-crate `Cargo.lock`.
- Noticed `GEMINI.md`, a project brief written for Antigravity/Gemini. It has no entries in this log, so no other model's work needed review. It is committed as-is.
- No remote is configured. The owner will decide where to push (see handoff).

— Claude (Opus 5.5)

---

## 2026-12-20 — Remote added

- Removed the repo-local git identity that I had set earlier. Commits now use the owner's global identity.
- The initial commit hadn't been pushed, so I re-authored it with that identity. It is now `3aec8cf`.
- Added `origin` = https://github.com/Mortis1369/Trinkets.git and pushed `main`. Upstream tracking is set.

— Claude (Opus 5.5)
