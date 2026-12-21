// SPDX-License-Identifier: GPL-3.0-or-later
//! XGecu T48 command set. Packet layouts follow minipro `src/t48.c`.

use super::{Link, Model, SystemInfo};
use crate::{ChipParams, Error, Result};

pub mod cmd {
    pub const BEGIN_TRANS: u8 = 0x03;
    pub const END_TRANS: u8 = 0x04;
    pub const READID: u8 = 0x05;
    pub const WRITE_CODE: u8 = 0x0c;
    pub const READ_CODE: u8 = 0x0d;
    pub const ERASE: u8 = 0x0e;
    pub const READ_DATA: u8 = 0x10;
    pub const WRITE_DATA: u8 = 0x11;
    pub const PROTECT_OFF: u8 = 0x18;
    pub const PROTECT_ON: u8 = 0x19;
    pub const REQUEST_STATUS: u8 = 0x39;
}

/// Firmware version minipro was validated against (01.1.39).
pub const EXPECTED_FIRMWARE: u16 = 0x0127;

/// Status reply of command 0x39.
#[derive(Debug, Clone, Copy)]
pub struct Status {
    /// Non-zero when a verify-while-writing mismatch occurred.
    pub error: u8,
    pub address: u32,
    pub c1: u16,
    pub c2: u16,
    pub overcurrent: bool,
}

pub struct T48 {
    link: Link,
    pub info: SystemInfo,
}

fn put16(m: &mut [u8], off: usize, v: u32) {
    m[off..off + 2].copy_from_slice(&(v as u16).to_le_bytes());
}
fn put32(m: &mut [u8], off: usize, v: u32) {
    m[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// Build the 64-byte BEGIN_TRANSACTION packet (minipro `t48_begin_transaction`).
pub fn begin_packet(chip: &ChipParams, icsp: u8) -> [u8; 64] {
    let mut m = [0u8; 64];
    let v = chip.voltages;
    m[0] = cmd::BEGIN_TRANS;
    m[1] = chip.protocol_id;
    m[2] = chip.variant as u8;
    m[3] = icsp;
    put16(&mut m, 4, v);
    m[6] = chip.chip_info as u8;
    m[7] = chip.pin_map as u8;
    put16(&mut m, 8, chip.data_memory_size);
    put16(&mut m, 10, chip.page_size);
    put16(&mut m, 12, chip.pulse_delay);
    put16(&mut m, 14, chip.data_memory2_size);
    put32(&mut m, 16, chip.code_memory_size);
    m[20] = (v >> 16) as u8;
    if v & 0xf0 == 0xf0 {
        m[22] = v as u8;
    } else {
        m[21] = (v as u8) & 0x0f;
        m[22] = (v as u8) & 0xf0;
    }
    if v & 0x8000_0000 != 0 {
        m[22] = ((v >> 16) & 0x0f) as u8;
    }
    put32(&mut m, 40, chip.package_details);
    put16(&mut m, 44, chip.read_buffer_size as u32);
    put32(&mut m, 56, chip.flags);
    m
}

impl T48 {
    /// Open the first connected T48.
    pub fn open_first() -> Result<Self> {
        for info in super::list()? {
            let mut link = Link::open(&info)?;
            let si = link.system_info()?;
            match si.model {
                Model::T48 => {
                    if si.bootloader {
                        return Err(Error::Bootloader);
                    }
                    return Ok(T48 { link, info: si });
                }
                other => log::info!("skipping {} (not a T48)", other.name()),
            }
        }
        Err(Error::NoProgrammer)
    }

    pub fn begin(&mut self, chip: &ChipParams) -> Result<()> {
        self.link.send(&begin_packet(chip, 0))?;
        if self.status()?.overcurrent {
            return Err(Error::OverCurrent);
        }
        Ok(())
    }

    pub fn end(&mut self) -> Result<()> {
        let mut m = [0u8; 8];
        m[0] = cmd::END_TRANS;
        self.link.send(&m)
    }

    pub fn status(&mut self) -> Result<Status> {
        let mut m = [0u8; 8];
        m[0] = cmd::REQUEST_STATUS;
        self.link.send(&m)?;
        let r = self.link.recv(32)?;
        Ok(Status {
            error: r[0],
            c1: u16::from_le_bytes([r[2], r[3]]),
            c2: u16::from_le_bytes([r[4], r[5]]),
            address: u32::from_le_bytes([r[8], r[9], r[10], r[11]]),
            overcurrent: r[12] != 0,
        })
    }

    /// Read the chip ID. Returns (id type 1..5, id value).
    pub fn read_id(&mut self, chip: &ChipParams) -> Result<(u8, u32)> {
        let mut m = [0u8; 8];
        m[0] = cmd::READID;
        self.link.send(&m)?;
        let r = self.link.recv(32)?;
        let ty = r[0];
        let n = chip.chip_id_bytes().min(4);
        let bytes = &r[2..2 + n];
        // Types 3 and 4 are little-endian, the rest big-endian.
        let id = if ty == 3 || ty == 4 {
            bytes.iter().rev().fold(0u32, |a, &b| (a << 8) | b as u32)
        } else {
            bytes.iter().fold(0u32, |a, &b| (a << 8) | b as u32)
        };
        Ok((ty, id))
    }

    /// Read one block of code memory.
    pub fn read_code_block(&mut self, address: u32, len: usize) -> Result<Vec<u8>> {
        let mut m = [0u8; 8];
        m[0] = cmd::READ_CODE;
        put16(&mut m, 2, len as u32);
        put32(&mut m, 4, address);
        self.link.send(&m)?;
        self.link.read_payload(len)
    }

    /// Write one block of code memory (len must equal the chip's write_buffer_size).
    pub fn write_code_block(&mut self, address: u32, data: &[u8]) -> Result<()> {
        let mut m = [0u8; 8];
        m[0] = cmd::WRITE_CODE;
        put16(&mut m, 2, data.len() as u32);
        put32(&mut m, 4, address);
        self.link.send(&m)?;
        self.link.write_payload(data)
    }

    /// Chip erase (memory devices: num_fuses = 0, pld = 0).
    pub fn erase(&mut self, num_fuses: u8, pld: u8) -> Result<()> {
        let mut m = [0u8; 15];
        m[0] = cmd::ERASE;
        m[2] = num_fuses;
        m[4] = pld;
        self.link.send(&m)?;
        self.link.recv(64)?;
        Ok(())
    }

    /// Read the whole code memory, calling `progress(done, total)` per block.
    pub fn read_code(&mut self, chip: &ChipParams, mut progress: impl FnMut(usize, usize)) -> Result<Vec<u8>> {
        let total = chip.code_memory_size as usize;
        let bs = (chip.read_buffer_size as usize).min(total).max(1);
        let mut out = Vec::with_capacity(total);
        while out.len() < total {
            let addr = out.len() as u32;
            out.extend(self.read_code_block(addr, bs)?);
            if self.status()?.overcurrent {
                return Err(Error::OverCurrent);
            }
            progress(out.len().min(total), total);
        }
        out.truncate(total);
        Ok(out)
    }

    /// Write the whole code memory from `data` (padded with the blank value).
    pub fn write_code(&mut self, chip: &ChipParams, data: &[u8], mut progress: impl FnMut(usize, usize)) -> Result<()> {
        let total = chip.code_memory_size as usize;
        let bs = chip.write_buffer_size as usize;
        let mut buf = data.to_vec();
        buf.resize(total, chip.blank_value);
        for (i, block) in buf.chunks(bs).enumerate() {
            let mut b = block.to_vec();
            b.resize(bs, chip.blank_value);
            self.write_code_block((i * bs) as u32, &b)?;
            let st = self.status()?;
            if st.overcurrent {
                return Err(Error::OverCurrent);
            }
            if st.error != 0 {
                return Err(Error::Device(format!(
                    "write verify failed at 0x{:05x} (expected 0x{:02x}, got 0x{:02x})",
                    st.address, st.c1, st.c2
                )));
            }
            progress(((i + 1) * bs).min(total), total);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chip::builtin::SST27SF512_DIP28;

    #[test]
    fn begin_packet_sst27sf512() {
        let m = begin_packet(&SST27SF512_DIP28, 0);
        assert_eq!(m[0], 0x03);
        assert_eq!(m[1], 0x07); // protocol
        assert_eq!(m[2], 0x10); // variant low byte
        assert_eq!(m[7], 0x16); // pin map low byte
        assert_eq!(&m[12..14], &[0x32, 0x00]); // pulse delay
        assert_eq!(&m[16..20], &[0x00, 0x00, 0x01, 0x00]); // 64 KiB
        assert_eq!(&m[40..44], &[0x00, 0x00, 0x00, 0x1c]); // 28 pins
        assert_eq!(&m[44..46], &[0x00, 0x04]); // read buffer 0x400
        assert_eq!(&m[56..60], &[0x78, 0x00, 0x00, 0x00]); // flags
    }
}
