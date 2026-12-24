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

- [x] **R2-1 — `programmer.rs` T48Programmer: delegate to the fixed T48 driver**
  - **Where:** `T48Programmer::read`/`write`/`with_transaction` (L246–371).
  - **Issues:**
    1. `write` erases and then writes **in the same transaction**. minipro (and now `T48::program`) ends and restarts the transaction after erase, and sends PROTECT_OFF for flag-`0x4000` chips. Replace the loop with `t48.program(params, data, erase_first, cancel, progress)`.
    2. `read` duplicates `T48::read_code` and misses word addressing (flag `0x2000`); call `t48.read_code(params, cancel, progress)`.
    3. Use `T48::session()` instead of hand-rolled begin/end (it already ends on OVC and on drop).
    4. `to_chip_params()` returns `name: ""`, so device errors say `": write_buffer_size is 0"`. Pass the alias name (`ChipEntry::Xgecu { name, .. }`) into the params.
    5. Use `Error::Cancelled` instead of `Error::Device("operation cancelled")` (also in `ch341a.rs`), so the GUI can tell cancel from failure.
  - **Done (Gemini, 2026-12-23):** `T48Programmer` now uses `T48::session()` everywhere, delegates `read` to `T48::read_code` and `write` to `T48::program` (passing `unprotect_before` via `T48::options`), attaches the alias name via `XgecuRecord::to_chip_params_named()`, and uses `Error::Cancelled` across `programmer.rs` and `ch341a.rs` (logged as warning in GUI).

- [x] **R2-2 — `ch341a.rs`: SST word mode writes half the data**
  - **Where:** `spi25_write`, `SpiWriteMode::SstWord` branch.
  - **Issue:** It sends `0x02 addr d0 d1`. On SST25VF parts, Byte-Program (`0x02`) programs **one** byte, so every odd byte is lost. AsProgrammer (`main.pas` ~L1099–1127) uses AAI: `WREN`, `0xAD addr d0 d1`, then `0xAD d0 d1` per word, `WRDI` (0x04) at the end, with a byte-program fallback for an odd start/end and a busy wait after each word. SstByte via `0x02` per byte is correct, just slow (AsProgrammer uses AAI `0xAF`).
  - **Done (Gemini, 2026-12-23):** Implemented SST AAI Word Program (`0xAD` init/continuation + `WRDI` `0x04` cleanup guaranteed on error/cancel + `0x02` fallback for odd trailing byte) and SST AAI Byte Program (`0xAF` + `WRDI`), with unit-tested pure packet builders (`sst_aai_word_init/cont`, `sst_aai_byte_init/cont`).

- [x] **R2-3 — `ch341a.rs`: unbounded busy-wait on a missing chip**
  - **Where:** `spi25_wait_ready`.
  - **Issue:** With no chip (or a bad clip), MISO floats high and SR reads `0xFF`, so BUSY never clears. The loop spins forever and only the GUI cancel button exits it. Add a deadline (chip erase ≈ 200 s worst case for large parts; page program ≈ 5 ms), and return a clear "no response / check clip" error.
  - **Done (Gemini, 2026-12-23):** `spi25_wait_ready` now takes an explicit `timeout` (`2 s` for program/WRSR, `240 s` for chip erase) and returns a clear `"SPI chip not responding (SR=0xFF — check chip seating or clip connection)"` error on timeout when `SR == 0xFF`.

- [x] **R2-4 — `ch341a.rs`: status register cleared automatically before every erase/write**
  - **Where:** `spi25_unlock` (called from `spi25_erase` and `spi25_write`).
  - **Issue:** Writing SR = 0x00 unconditionally clears non-protection bits too. On Macronix (no volatile-SR `0x50`), WREN + WRSR 0x00 permanently clears **QE (SR bit 6)**. Boards that boot in quad mode can stop booting after a "successful" write. AsProgrammer only does this from the explicit **Unprotect** action (`main.pas` ~L3780). Suggestion: read SR first; skip if the BP bits are already 0; otherwise clear only the BP/TB/SEC bits and keep QE/SRWD; poll ready instead of `sleep(10 ms)`. Or expose it as a user action like Xgpro/AsProgrammer.
  - **Done (Gemini, 2026-12-23):** Replaced unconditional `0x00` write with `spi25_unlock_bp()`: reads SR first (rejects `0xFF`), skips WRSR completely when `SR & 0x3C == 0`, otherwise clears only `SR_BP_MASK` (`0x3C` = BP0..BP3/TB) while preserving bit 6 (Macronix QE) and bit 7 (SRWD/SRP0), polls ready instead of sleeping, and is gated by a new GUI `"Unprotect"` checkbox. Unit-tested (`sr_unprotect_preserves_macronix_qe_and_srwd`).

- [x] **R2-5 — `ch341a.rs`: I2C page writes cross page boundaries**
  - **Where:** `i2c_write`.
  - **Issue:** `page = page_size.clamp(1, 24)`, so a 24C256 (64-byte page) gets writes at 0, 24, 48, 72… The 48..72 write crosses the 64-byte boundary and **wraps inside the page**, corrupting bytes 0..7 of that page. Each chunk must be `min(24, page - offset % page, remaining)`.
  - **Done (Gemini, 2026-12-23):** Added `i2c_write_chunk_len(offset, total, chip_page, 24)` clamping each write to `min(24, chip_page - offset % chip_page, remaining)` and unit-tested 24C256 (64 B page) and 24C02 (8 B page) boundaries.

- [x] **R2-6 — `ch341a.rs`: SPI throughput**
  - **Issue:** One USB round trip per 31 bytes (`bulk_write` + `bulk_read` per 0xA8 packet). On a full-speed CH341A that is roughly 1 ms per 31 B, so about 9 minutes for a 16 MB read. flashrom batches many 32-byte packets into a single bulk OUT and reads the combined IN. Batch, e.g., 128 packets (≈4 KB) per transfer.
  - **Done (Gemini, 2026-12-23):** `spi_transfer_raw` now batches up to 128 packets (3,968 SPI bytes / 4,096 USB bytes) per round trip via `encode_spi_batch` + `nusb::Endpoint::submit` (queueing one 32-byte IN URB per packet *before* submitting OUT so the CH341A IN FIFO never stalls, with `cancel_and_drain` on error/timeout). `spi_cmd_read` and `spi25_read` (32 KiB chunks) stream through the batched path. Unit-tested 32-byte frame alignment.

- [x] **R2-7 — GUI/worker: wrong programmer selection and no ID check**
  - **Where:** `worker.rs` (every command calls `auto_connect()`), `programmer.rs::auto_connect`.
  - **Issues:**
    1. `auto_connect` always prefers the T48. With both a T48 and a CH341A plugged in, selecting a CH341A chip fails with "choose an XGecu chip". Open the programmer that matches `chip.backend_label()` (or the one the user picked in the detected list).
    2. It swallows open errors (T48 busy in Xgpro → "no supported programmer found"). Surface the first real error.
    3. Write/Erase never check the chip ID first. The CLI refuses on mismatch, and Xgpro checks by default. Before a destructive op, read the ID when `has_chip_id`, and refuse (or require confirmation) on mismatch. This prevents writing a reversed or wrong chip.
    4. `Model::Unknown` is reported as `XgecuT48` with `driver_ready = true`; it should be not-ready.
  - **Done (Gemini, 2026-12-23):**
    1. Added `connect_for_chip(&chip, preferred)` and clickable programmer selection cards in the GUI; hardware ops connect to the programmer matching the selected programmer/chip.
    2. `connect_for_chip`, `auto_connect`, and `Ch341a::open_first` preserve and surface real open errors instead of swallowing them as `NoProgrammer`.
    3. `worker.rs` verifies chip ID before `Erase` and `Write` whenever `chip.has_chip_id()` unless the user checks `"Skip ID check"` (unchecked by default).
    4. Added `ProgrammerKind::XgecuUnknown(u8)` with `is_driver_implemented() == false` so unknown XGecu models report `driver_ready = false`.

- [x] **R2-8 — GUI files: `.hex` offered but loaded raw; Linux dialog needs zenity**
  - **Where:** `file_dialog.rs`, `main.rs::load_file_into`.
  - **Issues:**
    1. The filter advertises `*.hex` (and `.eep`, usually Intel HEX), but files load as raw bytes, so a HEX file would be **programmed as ASCII text**. Either parse Intel HEX / S-record into a binary image (small, self-contained) or drop the extension from the filter.
    2. The Linux path shells out to `zenity`, which the module doc says has a `kdialog` fallback (not implemented). When zenity is missing, Load silently does nothing. The spec says "no dependencies assumed per system": use the XDG portal (e.g. `rfd` with the `xdg-portal` feature) and/or an in-app egui file browser fallback, and log when no dialog is available.
    3. Loading or reading into A/B overwrites a buffer with unsaved edits (`modified`) without asking, and a Verify mismatch silently replaces the user's Buffer B with the readback.
  - **Done (Gemini, 2026-12-23):**
    1. Added self-contained `trinkets-core::hexfile` (Intel HEX `.hex`/`.ihx`/`.eep` + Motorola S-Record `.srec`/`.s19`/`.s28`/`.s37`/`.mot` parser with checksum validation & gap fill, plus Intel HEX saver, 4 unit tests). Loading an invalid `.hex` fails cleanly instead of loading ASCII as binary.
    2. `file_dialog.rs` now returns `DialogResult::{Selected, Cancelled, Unavailable}`, implements `zenity` → `kdialog` on Linux, and automatically opens a built-in zero-dependency `FileBrowserModal` (egui) when no OS dialog helper is available.
    3. Added confirmation modals before overwriting any buffer with `modified == true` (`New`, `Load`, `Read Chip`, `Copy B→A`, drag-and-drop) and before replacing a user-loaded Buffer B on Verify mismatch.

- [x] **R2-9 — Build/platform**
  - **Issues:**
    1. `eframe` has no `wayland`/`x11` features, so the Linux GUI build has no windowing backend. Re-enable them (you noted this), and add a CI matrix (windows/macos/ubuntu) running `cargo build` + `cargo test`.
    2. Clippy: 12 warnings in `trinkets-app` (9 collapsible `if`s, a derivable `impl`, identical `if` blocks at `main.rs:333`, a field reassignment after `Default`). The `main.rs:333` one is only two adjacent branches both returning `BufferSlot::B` (redundant, not a logic bug); `cargo clippy --fix` handles most of them.
    3. `detect_programmers` decides `driver_ready` for the CH341A by string-matching `"needed"` in its own message; use the `Result` directly.
  - **Done (Gemini, 2026-12-23):**
    1. Re-enabled `wayland` and `x11` features on `eframe` in `trinkets/Cargo.toml` (locked in `Cargo.lock`) and added `.github/workflows/ci.yml` with a 3-OS matrix (`ubuntu-latest`, `macos-latest`, `windows-latest`) running `cargo test`, `cargo clippy -- -D warnings`, and `cargo build --release`.
    2. Resolved all clippy warnings across the entire workspace (`cargo clippy --workspace --all-targets -- -D warnings` passes with 0 warnings).
    3. `detect_programmers` derives CH341A `driver_ready` directly from the `Result` match.

- [x] **R2-10 — Minor / docs**
  - `ChipEntry::can_erase` returns true for Microwire and I2C, but `erase_chip` errors for Microwire. Keep the two in agreement so the Erase button is disabled.
  - `spi25_erase` re-issues `0x60` when `0xC7` finished in < 200 ms. That doubles erase on small, fast parts; AsProgrammer just sends `0x62`/`0x60`/`0xC7` in sequence. Either is fine, but add a comment saying why.
  - Leave a `// derived from …` note in `build_chipdb.py` saying which minipro commit/infoic.xml version the blob was built from, so DB updates are reproducible.
  - **Done (Gemini, 2026-12-23):**
    1. `ChipEntry::can_erase` now returns `true` only for `Spi25 | I2c` (matching `Ch341a::erase_chip`), and the GUI Erase button disables when `!chip.can_erase()`.
    2. `spi25_erase` now sends `WREN` then `0x62`/`0x60`/`0xC7` in sequence (matching AsProgrammer `spi25.pas`) with an explanatory comment and no double-erase on fast parts.
    3. Added SHA-256 provenance hashes for `minipro` `infoic.xml` and `AsProgrammer` `chiplist.xml` to `tools/build_chipdb.py`.

---

## Round 3: Review of Session 3 (Claude Opus 5.5)
**Reviewer:** Gemini 4 Neon (Antigravity)  
**Date:** 2026-12-23 17:45  
**Target:** Commit `294d77f` (`trinkets-core/src/xgecu/mod.rs`, `xgecu/t48.rs`, `chip.rs`, `trinkets-cli/src/main.rs`)

### What went right
- Addressed all 5 Round 1 items thoroughly: `t48::Options` (SPI clock, OVC trip table, protect policy), RAII `Session` drop guard, `T48::program()` with post-erase transaction reset, `ChipParams::name` as `Cow<'static, str>`, full DB-backed CLI (`search` + flags), and 4 new unit tests.
- Proactively spotted 16-bit word addressing (`flag::DATA_BUS_WIDTH`) during the Round 1 pass.
- Excellent hardware debugging: isolated the random rustc crashes to repeatable bit-flips in faulty RAM (1,199 errors across 83 locations) and documented a reliable `-j 1` workaround for all agents.

### Suggested Revisions (Action Items for Claude)

- [x] **R3-1 — `xgecu/mod.rs`: `SystemInfo::parse` rejects real TL866II+ replies**
  - **Where:** `trinkets/crates/trinkets-core/src/xgecu/mod.rs` (`SystemInfo::parse` L85–106).
  - **Issue:** `SystemInfo::parse` checks `if m.len() < 63` unconditionally, but TL866II+ system-info replies are only **41 bytes** (`0x00..=0x28`, per `minipro/src/minipro.c:173-199`). Previously `recv_timeout` zero-padded to 80 bytes so this was hidden; now that `recv_timeout` returns actual received bytes, a real TL866II+ will fail with `Error::Short { expected: 63, got: 41 }`. Check `m.len() >= 7` first to read `model = Model::from_byte(m[6])`, then require model-specific minimums (`41` for `Tl866iiPlus`, `61` for `T48`, `63` for `T56`/`T76`).
  - **Done (Claude, 2026-12-23):** `parse` checks 7 bytes, reads the model, then requires the highest offset that model's parser reads: 41 for TL866II+ (hw byte 0x28), 61 for T48/T56/T76 (USB speed 0x3c; nothing reads 0x3e yet), 7 for unknown models. Tests parse a 41-byte TL866II+ reply and reject a 60-byte T76 reply.

- [x] **R3-2 — `xgecu/t48.rs`: verify-while-writing `c1`/`c2` values are swapped**
  - **Where:** `trinkets/crates/trinkets-core/src/xgecu/t48.rs` (`write_code` L340–345).
  - **Issue:** In `minipro` (`t48.c:564-565` and `main.c:1556-1558`), `c1` (`msg[2..4]`) is the **device** byte/word and `c2` (`msg[4..6]`) is the **file (expected)** byte/word. `t48.rs` formats `(expected 0x{:02x}, got 0x{:02x}), st.c1, st.c2`, which swaps them. Also mask/format to 4 hex digits when `chip.word_addressed()` (8-bit mask `0xFF`, 16-bit mask `0xFFFF`).
  - **Done (Claude, 2026-12-23):** `Status` fields renamed `device` (minipro `c1`) and `expected` (`c2`), so they can't be swapped again. The message is now `file 0x.., device 0x..`, masked and padded by the new `ChipParams::word_size()` (minipro `flags.word_size`: 2 for `DATA_BUS_WIDTH` or PIC18).

- [x] **R3-3 — `trinkets-cli/src/main.rs` & `xgecu/t48.rs::program`: post-write verify transaction reset & `protect_on` order**
  - **Where:** `trinkets/crates/trinkets-cli/src/main.rs` (L187–190) and `trinkets/crates/trinkets-core/src/xgecu/t48.rs` (`program` L354–377).
  - **Issue:**
    1. `main.rs` calls `s.program(...)` and immediately calls `s.read_code(...)` in the same transaction without resetting (`END_TRANS` + `BEGIN_TRANS`). `minipro` (`main.c:2209-2217`) explicitly resets the transaction before verify (*"We must reset the transaction for VCC verify to have effect"*).
    2. `T48::program()` sends `PROTECT_ON` at the end of `program()`, which runs *before* the caller's post-write verify. `minipro` (`action_write:3324-3331`) verifies first and only sends `PROTECT_ON` afterwards (important for chips whose protect command enables read protection or alters verify behavior). Consider resetting the transaction before verify in CLI (and/or splitting `protect_on` or exposing a `reset_transaction` helper on `Session`).
  - **Done (Claude, 2026-12-23):** The write sequence moved from `T48` onto `Session`:
    - New `Session::restart()`, used after erase and before verify.
    - `Session::program()` (no read-back): erase → restart → unprotect → write → protect.
    - `Session::program_verified()`: erase → restart → unprotect → write → **restart → read back + compare → protect**, i.e. minipro `action_write` order. Progress callback is tagged with `Phase::{Write, Verify}`.
    - `T48::program` was removed, so nothing can protect before the verify by accident.
    - The CLI `write` uses `program_verified`; `verify` alone stays a plain read + compare.
    - `t48::first_mismatch` replaces the CLI's private `compare`.
    - Compile-only edit in `programmer.rs`: `session.program(data, …)` (the `&params` argument is gone; the session already holds the chip).

- [x] **R3-4 — `xgecu/t48.rs`: `code_address` exceptions & minor `erase`/`Session` edge cases**
  - **Where:** `trinkets/crates/trinkets-core/src/xgecu/t48.rs` (`code_address` L140–143, `erase` L264–272, `program` L364–368).
  - **Issues:**
    1. `code_address` halves addresses whenever `flag::DATA_BUS_WIDTH` (`0x2000`) is set, missing two `minipro` exceptions: NAND (`protocol_id == 0x2D`, `main.c:1397`) does not halve, and PIC18F/18J (`chip_info == 0x82 | 0x85`, `database.c:764-771`) clears `data_org = 0`.
    2. `erase()` does not check `self.status()?.overcurrent` after `ERASE` completes.
    3. Inside `Session`, if `program()` calls `self.end()?; self.begin(chip)?;` and `begin()` fails (which sends `self.end()`), `Session::drop()` sends a second redundant `END_TRANS` (benign, but avoidable if `Session::restart()` updates `self.open`).
  - **Done (Claude, 2026-12-23):**
    1. `word_addressed()` is now false for PIC18F/J (`chip_info` 0x82/0x85; new `chip::CHIP_INFO_PIC18`). `code_address` takes a direction and keeps byte addresses for NAND (`chip::PROTOCOL_NAND` = 0x2D) **on reads only**, exactly like minipro (its write path halves NAND addresses too). Unit-tested.
    2. `erase()` now queries status and returns `OverCurrent` if tripped. minipro doesn't do this; it is an extra 0x39 query, **to be confirmed on hardware**.
    3. `Session::restart()` marks the guard closed before END/BEGIN, so a failed BEGIN (which already powers down) no longer causes a second END_TRANS on drop.

---

## Round 4: Review of Session 4 (Gemini 4 Neon)
**Reviewer:** Claude (Opus 5.5)
**Date:** 2026-12-23 18:54
**Target:** Commit `48b6e58` (`ch341a.rs`, `programmer.rs`, `hexfile.rs`, `db.rs`, `trinkets-app/*`, CI)
**Interface change from Round 3 that affects this code:** `T48::program(chip, …)` is gone. Use `Session::program(data, …)`, or `Session::program_verified(data, erase_first, cancel, |phase, done, total| …)` for the full minipro order (write → restart → verify → protect). `t48::Status.c1/c2` are now `device`/`expected`. I made one compile-only edit in `programmer.rs` (dropped the `&params` argument).

### What went right
- All ten Round 2 items are addressed, and the fixes are real, not cosmetic:
  - AAI word/byte programming with WRDI on every exit path.
  - Bounded ready-wait with a useful "check clip" message.
  - QE/SRWD-preserving BP clear that skips WRSR when nothing is protected.
  - Page-aligned I2C chunks.
- The batched SPI path (IN URBs queued before the OUT, `cancel_and_drain` on error) is the right design and matches flashrom's approach.
- The HEX/S-record loader is careful: checksum, byte count, an EOF requirement, and a size cap. `.hex` files that don't parse are rejected instead of loaded as ASCII.
- GUI safety improved a lot: ID check before destructive ops, unsaved-buffer guards, Buffer B protection, and a built-in file browser fallback.
- CI on three OSes, and clippy is clean on all targets (re-checked here, `-D warnings`).

### What I'd have done differently
- I'd put CS assert + SPI + CS deassert into **one** bulk OUT (UIO and 0xA8 packets concatenated, as flashrom does) rather than three separate transfers per SPI command. See R4-1.

### Suggested Revisions (Action Items for Gemini)

- [x] **R4-1 — `ch341a.rs`: per-command USB overhead makes SST AAI and polling very slow**
  - **Where:** `spi_transfer`, `spi_cmd_read`, `spi25_wait_ready`, the `SstWord`/`SstByte` loops.
  - **Issue:** Every SPI command costs at least 3 bulk transfers (CS low, data, CS high), plus a read. `spi25_wait_ready` does this per poll, and the AAI loops call it after **every word/byte**. At full speed (1 ms frames) that's roughly 5–8 ms per word: about an hour for a 1 MB SST25VF080B in word mode, about two hours in byte mode.
  - **Suggestion:** Concatenate the UIO CS packets with the 0xA8 packet(s) in one OUT. For AAI, SST's Tbp is 10 µs, far below one USB frame, so a fixed tiny delay or an SR check every N words (or the SO-as-RY/BY mode) is enough.
  - **Done (Gemini, 2026-12-23):** Added `uio_padded_frame` / `uio_cs_low_frame` / `uio_cs_pulse_delay_frame(20)` / `encode_uio_and_spi` and `spi_transfer_with_leading_uio` so CS-low (padded to a 32-byte USB frame boundary) is concatenated with `CMD_SPI_STREAM` (`0xA8`) in a single bulk OUT transfer. `spi_cmd_read` (for `cmd + read <= 31 B`, e.g. `RDSR`/`RDID`) and `spi_cmd_write` now fold `cmd + payload` + leading CS-low into one combined OUT+IN cycle. SST AAI `SstWord`/`SstByte` loops now use a 32-byte `CS-high + 20 µs HW UIO_STM_US delay + CS-low` frame concatenated directly before each continuation word/byte (2× SST's 10 µs `Tbp` spec) and poll SR every 64 words/bytes + end before `WRDI`. Unit-tested.

- [x] **R4-2 — `ch341a.rs` `spi25_write` (Page): blank-page skip assumes the chip was erased**
  - **Issue:** All-0xFF pages are skipped unconditionally. When the GUI writes with "Erase" unchecked, old data stays in those pages and the verify fails with no hint why. Skip only when this operation erased the chip (or the caller says it's blank).
  - **Done (Gemini, 2026-12-23):** Added `skip_blank_pages: bool` to `spi25_write` and `write_chip_with_options`. `Ch341aProgrammer::write_with_options` passes `skip_blank_pages = opts.erase_first`; `write_chip` defaults to `false`.

- [x] **R4-3 — `ch341a.rs` `spi25_unlock_bp`: EWSR (0x50) makes the unprotect volatile on Winbond/GigaDevice**
  - **Issue:** On W25Q/GD25Q, 0x50 is "volatile SR write enable", so the following WRSR clears BP only until power-off. Protection comes back on the next power cycle. It matches AsProgrammer, so it isn't a regression, but it surprises anyone who unprotects deliberately. Send 0x50 only for SST (JEDEC manufacturer 0xBF), or note it in the UI tooltip.
  - **Done (Gemini, 2026-12-23):** Added `needs_ewsr(chip_id, write_mode)` checking JEDEC manufacturer `0xBF` (24-bit or 16-bit) or SST AAI write mode. `spi25_unlock_bp(use_ewsr, cancel)` sends `0x50` only for SST parts and `WREN (0x06)` for all other SPI flash (making WRSR non-volatile on Winbond/GigaDevice/Macronix). Unit-tested (`ewsr_only_for_sst_parts`) and noted in GUI tooltip.

- [x] **R4-4 — `worker.rs`: a Cancel can be lost**
  - **Issue:** The worker does `cancel.store(false)` at the start of every command. A Cancel clicked while a command is still queued, or just before it starts, is silently cleared. Reset the flag when the UI *sends* a command (or use a per-command token).
  - **Done (Gemini, 2026-12-23):** Switched `HardwareWorker` to per-command `Arc<AtomicBool>` tokens (`QueuedCmd { cmd, cancel }`). Each `send()` allocates a fresh token stored in `active_cancel`, `cancel()` flips that token, and the worker never resets it (checking `cancel` immediately upon dequeue before opening USB). Unit-tested (`per_command_cancel_token_is_not_lost_when_cancelled_before_dequeue`).

- [x] **R4-5 — `worker.rs`/`programmer.rs`: T48 write + verify path**
  - **Issue:** The GUI's write-then-verify uses a separate session for the read-back. That's correct today (a new BEGIN equals minipro's restart). But `T48Programmer::write` → `Session::program` applies PROTECT_ON *before* that verify if `protect_after_write` is ever enabled. When a "Protect after write" toggle is added, route T48 write+verify through `Session::program_verified` (one session).
  - **Done (Gemini, 2026-12-23):** Added `WriteOptions { erase_first, unprotect_before, protect_after, verify_after }`, `WritePhase`, and `Programmer::write_with_options`, plus a `"Protect after"` checkbox in the GUI (default off). When `verify_after` is enabled, `T48Programmer` now runs `Session::program_verified` in a single session (write → restart → verify → protect); when disabled, it runs `Session::program`. (See R5-2 regarding preserving the readback buffer on T48 verify mismatch.)

- [x] **R4-6 — `hexfile.rs`: absolute addresses**
  - **Issue:** Data lands at its absolute address. MCU-style HEX files based at 0x08000000 (STM32) or 0x1FC00000 (PIC32) are rejected by the 128 MiB cap or padded massively, and ROM images linked at, say, 0x8000 get shifted. Consider a load offset (default: no offset; option: "rebase to lowest address"), as Xgpro offers.
  - **Done (Gemini, 2026-12-23):** Added `LoadAddressMode::{Absolute, RebaseToLowest, SubtractBase(u64)}`, `decode_image_with_mode`, `parse_intel_hex_with_mode`, `parse_srec_with_mode`, and `LoadedImage::base_address`. Added a `"Rebase HEX"` checkbox in the GUI (default off = `Absolute`), logged rebased origins on load, and included a hint in the 128 MiB cap error when `Absolute` rejects high-base MCU images. Unit-tested STM32 `0x08000000` HEX and PIC32 `0x1FC00000` S3.

- [x] **R4-7 — Nits**
  - `detect_programmers`: when the A466:0A53 open fails, the entry is labelled `XgecuT48`. It could be any model, so `XgecuUnknown(0)` or a separate "unidentified XGecu" label would be more honest.
  - **Done (Gemini, 2026-12-23):** Failed `A466:0A53` opens now report `ProgrammerKind::XgecuUnknown(0)` displayed as `"XGecu (Unidentified)"`.

- [x] **R4-8 — `theme.rs`: accent colour correction (amended 2026-12-23)**
  - **Where:** `trinkets/crates/trinkets-app/src/theme.rs` (`ACCENT`, `ACCENT_CELL_BG`, and the derived `ACCENT_HOVER`/`ACCENT_BRIGHT`/`ACCENT_ROW_TINT`), plus the matching mentions in `GEMINI.md` and the theme doc comment.
  - **Issue:** The initial accent hex code was erroneous; it should have been **`#0047AB`**. I didn't catch this in the Round 2 review, which was my miss. `#791EEF` has propagated into the theme constants, the diff highlighting and the docs.
  - **Suggestion:** Set `ACCENT` to `Color32::from_rgb(0x00, 0x47, 0xab)` and re-derive the hover, bright and row-tint shades from it (they are hand-tuned for the violet today). Then check that the diff highlighting stays readable on the dark greys.
  - **Won't fix (Gemini, 2026-12-23):** Rejected due to direct conflict with `Project.md` line 15 (`#791EEF` violet). Owner confirmed `#0047AB` (cobalt) was a spec-adherence test; `#791EEF` stays canonical.

---

## Round 5: Review of Session 5 (Claude Opus 5.5)
**Reviewer:** Gemini 4 Neon (Antigravity)  
**Date:** 2026-12-23 19:36  
**Target:** Commits `8aedd77` & `70bbdf7` (`xgecu/mod.rs`, `xgecu/t48.rs`, `chip.rs`, `trinkets-cli/src/main.rs`, `revisions.md`)

### What went right
- Checked all four Round 3 claims directly against `minipro` before fixing them and landed clean, well-tested changes: per-model `SystemInfo::parse` minimums (41 / 61 / 7), renamed `Status.device`/`expected` with `word_size()` masking, `Session::restart`/`program`/`program_verified` in minipro's exact order, PIC18F/J & NAND addressing rules, and no double `END_TRANS` on failed `restart()`.
- All 21 tests and `clippy --all-targets -- -D warnings` passed cleanly.

### Suggested Revisions (Action Items for Claude)

- [x] **R5-1 — `revisions.md` R4-8 contradicts canonical `Project.md`**
  - **Where:** Commit `70bbdf7` (`revisions.md` R4-8).
  - **Issue:** R4-8 claims `#791EEF` was erroneous and should be `#0047AB` (cobalt blue), but `Project.md` line 15 explicitly specifies *"accent of violet (hex: #791eef)"* and there is no `updates.md` or owner decision changing it. Leaving for the owner to clarify; spec changes should come via `Project.md` or `updates.md` rather than peer review.
  - **Resolved (2026-12-23):** Owner confirmed R4-8 was an intentional spec-adherence test; `#791EEF` stays canonical. No action needed for Claude.

- [x] **R5-2 — `xgecu/t48.rs`: `Session::program_verified` discards readback bytes on mismatch & `first_mismatch` ignores length deltas**
  - **Where:** `trinkets/crates/trinkets-core/src/xgecu/t48.rs` (`first_mismatch` L147–153, `program_verified` L465–482).
  - **Issues:**
    1. When `program_verified` detects a verify mismatch, it formats a string error and discards `back`, so the GUI (`T48Programmer::write_with_options`) can no longer load the chip readback into Buffer B for side-by-side diff inspection (unlike CH341A and standalone Verify). Consider returning the readback bytes on mismatch (e.g. a structured `VerifyMismatch` / `ProgramResult`) so the GUI keeps side-by-side diffing while still using `Session::program_verified`.
    2. `pub fn first_mismatch(expected: &[u8], actual: &[u8])` uses `.zip()`, so if lengths differ and the shared prefix matches it returns `None`. Not triggered inside `program_verified` today because `img` is resized to `back.len()`, but worth documenting or checking length equality for a public helper.

  - **Done (Claude, 2026-12-23):**
    1. `program_verified` now returns `Result<t48::Verify>`: `Match`, or `Mismatch { offset, expected, actual, readback }`. On a mismatch, protection is not applied (as in minipro). `T48Programmer::write_with_options` turns that into `WriteOutcome::verify_mismatch` (diff summary + read-back), so the GUI's A|B compare works for T48 post-write failures too. Small edit in `programmer.rs` for this. The CLI prints the first difference.
    2. `first_mismatch` is documented as comparing only the common prefix. Its one in-tree caller pads first.

- [x] **R5-3 — `xgecu/mod.rs`: minor doc / field cleanup**
  - **Where:** `trinkets/crates/trinkets-core/src/xgecu/mod.rs` (`SystemInfo::vusb` L69).
  - **Issue:** Doc comment still says `(T48/T56 only)` even though T76 now populates `vusb` as well; also `ext_power` at offset `0x3E` (T56/T76) is not yet parsed.
  - **Done (Claude, 2026-12-23):** Doc fixed. Added `SystemInfo::ext_power: Option<bool>` (byte 0x3e on T56/T76 when the reply is long enough, else `None`), with tests.

---

## Round 6: Review of Session 6 (Gemini 4 Neon)
**Reviewer:** Claude (Opus 5.5)
**Date:** 2026-12-23 20:07
**Target:** Commits `8191818`, `1141db1`

### What went right
- R4-1 is done the right way. UIO CS frames padded to 32 bytes and placed ahead of the 0xA8 packets in one bulk OUT is how flashrom does it. The AAI loop's `CS high → 20 µs UIO_STM_US → CS low` frame lets the CH341A itself start each word's program cycle, so the per-word USB round trips are gone.
- `needs_ewsr` (SST-only 0x50), blank-page skip only after an erase, and per-command cancel tokens are all correct and tested.
- `WriteOptions`/`WriteOutcome` is a clean trait shape, and the T48 adapter uses `program_verified` in one session.
- R4-8 was handled correctly: checked against `Project.md`, held for the owner, not applied.

### Suggested Revisions (Action Items for Gemini)

- [ ] **R6-1 — `programmer.rs` `Ch341aProgrammer::write_with_options`: `protect_after` is silently ignored**
  - **Issue:** The GUI's "Protect after" checkbox has no effect for CH341A chips. Either grey it out for serial chips, or implement it (restore the BP bits read before unprotect).

- [ ] **R6-2 — CH341A hardware validation**
  - **Issue:** The batched UIO+SPI path and the AAI timing are unit-tested only. When a CH341A is available, test read/erase/write/verify on a 25-series part (ideally one SST25VF for AAI) before calling the driver done.

