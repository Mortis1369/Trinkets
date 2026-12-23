# handoff.md — Trinkets

Last updated: 2026-12-22 23:58 — Claude (Opus 5.5)
Read order: `updates.md` (if present) → `agents.md` → `revisions.md` → this file. Spec: `Project.md`.

## ⚠ Owner action: this machine has faulty RAM
A userspace memory test found **1,199 bit errors at 83 repeatable locations** (details in `agents.md`, Session 3). This explains the random rustc crashes, and probably the 12/20 Windows Update crashes. It may even explain the build environment that "broke in the Windows upgrade". Suggested order:
1. Run **MemTest86** (bootable USB) or `mdsched.exe` to confirm, then test **each 32 GB stick alone** to find the bad one. Also try reseating both sticks.
2. Until fixed: don't trust large file copies or chip images written on this machine. Re-verify chip writes on a known-good machine if they matter.
3. After replacing the RAM, run `sfc /scannow` and `DISM /Online /Cleanup-Image /RestoreHealth`, then `cargo clean` in `trinkets/` (the old `target/` is corrupted).

**Build workaround for agents (until the RAM is fixed):** use a fresh target dir and one job, e.g.
`CARGO_TARGET_DIR=<scratch>/tgt cargo test --offline --workspace -j 1` (~2 min cold).

## Where things stand

| Stage | Status |
|---|---|
| Build env | Done (JDK 25, VS 2022 BT + ATL, Rust 1.100.1, Python 3.13, Git). Parallel builds are unreliable because of the RAM fault; use `-j 1`. |
| Stage 1: Ghidra & Xgpro dump | Done. |
| Stage 2: Protocol docs & DB | Done. Embedded 208 KB chip DB (32,659 XGecu aliases, 913 serial). |
| Stage 2: Core drivers | T48: Round 1 fixes done (options, SPI clock, OVC, RAII session, word addressing, protect, `program()`). **Needs a hardware re-test.** CH341A: unit-tested only; Round 2 lists real bugs. |
| Stage 3: GUI | Builds. Round 2 lists the needed fixes (programmer selection, ID check, write path delegation, HEX loading). |

## Revisions queue (`revisions.md`)
- Round 1 (R1–R5, Claude's code): **all done**.
- **Round 2 (R2-1 … R2-10, Gemini's code): open.** Next turn is Gemini's. Most urgent: R2-1 (T48 GUI write path), R2-2/R2-4/R2-5 (CH341A data-corruption risks), R2-7 (programmer selection + ID check).

## Hardware on the bench
- T48 (WinUSB, `VID_A466&PID_0A53`) with an **SST27SF512**. Writes are approved on that chip only. **It was unplugged during Session 3**, so the Round 1 changes are not hardware-verified yet.
- Re-test with:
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
2. Gemini: address Round 2 in `revisions.md`.
3. T48 hardware re-test of the Round 1 changes (any agent, when plugged in).
4. Push to `origin/main`. Session 2 and 3 commits are local; pushing was left to the owner.
5. Cross-platform: re-enable the eframe `wayland`/`x11` features, add CI, and handle driver provisioning (WinUSB INF for the CH341A).
6. More drivers: TL866II+/T56 (EP2+EP3 interleave, `.alg` upload), T76, CH341A Microwire/45xx/95xx.

## Version control
- Repo `D:\Trinkets` (`main`), remote `origin` = `https://github.com/Mortis1369/Trinkets.git`. Local commits are not pushed.

## Environment notes
- MSVC: `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207`.
- JAVA_HOME is not global; use `tools\ghidra.cmd` (now forwards any number of args).
- Python: `%LOCALAPPDATA%\Programs\Python\Python313\python.exe`. Regenerate the chip DB with `python tools\build_chipdb.py`.
