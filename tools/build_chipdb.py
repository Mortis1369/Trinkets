#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Compile minipro infoic.xml (INFOIC2PLUS) + AsProgrammer chiplist.xml into a
compact zlib-compressed binary database embedded by trinkets-core.

Attribution & Provenance (derived from workspace reference snapshots):
- XGecu chip parameters derived from minipro (`infoic.xml`, GPLv3)
  SHA-256: 9bb35ee9821cd60d43a709c0534888ab6ac29445370d81fb87d2ba7f3a3f179e
- Serial SPI/I2C/Microwire chip list derived from AsProgrammer dregmod fork (`chiplist.xml`, MIT)
  SHA-256: 528b4b4e43799192d36a173bbbe546803a808107fc17fb58527be8cf77aebafd

To regenerate `trinkets/crates/trinkets-core/assets/chipdb.zlib` after updating
either upstream XML file, run: `python tools/build_chipdb.py`.
"""

import re
import struct
import sys
import xml.etree.ElementTree as ET
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
INFOIC_XML = ROOT / "minipro-master" / "minipro-master" / "infoic.xml"
CHIPLIST_XML = ROOT / "asprogrammer-dregmod-main" / "asprogrammer-dregmod-main" / "chiplist.xml"
OUT_PATH = ROOT / "trinkets" / "crates" / "trinkets-core" / "assets" / "chipdb.zlib"

MAGIC = b"TRKDB\x01\x00\x00"


def parse_int(s: str | None, default: int = 0) -> int:
    if not s:
        return default
    s = s.strip()
    if not s or s.upper() == "NULL":
        return default
    return int(s, 0)


def parse_hex_id(s: str | None) -> int:
    if not s:
        return 0
    s = s.strip()
    if not s or s == "0":
        return 0
    try:
        return int(s, 16)
    except ValueError:
        return 0


def clean_xml_tag(tag: str) -> str:
    if len(tag) >= 2 and tag[0] == "_" and tag[1].isdigit():
        return tag[1:]
    return tag


def main() -> int:
    if not INFOIC_XML.exists():
        print(f"error: missing {INFOIC_XML}", file=sys.stderr)
        return 1
    if not CHIPLIST_XML.exists():
        print(f"error: missing {CHIPLIST_XML}", file=sys.stderr)
        return 1

    mfcs: list[str] = []
    mfc_map: dict[str, int] = {}

    def intern_mfc(name: str) -> int:
        key = name.strip() or "UNKNOWN"
        idx = mfc_map.get(key)
        if idx is None:
            idx = len(mfcs)
            mfcs.append(key)
            mfc_map[key] = idx
        return idx

    # Parse minipro infoic.xml (strip comments because line 241548 has '--' inside a comment)
    raw_infoic = INFOIC_XML.read_text(encoding="utf-8", errors="replace")
    raw_infoic = re.sub(r"<!--.*?-->", "", raw_infoic, flags=re.DOTALL)
    infoic_root = ET.fromstring(raw_infoic)

    xgecu_entries: list[tuple] = []
    for db in infoic_root.findall("database"):
        if db.attrib.get("type") != "INFOIC2PLUS":
            continue
        for parent in db:
            if parent.tag not in ("manufacturer", "custom"):
                continue
            mfc_name = parent.attrib.get("name", "CUSTOM" if parent.tag == "custom" else "UNKNOWN")
            mfc_idx = intern_mfc(mfc_name)
            for ic in parent.findall("ic"):
                name = ic.attrib.get("name", "").strip()
                if not name:
                    continue
                chip_type = parse_int(ic.attrib.get("type")) & 0xFF
                protocol_id = parse_int(ic.attrib.get("protocol_id")) & 0xFF
                # Default blank value: 0xFF for memory/flash/MCU, 0x00 for some PLDs
                blank_value = 0xFF
                read_buf = parse_int(ic.attrib.get("read_buffer_size")) & 0xFFFF
                write_buf = parse_int(ic.attrib.get("write_buffer_size")) & 0xFFFF
                variant = parse_int(ic.attrib.get("variant")) & 0xFFFFFFFF
                code_size = parse_int(ic.attrib.get("code_memory_size")) & 0xFFFFFFFF
                data_size = parse_int(ic.attrib.get("data_memory_size")) & 0xFFFFFFFF
                data2_size = parse_int(ic.attrib.get("data_memory2_size")) & 0xFFFFFFFF
                page_size = parse_int(ic.attrib.get("page_size")) & 0xFFFFFFFF
                pages_per_block = parse_int(ic.attrib.get("pages_per_block")) & 0xFFFFFFFF
                chip_id = parse_int(ic.attrib.get("chip_id")) & 0xFFFFFFFF
                voltages = parse_int(ic.attrib.get("voltages")) & 0xFFFFFFFF
                pulse_delay = parse_int(ic.attrib.get("pulse_delay")) & 0xFFFFFFFF
                flags = parse_int(ic.attrib.get("flags")) & 0xFFFFFFFF
                chip_info = parse_int(ic.attrib.get("chip_info")) & 0xFFFFFFFF
                pin_map = parse_int(ic.attrib.get("pin_map")) & 0xFFFFFFFF
                package_details = parse_int(ic.attrib.get("package_details")) & 0xFFFFFFFF

                xgecu_entries.append((
                    mfc_idx, name, chip_type, protocol_id, blank_value,
                    read_buf, write_buf, variant, code_size, data_size, data2_size,
                    page_size, pages_per_block, chip_id, voltages, pulse_delay,
                    flags, chip_info, pin_map, package_details,
                ))

    # Parse AsProgrammer chiplist.xml
    chiplist_root = ET.parse(CHIPLIST_XML).getroot()
    serial_entries: list[tuple] = []
    for cat in chiplist_root:
        cat_tag = cat.tag.upper()
        for mfc_el in cat:
            mfc_idx = intern_mfc(clean_xml_tag(mfc_el.tag))
            for chip_el in mfc_el:
                name = clean_xml_tag(chip_el.tag)
                size = parse_int(chip_el.attrib.get("size")) & 0xFFFFFFFF
                chip_id = parse_hex_id(chip_el.attrib.get("id")) & 0xFFFFFFFF
                page_raw = (chip_el.attrib.get("page") or "256").strip().upper()
                if page_raw == "SSTB":
                    write_mode = 1
                    page_size = 1
                elif page_raw == "SSTW":
                    write_mode = 2
                    page_size = 2
                else:
                    write_mode = 0
                    page_size = parse_int(page_raw, 256) & 0xFFFF

                if cat_tag == "SPI":
                    spicmd = (chip_el.attrib.get("spicmd") or "25").strip().upper()
                    bus = {"25": 0, "45": 1, "95": 2, "KB": 5}.get(spicmd, 0)
                    addr_type = 0
                elif cat_tag == "I2C":
                    bus = 3
                    addr_type = parse_int(chip_el.attrib.get("addrtype"), 1) & 0xFF
                elif cat_tag == "MICROWIRE":
                    bus = 4
                    addr_type = parse_int(chip_el.attrib.get("addrbitlen"), 6) & 0xFF
                else:
                    continue

                serial_entries.append((
                    mfc_idx, name, bus, write_mode, addr_type, chip_id, size, page_size
                ))

    # Encode binary payload
    buf = bytearray()
    buf.extend(MAGIC)
    buf.extend(struct.pack("<H", len(mfcs)))
    for m in mfcs:
        mb = m.encode("utf-8")[:255]
        buf.append(len(mb))
        buf.extend(mb)

    buf.extend(struct.pack("<I", len(xgecu_entries)))
    total_aliases = 0
    for e in xgecu_entries:
        (
            mfc_idx, name, chip_type, protocol_id, blank_value,
            read_buf, write_buf, variant, code_size, data_size, data2_size,
            page_size, pages_per_block, chip_id, voltages, pulse_delay,
            flags, chip_info, pin_map, package_details,
        ) = e
        aliases = [a.strip() for a in name.split(",") if a.strip()]
        total_aliases += len(aliases)
        buf.extend(struct.pack("<HH", mfc_idx, len(aliases)))
        for alias in aliases:
            ab = alias.encode("utf-8")[:255]
            buf.append(len(ab))
            buf.extend(ab)
        buf.extend(struct.pack(
            "<BBBHHIIIIIIIIIIIII",
            chip_type, protocol_id, blank_value, read_buf, write_buf,
            variant, code_size, data_size, data2_size, page_size,
            pages_per_block, chip_id, voltages, pulse_delay, flags,
            chip_info, pin_map, package_details,
        ))

    buf.extend(struct.pack("<I", len(serial_entries)))
    for e in serial_entries:
        mfc_idx, name, bus, write_mode, addr_type, chip_id, size, page_size = e
        nb = name.encode("utf-8")[:255]
        buf.extend(struct.pack("<HB", mfc_idx, len(nb)))
        buf.extend(nb)
        buf.extend(struct.pack("<BBBIIH", bus, write_mode, addr_type, chip_id, size, page_size))

    compressed = zlib.compress(bytes(buf), level=9)
    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    OUT_PATH.write_bytes(compressed)

    t48_aliases = sum(
        len([a for a in e[1].split(",") if a.strip()])
        for e in xgecu_entries
        if (e[18] & 0x70000000) == 0 or (e[18] & 0x40000000) != 0
    )
    print(
        f"Built {OUT_PATH}: {len(mfcs)} manufacturers, {len(xgecu_entries)} XGecu records "
        f"({total_aliases} total aliases, {t48_aliases} T48-compatible), {len(serial_entries)} serial ICs; "
        f"raw={len(buf):,} B -> zlib={len(compressed):,} B"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
