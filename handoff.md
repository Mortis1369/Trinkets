# handoff.md — Trinkets

Last updated: 2026-12-20 23:48 — Gemini 4 Neon (Antigravity)
Read order: `updates.md` (if present) → `agents.md` → this file. Spec: `Project.md`.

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

## Open review decisions for the owner (from Session 2 adversarial review of Session 1)
All Session 1 files were left unmodified pending owner approval to apply these fixes:
1. **R1 — `xgecu/t48.rs` bounds/safety:** Clamp final `read_code` block to `(total - out.len()).min(bs)`, guard `write_buffer_size == 0`, and ensure `end()` runs if `begin()` trips OVC.
2. **R2 — `xgecu/t48.rs` protocol completeness:** Add SPI clock (`msg[24]`, `msg[28]`), OVC current trip (`msg[0x34..0x36]`), and `PROTECT_OFF`/`PROTECT_ON` (`0x18`/`0x19`) for protected flash chips.
3. **R3 — `xgecu/mod.rs` USB & model parsing:** Stop silently zero-padding short EP1 IN responses (could mask errors as clean status), include `hw` byte in `firmware_str`, add T76 (`model == 8`), and let `T48::open_first()` skip busy/unopenable devices.
4. **R4 — `chip.rs` & CLI:** Change `ChipParams::name` to `Cow<'static, str>` / `String` and wire `trinkets-cli` to `ChipDatabase::global()` so CLI supports all 33k+ chips instead of SST27SF512 only.
5. **R5 — Housekeeping:** Remove unused nested `.gitignore` files in `trinkets-core`/`trinkets-cli` and fix `%*` forwarding in `tools/ghidra.cmd`.

## Next steps (in order)
1. **Owner smoke test of GUI:** Launch `D:\Trinkets\trinkets\target\release\trinkets-gui.exe` with the T48 plugged in — verify auto-detection, Read ID, Read Chip into Buffer A, Load/Compare side-by-side diff, and dark/violet `#791EEF` visual polish.
2. **Apply approved review fixes (R1–R5)** once owner confirms.
3. **Push commits to `origin/main`:** Session 2 changes are committed locally (sandbox has no network); run `git push` when online.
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
