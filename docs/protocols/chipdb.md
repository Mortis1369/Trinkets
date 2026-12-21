# Chip Database Architecture & Reverse-Engineered Schemas

Sources:
- `InfoIC2Plus.dll` (Xgpro v13.16, Ghidra decompilation in `T48 Dump/ghidra/export/InfoIC2Plus.dll.decomp.c`)
- `minipro` (`infoic.xml`, `logicic.xml`, `src/database.c`)
- `AsProgrammer` (`chiplist.xml`)
- `NeoProgrammer` (`devicelist.txt`, `Import.xml`)

---

## 1. `InfoIC2Plus.dll` Binary ABI (Ghidra Findings)

`InfoIC2Plus.dll` (7.65 MB, 32-bit x86 MSVC DLL) exports 9 symbols (`InfoIC2Plus.dll.exports.txt`):

| Ordinal | Export | Purpose |
| :--- | :--- | :--- |
| 1–3 | `CInfoIC` ctor / `operator=` | Empty wrapper class |
| 4 | `GetDllInfo(out_ver, out_mfc_count, dev_mask)` | Sets `*out_ver = 100`, `*out_mfc_count = DAT_100dea1c`. Returns total IC count for `dev_mask`: `0x20000000` (TL866II+) → `0x4D1C` (19,740), `0x40000000` (T48) → `0x90EF` (37,103), `0x80000000` (T56) → `0xA0E6` (41,190), `0x90000000` → `0x9C67` (40,039). |
| 5 | `GetIcList(filter, out_indices, mfc_idx, type_mask, dev_mask, exact)` | Filters ICs belonging to manufacturer `mfc_idx` by substring, chip category, and programmer bitmask. |
| 6 | `GetIcMFC(filter, out_mfc_indices, type_mask, dev_mask, exact)` | Lists manufacturers that have matching ICs. |
| 7 | `GetIcStru(mfc_idx, ic_idx, out_buf)` | Copies `0x1D` DWORDs (**116 bytes**) describing one IC record from manufacturer's IC table (`(&PTR_DAT_101c9374)[mfc_idx * 0x13] + ic_idx * 0x1D`). |
| 8 | `GetMfcStru(mfc_idx, out_buf)` | Copies `0x13` DWORDs (**76 bytes**) for manufacturer `mfc_idx` (short name, full display name, IC pointer, IC count). |
| 9 | `nInfoIC` | Exported integer variable |

---

## 2. `minipro` `infoic.xml` Schema

`infoic.xml` (~19 MB, GPLv3) is extracted from `InfoIC2Plus.dll` and `InfoIC.dll` and organized into `<database type="...">` sections:

- `INFOIC`: Legacy TL866A / TL866CS (~14,162 devices)
- `INFOIC2PLUS`: Shared table for TL866II+, T48, T56 (~29,739 T48 devices, ~32,513 T56 devices)
- `INFOICT76`: T76 (~32,519 devices)

### Key `<ic>` Attributes in `INFOIC2PLUS`

| Attribute | Type | Meaning |
| :--- | :--- | :--- |
| `name` | string | Chip part number + package suffix (e.g. `SST27SF512@DIP28`) |
| `type` | `u8` | `1`=Memory/EEPROM, `2`=MCU, `3`=PLD, `4`=SRAM, `5`=Logic, `6`=NAND, `7`=eMMC, `8`=VGA/HDMI |
| `protocol_id` | `u8` | Built-in firmware protocol ID |
| `variant` | `u32` | Sub-protocol / algorithm variant |
| `read_buffer_size` | `u16` | USB block size for read ops |
| `write_buffer_size` | `u16` | USB block size for write ops |
| `code_memory_size` | `u32` | Main flash/EPROM capacity in bytes |
| `data_memory_size` | `u32` | Secondary EEPROM/data capacity in bytes |
| `data_memory2_size` | `u32` | Tertiary data/ID memory capacity |
| `page_size` | `u32` | Programming page size |
| `pages_per_block` | `u32` | NAND pages per erase block |
| `chip_id` | `u32` | Expected device ID (`0` if unsupported) |
| `voltages` | `u32` | Packed VCC / VPP lookup table indices (`minipro/src/database.c`) |
| `pulse_delay` | `u32` | Programming pulse width / delay |
| `flags` | `u32` | Bit `0x10` = erasable, `0x20` = has chip ID, `0x4000` = protect off before write, `0x8000` = protect on after write, `0x2000` = 16-bit data org |
| `chip_info` | `u32` | Chip-specific option word |
| `pin_map` | `u32` | Low byte = pin map index; bits `30:28` (`0x70000000`) encode programmer restrictions: `0` = all (TL866II+/T48/T56), otherwise bitmask of `0x40000000` (T48), `0x20000000` (TL866II+), `0x10000000` (T56) |
| `package_details` | `u32` | Bit 31 = SMD, bits `29:24` = pin count, bits `15:8` = ICSP, bits `7:0` = adapter code |

> **Parser Note:** `minipro`'s `infoic.xml` contains a non-standard XML comment with an embedded `--` at line 241548 (`<!-- ... -- verify -->`), which causes strict XML 1.0 parsers (like Python's `ElementTree`) to error. Any build-time or runtime parser must strip comments or use a lenient streaming parser (`quick-xml` without strict comment validation).

---

## 3. `AsProgrammer` `chiplist.xml` Schema (CH341A / SPI / I2C / Microwire)

`chiplist.xml` (~1,053 lines, MIT) defines 913 serial memory chips grouped as `<chiplist><SPI|I2C|Microwire><MANUFACTURER><CHIP .../></MANUFACTURER></...></chiplist>`:

- **SPI (895 chips, 57 manufacturers)**: `id` (hex JEDEC/RDID), `size` (bytes), `page` (bytes, or `SSTW`/`SSTB` for SST AAI modes), `spicmd` (`25` default, `45` DataFlash, `95` SPI EEPROM, `KB` EC), optional `otp` / `script`.
- **I2C (12 chips)**: `24C01`–`24C1024`, `size`, `page`, `addrtype` (`0..6`).
- **Microwire (6 chips)**: `93C46`–`93C86`, `size`, `page`, `addrbitlen`.

---

## 4. Trinkets Compact Embedded Database Strategy

To keep Trinkets **100% self-contained** (zero runtime XML files to ship or locate) while keeping the binary fast and small:
1. Build-time/generator tool compiles `infoic.xml` (`INFOIC2PLUS` entries with T48/TL866II+/T56 flags) and `chiplist.xml` (SPI/I2C/Microwire) into a **deflate-compressed binary blob** (`trinkets-core/assets/chipdb.bin.zlib`, ~350–500 KB compressed vs. ~19 MB raw XML!).
2. `trinkets-core` embeds the compressed blob via `include_bytes!`, inflates it once on startup with `flate2` in <20 ms, and provides instant case-insensitive multi-token search across 30,000+ chips (filtered by connected programmer capability: T48 / CH341A / All).
3. Attribution to **minipro** (GPLv3), **AsProgrammer** (MIT), and **NeoProgrammer** is preserved in source headers and the application's Credits panel.
