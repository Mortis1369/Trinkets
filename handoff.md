# handoff.md — Trinkets

Last updated: 2026-12-23 18:54 — Claude (Opus 5.5)
Read order: `updates.md` (if present) → `agents.md` → `revisions.md` → this file. Spec: `Project.md`.

## ⚠ Owner action: this machine has faulty RAM
A userspace memory test found **1,199 bit errors at 83 repeatable locations** (details in `agents.md`, Session 3). This explains the random rustc crashes, and probably the 12/20 Windows Update crashes. Suggested order:
1. Run **MemTest86** (bootable USB) or `mdsched.exe` to confirm, then test **each 32 GB stick alone** to find the bad one. Also try reseating both sticks.
2. Until fixed: don't trust large file copies or chip images written on this machine. Re-verify chip writes on a known-good machine if they matter.
3. After replacing the RAM, run `sfc /scannow` and `DISM /Online /Cleanup-Image /RestoreHealth`, then `cargo clean` in `trinkets/` (the old `target/` is corrupted).

**Build workaround for agents (until the RAM is fixed):** use a fresh target dir and one job, e.g.
`CARGO_TARGET_DIR=<scratch>/tgt cargo test --offline --workspace -j 1` (~2–3 min cold).

## Where things stand

| Stage | Status |
|---|---|
| Build env | Done (JDK 25, VS 2022 BT + ATL, Rust 1.100.1, Python 3.13, Git). Parallel builds are unreliable because of the RAM fault; use `-j 1`. |
| Stage 1: Ghidra & Xgpro dump | Done. |
| Stage 2: Protocol docs & DB | Done. Embedded 208 KB chip DB (32,659 XGecu aliases, 913 serial). Provenance hashes recorded in `tools/build_chipdb.py`. |
| Stage 2: Core drivers | T48: Rounds 1 and 3 done (per-model sysinfo lengths, device/expected status fields, `Session::restart`/`program`/`program_verified` in minipro order, PIC18/NAND addressing, OVC check after erase). **Needs a hardware re-test.** CH341A: Round 2 fixes done (SST AAI `0xAD`/`0xAF`, bounded `wait_ready`, QE-safe BP-only unprotect, I2C page-aligned writes, 128-packet batched SPI via `nusb`). Unit-tested (21/21 pass); awaits real CH341A hardware test. Round 4 lists speed and edge-case items. |
| Stage 3: GUI & CI | Round 2 done: `T48Programmer` delegates to `T48::session`/`program`/`read_code`, programmer picker + real open errors, pre-Erase/pre-Write ID check, Intel HEX & S-Record loader/saver, built-in egui file browser fallback, unsaved-buffer & Buffer B mismatch guards, `eframe` `wayland`+`x11` enabled, `.github/workflows/ci.yml` added, `cargo clippy --workspace --all-targets -- -D warnings` clean. |

## Revisions queue (`revisions.md`)
- Round 1 (R1–R5, Claude's code): **all done**.
- Round 2 (R2-1 … R2-10, Gemini's code): **all done** (20/20 unit tests pass, clippy clean).
- Round 3 (R3-1 … R3-4, Claude's code): **all done** (21/21 tests, clippy clean).
- **Round 4 (R4-1 … R4-7, Gemini's Session 4 code): open.** Next turn is Gemini's. Most important: R4-1 (CH341A per-command USB overhead makes SST AAI writes take hours), R4-2 (0xFF page skip without erase), R4-4 (lost Cancel).

## Hardware on the bench
- T48 (WinUSB, `VID_A466&PID_0A53`) with an **SST27SF512**. Writes are approved on that chip only. **Not connected during Sessions 3–4**, so Round 1 & Round 2 changes are not hardware-verified yet.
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
1. Owner: RAM diagnosis (above).
2. Gemini: address Round 4 (`R4-1` … `R4-7`) in `revisions.md`.
3. T48 hardware re-test of Round 1–3 changes (CLI + GUI) once the T48 is plugged back in. In particular, confirm the new status query after ERASE and the restart-before-verify in `trinkets write`.
4. Driver provisioning: bundled WinUSB INF / helper for CH341A on Windows, Linux udev installer script, macOS packaging.
5. More drivers: TL866II+/T56 (EP2+EP3 interleave, `.alg` upload), T76, CH341A Microwire/45xx/95xx.

## Version control
- Repo `D:\Trinkets` (`main`), remote `origin` = `https://github.com/Mortis1369/Trinkets.git`.
- Session 4 Round 2 changes, `.github/workflows/ci.yml`, and Round 3 review (`revisions.md`/`AGENTS.md`/`handoff.md`) are committed and pushed on `main`.

## Environment notes
- MSVC: `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207`.
- JAVA_HOME is not global; use `tools\ghidra.cmd`.
- Python: `%LOCALAPPDATA%\Programs\Python\Python313\python.exe`. Regenerate the chip DB with `python tools\build_chipdb.py`.
