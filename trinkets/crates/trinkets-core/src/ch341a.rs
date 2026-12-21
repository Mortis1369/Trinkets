// SPDX-License-Identifier: GPL-3.0-or-later
//! WCH CH341A / CH341B USB programmer driver (EPP/MEM/SPI/I2C mode, VID 0x1A86 / PID 0x5512).
//!
//! Protocol derived from AsProgrammer (MIT, `ch341dll.pas`, `ch341hw.pas`,
//! `spi25.pas`, `i2c.pas`) and NeoProgrammer robustness notes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use nusb::{
    MaybeFuture,
    transfer::{Buffer, Bulk, ControlIn, ControlType, In, Out, Recipient},
};

use crate::{
    Error, Result,
    db::{SerialBus, SerialChip, SpiWriteMode},
};

pub const VID: u16 = 0x1a86;
pub const PID: u16 = 0x5512;

const EP_OUT: u8 = 0x02;
const EP_IN: u8 = 0x82;
const PACKET_LEN: usize = 32;
const SPI_MAX_CHUNK: usize = PACKET_LEN - 1; // 31 bytes per 0xA8 packet

const CMD_SPI_STREAM: u8 = 0xa8;
const CMD_I2C_STREAM: u8 = 0xaa;
const CMD_UIO_STREAM: u8 = 0xab;

const I2C_STM_END: u8 = 0x00;
const I2C_STM_SET: u8 = 0x60;
const I2C_STM_STA: u8 = 0x74;
const I2C_STM_STO: u8 = 0x75;
const I2C_STM_OUT: u8 = 0x80;
const I2C_STM_IN: u8 = 0xc0;

const UIO_STM_END: u8 = 0x20;
const UIO_STM_DIR: u8 = 0x40;
const UIO_STM_OUT: u8 = 0x80;

/// D5 (MOSI) | D3 (SCK) | D0 (CS0) as outputs.
const SPI_DIR_MASK: u8 = 0x29;
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// List connected CH341A/B programmers in EPP/MEM/SPI/I2C mode.
pub fn list() -> Result<Vec<nusb::DeviceInfo>> {
    Ok(nusb::list_devices()
        .wait()?
        .filter(|d| d.vendor_id() == VID && d.product_id() == PID)
        .collect())
}

/// Build a UIO stream packet to drive SPI CS0 (`assert_cs = true` -> D0 low).
pub fn uio_cs_packet(assert_cs: bool) -> [u8; 4] {
    let out_bits = if assert_cs { 0x00 } else { 0x01 };
    [
        CMD_UIO_STREAM,
        UIO_STM_OUT | out_bits,
        UIO_STM_DIR | SPI_DIR_MASK,
        UIO_STM_END,
    ]
}

/// Build a UIO stream packet that tri-states D5..D0 safely on deinit.
pub fn uio_tristate_packet() -> [u8; 4] {
    [CMD_UIO_STREAM, UIO_STM_DIR, UIO_STM_OUT, UIO_STM_END]
}

/// Encode up to 31 MSB-first SPI bytes into a CH341A `CMD_SPI_STREAM` packet.
/// CH341A hardware shifts each byte LSB-first, so every byte is bit-reversed.
pub fn encode_spi_packet(tx: &[u8]) -> Vec<u8> {
    assert!(!tx.is_empty() && tx.len() <= SPI_MAX_CHUNK);
    let mut pkt = Vec::with_capacity(tx.len() + 1);
    pkt.push(CMD_SPI_STREAM);
    pkt.extend(tx.iter().map(|b| b.reverse_bits()));
    pkt
}

/// Decode CH341A SPI response bytes back to MSB-first order.
pub fn decode_spi_bytes(rx: &[u8]) -> Vec<u8> {
    rx.iter().map(|b| b.reverse_bits()).collect()
}

/// Encode 24xx I2C EEPROM device byte (8-bit write address) + word address bytes.
pub fn encode_i2c_address(base_dev_addr: u8, addr_type: u8, addr: u32) -> (u8, Vec<u8>) {
    let mut dev = base_dev_addr & 0xfe;
    match addr_type {
        0 => (((addr as u8) << 1) & 0xfe, Vec::new()),
        1 => (dev, vec![addr as u8]),
        2 => {
            dev |= (((addr >> 8) as u8) & 0x01) << 1;
            (dev, vec![addr as u8])
        }
        3 => {
            dev |= (((addr >> 8) as u8) & 0x03) << 1;
            (dev, vec![addr as u8])
        }
        4 => {
            dev |= (((addr >> 8) as u8) & 0x07) << 1;
            (dev, vec![addr as u8])
        }
        5 => (dev, vec![(addr >> 8) as u8, addr as u8]),
        6 => {
            dev |= (((addr >> 16) as u8) & 0x01) << 1;
            (dev, vec![(addr >> 8) as u8, addr as u8])
        }
        _ => (dev, vec![(addr >> 8) as u8, addr as u8]),
    }
}

pub struct Ch341a {
    ep_out: nusb::Endpoint<Bulk, Out>,
    ep_in: nusb::Endpoint<Bulk, In>,
    iface: nusb::Interface,
    pub ic_version: u8,
}

impl Ch341a {
    pub fn open(info: &nusb::DeviceInfo) -> Result<Self> {
        let dev = info.open().wait()?;
        let iface = dev.claim_interface(0).wait()?;
        let ep_out = iface.endpoint::<Bulk, Out>(EP_OUT)?;
        let ep_in = iface.endpoint::<Bulk, In>(EP_IN)?;

        // Query chip IC version via vendor control IN 0x5F (0x30 = CH341A).
        let ver_res = iface
            .control_in(
                ControlIn {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Device,
                    request: 0x5f,
                    value: 0,
                    index: 0,
                    length: 2,
                },
                IO_TIMEOUT,
            )
            .wait();
        let ic_version = ver_res
            .ok()
            .and_then(|v| v.first().copied())
            .unwrap_or(0x30);

        Ok(Self {
            ep_out,
            ep_in,
            iface,
            ic_version,
        })
    }

    pub fn open_first() -> Result<Self> {
        let devs = list()?;
        let first = devs.first().ok_or(Error::NoProgrammer)?;
        Self::open(first)
    }

    fn bulk_write(&mut self, data: &[u8]) -> Result<()> {
        let c = self
            .ep_out
            .transfer_blocking(Buffer::from(data.to_vec()), IO_TIMEOUT);
        let n = c.actual_len;
        c.status?;
        if n != data.len() {
            return Err(Error::Short {
                expected: data.len(),
                got: n,
            });
        }
        Ok(())
    }

    fn bulk_read(&mut self, len: usize) -> Result<Vec<u8>> {
        let mps = self.ep_in.max_packet_size().max(PACKET_LEN);
        let req = len.div_ceil(mps).max(1) * mps;
        let c = self.ep_in.transfer_blocking(Buffer::new(req), IO_TIMEOUT);
        c.status?;
        let mut v = c.buffer.into_vec();
        if v.len() < len {
            return Err(Error::Short {
                expected: len,
                got: v.len(),
            });
        }
        v.truncate(len);
        Ok(v)
    }

    /// Configure CH341A stream mode (`speed_bits`: 0=20kHz, 1=100kHz, 2=400kHz, 3=750kHz).
    pub fn set_stream_mode(&mut self, speed_bits: u8) -> Result<()> {
        let pkt = [CMD_I2C_STREAM, I2C_STM_SET | (speed_bits & 0x07), I2C_STM_END];
        self.bulk_write(&pkt)
    }

    pub fn spi_init(&mut self) -> Result<()> {
        self.set_stream_mode(0x01)?;
        self.bulk_write(&uio_cs_packet(false))
    }

    pub fn deinit_pins(&mut self) -> Result<()> {
        self.bulk_write(&uio_tristate_packet())
    }

    /// Full-duplex SPI transaction: asserts CS0 low, streams `tx`, deasserts CS0 high.
    pub fn spi_transfer(&mut self, tx: &[u8]) -> Result<Vec<u8>> {
        self.bulk_write(&uio_cs_packet(true))?;
        let res = self.spi_transfer_raw(tx);
        let _ = self.bulk_write(&uio_cs_packet(false));
        res
    }

    fn spi_transfer_raw(&mut self, tx: &[u8]) -> Result<Vec<u8>> {
        let mut rx = Vec::with_capacity(tx.len());
        for chunk in tx.chunks(SPI_MAX_CHUNK) {
            let pkt = encode_spi_packet(chunk);
            self.bulk_write(&pkt)?;
            let raw = self.bulk_read(chunk.len())?;
            rx.extend(raw.into_iter().map(u8::reverse_bits));
        }
        Ok(rx)
    }

    /// Send an SPI command header followed by reading `read_len` bytes in one CS cycle.
    pub fn spi_cmd_read(&mut self, cmd: &[u8], read_len: usize) -> Result<Vec<u8>> {
        self.bulk_write(&uio_cs_packet(true))?;
        let res = (|| -> Result<Vec<u8>> {
            let _ = self.spi_transfer_raw(cmd)?;
            let mut out = Vec::with_capacity(read_len);
            let dummy = [0xffu8; SPI_MAX_CHUNK];
            let mut rem = read_len;
            while rem > 0 {
                let n = rem.min(SPI_MAX_CHUNK);
                out.extend(self.spi_transfer_raw(&dummy[..n])?);
                rem -= n;
            }
            Ok(out)
        })();
        let _ = self.bulk_write(&uio_cs_packet(false));
        res
    }

    /// Send an SPI command header followed by `payload` bytes in one CS cycle.
    pub fn spi_cmd_write(&mut self, cmd: &[u8], payload: &[u8]) -> Result<()> {
        self.bulk_write(&uio_cs_packet(true))?;
        let res = (|| -> Result<()> {
            let _ = self.spi_transfer_raw(cmd)?;
            if !payload.is_empty() {
                let _ = self.spi_transfer_raw(payload)?;
            }
            Ok(())
        })();
        let _ = self.bulk_write(&uio_cs_packet(false));
        res
    }

    /// Read SPI 25-series JEDEC ID (`0x9F`).
    pub fn spi25_read_jedec_id(&mut self) -> Result<u32> {
        let b = self.spi_cmd_read(&[0x9f], 3)?;
        let id = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32);
        Ok(id)
    }

    pub fn spi25_read_sr(&mut self) -> Result<u8> {
        let b = self.spi_cmd_read(&[0x05], 1)?;
        Ok(b[0])
    }

    pub fn spi25_wren(&mut self) -> Result<()> {
        let _ = self.spi_transfer(&[0x06])?;
        Ok(())
    }

    pub fn spi25_unlock(&mut self) -> Result<()> {
        self.spi25_wren()?;
        let _ = self.spi_transfer(&[0x50])?;
        let _ = self.spi_transfer(&[0x01, 0x00])?;
        thread::sleep(Duration::from_millis(10));
        Ok(())
    }

    fn spi25_wait_ready(&mut self, cancel: &AtomicBool, poll_ms: u64) -> Result<()> {
        let mut consecutive_err = 0u8;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Device("operation cancelled".into()));
            }
            match self.spi25_read_sr() {
                Ok(sr) => {
                    consecutive_err = 0;
                    if sr & 0x01 == 0 {
                        return Ok(());
                    }
                }
                Err(e) => {
                    consecutive_err += 1;
                    if consecutive_err >= 3 {
                        return Err(e);
                    }
                }
            }
            if poll_ms > 0 {
                thread::sleep(Duration::from_millis(poll_ms));
            }
        }
    }

    pub fn spi25_erase(&mut self, cancel: &AtomicBool) -> Result<()> {
        self.spi25_unlock()?;
        self.spi25_wren()?;
        let started = Instant::now();
        let _ = self.spi_transfer(&[0xc7])?;
        self.spi25_wait_ready(cancel, 100)?;
        if started.elapsed() < Duration::from_millis(200) {
            // Legacy SST fallback opcode 0x60
            self.spi25_wren()?;
            let _ = self.spi_transfer(&[0x60])?;
            self.spi25_wait_ready(cancel, 100)?;
        }
        Ok(())
    }

    pub fn spi25_read(
        &mut self,
        chip: &SerialChip,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        let total = chip.size as usize;
        let use_4b = total > 0x0100_0000;
        let block = 4096usize;
        let mut out = Vec::with_capacity(total);
        while out.len() < total {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Device("operation cancelled".into()));
            }
            let addr = out.len() as u32;
            let len = (total - out.len()).min(block);
            let cmd = if use_4b {
                vec![0x13, (addr >> 24) as u8, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8]
            } else {
                vec![0x03, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8]
            };
            out.extend(self.spi_cmd_read(&cmd, len)?);
            progress(out.len(), total);
        }
        Ok(out)
    }

    pub fn spi25_write(
        &mut self,
        chip: &SerialChip,
        data: &[u8],
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        let total = chip.size as usize;
        let page = (chip.page_size as usize).max(1);
        let use_4b = total > 0x0100_0000;
        let mut buf = data.to_vec();
        buf.resize(total, 0xff);

        self.spi25_unlock()?;

        match chip.write_mode {
            SpiWriteMode::Page => {
                let mut offset = 0usize;
                while offset < total {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(Error::Device("operation cancelled".into()));
                    }
                    let end = (offset + page).min(total);
                    let slice = &buf[offset..end];
                    // Skip all-0xFF pages after erase for speed.
                    if slice.iter().any(|&b| b != 0xff) {
                        self.spi25_wren()?;
                        let addr = offset as u32;
                        let cmd = if use_4b {
                            vec![
                                0x12,
                                (addr >> 24) as u8,
                                (addr >> 16) as u8,
                                (addr >> 8) as u8,
                                addr as u8,
                            ]
                        } else {
                            vec![0x02, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8]
                        };
                        self.spi_cmd_write(&cmd, slice)?;
                        self.spi25_wait_ready(cancel, 1)?;
                    }
                    offset = end;
                    progress(offset, total);
                }
            }
            SpiWriteMode::SstByte | SpiWriteMode::SstWord => {
                let step = if chip.write_mode == SpiWriteMode::SstWord { 2 } else { 1 };
                for (i, chunk) in buf.chunks(step).enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(Error::Device("operation cancelled".into()));
                    }
                    let addr = (i * step) as u32;
                    self.spi25_wren()?;
                    let cmd = [0x02, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8];
                    self.spi_cmd_write(&cmd, chunk)?;
                    self.spi25_wait_ready(cancel, 0)?;
                    if i % 64 == 0 || (i + 1) * step >= total {
                        progress(((i + 1) * step).min(total), total);
                    }
                }
            }
        }
        Ok(())
    }

    // --- I2C 24xx EEPROM support ---

    fn i2c_wait_ack(&mut self, dev_write_addr: u8, cancel: &AtomicBool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Device("operation cancelled".into()));
            }
            let pkt = [
                CMD_I2C_STREAM,
                I2C_STM_STA,
                I2C_STM_OUT,
                dev_write_addr,
                I2C_STM_STO,
                I2C_STM_END,
            ];
            self.bulk_write(&pkt)?;
            let ack = self.bulk_read(1)?;
            if ack[0] & 0x80 == 0 {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(2));
        }
        Err(Error::Device("I2C EEPROM write ACK timeout".into()))
    }

    pub fn i2c_read(
        &mut self,
        chip: &SerialChip,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        self.set_stream_mode(0x01)?;
        let total = chip.size as usize;
        let mut out = Vec::with_capacity(total);
        let mut addr = 0u32;
        while out.len() < total {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Device("operation cancelled".into()));
            }
            let chunk = (total - out.len()).min(24);
            let (dev_w, addr_bytes) = encode_i2c_address(0xa0, chip.addr_type, addr);
            let mut pkt = Vec::with_capacity(PACKET_LEN);
            pkt.push(CMD_I2C_STREAM);
            pkt.push(I2C_STM_STA);
            pkt.push(I2C_STM_OUT | (1 + addr_bytes.len() as u8));
            pkt.push(dev_w);
            pkt.extend_from_slice(&addr_bytes);
            pkt.push(I2C_STM_STA);
            pkt.push(I2C_STM_OUT | 1);
            pkt.push(dev_w | 0x01);
            if chunk > 1 {
                pkt.push(I2C_STM_IN | ((chunk - 1) as u8));
            }
            pkt.push(I2C_STM_IN); // final byte with NACK
            pkt.push(I2C_STM_STO);
            pkt.push(I2C_STM_END);
            self.bulk_write(&pkt)?;
            let data = self.bulk_read(chunk)?;
            out.extend_from_slice(&data);
            addr += chunk as u32;
            progress(out.len(), total);
        }
        Ok(out)
    }

    pub fn i2c_write(
        &mut self,
        chip: &SerialChip,
        data: &[u8],
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        self.set_stream_mode(0x01)?;
        let total = chip.size as usize;
        let page = (chip.page_size as usize).clamp(1, 24);
        let mut buf = data.to_vec();
        buf.resize(total, 0xff);

        let mut offset = 0usize;
        while offset < total {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Device("operation cancelled".into()));
            }
            let end = (offset + page).min(total);
            let slice = &buf[offset..end];
            let (dev_w, addr_bytes) = encode_i2c_address(0xa0, chip.addr_type, offset as u32);
            let mut pkt = Vec::with_capacity(PACKET_LEN);
            pkt.push(CMD_I2C_STREAM);
            pkt.push(I2C_STM_STA);
            pkt.push(I2C_STM_OUT | (1 + addr_bytes.len() + slice.len()) as u8);
            pkt.push(dev_w);
            pkt.extend_from_slice(&addr_bytes);
            pkt.extend_from_slice(slice);
            pkt.push(I2C_STM_STO);
            pkt.push(I2C_STM_END);
            self.bulk_write(&pkt)?;
            self.i2c_wait_ack(dev_w, cancel)?;
            offset = end;
            progress(offset, total);
        }
        Ok(())
    }

    /// Dispatch a high-level serial chip read.
    pub fn read_chip(
        &mut self,
        chip: &SerialChip,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        match chip.bus {
            SerialBus::Spi25 => {
                self.spi_init()?;
                let r = self.spi25_read(chip, cancel, progress);
                let _ = self.deinit_pins();
                r
            }
            SerialBus::I2c => self.i2c_read(chip, cancel, progress),
            other => Err(Error::Device(format!(
                "CH341A bus '{}' read is not yet implemented",
                other.label()
            ))),
        }
    }

    /// Dispatch a high-level serial chip write.
    pub fn write_chip(
        &mut self,
        chip: &SerialChip,
        data: &[u8],
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        match chip.bus {
            SerialBus::Spi25 => {
                self.spi_init()?;
                let r = self.spi25_write(chip, data, cancel, progress);
                let _ = self.deinit_pins();
                r
            }
            SerialBus::I2c => self.i2c_write(chip, data, cancel, progress),
            other => Err(Error::Device(format!(
                "CH341A bus '{}' write is not yet implemented",
                other.label()
            ))),
        }
    }

    /// Dispatch a high-level serial chip erase.
    pub fn erase_chip(&mut self, chip: &SerialChip, cancel: &AtomicBool) -> Result<()> {
        match chip.bus {
            SerialBus::Spi25 => {
                self.spi_init()?;
                let r = self.spi25_erase(cancel);
                let _ = self.deinit_pins();
                r
            }
            SerialBus::I2c => {
                let blank = vec![0xffu8; chip.size as usize];
                let mut noop = |_, _| {};
                self.i2c_write(chip, &blank, cancel, &mut noop)
            }
            other => Err(Error::Device(format!(
                "CH341A bus '{}' erase is not yet implemented",
                other.label()
            ))),
        }
    }

    pub fn interface_ref(&self) -> &nusb::Interface {
        &self.iface
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spi_packet_bit_reversal_roundtrip() {
        let cmd = [0x9f, 0x03, 0xa5, 0x01];
        let pkt = encode_spi_packet(&cmd);
        assert_eq!(pkt[0], CMD_SPI_STREAM);
        assert_eq!(pkt[1], 0x9fu8.reverse_bits());
        assert_eq!(pkt[2], 0x03u8.reverse_bits());
        assert_eq!(decode_spi_bytes(&pkt[1..]), cmd);
    }

    #[test]
    fn uio_cs_packets_match_ch341_pins() {
        assert_eq!(uio_cs_packet(true), [0xab, 0x80, 0x69, 0x20]);
        assert_eq!(uio_cs_packet(false), [0xab, 0x81, 0x69, 0x20]);
        assert_eq!(uio_tristate_packet(), [0xab, 0x40, 0x80, 0x20]);
    }

    #[test]
    fn i2c_address_encoding_variants() {
        // 24C02 (addrtype 1): 1-byte word address
        assert_eq!(encode_i2c_address(0xa0, 1, 0x34), (0xa0, vec![0x34]));
        // 24C16 (addrtype 4): 3 high bits in device address
        assert_eq!(encode_i2c_address(0xa0, 4, 0x05ab), (0xaa, vec![0xab]));
        // 24C256 (addrtype 5): 2-byte big-endian address
        assert_eq!(encode_i2c_address(0xa0, 5, 0x1234), (0xa0, vec![0x12, 0x34]));
        // 24C1024 (addrtype 6): bit 16 in device address bit 1
        assert_eq!(encode_i2c_address(0xa0, 6, 0x1_0042), (0xa2, vec![0x00, 0x42]));
    }
}
