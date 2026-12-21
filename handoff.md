# handoff.md — Trinkets

Last updated: 2026-12-20 — Claude (Opus 5.5)
Read order: `updates.md` (if present) → `agents.md` → this file. Spec: `Project.md`.

## Where things stand

| Stage | Status |
|---|---|
| Build env | Done. JDK 25, VS 2022 Build Tools (C++), Rust stable MSVC, Python 3.13 |
| Stage 1: Ghidra install | Done. `D:\ghidra\ghidra_12.3_DEV` (full build incl. `pdb.exe`) |
| Stage 1: Xgpro dump | Done (first pass). `T48 Dump/` (installer payload, installed-only files, Ghidra export) |
| Stage 2: protocols | T48 implemented from minipro and **hardware-verified** (read/erase/write/verify). Write-up in `docs/protocols/` still to do |
| Stage 3: build | Workspace `D:\Trinkets\trinkets` exists: `trinkets-core` (T48 driver) + `trinkets-cli`. GUI not started |

## Hardware on the bench
T48 connected (WinUSB, `VID_A466&PID_0A53`) with an **SST27SF512** in the ZIF socket.
The owner approved erase/write testing on this chip (its contents don't matter). Close Xgpro before our tool opens the device.

## Next steps (in order)
1. **Stage 2 write-up:** create `docs/protocols/` with:
   - `t48.md`: the command table, packet layouts (BEGIN_TRANS 64-byte block, read/write block, EP2/EP3 interleave, system-info reply), and firmware update flow. Source: minipro `src/t48.c`, `minipro.c`, `usb_nix.c`. Cross-check against `T48 Dump/ghidra/export/Xgpro.exe.decomp.c` (search for the WinUsb_WritePipe callers).
   - `ch341a.md`: from AsProgrammer (`software/` Pascal source; SPI/I2C/MW over CH341). NeoProgrammer is binary only, so mine its chip list and strings only.
   - `chipdb.md`: how `InfoIC2Plus.dll` exposes the DB (GetIcList/GetIcStru), and minipro's `infoic.xml` schema.
2. ~~Hardware smoke test~~: done, see the `agents.md` entry "first T48 hardware success". Build: `cargo build --release` in `D:\Trinkets\trinkets`. Run: `target\release\trinkets.exe info|id|read|blank|erase|write|verify SST27SF512 [file]`.
3. **Chip DB loader:** parse `infoic.xml` (INFOIC2PLUS section, ~240k lines) into `ChipParams`, so any chip name works. Consider a pre-processed compact embedded DB (bincode/zstd) so the binary stays self-contained.
4. **Programmer abstraction:** a `Programmer` trait in trinkets-core (info/begin/read/write/erase/end), auto-detection over all known VID/PIDs, T48 as the first impl.
5. **GUI (`crates/trinkets-app`, eframe 0.38):** dark only, accent `#791EEF`, VS Code-style layout (left action panel: New/Load/Save/Erase/Blank/Verify/Write/Read/Compare; right: hex view), side-by-side diff of two binaries with highlighted differences. Run device ops on a worker thread.
6. Credits: minipro, AsProgrammer (dregmod fork), NeoProgrammer must be listed (per spec).

## Owner decisions (resolved 2026-12-20)
- **D1 ATL:** installed. A full Ghidra rebuild with `pdb.exe` was started (check `agents.md` for its result).
- **D2 Chip writes:** the SST27SF512 may be erased/written freely. Ask before writing any other chip.
- **D3 License:** GPLv3-or-later. minipro code/data may be reused with attribution.
- **D4 GUI:** egui / eframe.

## Open decisions for the owner
- **Git remote:** where to push the repo (e.g. a GitHub URL), and whether it is public or private. Until then the repo is local only.

## Version control
- Local git repo at `D:\Trinkets` (branch `main`). No remote yet, so nothing has been pushed anywhere.
- `.gitignore` keeps the following out of the repo:
  - Vendor material (`XgproV1316_Setup.exe`, `T48 Dump/`, which holds proprietary binaries and decompiled output).
  - The third-party reference projects.
  - `*.bin` chip images.
  - `target/`.
- Git is at `C:\Program Files\Git\cmd`. Shells opened before the install may need it added to PATH.
- TODO: add a `LICENSE` file (GPL-3.0 text) at the repo root.

## Environment notes
- JAVA_HOME is **not** global. Use `tools\ghidra.cmd` (GUI) / `tools\ghidra.cmd headless ...`.
- Python: `%LOCALAPPDATA%\Programs\Python\Python313\python.exe`.
- Rust: `%USERPROFILE%\.cargo\bin` (new shells pick it up from PATH).
- `minipro-master.zip` is extracted at `D:\Trinkets\minipro-master\minipro-master\`.
- Ignore `D:\ghidra-master\ghidra-master\BM_BSP_2026_Q3_V2_A16.xml` (owner: unrelated).
