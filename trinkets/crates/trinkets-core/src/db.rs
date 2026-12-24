// SPDX-License-Identifier: GPL-3.0-or-later
//! Compact embedded chip database for Trinkets.
//!
//! Data attribution:
//! - XGecu `INFOIC2PLUS` entries derived from `minipro` (`infoic.xml`, GPLv3).
//! - Serial SPI / I2C / Microwire entries derived from `AsProgrammer` (`chiplist.xml`, MIT).
//! - Operational notes informed by `NeoProgrammer`.

use std::borrow::Cow;
use std::io::Read;
use std::sync::OnceLock;

use flate2::read::ZlibDecoder;

use crate::ChipParams;

const EMBEDDED_DB: &[u8] = include_bytes!("../assets/chipdb.zlib");
const MAGIC: &[u8; 8] = b"TRKDB\x01\x00\x00";

/// High-bit programmer restriction mask in `pin_map` (minipro `database.c`).
pub const T56_FLAG: u32 = 0x1000_0000;
pub const TL866II_FLAG: u32 = 0x2000_0000;
pub const T48_FLAG: u32 = 0x4000_0000;
pub const DEVICE_MASK: u32 = T56_FLAG | TL866II_FLAG | T48_FLAG;

/// Shared hardware parameters for one XGecu `INFOIC2PLUS` record.
#[derive(Debug, Clone)]
pub struct XgecuRecord {
    pub manufacturer_idx: u16,
    pub chip_type: u8,
    pub protocol_id: u8,
    pub blank_value: u8,
    pub read_buffer_size: u16,
    pub write_buffer_size: u16,
    pub variant: u32,
    pub code_memory_size: u32,
    pub data_memory_size: u32,
    pub data_memory2_size: u32,
    pub page_size: u32,
    pub pages_per_block: u32,
    pub chip_id: u32,
    pub voltages: u32,
    pub pulse_delay: u32,
    pub flags: u32,
    pub chip_info: u32,
    pub pin_map: u32,
    pub package_details: u32,
}

impl XgecuRecord {
    pub fn supports_t48(&self) -> bool {
        let mask = self.pin_map & DEVICE_MASK;
        mask == 0 || (mask & T48_FLAG) != 0
    }

    pub fn supports_tl866ii(&self) -> bool {
        let mask = self.pin_map & DEVICE_MASK;
        mask == 0 || (mask & TL866II_FLAG) != 0
    }

    pub fn supports_t56(&self) -> bool {
        let mask = self.pin_map & DEVICE_MASK;
        mask == 0 || (mask & T56_FLAG) != 0
    }

    pub fn can_erase(&self) -> bool {
        self.flags & 0x10 != 0
    }

    pub fn has_chip_id(&self) -> bool {
        self.flags & 0x20 != 0
    }

    pub fn protect_off_before(&self) -> bool {
        self.flags & 0x4000 != 0
    }

    pub fn protect_on_after(&self) -> bool {
        self.flags & 0x8000 != 0
    }

    pub fn pin_count(&self) -> u8 {
        ((self.package_details >> 24) & 0x3f) as u8
    }

    pub fn chip_type_label(&self) -> &'static str {
        match self.chip_type {
            1 => "Memory / EEPROM",
            2 => "MCU / MPU",
            3 => "PLD / CPLD",
            4 => "SRAM",
            5 => "Logic IC",
            6 => "NAND Flash",
            7 => "eMMC",
            8 => "VGA / HDMI",
            _ => "Other",
        }
    }

    /// Convert to `ChipParams` compatible with `xgecu::t48::T48`, attaching `name`.
    pub fn to_chip_params_named(&self, name: impl Into<Cow<'static, str>>) -> ChipParams {
        ChipParams {
            name: name.into(),
            chip_type: self.chip_type,
            protocol_id: self.protocol_id,
            variant: self.variant,
            read_buffer_size: self.read_buffer_size,
            write_buffer_size: self.write_buffer_size,
            code_memory_size: self.code_memory_size,
            data_memory_size: self.data_memory_size,
            data_memory2_size: self.data_memory2_size,
            page_size: self.page_size,
            chip_id: self.chip_id,
            voltages: self.voltages,
            pulse_delay: self.pulse_delay,
            flags: self.flags,
            chip_info: self.chip_info,
            pin_map: self.pin_map,
            package_details: self.package_details,
            blank_value: self.blank_value,
        }
    }

    /// Convert to `ChipParams` compatible with `xgecu::t48::T48` with an empty name.
    pub fn to_chip_params(&self) -> ChipParams {
        self.to_chip_params_named("")
    }
}

/// One searchable XGecu chip alias pointing at its parameter record.
#[derive(Debug, Clone)]
pub struct XgecuAlias {
    pub name: String,
    pub name_lower: String,
    pub record_idx: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SerialBus {
    Spi25,
    Spi45,
    Spi95,
    I2c,
    Microwire,
    SpiKb,
}

impl SerialBus {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Spi25,
            1 => Self::Spi45,
            2 => Self::Spi95,
            3 => Self::I2c,
            4 => Self::Microwire,
            5 => Self::SpiKb,
            _ => Self::Spi25,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Spi25 => "SPI 25xx Flash",
            Self::Spi45 => "SPI 45xx DataFlash",
            Self::Spi95 => "SPI 95xx EEPROM",
            Self::I2c => "I2C 24xx EEPROM",
            Self::Microwire => "Microwire 93Cxx",
            Self::SpiKb => "SPI EC (KB90xx)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpiWriteMode {
    Page,
    SstByte,
    SstWord,
}

impl SpiWriteMode {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::SstByte,
            2 => Self::SstWord,
            _ => Self::Page,
        }
    }
}

/// Serial memory entry (CH341A / SPI / I2C / Microwire).
#[derive(Debug, Clone)]
pub struct SerialChip {
    pub manufacturer_idx: u16,
    pub name: String,
    pub name_lower: String,
    pub bus: SerialBus,
    pub write_mode: SpiWriteMode,
    pub addr_type: u8,
    pub chip_id: u32,
    pub size: u32,
    pub page_size: u16,
}

/// Unified selected chip entry usable across both CLI and GUI.
#[derive(Debug, Clone)]
pub enum ChipEntry {
    Xgecu {
        name: String,
        manufacturer: String,
        record: XgecuRecord,
    },
    Serial {
        manufacturer: String,
        chip: SerialChip,
    },
}

impl ChipEntry {
    pub fn name(&self) -> &str {
        match self {
            Self::Xgecu { name, .. } => name,
            Self::Serial { chip, .. } => &chip.name,
        }
    }

    pub fn manufacturer(&self) -> &str {
        match self {
            Self::Xgecu { manufacturer, .. } => manufacturer,
            Self::Serial { manufacturer, .. } => manufacturer,
        }
    }

    pub fn capacity_bytes(&self) -> usize {
        match self {
            Self::Xgecu { record, .. } => record.code_memory_size as usize,
            Self::Serial { chip, .. } => chip.size as usize,
        }
    }

    pub fn chip_id(&self) -> u32 {
        match self {
            Self::Xgecu { record, .. } => record.chip_id,
            Self::Serial { chip, .. } => chip.chip_id,
        }
    }

    pub fn blank_value(&self) -> u8 {
        match self {
            Self::Xgecu { record, .. } => record.blank_value,
            Self::Serial { .. } => 0xff,
        }
    }

    pub fn has_chip_id(&self) -> bool {
        match self {
            Self::Xgecu { record, .. } => record.has_chip_id(),
            Self::Serial { chip, .. } => chip.bus == SerialBus::Spi25 && chip.chip_id != 0,
        }
    }

    pub fn can_erase(&self) -> bool {
        match self {
            Self::Xgecu { record, .. } => record.can_erase(),
            // Keep in sync with Ch341a::erase_chip (SPI 25xx chip erase & I2C 0xFF fill).
            Self::Serial { chip, .. } => matches!(chip.bus, SerialBus::Spi25 | SerialBus::I2c),
        }
    }

    pub fn family_label(&self) -> &'static str {
        match self {
            Self::Xgecu { record, .. } => record.chip_type_label(),
            Self::Serial { chip, .. } => chip.bus.label(),
        }
    }

    pub fn backend_label(&self) -> &'static str {
        match self {
            Self::Xgecu { .. } => "XGecu",
            Self::Serial { .. } => "CH341A / Serial",
        }
    }
}

/// Filter applied when searching the embedded chip database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipFilter {
    All,
    T48,
    Ch341a,
    XgecuAll,
}

/// Lightweight handle to a search match inside `ChipDatabase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipRef {
    XgecuAlias(usize),
    Serial(usize),
}

pub struct ChipDatabase {
    pub manufacturers: Vec<String>,
    pub manufacturers_lower: Vec<String>,
    pub xgecu_records: Vec<XgecuRecord>,
    pub xgecu_aliases: Vec<XgecuAlias>,
    pub serial_chips: Vec<SerialChip>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], &'static str> {
        if self.pos + n > self.data.len() {
            return Err("unexpected EOF in chip database");
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, &'static str> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, &'static str> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, &'static str> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn str_u8(&mut self) -> Result<String, &'static str> {
        let len = self.u8()? as usize;
        let b = self.take(len)?;
        Ok(String::from_utf8_lossy(b).into_owned())
    }
}

static GLOBAL_DB: OnceLock<ChipDatabase> = OnceLock::new();

impl ChipDatabase {
    /// Load (or return cached) embedded chip database.
    pub fn global() -> &'static Self {
        GLOBAL_DB.get_or_init(|| {
            Self::from_zlib(EMBEDDED_DB).expect("embedded chipdb.zlib must be valid")
        })
    }

    /// Decode a zlib-compressed `TRKDB` blob.
    pub fn from_zlib(compressed: &[u8]) -> Result<Self, String> {
        let mut decoder = ZlibDecoder::new(compressed);
        let mut raw = Vec::with_capacity(1_400_000);
        decoder
            .read_to_end(&mut raw)
            .map_err(|e| format!("zlib decode failed: {e}"))?;
        Self::from_raw(&raw).map_err(str::to_string)
    }

    fn from_raw(raw: &[u8]) -> Result<Self, &'static str> {
        let mut r = Reader::new(raw);
        let magic = r.take(8)?;
        if magic != MAGIC {
            return Err("invalid chip database magic");
        }

        let mfc_count = r.u16()? as usize;
        let mut manufacturers = Vec::with_capacity(mfc_count);
        let mut manufacturers_lower = Vec::with_capacity(mfc_count);
        for _ in 0..mfc_count {
            let s = r.str_u8()?;
            manufacturers_lower.push(s.to_ascii_lowercase());
            manufacturers.push(s);
        }

        let xgecu_count = r.u32()? as usize;
        let mut xgecu_records = Vec::with_capacity(xgecu_count);
        let mut xgecu_aliases = Vec::with_capacity(xgecu_count * 3);
        for rec_idx in 0..xgecu_count {
            let manufacturer_idx = r.u16()?;
            let alias_count = r.u16()? as usize;
            for _ in 0..alias_count {
                let name = r.str_u8()?;
                let name_lower = name.to_ascii_lowercase();
                xgecu_aliases.push(XgecuAlias {
                    name,
                    name_lower,
                    record_idx: rec_idx as u32,
                });
            }
            let chip_type = r.u8()?;
            let protocol_id = r.u8()?;
            let blank_value = r.u8()?;
            let read_buffer_size = r.u16()?;
            let write_buffer_size = r.u16()?;
            let variant = r.u32()?;
            let code_memory_size = r.u32()?;
            let data_memory_size = r.u32()?;
            let data_memory2_size = r.u32()?;
            let page_size = r.u32()?;
            let pages_per_block = r.u32()?;
            let chip_id = r.u32()?;
            let voltages = r.u32()?;
            let pulse_delay = r.u32()?;
            let flags = r.u32()?;
            let chip_info = r.u32()?;
            let pin_map = r.u32()?;
            let package_details = r.u32()?;
            xgecu_records.push(XgecuRecord {
                manufacturer_idx,
                chip_type,
                protocol_id,
                blank_value,
                read_buffer_size,
                write_buffer_size,
                variant,
                code_memory_size,
                data_memory_size,
                data_memory2_size,
                page_size,
                pages_per_block,
                chip_id,
                voltages,
                pulse_delay,
                flags,
                chip_info,
                pin_map,
                package_details,
            });
        }

        let serial_count = r.u32()? as usize;
        let mut serial_chips = Vec::with_capacity(serial_count);
        for _ in 0..serial_count {
            let manufacturer_idx = r.u16()?;
            let name = r.str_u8()?;
            let name_lower = name.to_ascii_lowercase();
            let bus = SerialBus::from_u8(r.u8()?);
            let write_mode = SpiWriteMode::from_u8(r.u8()?);
            let addr_type = r.u8()?;
            let chip_id = r.u32()?;
            let size = r.u32()?;
            let page_size = r.u16()?;
            serial_chips.push(SerialChip {
                manufacturer_idx,
                name,
                name_lower,
                bus,
                write_mode,
                addr_type,
                chip_id,
                size,
                page_size,
            });
        }

        Ok(Self {
            manufacturers,
            manufacturers_lower,
            xgecu_records,
            xgecu_aliases,
            serial_chips,
        })
    }

    pub fn manufacturer_name(&self, idx: u16) -> &str {
        self.manufacturers
            .get(idx as usize)
            .map(String::as_str)
            .unwrap_or("UNKNOWN")
    }

    pub fn t48_alias_count(&self) -> usize {
        self.xgecu_aliases
            .iter()
            .filter(|a| self.xgecu_records[a.record_idx as usize].supports_t48())
            .count()
    }

    pub fn resolve(&self, r: ChipRef) -> ChipEntry {
        match r {
            ChipRef::XgecuAlias(i) => {
                let alias = &self.xgecu_aliases[i];
                let record = self.xgecu_records[alias.record_idx as usize].clone();
                let manufacturer = self.manufacturer_name(record.manufacturer_idx).to_string();
                ChipEntry::Xgecu {
                    name: alias.name.clone(),
                    manufacturer,
                    record,
                }
            }
            ChipRef::Serial(i) => {
                let chip = self.serial_chips[i].clone();
                let manufacturer = self.manufacturer_name(chip.manufacturer_idx).to_string();
                ChipEntry::Serial { manufacturer, chip }
            }
        }
    }

    /// Multi-token case-insensitive search (space or `*`-separated tokens, e.g. `"25q64 winbond"`).
    pub fn search(&self, query: &str, filter: ChipFilter, limit: usize) -> Vec<ChipRef> {
        let tokens: Vec<String> = query
            .split(|c: char| c.is_whitespace() || c == '*')
            .filter(|t| !t.is_empty())
            .map(|t| t.to_ascii_lowercase())
            .collect();

        let mut results = Vec::with_capacity(limit.min(256));

        let include_xgecu = matches!(filter, ChipFilter::All | ChipFilter::T48 | ChipFilter::XgecuAll);
        let include_serial = matches!(filter, ChipFilter::All | ChipFilter::Ch341a);

        if include_xgecu {
            for (i, alias) in self.xgecu_aliases.iter().enumerate() {
                if results.len() >= limit {
                    return results;
                }
                let rec = &self.xgecu_records[alias.record_idx as usize];
                if filter == ChipFilter::T48 && !rec.supports_t48() {
                    continue;
                }
                let mfc_lower = &self.manufacturers_lower[rec.manufacturer_idx as usize];
                if tokens
                    .iter()
                    .all(|t| alias.name_lower.contains(t.as_str()) || mfc_lower.contains(t.as_str()))
                {
                    results.push(ChipRef::XgecuAlias(i));
                }
            }
        }

        if include_serial {
            for (i, sc) in self.serial_chips.iter().enumerate() {
                if results.len() >= limit {
                    return results;
                }
                let mfc_lower = &self.manufacturers_lower[sc.manufacturer_idx as usize];
                if tokens
                    .iter()
                    .all(|t| sc.name_lower.contains(t.as_str()) || mfc_lower.contains(t.as_str()))
                {
                    results.push(ChipRef::Serial(i));
                }
            }
        }

        results
    }

    /// Exact or prefix lookup for an XGecu chip (e.g. `"SST27SF512"` or `"SST27SF512@DIP28"`).
    pub fn find_xgecu(&self, name: &str) -> Option<ChipEntry> {
        let target = name.trim().to_ascii_lowercase();
        // Prefer exact match first.
        if let Some((i, _)) = self
            .xgecu_aliases
            .iter()
            .enumerate()
            .find(|(_, a)| a.name_lower == target)
        {
            return Some(self.resolve(ChipRef::XgecuAlias(i)));
        }
        // Fallback: base part number before '@'.
        self.xgecu_aliases
            .iter()
            .enumerate()
            .find(|(_, a)| {
                a.name_lower
                    .split('@')
                    .next()
                    .is_some_and(|base| base == target)
            })
            .map(|(i, _)| self.resolve(ChipRef::XgecuAlias(i)))
    }

    /// Look up serial SPI chips matching a 24-bit JEDEC / RDID code.
    pub fn find_serial_by_id(&self, chip_id: u32) -> Vec<ChipEntry> {
        if chip_id == 0 || chip_id == 0x00ff_ffff || chip_id == 0xffff_ffff {
            return Vec::new();
        }
        self.serial_chips
            .iter()
            .enumerate()
            .filter(|(_, c)| c.chip_id == chip_id)
            .map(|(i, _)| self.resolve(ChipRef::Serial(i)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chip::builtin::SST27SF512_DIP28;

    #[test]
    fn embedded_db_loads_and_matches_sst27sf512() {
        let db = ChipDatabase::global();
        assert!(db.xgecu_aliases.len() > 30_000);
        assert!(db.t48_alias_count() > 29_000);
        assert!(db.serial_chips.len() > 900);

        let entry = db.find_xgecu("SST27SF512@DIP28").expect("SST27SF512 must exist");
        let ChipEntry::Xgecu { record, .. } = entry else {
            panic!("expected Xgecu entry");
        };
        assert!(record.supports_t48());
        let p = record.to_chip_params();
        assert_eq!(p.protocol_id, SST27SF512_DIP28.protocol_id);
        assert_eq!(p.variant, SST27SF512_DIP28.variant);
        assert_eq!(p.read_buffer_size, SST27SF512_DIP28.read_buffer_size);
        assert_eq!(p.write_buffer_size, SST27SF512_DIP28.write_buffer_size);
        assert_eq!(p.code_memory_size, SST27SF512_DIP28.code_memory_size);
        assert_eq!(p.chip_id, SST27SF512_DIP28.chip_id);
        assert_eq!(p.pulse_delay, SST27SF512_DIP28.pulse_delay);
        assert_eq!(p.flags, SST27SF512_DIP28.flags);
        assert_eq!(p.pin_map, SST27SF512_DIP28.pin_map);
        assert_eq!(p.package_details, SST27SF512_DIP28.package_details);
    }

    #[test]
    fn search_and_serial_lookup() {
        let db = ChipDatabase::global();
        let hits = db.search("w25q64 winbond", ChipFilter::Ch341a, 20);
        assert!(!hits.is_empty(), "expected Winbond W25Q64 serial entries");

        // W25Q64 JEDEC ID 0xEF4017
        let by_id = db.find_serial_by_id(0xef4017);
        assert!(
            by_id.iter().any(|c| c.name().contains("W25Q64")),
            "expected W25Q64 for JEDEC 0xEF4017"
        );

        let i2c_hits = db.search("24c256", ChipFilter::Ch341a, 10);
        assert!(!i2c_hits.is_empty(), "expected 24C256 I2C entry");
    }
}
