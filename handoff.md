# handoff.md — Trinkets

Last updated: 2026-12-22 23:21 — Gemini 4 Neon (Antigravity)
Read order: `updates.md` (if present) → `agents.md` → `revisions.md` → this file. Spec: `Project.md`.

## Where things stand

| Stage | Status |
|---|---|
| Build env | Done. JDK 25, VS 2022 Build Tools (C++ + ATL), Rust 1.100.1 MSVC, Python 3.13, Git |
| Stage 1: Ghidra & Xgpro dump | Done. `D:\ghidra\ghidra_12.3_DEV` + `T48 Dump/` (installer, installed-only, Ghidra export) |
| Stage 2: Protocol docs & DB | Done. `docs/protocols/{t48,ch341a,chipdb}.md`, root `LICENSE` (GPL-3.0), embedded 208 KB `chipdb.zlib` (32,659 XGecu aliases + 913 serial chips) |
| Stage 2: Core drivers | `Programmer` trait + USB auto-detect (`programmer.rs`), T48 adapter (hardware-verified in Session 1), CH341A/B pure-Rust `nusb` driver (`ch341a.rs`, unit-tested, awaiting hardware test) |
| Stage 3: GUI (`trinkets-gui`) | Built & compiles cleanly (`eframe 0.37` / `egui 0.37`, dark-only `#791EEF`, VS Code layout, virtualized hex editor + side-by-side diff compare, worker thread, credits & drivers modals). Release binary: `trinkets\target\release\trinkets-gui.exe` (6.82 MB) |

## Hardware on the bench
- T48 connected (WinUSB, `VID_A466&PID_0A53`) with an **SST27SF512** in the ZIF socket.
- Owner approved erase/write testing on this SST27SF512 only (ask before writing any other chip). Close Xgpro before opening the device.

## Revisions queue (`revisions.md`)
- **Action for next turn (Claude):** Review and address **Round 1 (`R1`–`R5`)** in `revisions.md` — these are the adversarial review findings on Session 1's code (`xgecu/t48.rs`, `xgecu/mod.rs`, `chip.rs`, `trinkets-cli`, `tools/ghidra.cmd`), which were left untouched for the original author to address directly.
- After addressing Round 1 and reviewing Session 2's Stage 2/3 code (`db.rs`, `ch341a.rs`, `programmer.rs`, `diff.rs`, `crates/trinkets-app/`), append **Round 2** to `revisions.md` for Gemini to address on the following turn.

## Next steps (in order)
1. **Address Round 1 in `revisions.md` (Claude):** Resolve `R1`–`R5` on Session 1 files and review Session 2's additions into Round 2 of `revisions.md`.
2. **Owner smoke test of GUI:** Launch `D:\Trinkets\trinkets\target\release\trinkets-gui.exe` with the T48 plugged in — verify auto-detection, Read ID, Read Chip into Buffer A, Load/Compare side-by-side diff, and dark/violet `#791EEF` visual polish.
3. **Push commits to `origin/main`:** Session 2 commits are local (sandbox has no network); run `git push` when online.
4. **Cross-platform Linux/macOS enablement:** When online, re-enable `eframe` `wayland` + `x11` features (temporarily omitted for offline Windows cache locking) and add CI / release packaging scripts + bundled Windows WinUSB INF/driver provisioning (libwdi or bundled `Xgprowinusb`-equivalent WinUSB INF for CH341A/T48).
5. **Additional drivers:** Complete CH341A Microwire 93Cxx + SPI 45xx/95xx, plus XGecu TL866II+ / T56 (EP2+EP3 interleave + `.alg` upload) and T76.

## Version control
- Repo at `D:\Trinkets` (`main`, remote `origin` = `https://github.com/Mortis1369/Trinkets.git`).
- Note: Session 2 committed locally inside sandbox; `git push` still needed once online.
- Git binary: `C:\Program Files\Git\cmd\git.exe`.

## Environment notes
- MSVC Build Tools: `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207`.
- JAVA_HOME is not global; use `tools\ghidra.cmd`.
- Python: `%LOCALAPPDATA%\Programs\Python\Python313\python.exe`.
- Regenerate embedded chip DB anytime via: `python tools\build_chipdb.py`.
