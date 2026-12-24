// SPDX-License-Identifier: GPL-3.0-or-later
//! Chip description, as stored in the XGecu chip database (InfoIC2Plus.dll /
//! minipro `infoic.xml`, section `INFOIC2PLUS`).
//!
//! Field meanings follow minipro `database.c::load_mem_device`.

use std::borrow::Cow;

/// Flag bits of `ChipParams::flags` (minipro `database.c`).
pub mod flag {
    pub const ERASE: u32 = 0x0000_0010;
    pub const CHIP_ID: u32 = 0x0000_0020;
    pub const DATA_MEMORY_ADDRESS: u32 = 0x0000_1000;
    /// 16-bit data bus: code memory is addressed in words, not bytes.
    pub const DATA_BUS_WIDTH: u32 = 0x0000_2000;
    pub const OFF_PROTECT_BEFORE: u32 = 0x0000_4000;
    pub const PROTECT_AFTER: u32 = 0x0000_8000;
}

/// Protocol IDs whose SPI clock the T48/T56/T76 can adjust (minipro
/// `IC2_ALG_SPI25F_1`, `IC2_ALG_AT45D`, `IC2_ALG_SPI25F_2`).
pub const SPI_CLOCK_PROTOCOLS: [u8; 3] = [0x03, 0x04, 0x0f];

/// Parallel NAND protocol (minipro `IC2_ALG_NAND`).
pub const PROTOCOL_NAND: u8 = 0x2d;

/// `chip_info` values of PIC18F / PIC18J parts (minipro
/// `PIC_INSTR_WORD_WIDTH_16_PIC18F/J`): 16-bit words, byte-addressed code.
pub const CHIP_INFO_PIC18: [u32; 2] = [0x82, 0x85];

/// Raw parameters for one chip entry. These are sent mostly verbatim to the
/// programmer in the BEGIN_TRANSACTION packet.
#[derive(Debug, Clone)]
pub struct ChipParams {
    pub name: Cow<'static, str>,
    /// 1 = memory, 2 = MCU, 3 = PLD, 4 = SRAM, 5 = logic, 6 = NAND, 7 = eMMC.
    pub chip_type: u8,
    pub protocol_id: u8,
    pub variant: u32,
    pub read_buffer_size: u16,
    pub write_buffer_size: u16,
    pub code_memory_size: u32,
    pub data_memory_size: u32,
    pub data_memory2_size: u32,
    pub page_size: u32,
    pub chip_id: u32,
    pub voltages: u32,
    pub pulse_delay: u32,
    pub flags: u32,
    pub chip_info: u32,
    pub pin_map: u32,
    pub package_details: u32,
    pub blank_value: u8,
}

impl ChipParams {
    /// Number of significant bytes in `chip_id` (minipro `get_id_bytes_count`).
    pub fn chip_id_bytes(&self) -> usize {
        match self.chip_id {
            0 => 0,
            id if id & 0xff00_0000 != 0 => 4,
            id if id & 0x00ff_0000 != 0 => 3,
            id if id & 0x0000_ff00 != 0 => 2,
            _ => 1,
        }
    }

    pub fn can_erase(&self) -> bool {
        self.flags & flag::ERASE != 0
    }

    pub fn has_chip_id(&self) -> bool {
        self.flags & flag::CHIP_ID != 0
    }

    fn is_pic18(&self) -> bool {
        CHIP_INFO_PIC18.contains(&self.chip_info)
    }

    /// Code memory is addressed in 16-bit words: block addresses are halved
    /// (minipro `data_org == MP_ORG_WORDS`, which it clears for PIC18).
    /// minipro's read path additionally skips the halving for NAND; see
    /// `t48::code_address`.
    pub fn word_addressed(&self) -> bool {
        self.flags & flag::DATA_BUS_WIDTH != 0 && !self.is_pic18()
    }

    /// Width of one data item in bytes (minipro `flags.word_size`): 2 for
    /// 16-bit-bus chips and PIC18, else 1.
    pub fn word_size(&self) -> usize {
        if self.flags & flag::DATA_BUS_WIDTH != 0 || self.is_pic18() { 2 } else { 1 }
    }

    /// The chip must be unprotected before programming.
    pub fn off_protect_before(&self) -> bool {
        self.flags & flag::OFF_PROTECT_BEFORE != 0
    }

    /// The chip can be re-protected after programming.
    pub fn protect_after(&self) -> bool {
        self.flags & flag::PROTECT_AFTER != 0
    }

    /// The programmer's SPI clock can be set for this chip.
    pub fn can_adjust_clock(&self) -> bool {
        SPI_CLOCK_PROTOCOLS.contains(&self.protocol_id)
    }
}

/// Built-in reference entry. Chips are normally looked up in the embedded
/// database (`crate::db`); this constant pins a hardware-verified record for
/// tests.
pub mod builtin {
    use std::borrow::Cow;

    use super::ChipParams;

    /// SST27SF512 @ DIP28, `INFOIC2PLUS` section of infoic.xml.
    pub const SST27SF512_DIP28: ChipParams = ChipParams {
        name: Cow::Borrowed("SST27SF512@DIP28"),
        chip_type: 1,
        protocol_id: 0x07,
        variant: 0x3110,
        read_buffer_size: 0x400,
        write_buffer_size: 0x100,
        code_memory_size: 0x10000,
        data_memory_size: 0,
        data_memory2_size: 0,
        page_size: 0,
        chip_id: 0xbfa4,
        voltages: 0x0000,
        pulse_delay: 0x0032,
        flags: 0x0000_0078,
        chip_info: 0,
        pin_map: 0xc916,
        package_details: 0x1c00_0000,
        blank_value: 0xff,
    };
}
