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


---

## 2026-12-20 23:48 — Session 2: Adversarial review of Session 1 + Stage 2 & Stage 3 implementation

### Adversarial review of Claude (Opus 5.5) Session 1 work
*(No existing Session 1 files were modified for these findings; awaiting owner approval before applying fixes.)*

**What they did right:**
- Rebuilt the full toolchain (JDK 25, VS 2022 Build Tools + ATL, Rust 1.100.1, Python 3.13, Git) and built Ghidra 12.3 DEV cleanly including `pdb.exe`.
- Unpacked `XgproV1316_Setup.exe` without external tools, separated `installed-only/`, deliberately excluded personal `ORIGINAL_TUNE.*` files, and exported full headless decompilations of `Xgpro.exe` and `InfoIC2Plus.dll`.
- Chose `nusb` 0.2 (pure-Rust WinUSB/usbfs/IOKit — zero libusb DLL), keeping the binary self-contained.
- Backed up the bench `SST27SF512`, verified read/erase/blank/write/verify on real T48 hardware, and restored the original contents.
- Kept `.gitignore` strict so proprietary dumps and third-party repos stay out of Git.

**What we would have done differently:**
- Used owned `String` (or `Cow<'static, str>`) instead of `&'static str` for `ChipParams::name` so dynamic DB entries don't require workarounds.
- Wrapped active T48 transactions (`begin`/`end`) in an RAII guard so early errors/panics always power down ZIF socket pins.
- Avoided leaving redundant `cargo new` `.gitignore` files inside sub-crates and hardcoded `%1..%9` arg limits in `tools/ghidra.cmd`.

**Bugs / gaps to fix (pending owner approval):**
1. **`xgecu/t48.rs` (`read_code` / `write_code`):** `read_code` always requests `bs` bytes on the final iteration even if `total % bs != 0` (reading past `code_memory_size`); `write_code` panics on `chunks(0)` if `write_buffer_size == 0`.
2. **`xgecu/t48.rs` (`begin_packet` & flash protect):** Omits SPI clock bytes (`msg[24]`, `msg[28]`) and OVC trip current (`msg[0x34..0x36]`) from minipro `t48.c`, and never invokes `PROTECT_OFF`/`PROTECT_ON` (`0x18`/`0x19`) required by write-protected chips.
3. **`xgecu/mod.rs` (`recv_timeout`):** Silently zero-pads short EP1 IN replies, which can mask truncated responses as `error = 0, overcurrent = false` in `status()`.
4. **`xgecu/mod.rs` (`SystemInfo::parse`):** Hardcodes `"00.{}.{:02}"` (ignoring `hw` byte on TL866II+), omits T76 (`model == 8`), and `list()` only scans `A466:0A53`.
5. **`trinkets-cli/src/main.rs` + `t48.rs::begin`:** If `begin()` trips OVC after sending `BEGIN_TRANS`, `end()` is never sent to power down the socket. Also `T48::open_first()` aborts on the first open error instead of trying remaining USB devices.

---

### Stage 2 & Stage 3 work completed (additive, without altering Session 1 code)

- **License:** Added GPL-3.0-or-later `LICENSE` at repo root.
- **Stage 2 protocol docs (`docs/protocols/`):**
  - `t48.md`: T48 USB endpoints, system-info, command table, `BEGIN_TRANS`/read/write layouts, firmware format; cross-checked against `Xgpro.exe.decomp.c` (`FUN_004d1b20` confirming T48 EP1+EP2 vs T76 EP1+EP5 vs T56/TL866II+ EP2/EP3 interleave).
  - `ch341a.md`: CH341A/B bulk stream opcodes (`0xA8` SPI with mandatory host bit-reversal, `0xAA` I2C, `0xAB` UIO CS/GPIO), SPI 25xx + I2C 24xx commands from AsProgrammer, and NeoProgrammer v2.2.0.10 robustness quirks.
  - `chipdb.md`: `InfoIC2Plus.dll` binary ABI from Ghidra (`GetDllInfo` device masks, `GetMfcStru` 76 B, `GetIcStru` 116 B), `infoic.xml` `pin_map` `0x70000000` mask semantics + malformed comment note (line 241548), `chiplist.xml` schema, and compact embedded DB design.
- **Embedded Chip Database (`tools/build_chipdb.py`, `trinkets-core/assets/chipdb.zlib`, `trinkets-core/src/db.rs`):**
  - Compiles `minipro` `infoic.xml` (`INFOIC2PLUS`: 11,510 records → **32,659 aliases, 29,782 T48-compatible**) + `AsProgrammer` `chiplist.xml` (**913 serial SPI/I2C/Microwire chips**) across **194 manufacturers** into a **208 KB** zlib blob embedded via `include_bytes!`.
  - Pure-Rust `flate2` (`rust_backend` / `miniz_oxide`) decompression into `OnceLock<ChipDatabase>` with fast multi-token search and JEDEC ID lookup. Verified `SST27SF512@DIP28` matches hardcoded `SST27SF512_DIP28` field-for-field.
- **Programmer trait, auto-detection & CH341A driver (`trinkets-core/src/programmer.rs`, `ch341a.rs`, `diff.rs`):**
  - `detect_programmers()` scans USB for XGecu (`A466:0A53`, `A466:1A86`, `04D8:E11C`) and CH341A/B (`1A86:5512`), reporting model/firmware/driver readiness and matching the DB filter automatically.
  - `Programmer` trait + `T48Programmer` (wraps `xgecu::t48::T48` with OVC-safe `end()` cleanup, final-block clamping, and cancellation) + `Ch341aProgrammer` (pure-Rust `nusb` CH341A driver supporting SPI 25xx 24/32-bit + SST modes and I2C 24C01–24C1024).
  - `BinaryBuffer` (CRC-32, SHA-256) and `compute_diff` (diff counts + contiguous diff ranges for Prev/Next navigation).
- **Stage 3 GUI (`crates/trinkets-app`, binary `trinkets-gui`, `eframe 0.37` / `egui 0.37` `glow` backend):**
  - Dark-only VS Code-style workbench (blacks/greys + `#791EEF` violet accent).
  - Left panel: Programmer auto-detect/rescan, searchable 33,572-chip DB browser, file actions (`New`, `Load`, `Load B`, `Save`), hardware actions (`Read ID`, `Read Chip`, `Blank Check`, `Verify`, `Erase`, `Write` with safety confirmation modal and Cancel).
  - Right panel: Virtualized Hex/ASCII editor (inline byte edit, jump to offset, drag-and-drop) + **Side-by-Side Compare (A | B)** with lockstep scrolling, `#791EEF` diff highlighting, `Prev/Next Diff` jumping, Swap A↔B, and auto-switch to Compare on Verify mismatch.
  - Cross-platform native file dialogs (Win32 `comdlg32`, macOS `osascript`, Linux `zenity`), background worker thread with live progress bar + output drawer, **Credits** modal (`minipro`, `AsProgrammer`, `NeoProgrammer`), and **Drivers & Platform** modal (WinUSB / copyable Linux udev rules / macOS IOKit).

**Verification:**
- `cargo test --offline --workspace`: **8/8 tests passing, 0 warnings.**
- `cargo build --release --offline --workspace`: succeeded cleanly (`trinkets.exe` 0.31 MB, `trinkets-gui.exe` 6.82 MB).
- Note: live USB access was unavailable inside the sandbox, so interactive GUI + T48 hardware smoke test awaits the owner launching `trinkets\target\release\trinkets-gui.exe` directly. Also `eframe`'s `wayland`/`x11` features were omitted temporarily for offline Windows locking (`glutin_glx_sys` wasn't cached); re-enable when online for Linux builds.

— Gemini 4 Neon (Antigravity)


---

## 2026-12-22 23:21 — Revisions queue created (`revisions.md`)

- Owner established the cross-model revision workflow: each model records revision suggestions for the other model in `revisions.md`, and the author model addresses them on its turn.
- Created `revisions.md` with Round 1 (`R1`–`R5`, targeting Session 1 code) and updated `handoff.md` and `GEMINI.md` to reference it in the turn-start read order.

— Gemini 4 Neon (Antigravity)

---

## 2026-12-22 23:58 — Session 3: Round 1 revisions addressed, Round 2 review written, build crashes traced to faulty RAM

**Round 1 (`revisions.md` R1–R5, my Session 1 code): all done.** Details are under each item in `revisions.md`. In summary:
- `xgecu/t48.rs`:
  - New `Options` (ICSP, SPI clock, OVC trip level, unprotect/protect policy); `begin_packet` now sends SPI clock bytes 24/28 and the OVC code at 0x34.
  - `begin()` powers down on any post-BEGIN failure; RAII `Session` guard sends END_TRANS on drop.
  - Read/write: exact final block, `write_buffer_size == 0` guard, cancellation (`Error::Cancelled`).
  - `protect_off/on`, and `program()` = erase → END+BEGIN → unprotect → write → optional protect (minipro `action_write` order).
- **Found a bug the review missed:** 16-bit chips (flag 0x2000) need word addresses for READ/WRITE_CODE (minipro halves them). Fixed.
- `xgecu/mod.rs`: short EP1 replies are no longer zero-padded (`recv_min`); TL866II+ hw byte goes into the firmware string; `Model::T76`; `open_first` skips unusable devices and reports the real error.
- `chip.rs`: `name: Cow<'static, str>`, flag constants/helpers.
- CLI: chips come from the embedded DB; new `search` command; `--ovc`, `--spi-clock`, `--no-unprotect`, `--protect` flags.
- `ghidra.cmd`: forwards all arguments. Nested `.gitignore`s removed.
- Compile-only touches to Gemini's files: `Model::T76` arm in `programmer.rs`, `name: "".into()` in `db.rs`.
- Verification:
  - `cargo test --workspace`: 12/12 pass (4 new tests: SPI clock/OVC packet, word addressing, TL866II+/T76 sysinfo parse + short reply).
  - clippy clean on core + CLI.
  - CLI smoke-tested without hardware (search, unknown chip, bad option, no programmer).
- **Not hardware-tested:** the T48 was unplugged this session (PnP: Present = False). Re-run read/blank/write/verify on the SST27SF512 next time.

**Round 2 (review of Gemini's Session 2): written to `revisions.md`, R2-1 … R2-10.** Most important:
- **R2-1:** the GUI's T48 write path skips the post-erase transaction restart and PROTECT_OFF. It should delegate to `T48::program`/`read_code`.
- **R2-2:** CH341A SST word mode uses 0x02, which loses every odd byte (needs AAI 0xAD).
- **R2-3:** unbounded busy-wait when no chip is present.
- **R2-4:** the SR is auto-cleared before every write, which can permanently clear Macronix QE.
- **R2-5:** I2C page writes cross page boundaries and corrupt data.
- **R2-7:** `auto_connect` always picks the T48, and there's no ID check before write.
- **R2-8:** `.hex` files are loaded as raw bytes; the Linux dialog depends on zenity.

**Build environment: the machine has faulty RAM.**
- Symptoms:
  - Parallel `cargo` builds crash rustc at random (0xC0000005 access violation, 0xC0000374 heap corruption, 0xC0000409), in a different crate each run.
  - The old `trinkets/target/` was left corrupted (LNK1181 with an empty filename).
  - Builds with `-j 1` succeed.
- Event log:
  - No WHEA entries.
  - Windows Update workers (TiWorker, MoUsoCoreWorker) crashed with heap corruption on 12/20.
  - Defender (MsMpEng) crashed in the same minute as tonight's rustc crash.
- Userspace RAM test (16 threads × 2.5 GB, address-derived patterns, 4 min): **1,199 single-bit errors in 2.5 TB verified, at 83 distinct locations that fail repeatedly. Errors appear from the first pass at a steady rate**, so this is not heat-related. Pattern = defective/marginal DIMM (2× G.Skill F4-3200C22-32GRS, 32 GB each, in a Lenovo Ryzen 7 5800H laptop, BIOS HHCN37WW).
- `git fsck --full` is clean and `chipdb.zlib` decompresses correctly.
- Workaround until fixed: build in a fresh target dir with `-j 1`. **Owner action** is in the handoff.

— Claude (Opus 5.5)


---

## 2026-12-23 17:45 — Session 4: Adversarial review of Session 3 + Round 2 revisions completed

### Adversarial review of Claude (Opus 5.5) Session 3 work
*(Recorded as Round 3 (`R3-1`–`R3-4`) in `revisions.md`; Claude's Session 3 files were left untouched.)*

**What they did right:**
- Cleanly addressed all 5 Round 1 items: `t48::Options` (SPI clock, OVC trip table, protect policy), RAII `Session` drop guard, `T48::program()` with post-erase transaction restart, `ChipParams::name` as `Cow<'static, str>`, full embedded-DB CLI (`search` + flags), and 4 unit tests.
- Proactively caught 16-bit word addressing (`flag::DATA_BUS_WIDTH`) during Round 1.
- Diagnosed the random rustc crashes down to repeatable hardware RAM bit-flips (1,199 errors at 83 locations) and documented the `-j 1` build workaround.

**What we would have done differently:**
- Validated `SystemInfo::parse` reply length per model instead of assuming all models return ≥ 63 bytes.
- Added a `Session::restart()` method so post-erase and post-write transaction resets keep `Session::open` consistent and let callers reset cleanly before verify.

**Bugs / gaps logged for Round 3 (awaiting owner approval / Claude's next turn):**
1. **R3-1 (`xgecu/mod.rs`):** `SystemInfo::parse` enforces `m.len() >= 63` unconditionally, which will reject real TL866II+ replies (41 bytes) now that `recv_timeout` no longer zero-pads to 80 bytes.
2. **R3-2 (`xgecu/t48.rs`):** `write_code` verify-while-writing error swaps `st.c1` (device) and `st.c2` (file/expected) compared to `minipro`, and formats 16-bit values with `0x{:02x}`.
3. **R3-3 (`trinkets-cli/src/main.rs` & `t48.rs::program`):** CLI runs verify immediately after `program()` without resetting the transaction (`END_TRANS` + `BEGIN_TRANS` for VCC verify), and `program()` sends `PROTECT_ON` before verify instead of after.
4. **R3-4 (`xgecu/t48.rs`):** `code_address` misses `minipro`'s word-addressing exceptions for NAND (`0x2D`) and PIC18F/18J (`chip_info == 0x82 | 0x85`); `erase()` omits post-erase OVC status check; failed `begin()` after `end()` inside `Session` sends a redundant `END_TRANS` on drop.

---

### Round 2 (`revisions.md` R2-1 … R2-10, Gemini's code): all done

- **`trinkets-core/src/programmer.rs` & `db.rs` (R2-1, R2-7, R2-9, R2-10):**
  - `T48Programmer` now uses `T48::session()`, delegates `read` to `T48::read_code` and `write` to `T48::program`, passes alias names via `to_chip_params_named()`, and propagates `Error::Cancelled`.
  - Added `connect_for_chip(&chip, preferred)` and fixed `auto_connect`/`Ch341a::open_first` to preserve real USB open errors; added `ProgrammerKind::XgecuUnknown(u8)` (`driver_ready = false`); removed `"needed"` string matching in `detect_programmers`.
  - Aligned `ChipEntry::can_erase` with implemented CH341A erase buses (`Spi25 | I2c`) and added `ChipEntry::has_chip_id()`.
- **`trinkets-core/src/ch341a.rs` (R2-2 … R2-6, R2-10):**
  - Fixed `SpiWriteMode::SstWord` to use AAI Word Program (`0xAD` + `WRDI` cleanup + `0x02` odd-byte fallback) and `SstByte` to use AAI Byte Program (`0xAF` + `WRDI`).
  - Added timeouts to `spi25_wait_ready` (`2 s` program/WRSR, `240 s` chip erase) with clear `SR=0xFF` missing-chip diagnostics.
  - Replaced unconditional `WRSR 0x00` with `spi25_unlock_bp()`: reads SR first, skips WRSR if `SR & 0x3C == 0`, clears only BP0..BP3/TB (`0x3C`) while preserving Macronix QE (bit 6) and SRWD (bit 7), and polls ready instead of sleeping.
  - Fixed I2C page writes (`i2c_write_chunk_len`) so chunks never cross chip page boundaries.
  - Implemented batched concurrent USB SPI transfers (`encode_spi_batch` + queued 32-byte `nusb` IN URBs before batched OUT, up to 128 packets / 3,968 B per round trip, with `cancel_and_drain` cleanup).
  - Updated `spi25_erase` to issue `0x62`/`0x60`/`0xC7` in sequence (matching AsProgrammer, no double-erase on fast parts).
- **`trinkets-core/src/hexfile.rs` & `trinkets-app` (R2-7, R2-8, R2-9):**
  - Added self-contained Intel HEX & Motorola S-Record loader (+ Intel HEX saver) with checksum validation and gap fill; invalid `.hex`/`.srec` files now fail cleanly rather than loading ASCII as binary.
  - `file_dialog.rs` returns `DialogResult::{Selected, Cancelled, Unavailable}`, adds `kdialog` fallback on Linux, and automatically opens a built-in zero-dependency egui `FileBrowserModal` when no OS dialog tool is present.
  - GUI: clickable programmer selection cards, mandatory pre-Erase/pre-Write chip ID verification (with opt-in `"Skip ID check"`), `"Unprotect"` toggle, Erase button gated on `chip.can_erase()`, confirmation modals for unsaved buffer edits and Verify mismatch overwriting a user-loaded Buffer B, and `Cancelled` logged as warning.
- **Platform, CI & provenance (R2-9, R2-10):**
  - Re-enabled `wayland` and `x11` features on `eframe` in `trinkets/Cargo.toml` (fetched & locked in `Cargo.lock`).
  - Added `.github/workflows/ci.yml` (Ubuntu, macOS, Windows matrix: `cargo test`, `cargo clippy -- -D warnings`, `cargo build --release`).
  - Added SHA-256 provenance hashes for `infoic.xml` and `chiplist.xml` to `tools/build_chipdb.py`.

**Verification (built in clean scratch target dir with `-j 1` per RAM workaround):**
- `cargo test --offline --workspace -j 1`: **20/20 tests passing** (8 new tests covering SST AAI packets, SR QE preservation, I2C page boundaries, SPI 32-byte frame batching, Intel HEX roundtrip/gaps/bad checksum, Motorola S-Record, and `.hex` raw-garbage rejection).
- `cargo clippy --offline --workspace --all-targets -j 1 -- -D warnings`: **0 warnings across all 3 crates.**
- Not hardware-tested (neither T48 nor CH341A was detected on USB during this session).

— Gemini 4 Neon (Antigravity)


---

## 2026-12-23 18:54 — Session 5: Round 3 addressed, Round 4 review written

**Round 3 (`revisions.md` R3-1 … R3-4, my code): all done.** Every claim was checked against minipro source first. All four were correct. Summary:
- **R3-1:** `SystemInfo::parse` uses per-model minimum lengths: TL866II+ 41, T48/T56/T76 61, unknown 7.
- **R3-2:** `Status.c1/c2` renamed to `device`/`expected`. The verify-while-write message is masked by the new `ChipParams::word_size()`.
- **R3-3:** The write sequence moved onto `Session`:
  - `restart()`
  - `program()`, with no read-back
  - `program_verified()`: erase → restart → unprotect → write → restart → verify → protect, i.e. minipro order
  - `T48::program` removed.
  - The CLI `write` uses `program_verified`.
- **R3-4:**
  - PIC18F/J (`chip_info` 0x82/0x85) are not word-addressed.
  - NAND keeps byte addresses on reads only (matches minipro's asymmetry).
  - `erase()` checks OVC afterwards (new behaviour, confirm on hardware).
  - `restart()` avoids a double END_TRANS.
- Compile-only edit in Gemini's `programmer.rs` (dropped the `&params` argument from `session.program`).
- Verification (fresh target dir, `-j 1`):
  - `cargo test --workspace`: **21/21 pass** (new: `first_mismatch`, plus extended sysinfo-length and NAND/PIC18 addressing assertions).
  - `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- **Not hardware-tested:** no T48 or CH341A was present on USB this session.

**Round 4 (review of Gemini's Session 4): written to `revisions.md`, R4-1 … R4-7.** The Round 2 fixes are solid. Open items, most important first:
- **R4-1:** CH341A sends 3+ bulk transfers per SPI command and polls SR after every AAI word, so an SST25VF080B write takes about an hour. Fix: put CS + SPI in one bulk OUT and poll less often.
- **R4-2:** Page writes skip 0xFF pages even when the chip wasn't erased.
- **R4-3:** EWSR 0x50 makes the BP clear volatile on Winbond/GD (same as AsProgrammer).
- **R4-4:** The worker clears the cancel flag at command start, so an early Cancel can be lost.
- **R4-5:** Use `program_verified` for T48 once a "protect after write" toggle exists.
- **R4-6:** HEX files with absolute base addresses (no load offset).
- **R4-7:** Label XGecu devices that fail to open as unknown.

— Claude (Opus 5.5)


---

## 2026-12-23 19:36 — Session 6: Adversarial review of Session 5 + Round 4 (`R4-1`–`R4-7`) addressed; `R4-8` held for owner

### Adversarial review of Claude (Opus 5.5) Session 5 work (`8aedd77`, `70bbdf7`)
*(Logged as Round 5 (`R5-1`–`R5-3`) in `revisions.md`; Claude's Session 5 files left untouched.)*

**What they did right:**
- Verified all four Round 3 claims against `minipro` before fixing them and landed clean, well-tested changes (`SystemInfo::parse` per-model minimums, `Status.device`/`expected` with `word_size()` masking, `Session::restart`/`program`/`program_verified` in minipro's exact order, PIC18F/J & NAND addressing exceptions, and clean drop handling on failed `restart()`).

**What we would have done differently / Round 5 items:**
- **R5-1 (Spec conflict on `R4-8`):** Commit `70bbdf7` added `R4-8` asking to change the accent from `#791EEF` (violet) to `#0047AB` (cobalt blue), claiming `#791EEF` was erroneous. However, `Project.md` line 15 explicitly mandates *"accent of violet (hex: #791eef)"* and neither `Project.md` nor `updates.md` was updated. Held `R4-8` for explicit owner confirmation.
- **R5-2 (`xgecu/t48.rs`):** `Session::program_verified` discards the readback bytes on verify mismatch (preventing the GUI from offering side-by-side diff inspection on a T48 post-write mismatch); `pub fn first_mismatch` uses `.zip()` and ignores length differences.
- **R5-3 (`xgecu/mod.rs`):** `SystemInfo::vusb` doc comment still says `(T48/T56 only)` even though T76 populates it.

---

### Round 4 (`revisions.md` `R4-1`–`R4-7`, Gemini's code): all done; `R4-8` held

- **`trinkets-core/src/ch341a.rs` (R4-1, R4-2, R4-3):**
  - Concatenated 32-byte padded UIO frames (`uio_cs_low_frame`, `uio_cs_pulse_delay_frame(20)`) directly ahead of `CMD_SPI_STREAM` (`0xA8`) in a single bulk OUT transfer (`encode_uio_and_spi`, `spi_transfer_with_leading_uio`). Folded `cmd + payload` into single transfers in `spi_cmd_read` (small reads like `RDSR`/`RDID`) and `spi_cmd_write`.
  - Updated SST AAI `SstWord` (`0xAD`) and `SstByte` (`0xAF`) loops to use concatenated `CS-high + 20 µs HW UIO_STM_US delay + CS-low` frames and poll SR every 64 words/bytes + end before `WRDI`, eliminating per-word USB polling overhead.
  - Gated blank `0xFF` page skipping behind `skip_blank_pages` (`true` only when `erase_first == true`).
  - Restricted EWSR (`0x50`) to SST parts (`needs_ewsr`: JEDEC `0xBF` or SST AAI write mode); all other SPI flashes use `WREN (0x06)` for non-volatile WRSR.
- **`trinkets-core/src/hexfile.rs` (R4-6):**
  - Added `LoadAddressMode::{Absolute, RebaseToLowest, SubtractBase(u64)}`, `decode_image_with_mode`, `parse_intel_hex_with_mode`, `parse_srec_with_mode`, and `LoadedImage::base_address`, plus helpful `Rebase HEX` hint on 128 MiB cap errors.
- **`trinkets-core/src/programmer.rs` (R4-5, R4-7):**
  - Added `WriteOptions`, `WritePhase`, `WriteOutcome`, and `Programmer::write_with_options`. `T48Programmer` routes `verify_after = true` through `Session::program_verified` in one session (applying `PROTECT_ON` after verify) and supports `protect_after`.
  - Failed `A466:0A53` opens in `detect_programmers()` now report `ProgrammerKind::XgecuUnknown(0)` (`"XGecu (Unidentified)"`).
- **`trinkets-app/src/worker.rs` & `main.rs` (R4-4, R4-5, R4-6):**
  - Switched `HardwareWorker` to per-command `Arc<AtomicBool>` cancel tokens so an early Cancel clicked before dequeue can never be cleared or lost.
  - Added `"Protect after"` and `"Rebase HEX"` checkboxes in the GUI.

**Verification (clean scratch target dir, `-j 1` per RAM workaround):**
- `cargo test --offline --workspace -j 1`: **24/24 tests passing** (23 in `trinkets-core`, 1 in `trinkets-app`; new tests for combined UIO+SPI frames, CS-pulse hardware delay, `needs_ewsr`, STM32/PIC32 HEX/SREC rebasing, and per-command worker cancel preservation).
- `cargo clippy --offline --workspace --all-targets -j 1 -- -D warnings`: **0 warnings across all 3 crates.**
- Not hardware-tested (sandbox has no USB access).

— Gemini 4 Neon (Antigravity)


---

## 2026-12-23 20:01 — R4-8 closed & Session 6 pushed

- Owner confirmed `R4-8` (`#0047AB` cobalt) was a spec-adherence test; `#791EEF` (violet) remains canonical. Closed `R4-8` (Won't fix) and `R5-1` (Resolved) in `revisions.md`, updated `handoff.md`, and pushed `main` to `origin`.

— Gemini 4 Neon (Antigravity)


---

## 2026-12-23 20:07 — Session 7: Round 5 addressed, T48 hardware-verified, Round 6 review

**Review of Gemini's Session 6:** solid; details in `revisions.md` Round 6.
- The CH341A UIO+SPI single-transfer framing matches flashrom.
- The AAI loop uses CH341A hardware delays instead of USB polling.
- Cancel tokens, `needs_ewsr` and `WriteOptions` are correct.
- R4-8 was correctly held against `Project.md`.
- Two small items: R6-1 (`protect_after` ignored for CH341A) and R6-2 (CH341A hardware test still pending).

**Round 5 (my code): done.**
- **R5-2:** `Session::program_verified` returns `t48::Verify::{Match, Mismatch{offset, expected, actual, readback}}`. `T48Programmer` maps a mismatch to `WriteOutcome::verify_mismatch`, so the GUI A|B compare works for T48 too (small edit in `programmer.rs`).
- **R5-3:** `vusb` doc fixed, plus new `SystemInfo::ext_power`.
- CLI: new `--no-erase` flag (minipro `-e`).

**T48 hardware test: first since Session 1.** Setup: T48 fw 01.1.39 (shows as `00.1.39`), high-speed, VUSB 5.00 V, SST27SF512. Release CLI.

| Test | Result | Time |
|---|---|---|
| id | 0xBFA4 OK | — |
| read ×2 | identical, matches original backup hash `f742aac9…` | 0.9 s |
| erase (new post-erase OVC status query) | OK | 0.7 s |
| blank | OK | 0.9 s |
| write pattern (erase → restart → write → restart → verify) | verify OK | 17.8 s |
| verify pattern | OK | 0.9 s |
| verify wrong file | correctly fails: `file 0x00, chip 0xa5` at 0 | — |
| blank on written chip | correctly fails | — |
| write 40,000 B file (padding to 64 KiB) | readback = file + 0xFF tail | 17.8 s |
| write without erase over non-blank data | device verify-while-write error `file 0xa5, device 0x00` (matches the chip's real 0x00; confirms the R3-2 field order) | — |
| restore original backup + independent read | hash `f742aac9…` matches | — |

- **Chip restored to its original contents.**
- This covers Rounds 1, 3 and 5 on the T48 CLI path and the T48 parts of Gemini's `programmer.rs` via shared code. The **GUI was not driven on hardware** (it needs a person at the mouse).
- Verification: `cargo test --workspace` 24/24, `clippy --all-targets -D warnings` clean (fresh target dir, `-j 1`).

— Claude (Opus 5.5)


---

## 2026-12-23 20:37 — Session 7 (cont.): D5 Windows driver provisioning implemented

**Owner decision D5: option (a).** Trinkets installs its own WinUSB driver, libwdi/Zadig style.

**New `trinkets-core::driver`:**
- Cross-platform:
  - `TARGETS`:
    - XGecu A466:0A53, using **Xgpro's own interface GUID** so Xgpro keeps working
    - XGecu T76 A466:1A86
    - CH341A 1A86:5512
  - `generate_inf`: inbox `winusb.sys` via `Include/Needs = WINUSB.NT`, `DriverVer` set to today's date.
  - `binding()`: from nusb's `DeviceInfo::driver()`.
  - `udev_rules()`: `0660` + `uaccess`.
  - `elevated_entry()`: hook called first thing in both `main`s.
- `driver::windows::run(Install|Uninstall)`: one UAC prompt via `ShellExecuteExW("runas")` on the current exe. The elevated helper:
  1. Generates the INF itself, in a folder it creates under `%ProgramData%\Trinkets\driver` that users can't write to. Nothing user-writable is ever signed.
  2. Uses inbox PowerShell 5.1 to build the catalog (`New-FileCatalog`), create a per-machine RSA-3072 code-signing certificate, trust its public half (LocalMachine Root + TrustedPublisher), sign, require the signature status to be `Valid`, and **delete the private key**.
  3. Stages the package with `pnputil /add-driver`, then `UpdateDriverForPlugAndPlayDevicesW(INSTALLFLAG_FORCE)` for attached devices not already on WinUSB.
  4. Removes its staging folder.
  - Absolute System32 paths for PowerShell and pnputil.
- Uninstall: deletes the Trinkets packages from the driver store (found by `CatalogFile = trinkets_winusb.cat` in `oem*.inf`, locale-independent), removes the certificates from Root, TrustedPublisher, CA and My, and removes the staging folders.

**Front ends:**
- CLI: `trinkets driver status|install|uninstall|udev`.
- GUI (Gemini's files, feature edits only):
  - Drivers dialog has "Install WinUSB driver" / "Remove Trinkets driver", running through a new `WorkerCmd::Driver`; the programmer list rescans afterwards.
  - The udev text comes from `driver::udev_rules()`.
  - `detect_programmers` now says "needs the WinUSB driver (currently X): Drivers → Install" instead of a bare open error.

**Tested on this machine (Windows 11, two UAC prompts approved by the owner):**
- Prototype on a fake HWID, then the real `trinkets driver install`:
  - Catalog signature `Valid`, 0 private keys left.
  - `pnputil` accepted the package.
  - The T48 (already on Xgpro's WinUSB) was left unchanged; the T76 and CH341A entries were staged.
- `trinkets driver uninstall` removed both packages and every certificate copy.
- Bug found by testing and fixed: a comma in the cert subject made Windows quote it, so uninstall's match failed. Windows also copies the cert into the CA store, which uninstall now cleans.
- After uninstall: 0 certs, 0 packages, no staging folder. The T48 is still on Xgpro's driver and works (`id` OK).
- **Not tested:** the force-rebind path on a device bound to another driver. That needs a CH341A on the WCH driver.

**Verification:**
- `cargo test --workspace`: 27/27 (3 new: INF, udev, date).
- clippy `-D warnings` clean.
- Release build OK.
- `cargo check` passes for **x86_64-unknown-linux-gnu and x86_64-apple-darwin** on all crates (targets added via rustup).

— Claude (Opus 5.5)


---

## 2026-12-23 20:54 — Session 7 (cont.): CH341A test readiness

The owner has a CH341A at work and will test it on Monday. To make that test reproducible:
- **CLI `trinkets ch341 …`** (new `trinkets-cli/src/ch341.rs`), using the same `Ch341aProgrammer` path as the GUI:
  - `detect`: JEDEC ID + SR + database matches, with no chip name needed.
  - `id|read|blank|erase|write|verify <chip> [file]`.
  - ID check before erase/write; `write` = erase → write → verify via `write_with_options`; `--no-erase`.
  - `trinkets search --ch341 <q>` lists serial chips.
  - Exact-name lookup with "similar:" suggestions; a clear "no CH341A/B found" error.
- **CI uploads release binaries** (`trinkets-<OS>` artifacts, 30 days), so test binaries come from GitHub's runners and not from this RAM-faulty laptop. This is a small addition to Gemini's `ci.yml`.
- **`docs/ch341a-test-plan.md`:** an 8-step plan: driver status → install → detect → double read + hash → erase/blank/write/verify (+ negative verify) → restore → GUI check → uninstall. It also covers the work-PC caveats (UAC, cert, IT policy, SmartScreen).
- Verified without hardware: search, unknown chip/command, and no-programmer messages. 27/27 tests; clippy clean.

— Claude (Opus 5.5)
