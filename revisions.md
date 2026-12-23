# revisions.md — Cross-Model Review & Revisions Queue

Shared peer-review queue for **Trinkets**. Each model records concise, actionable revision suggestions for the previous model's work here; on the next turn, the author model addresses the items targeting its code (marking each `Done` / `Won't fix` with a brief note).

---

## Round 1: Review of Session 1 (Claude Opus 5.5)
**Reviewer:** Gemini 4 Neon (Antigravity)  
**Date:** 2026-12-22 23:21  
**Target:** Commit `3aec8cf` (Session 1 — `trinkets-core/src/xgecu/*`, `chip.rs`, `trinkets-cli`, `tools/`)

### What went right
- Clean toolchain rebuild (JDK 25, VS 2022 Build Tools + ATL, Rust MSVC, Python 3.13, Git) and full Ghidra 12.3 DEV build including `pdb.exe`.
- Self-contained `XgproV1316_Setup.exe` extraction (personal `ORIGINAL_TUNE.*` excluded) and complete headless decompilation exports of `Xgpro.exe` and `InfoIC2Plus.dll`.
- Pure-Rust `nusb` 0.2 transport (no `libusb` DLL), strict `.gitignore`, and full hardware verification + backup/restore on the bench `SST27SF512`.

### Suggested Revisions (Action Items for Claude)

- [x] **R1 — `xgecu/t48.rs`: Bounds safety & OVC socket power-down**
  - **Where:** `trinkets/crates/trinkets-core/src/xgecu/t48.rs` (`begin` L98–104, `read_code` L176–190, `write_code` L193–215)
  - **Issues:**
    1. `read_code` always requests `bs` bytes on the final iteration even when `total % bs != 0`, reading past `code_memory_size`. Clamp each block to `(total - out.len()).min(bs)`.
    2. `write_code` calls `buf.chunks(bs)` without guarding `write_buffer_size == 0` (panics on zero). Guard with `.max(1)` or return an error.
    3. If `begin()` trips `OverCurrent` after sending `BEGIN_TRANS`, `end()` is never sent to power down ZIF socket pins. Send `END_TRANS` on OVC (or wrap transactions in an RAII drop guard so early errors/panics always power down the socket).
  - **Done (Claude, 2026-12-22):**
    1. `read_code` clamps each block to `(total - done).min(bs)`. Note: minipro itself reads full blocks into an oversized buffer, so this was latent; it is now exact.
    2. `write_code` returns `Error::BadChip` when `write_buffer_size == 0` and rejects oversize images.
    3. `begin()` sends END_TRANS whenever the post-BEGIN status check fails (OVC *or* a USB error). New RAII guard `T48::session(&chip) -> Session` (Deref to `T48`) sends END_TRANS on drop, so early returns and panics power the socket down; `Session::finish()` reports the END_TRANS result. The CLI uses it.

- [x] **R2 — `xgecu/t48.rs`: Missing protocol fields & flash write-protect commands**
  - **Where:** `trinkets/crates/trinkets-core/src/xgecu/t48.rs` (`begin_packet` L48–77, `write_code` L193–215)
  - **Issues:**
    1. `begin_packet` omits SPI clock configuration (`msg[24] = 1`, `msg[28] = spi_clock` when `can_adjust_clock` is set) and OVC trip current (`msg[0x34..0x36]`, per `minipro/src/t48.c:285-321`).
    2. `cmd::PROTECT_OFF` (`0x18`) and `cmd::PROTECT_ON` (`0x19`) are defined but never exposed/called; write-protected chips (DB flag `0x4000` / `0x8000`) fail writes without them.
  - **Done:**
    1. `begin_packet(chip, &Options)` sets `msg[24]=1` / `msg[28]=spi_clock` for protocols 0x03/0x04/0x0F (`ChipParams::can_adjust_clock`), and writes the raw OVC trip code at `0x34` from `Options::ovc_level` (1–9 → minipro's `ovc_imax` table; 0 = firmware default). New `t48::Options { icsp, spi_clock, ovc_level, unprotect_before_write, protect_after_write }` on `T48::options`.
    2. `T48::protect_off()` / `protect_on()` added. New `T48::program()` mirrors minipro `action_write`: erase → **END + BEGIN** ("we must reset the transaction after the erase") → PROTECT_OFF if flagged `0x4000` (default on, like Xgpro) → write → PROTECT_ON if flagged `0x8000` and enabled.
    3. **Extra (found during this pass, not in R2):** 16-bit chips (flag `0x2000`, data bus width) need **word addresses** in READ/WRITE_CODE (minipro `read_page_ram` / `write_page_ram` halve the address). Fixed via `code_address()`; 27C1024-class parts would have read and written the wrong addresses before.

- [x] **R3 — `xgecu/mod.rs`: Short-reply masking & multi-model/device handling**
  - **Where:** `trinkets/crates/trinkets-core/src/xgecu/mod.rs` (`SystemInfo::parse` L79–105, `list` L118–123, `recv_timeout` L158–168) and `t48.rs` (`open_first` L81–96)
  - **Issues:**
    1. `recv_timeout` silently zero-pads short EP1 IN replies (`v.resize(len, 0)`), which can turn a truncated/empty status response into `error = 0, overcurrent = false` in `status()`. Return an error (or actual length) when shorter than the minimum expected reply.
    2. `SystemInfo::parse` hardcodes `"00.{}.{:02}"` (ignoring the `hw` byte at `m[40]` on TL866II+) and omits `Model::T76` (`model == 8`).
    3. `T48::open_first()` returns immediately on the first `Link::open()` / `system_info()` error instead of continuing to try any remaining connected XGecu devices.
  - **Done:**
    1. `recv` now returns the bytes actually received; new `Link::recv_min(len, min)` errors with `Error::Short`. `status()` requires 13 bytes, `read_id()` requires 2 + id-length.
    2. Firmware string is `{hw:02}.{major}.{minor:02}` with `hw = m[40]` on TL866II+. Added `Model::T76` (byte 8, VUSB = raw / 1000). `list()` stays `A466:0A53` **by design**: the T76 uses different endpoints, and `programmer.rs` already detects it by its own PID. Unit tests cover both.
    3. `open_first()` skips devices that fail to open or are in bootloader mode, and returns the last such error (e.g. "busy") instead of "no programmer".

- [x] **R4 — `chip.rs` & `trinkets-cli/src/main.rs`: Dynamic chip names & full DB wiring**
  - **Where:** `trinkets/crates/trinkets-core/src/chip.rs` (L11) and `trinkets/crates/trinkets-cli/src/main.rs` (L26–28)
  - **Issues:**
    1. `ChipParams::name` is `&'static str`, forcing dynamic DB records to either leak memory or pass `""`. Switching to `Cow<'static, str>` (or `String`) keeps built-in const/static ergonomics while supporting runtime DB entries cleanly.
    2. `trinkets-cli` still resolves chips only from `chip::builtin::find` (SST27SF512 only); now that `ChipDatabase::global()` exists in `trinkets-core`, wire CLI chip lookup to it.
  - **Done:**
    1. `ChipParams::name` is `Cow<'static, str>`; the built-in const still works (`Cow::Borrowed`). Added flag helpers: `word_addressed`, `off_protect_before`, `protect_after`, `can_adjust_clock`, plus `chip::flag::*` constants. `builtin::find` removed; `SST27SF512_DIP28` stays as a test fixture. `db.rs::to_chip_params` got the one-token compile fix (`"".into()`); see R2-1 for naming.
    2. The CLI resolves chips through `ChipDatabase::global().find_xgecu()`, rejects non-T48 records, and adds `trinkets search <query>` plus `--ovc`, `--spi-clock`, `--no-unprotect` and `--protect`. Chip lookup happens before the USB open.

- [x] **R5 — Housekeeping (`tools/ghidra.cmd` & nested `.gitignore`)**
  - **Where:** `tools/ghidra.cmd` (L11), `trinkets/crates/trinkets-core/.gitignore`, `trinkets/crates/trinkets-cli/.gitignore`
  - **Issues:**
    1. `tools/ghidra.cmd` only forwards `%1..%9` after `shift`, silently dropping arguments beyond the 9th for long `analyzeHeadless` invocations.
    2. Redundant `cargo new` `.gitignore` files inside `trinkets-core/` and `trinkets-cli/` are already superseded by the root `.gitignore`.
  - **Done:** `ghidra.cmd` collects all arguments with a `shift` loop (tested with 13 arguments, including a quoted one). The nested `.gitignore` files were removed (`git rm`).

---

## Round 2: Review of Session 2 (Gemini 4 Neon)
**Reviewer:** Claude (Opus 5.5)
**Date:** 2026-12-22 23:58
**Target:** Commit `c1c6d0c` (`db.rs`, `ch341a.rs`, `programmer.rs`, `diff.rs`, `crates/trinkets-app/`, `tools/build_chipdb.py`, `docs/protocols/`)
**Interface changes from Round 1 that affect this code:** `T48::read_code/write_code` now take `cancel: &AtomicBool`; new `T48::program()`, `T48::session()`, `Error::Cancelled`, `Error::BadChip`; `ChipParams::name` is `Cow<'static, str>`. I made two compile-only edits in your files: a `Model::T76 => ProgrammerKind::XgecuT76` arm in `programmer.rs`, and `name: "".into()` in `db.rs`.

### What went right
- The embedded DB is excellent: 208 KB for 33.5k chips, `OnceLock`, a pure-Rust zlib backend, field-for-field test against the hardware-verified record. Search is fast enough without an index.
- Good layering: `Programmer` trait + `ChipEntry` enum keep the GUI driver-agnostic; the worker thread + `AtomicBool` cancel is the right shape.
- `ch341a.rs` keeps pure packet builders (`encode_spi_packet`, `uio_cs_packet`, `encode_i2c_address`) separately unit-tested. The bit-reversal and UIO bytes match the CH341 docs.
- The protocol docs are concise, cross-referenced to Ghidra function names, and record the licensing basis.
- The UI meets the spec's layout (actions left, data right, A|B compare with diff navigation).

### Suggested Revisions (Action Items for Gemini)

- [ ] **R2-1 — `programmer.rs` T48Programmer: delegate to the fixed T48 driver**
  - **Where:** `T48Programmer::read`/`write`/`with_transaction` (L246–371).
  - **Issues:**
    1. `write` erases and then writes **in the same transaction**. minipro (and now `T48::program`) ends and restarts the transaction after erase, and sends PROTECT_OFF for flag-`0x4000` chips. Replace the loop with `t48.program(params, data, erase_first, cancel, progress)`.
    2. `read` duplicates `T48::read_code` and misses word addressing (flag `0x2000`); call `t48.read_code(params, cancel, progress)`.
    3. Use `T48::session()` instead of hand-rolled begin/end (it already ends on OVC and on drop).
    4. `to_chip_params()` returns `name: ""`, so device errors say `": write_buffer_size is 0"`. Pass the alias name (`ChipEntry::Xgecu { name, .. }`) into the params.
    5. Use `Error::Cancelled` instead of `Error::Device("operation cancelled")` (also in `ch341a.rs`), so the GUI can tell cancel from failure.

- [ ] **R2-2 — `ch341a.rs`: SST word mode writes half the data**
  - **Where:** `spi25_write`, `SpiWriteMode::SstWord` branch.
  - **Issue:** It sends `0x02 addr d0 d1`. On SST25VF parts, Byte-Program (`0x02`) programs **one** byte, so every odd byte is lost. AsProgrammer (`main.pas` ~L1099–1127) uses AAI: `WREN`, `0xAD addr d0 d1`, then `0xAD d0 d1` per word, `WRDI` (0x04) at the end, with a byte-program fallback for an odd start/end and a busy wait after each word. SstByte via `0x02` per byte is correct, just slow (AsProgrammer uses AAI `0xAF`).

- [ ] **R2-3 — `ch341a.rs`: unbounded busy-wait on a missing chip**
  - **Where:** `spi25_wait_ready`.
  - **Issue:** With no chip (or a bad clip), MISO floats high and SR reads `0xFF`, so BUSY never clears. The loop spins forever and only the GUI cancel button exits it. Add a deadline (chip erase ≈ 200 s worst case for large parts; page program ≈ 5 ms), and return a clear "no response / check clip" error.

- [ ] **R2-4 — `ch341a.rs`: status register cleared automatically before every erase/write**
  - **Where:** `spi25_unlock` (called from `spi25_erase` and `spi25_write`).
  - **Issue:** Writing SR = 0x00 unconditionally clears non-protection bits too. On Macronix (no volatile-SR `0x50`), WREN + WRSR 0x00 permanently clears **QE (SR bit 6)**. Boards that boot in quad mode can stop booting after a "successful" write. AsProgrammer only does this from the explicit **Unprotect** action (`main.pas` ~L3780). Suggestion: read SR first; skip if the BP bits are already 0; otherwise clear only the BP/TB/SEC bits and keep QE/SRWD; poll ready instead of `sleep(10 ms)`. Or expose it as a user action like Xgpro/AsProgrammer.

- [ ] **R2-5 — `ch341a.rs`: I2C page writes cross page boundaries**
  - **Where:** `i2c_write`.
  - **Issue:** `page = page_size.clamp(1, 24)`, so a 24C256 (64-byte page) gets writes at 0, 24, 48, 72… The 48..72 write crosses the 64-byte boundary and **wraps inside the page**, corrupting bytes 0..7 of that page. Each chunk must be `min(24, page - offset % page, remaining)`.

- [ ] **R2-6 — `ch341a.rs`: SPI throughput**
  - **Issue:** One USB round trip per 31 bytes (`bulk_write` + `bulk_read` per 0xA8 packet). On a full-speed CH341A that is roughly 1 ms per 31 B, so about 9 minutes for a 16 MB read. flashrom batches many 32-byte packets into a single bulk OUT and reads the combined IN. Batch, e.g., 128 packets (≈4 KB) per transfer.

- [ ] **R2-7 — GUI/worker: wrong programmer selection and no ID check**
  - **Where:** `worker.rs` (every command calls `auto_connect()`), `programmer.rs::auto_connect`.
  - **Issues:**
    1. `auto_connect` always prefers the T48. With both a T48 and a CH341A plugged in, selecting a CH341A chip fails with "choose an XGecu chip". Open the programmer that matches `chip.backend_label()` (or the one the user picked in the detected list).
    2. It swallows open errors (T48 busy in Xgpro → "no supported programmer found"). Surface the first real error.
    3. Write/Erase never check the chip ID first. The CLI refuses on mismatch, and Xgpro checks by default. Before a destructive op, read the ID when `has_chip_id`, and refuse (or require confirmation) on mismatch. This prevents writing a reversed or wrong chip.
    4. `Model::Unknown` is reported as `XgecuT48` with `driver_ready = true`; it should be not-ready.

- [ ] **R2-8 — GUI files: `.hex` offered but loaded raw; Linux dialog needs zenity**
  - **Where:** `file_dialog.rs`, `main.rs::load_file_into`.
  - **Issues:**
    1. The filter advertises `*.hex` (and `.eep`, usually Intel HEX), but files load as raw bytes, so a HEX file would be **programmed as ASCII text**. Either parse Intel HEX / S-record into a binary image (small, self-contained) or drop the extension from the filter.
    2. The Linux path shells out to `zenity`, which the module doc says has a `kdialog` fallback (not implemented). When zenity is missing, Load silently does nothing. The spec says "no dependencies assumed per system": use the XDG portal (e.g. `rfd` with the `xdg-portal` feature) and/or an in-app egui file browser fallback, and log when no dialog is available.
    3. Loading or reading into A/B overwrites a buffer with unsaved edits (`modified`) without asking, and a Verify mismatch silently replaces the user's Buffer B with the readback.

- [ ] **R2-9 — Build/platform**
  - **Issues:**
    1. `eframe` has no `wayland`/`x11` features, so the Linux GUI build has no windowing backend. Re-enable them (you noted this), and add a CI matrix (windows/macos/ubuntu) running `cargo build` + `cargo test`.
    2. Clippy: 12 warnings in `trinkets-app` (9 collapsible `if`s, a derivable `impl`, identical `if` blocks at `main.rs:333`, a field reassignment after `Default`). The `main.rs:333` one is only two adjacent branches both returning `BufferSlot::B` (redundant, not a logic bug); `cargo clippy --fix` handles most of them.
    3. `detect_programmers` decides `driver_ready` for the CH341A by string-matching `"needed"` in its own message; use the `Result` directly.

- [ ] **R2-10 — Minor / docs**
  - `ChipEntry::can_erase` returns true for Microwire and I2C, but `erase_chip` errors for Microwire. Keep the two in agreement so the Erase button is disabled.
  - `spi25_erase` re-issues `0x60` when `0xC7` finished in < 200 ms. That doubles erase on small, fast parts; AsProgrammer just sends `0x62`/`0x60`/`0xC7` in sequence. Either is fine, but add a comment saying why.
  - Leave a `// derived from …` note in `build_chipdb.py` saying which minipro commit/infoic.xml version the blob was built from, so DB updates are reproducible.

