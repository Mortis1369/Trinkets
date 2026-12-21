// SPDX-License-Identifier: GPL-3.0-or-later
//! Chip description, as stored in the XGecu chip database (InfoIC2Plus.dll /
//! minipro `infoic.xml`, section `INFOIC2PLUS`).
//!
//! Field meanings follow minipro `database.c::load_mem_device`.

/// Raw parameters for one chip entry. These are sent mostly verbatim to the
/// programmer in the BEGIN_TRANSACTION packet.
#[derive(Debug, Clone)]
pub struct ChipParams {
    pub name: &'static str,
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
        self.flags & 0x10 != 0
    }

    pub fn has_chip_id(&self) -> bool {
        self.flags & 0x20 != 0
    }
}

/// Built-in entries used for bring-up until the full database loader lands.
pub mod builtin {
    use super::ChipParams;

    /// SST27SF512 @ DIP28, `INFOIC2PLUS` section of infoic.xml.
    pub const SST27SF512_DIP28: ChipParams = ChipParams {
        name: "SST27SF512@DIP28",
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

    pub fn find(name: &str) -> Option<&'static ChipParams> {
        [&SST27SF512_DIP28]
            .into_iter()
            .find(|c| c.name.eq_ignore_ascii_case(name) || c.name.split('@').next().is_some_and(|n| n.eq_ignore_ascii_case(name)))
    }
}
