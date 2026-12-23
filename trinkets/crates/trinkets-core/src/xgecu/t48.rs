// SPDX-License-Identifier: GPL-3.0-or-later
//! XGecu T48 command set. Packet layouts follow minipro `src/t48.c`.

use std::{
    ops::{Deref, DerefMut},
    sync::atomic::{AtomicBool, Ordering},
};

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

/// T48 SPI clock codes for BEGIN_TRANS byte 28 (minipro `t48_spi_clock`).
pub const SPI_CLOCK_MHZ: [(u8, u8); 4] = [(0, 4), (1, 8), (2, 15), (3, 30)];
/// Default SPI clock code: 8 MHz.
pub const DEFAULT_SPI_CLOCK: u8 = 0x01;

/// Raw VCC over-current trip codes for levels 1..=9 (120..400 mA nominal),
/// as Xgpro sends them at BEGIN_TRANS offset 0x34. Level 0 = firmware default.
pub const OVC_IMAX: [u16; 10] = [0, 130, 150, 180, 200, 220, 250, 300, 335, 400];

/// Per-session settings that are not part of the chip record.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// 1 = in-circuit (ICSP) programming.
    pub icsp: u8,
    /// SPI clock code (see `SPI_CLOCK_MHZ`); only sent for SPI-clocked chips.
    pub spi_clock: u8,
    /// Over-current trip level 0..=9 (0 = firmware default).
    pub ovc_level: u8,
    /// Send PROTECT_OFF before writing chips flagged `off_protect_before`
    /// (Xgpro's "unprotect before programming", on by default there).
    pub unprotect_before_write: bool,
    /// Send PROTECT_ON after writing chips flagged `protect_after`.
    pub protect_after_write: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            icsp: 0,
            spi_clock: DEFAULT_SPI_CLOCK,
            ovc_level: 0,
            unprotect_before_write: true,
            protect_after_write: false,
        }
    }
}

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
    pub options: Options,
}

fn put16(m: &mut [u8], off: usize, v: u32) {
    m[off..off + 2].copy_from_slice(&(v as u16).to_le_bytes());
}
fn put32(m: &mut [u8], off: usize, v: u32) {
    m[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// Build the 64-byte BEGIN_TRANSACTION packet (minipro `t48_begin_transaction`).
pub fn begin_packet(chip: &ChipParams, opts: &Options) -> [u8; 64] {
    let mut m = [0u8; 64];
    let v = chip.voltages;
    m[0] = cmd::BEGIN_TRANS;
    m[1] = chip.protocol_id;
    m[2] = chip.variant as u8;
    m[3] = opts.icsp;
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
    if chip.can_adjust_clock() {
        // Byte 24 must be 1 for byte 28 to take effect.
        m[24] = 1;
        m[28] = opts.spi_clock;
    }
    put32(&mut m, 40, chip.package_details);
    put16(&mut m, 44, chip.read_buffer_size as u32);
    if opts.ovc_level != 0 {
        put16(&mut m, 0x34, OVC_IMAX[opts.ovc_level.min(9) as usize] as u32);
    }
    put32(&mut m, 56, chip.flags);
    m
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

/// Protocol address of a code-memory byte offset (word-wide chips use word
/// addresses; minipro `read_page_ram` / `write_page_ram`).
fn code_address(chip: &ChipParams, byte_offset: usize) -> u32 {
    let a = byte_offset as u32;
    if chip.word_addressed() { a >> 1 } else { a }
}

impl T48 {
    /// Open the first connected T48 in normal (non-bootloader) mode. Devices
    /// that fail to open are skipped; if no T48 is found the last such error
    /// is returned, so "device busy" is not reported as "no programmer".
    pub fn open_first() -> Result<Self> {
        let mut last_err = None;
        for dev in super::list()? {
            let opened = Link::open(&dev).and_then(|mut link| link.system_info().map(|si| (link, si)));
            let (link, si) = match opened {
                Ok(x) => x,
                Err(e) => {
                    log::warn!("skipping XGecu device: {e}");
                    last_err = Some(e);
                    continue;
                }
            };
            match si.model {
                Model::T48 if si.bootloader => last_err = Some(Error::Bootloader),
                Model::T48 => {
                    return Ok(T48 {
                        link,
                        info: si,
                        options: Options::default(),
                    });
                }
                other => log::info!("skipping {} (not a T48)", other.name()),
            }
        }
        Err(last_err.unwrap_or(Error::NoProgrammer))
    }

    /// Start a transaction (powers the ZIF socket). If the over-current check
    /// fails, END_TRANS is sent before returning so the socket is powered down.
    /// Prefer `session`, which also ends the transaction on drop.
    pub fn begin(&mut self, chip: &ChipParams) -> Result<()> {
        self.link.send(&begin_packet(chip, &self.options))?;
        let res = match self.status() {
            Ok(st) if st.overcurrent => Err(Error::OverCurrent),
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        };
        if res.is_err() {
            let _ = self.end();
        }
        res
    }

    pub fn end(&mut self) -> Result<()> {
        let mut m = [0u8; 8];
        m[0] = cmd::END_TRANS;
        self.link.send(&m)
    }

    /// Begin a transaction that is ended automatically when the returned
    /// guard is dropped (including on early return or panic). Call
    /// `Session::finish` to observe the END_TRANS result.
    pub fn session<'a>(&'a mut self, chip: &'a ChipParams) -> Result<Session<'a>> {
        self.begin(chip)?;
        Ok(Session {
            t48: self,
            chip,
            open: true,
        })
    }

    pub fn status(&mut self) -> Result<Status> {
        let mut m = [0u8; 8];
        m[0] = cmd::REQUEST_STATUS;
        self.link.send(&m)?;
        let r = self.link.recv_min(32, 13)?;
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
        let n = chip.chip_id_bytes().min(4);
        let r = self.link.recv_min(32, 2 + n)?;
        let ty = r[0];
        let bytes = &r[2..2 + n];
        // Types 3 and 4 are little-endian, the rest big-endian.
        let id = if ty == 3 || ty == 4 {
            bytes.iter().rev().fold(0u32, |a, &b| (a << 8) | b as u32)
        } else {
            bytes.iter().fold(0u32, |a, &b| (a << 8) | b as u32)
        };
        Ok((ty, id))
    }

    /// Read one block of code memory. `address` is the protocol address
    /// (word address for 16-bit chips).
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

    /// Clear the chip's write protection (command 0x18).
    pub fn protect_off(&mut self) -> Result<()> {
        let mut m = [0u8; 8];
        m[0] = cmd::PROTECT_OFF;
        self.link.send(&m)
    }

    /// Set the chip's write protection (command 0x19).
    pub fn protect_on(&mut self) -> Result<()> {
        let mut m = [0u8; 8];
        m[0] = cmd::PROTECT_ON;
        self.link.send(&m)
    }

    /// Read the whole code memory, calling `progress(done, total)` per block.
    pub fn read_code(
        &mut self,
        chip: &ChipParams,
        cancel: &AtomicBool,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        let total = chip.code_memory_size as usize;
        let bs = (chip.read_buffer_size as usize).min(total).max(1);
        let mut out = Vec::with_capacity(total);
        while out.len() < total {
            check_cancel(cancel)?;
            let len = (total - out.len()).min(bs);
            let block = self.read_code_block(code_address(chip, out.len()), len)?;
            out.extend_from_slice(&block);
            if self.status()?.overcurrent {
                return Err(Error::OverCurrent);
            }
            progress(out.len(), total);
        }
        Ok(out)
    }

    /// Write the whole code memory from `data` (padded with the blank value).
    /// Assumes the chip is already erased/unprotected; see `program`.
    pub fn write_code(
        &mut self,
        chip: &ChipParams,
        data: &[u8],
        cancel: &AtomicBool,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<()> {
        let total = chip.code_memory_size as usize;
        let bs = chip.write_buffer_size as usize;
        if bs == 0 {
            return Err(Error::BadChip(format!("{}: write_buffer_size is 0", chip.name)));
        }
        if data.len() > total {
            return Err(Error::BadChip(format!(
                "image is {} bytes, chip holds {total}",
                data.len()
            )));
        }
        let mut buf = data.to_vec();
        buf.resize(total.div_ceil(bs) * bs, chip.blank_value);
        for (i, block) in buf.chunks(bs).enumerate() {
            check_cancel(cancel)?;
            self.write_code_block(code_address(chip, i * bs), block)?;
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

    /// Full programming sequence inside an open transaction, mirroring
    /// minipro `action_write`: erase (if supported) → restart the transaction
    /// → unprotect (if flagged) → write → protect (if flagged and enabled).
    pub fn program(
        &mut self,
        chip: &ChipParams,
        data: &[u8],
        erase_first: bool,
        cancel: &AtomicBool,
        progress: impl FnMut(usize, usize),
    ) -> Result<()> {
        if erase_first && chip.can_erase() {
            check_cancel(cancel)?;
            self.erase(0, 0)?;
            // minipro: "We must reset the transaction after the erase".
            self.end()?;
            self.begin(chip)?;
        }
        if self.options.unprotect_before_write && chip.off_protect_before() {
            self.protect_off()?;
        }
        self.write_code(chip, data, cancel, progress)?;
        if self.options.protect_after_write && chip.protect_after() {
            self.protect_on()?;
        }
        Ok(())
    }
}

/// An open T48 transaction. Dereferences to `T48`; sends END_TRANS on drop.
pub struct Session<'a> {
    t48: &'a mut T48,
    chip: &'a ChipParams,
    open: bool,
}

impl Session<'_> {
    pub fn chip(&self) -> &ChipParams {
        self.chip
    }

    /// End the transaction and report whether END_TRANS succeeded.
    pub fn finish(mut self) -> Result<()> {
        self.open = false;
        self.t48.end()
    }
}

impl Deref for Session<'_> {
    type Target = T48;
    fn deref(&self) -> &T48 {
        self.t48
    }
}

impl DerefMut for Session<'_> {
    fn deref_mut(&mut self) -> &mut T48 {
        self.t48
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        if self.open {
            let _ = self.t48.end();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chip::builtin::SST27SF512_DIP28;

    #[test]
    fn begin_packet_sst27sf512() {
        let m = begin_packet(&SST27SF512_DIP28, &Options::default());
        assert_eq!(m[0], 0x03);
        assert_eq!(m[1], 0x07); // protocol
        assert_eq!(m[2], 0x10); // variant low byte
        assert_eq!(m[7], 0x16); // pin map low byte
        assert_eq!(&m[12..14], &[0x32, 0x00]); // pulse delay
        assert_eq!(&m[16..20], &[0x00, 0x00, 0x01, 0x00]); // 64 KiB
        assert_eq!(&m[24..29], &[0; 5]); // parallel chip: no SPI clock
        assert_eq!(&m[40..44], &[0x00, 0x00, 0x00, 0x1c]); // 28 pins
        assert_eq!(&m[44..46], &[0x00, 0x04]); // read buffer 0x400
        assert_eq!(&m[0x34..0x36], &[0, 0]); // OVC: firmware default
        assert_eq!(&m[56..60], &[0x78, 0x00, 0x00, 0x00]); // flags
    }

    #[test]
    fn begin_packet_spi_clock_and_ovc() {
        let mut chip = SST27SF512_DIP28.clone();
        chip.protocol_id = 0x03; // SPI 25xx
        let opts = Options {
            spi_clock: 3,
            ovc_level: 9,
            ..Options::default()
        };
        let m = begin_packet(&chip, &opts);
        assert_eq!(m[24], 1);
        assert_eq!(m[28], 3);
        assert_eq!(&m[0x34..0x36], &400u16.to_le_bytes());
    }

    #[test]
    fn word_addressing() {
        let mut chip = SST27SF512_DIP28.clone();
        assert_eq!(code_address(&chip, 0x400), 0x400);
        chip.flags |= crate::chip::flag::DATA_BUS_WIDTH;
        assert_eq!(code_address(&chip, 0x400), 0x200);
    }
}
