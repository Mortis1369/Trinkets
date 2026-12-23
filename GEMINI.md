# GEMINI.md — Trinkets Project Brief & Agent Protocol

This is the Antigravity workspace rule and starting-point document for **Trinkets**, derived from [Project.md](Project.md).
Do not confuse this file with `agents.md` (the shared, cross-model work log).

---

## 1. Mandatory Turn-Start Protocol

Before taking any action at the start of a turn or session, read files in this exact order:

1. `updates.md` (if present — owner updates and new directives)
2. `agents.md` (shared, model-agnostic work log)
3. `revisions.md` (if present — cross-model review & revision items to address on our turn)
4. `handoff.md` (if present — state left by the previous session)
5. `Project.md` (canonical specification — re-check for edits)

### Adversarial Review Rule

Inspect the signature of the **last entry** in `agents.md`:

- **If another model worked last:**
  1. Perform an adversarial evaluation of their work before making changes:
     - **What they did right**
     - **What we would have done differently**
     - **What could/should be improved** (including bugs, gaps, or risks)
  2. **Ask the owner before making any improvements or fixing errors.**
- **If Gemini / Antigravity worked last:**
  - Pick up cleanly where we left off.

### Logging, Decisions & Handoff

- **Log all work in `agents.md`:** Keep entries model-agnostic. Every entry **must start with a timestamp** (local date/time) and **end with a signature** (e.g., `— Gemini 4 Neon (Antigravity)`).
- **Decisions for the owner:** Keep questions and decision prompts concise.
- **Session end:** Always assume the owner may not continue immediately — write or update `handoff.md` with current state, active artifacts/paths, open questions, and next steps.

---

## 2. Project Specification Summary (`Project.md`)

- **Project Name:** Trinkets
- **Language:** Rust
- **Core Goal:** A universal hardware programmer that automatically detects whichever programmer is plugged in and matches the appropriate workflow to read and write with it.
- **Primary Motivation:** The XGPRO T48 is locked behind proprietary software. `minipro` has reverse-engineered much of the logic, though it is not yet complete/perfect.
- **Target Platforms:** **Windows, macOS, and Linux** — design for cross-platform support from the very beginning.
- **Distribution / Packaging:** Fully self-contained with everything required built in. Assume **no** pre-installed system dependencies; bundle/include necessary drivers.

---

## 3. Staged Roadmap

### Stage 1 — Ghidra & T48 Reverse Engineering
- **Ghidra source:** `D:\ghidra-master` (check `agents.md` / `handoff.md` for build and install location). Ignore the unrelated `BM_BSP_2026_Q3_V2_A16.xml` file in the Ghidra root.
- **Target:** Inspect `XgproV1316_Setup.exe` and/or any existing Xgpro installation on the host machine to extract protocol, chip database, firmware, or algorithmic details.
- **Output directory:** Dump extracted findings and artifacts into `D:\Trinkets\T48 Dump\`.

### Stage 2 — Protocol Collection
Analyze and extract protocol / device support details from the three reference packages already in the workspace:
- `minipro-master\` (source code)
- `asprogrammer-dregmod-main\` (source code)
- `CH341B-NeoProgramer-main\` (binary/release only — no source available despite GPL; still mine configs, chip lists, assets, and inspectable data)

> **Attribution requirement:** All three projects (**NeoProgrammer**, **minipro**, and **AsProgrammer**) **must** be listed in the application's credits.

### Stage 3 — Build (Rust Application & UI)
- **Theme:** Dark mode only — blacks and greys with violet accent `#791eef`.
- **Layout:** VS Code-style workbench:
  - **Left panel:** Operations/actions (`New`, `Load`, `Erase`, `Blank Check`, `Verify`, `Write`, programmer/chip controls, etc.).
  - **Right panel:** Loaded binary/code view (hex/buffer display).
- **Multi-load & Compare:** Support loading two binaries side by side, comparing them, and visually highlighting differences.
- **Self-contained & Cross-platform:** No assumed system dependencies; bundled drivers; Windows, macOS, and Linux support.

---

## 4. Workspace Layout

| Path | Purpose |
| :--- | :--- |
| `Project.md` | Canonical project spec |
| `agents.md` | Shared cross-model work log (also auto-loaded as a rule) |
| `updates.md` | Owner-supplied updates (read first when present) |
| `handoff.md` | Session-to-session handoff state (create/update when finishing a session) |
| `GEMINI.md` | This file (Antigravity project brief & protocol) |
| `T48 Dump\` | Stage 1 output directory for Ghidra / Xgpro extraction |
| `XgproV1316_Setup.exe` | Xgpro installer for Stage 1 analysis |
| `minipro-master\` | Reference source (credit required) |
| `asprogrammer-dregmod-main\` | Reference source (credit required) |
| `CH341B-NeoProgramer-main\` | Reference binaries/data (credit required) |
| `D:\ghidra-master` | Ghidra source tree (ignore `BM_BSP_2026_Q3_V2_A16.xml`) |

---

## 5. Architecture & Review Checkpoints (For When It's Our Turn)

Keep these technical constraints front-of-mind during adversarial reviews and implementation:
- **Toolchain state:** Check `agents.md` and `handoff.md` for current JDK, MSVC Build Tools, Rustup, and Ghidra paths (note: `JAVA_HOME` may need to be set per shell).
- **Cross-platform USB & Driver Strategy:** Plan USB transport (e.g., `nusb`/`rusb`) and bundled driver provisioning (e.g., WinUSB/libwdi on Windows, udev rules/permissions on Linux, IOKit/libusb behavior on macOS) early so the "self-contained, no system deps" requirement holds on all three OSes.
- **Self-contained Native UI:** Favor a native, statically-linkable Rust GUI toolkit (e.g., `egui`/`eframe` or `iced`) over webview-dependent stacks unless the owner explicitly chooses otherwise, ensuring fast hex/diff rendering for large flash images.
- **Licensing & Clean-Room Hygiene:** Respect open-source licenses of referenced projects and ensure NeoProgrammer, minipro, and AsProgrammer are properly credited.
