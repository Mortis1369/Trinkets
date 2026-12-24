# handoff.md — Trinkets

Last updated: 2026-12-23 20:54 — Claude (Opus 5.5)
Read order: `updates.md` (if present) → `agents.md` → `revisions.md` → this file. Spec: `Project.md`.

## ⚠ Owner action: this machine has faulty RAM
A userspace memory test found **1,199 bit errors at 83 repeatable locations** (details in `agents.md`, Session 3). Suggested order:
1. Run **MemTest86** (bootable USB) or `mdsched.exe` to confirm, then test **each 32 GB stick alone** to find the bad one. Also try reseating both sticks.
2. Until fixed: don't trust large file copies or chip images written on this machine. Re-verify chip writes on a known-good machine if they matter.
3. After replacing the RAM, run `sfc /scannow` and `DISM /Online /Cleanup-Image /RestoreHealth`, then `cargo clean` in `trinkets/` (the old `target/` is corrupted).

**Build workaround for agents (until the RAM is fixed):** use a fresh target dir and one job, e.g.
`CARGO_TARGET_DIR=<scratch>/tgt cargo test --offline --workspace -j 1` (~2–3 min cold).

## Open decisions for the owner
- None. D5 (Windows drivers) was decided as option (a) and is implemented; see below.

## Where things stand

| Stage | Status |
|---|---|
| Build env | Done (JDK 25, VS 2022 BT + ATL, Rust 1.100.1, Python 3.13, Git). Parallel builds are unreliable due to the RAM fault; use `-j 1`. |
| Stage 1: Ghidra & Xgpro dump | Done. |
| Stage 2: Protocol docs & DB | Done. Embedded 208 KB chip DB (32,659 XGecu aliases, 913 serial). Provenance hashes in `tools/build_chipdb.py`. |
| Stage 2: Core drivers | T48: Rounds 1 & 3 done (`Session::restart`/`program`/`program_verified`, PIC18/NAND addressing, OVC check after erase). **Hardware-verified 2026-12-23 (CLI, SST27SF512): id/read/erase/blank/write/verify, error paths, restored.** CH341A: Rounds 2 & 4 done (concatenated UIO+SPI bulk OUT, 20 µs HW CS-pulse AAI loops with 64-word SR polling, blank-page skip only when erased, SST-only EWSR `0x50`, I2C page-aligned writes, 128-packet batched SPI). **24/24 tests pass, clippy clean. Not hardware-tested (no CH341A on hand).** |
| Driver provisioning | **Done for Windows** (`trinkets-core::driver`): self-signed WinUSB package, one UAC prompt, private key deleted, force-rebind of non-WinUSB devices, full uninstall. CLI `trinkets driver status/install/uninstall/udev`; GUI Drivers dialog buttons. Install and uninstall tested here; force-rebind is untested (needs a CH341A on the WCH driver). Linux: udev rule text (`trinkets driver udev`). macOS: nothing needed. |
| Stage 3: GUI & CI | Rounds 2 & 4 done: `T48Programmer` routes `verify_after` through `Session::program_verified` with `"Protect after"` option, per-command worker cancel tokens, `"Rebase HEX"` for STM32/PIC32 HEX & S-Record images, honest `"XGecu (Unidentified)"` on failed USB open, built-in egui file browser fallback, unsaved-buffer & Buffer B guards, 3-OS CI matrix. |

## Revisions queue (`revisions.md`)
- Round 1 (R1–R5, Claude): **all done**.
- Round 2 (R2-1 … R2-10, Gemini): **all done**.
- Round 3 (R3-1 … R3-4, Claude): **all done**.
- Round 4 (R4-1 … R4-7, Gemini): **all done** (`24/24` tests, `clippy --all-targets -- -D warnings` clean). `R4-8` closed as **Won't fix** (owner confirmed it was a test; `#791EEF` stays).
- Round 5 (R5-1 … R5-3, Claude): **all done**.
- **Round 6 (R6-1 … R6-2, Gemini's Session 6): open.** Small: `protect_after` ignored for CH341A; CH341A hardware test.

## Hardware on the bench
- T48 (WinUSB, `VID_A466&PID_0A53`) with an **SST27SF512**. Writes are approved on that chip only. Connected in Session 7: T48 CLI path verified end-to-end and the chip restored to its original image. GUI not yet driven on hardware.
- Re-test when plugged in:
  ```
  trinkets id sst27sf512
  trinkets read sst27sf512 a.bin
  trinkets write sst27sf512 pattern.bin
  trinkets verify sst27sf512 pattern.bin
  ```
  Restore from `T48 Dump/sst27sf512_original_backup.bin` afterwards.
- Close Xgpro / trinkets-gui before using the CLI (single WinUSB opener).

## Next steps (in order)
1. **Owner:** replace or repair the laptop (RAM fault). Until then, build with `-j 1` in a fresh target dir.
2. **Owner:** 5-minute GUI smoke test on the T48:
   - Read ID → Read → Verify.
   - Drivers dialog → "Install WinUSB driver" then "Remove Trinkets driver". Each shows a UAC prompt; the T48 is left alone either way.
   - If you write to the chip, restore from `T48 Dump/sst27sf512_original_backup.bin`.
3. **Gemini:** Round 6 (R6-1, plus R6-2 once a CH341A is available). Also consider `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in `trinkets-app` so release builds don't open a console window.
4. Release packaging from CI: Windows .exe, macOS .app/.dmg, Linux AppImage with the udev rule.
5. **Owner, Monday (at work): CH341A test** following `docs/ch341a-test-plan.md`, using the CI artifact binaries (`trinkets-Windows`). Paste the outputs into `updates.md`.
6. More drivers when hardware is available: TL866II+/T56/T76, CH341A Microwire/45xx/95xx.

## Version control
- Repo `D:\Trinkets` (`main`, remote `origin` = `https://github.com/Mortis1369/Trinkets.git`).
- Session 7 is committed on `main`.
- Git binary: `C:\Program Files\Git\cmd\git.exe`.

## Environment notes
- MSVC: `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207`.
- JAVA_HOME is not global; use `tools\ghidra.cmd`.
- Python: `%LOCALAPPDATA%\Programs\Python\Python313\python.exe`. Regenerate the chip DB with `python tools\build_chipdb.py`.
