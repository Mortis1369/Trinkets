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
/// Number of 32-byte SPI stream packets batched per USB transfer (128 * 31 = 3,968 bytes).
const SPI_BATCH_PACKETS: usize = 128;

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
/// Status Register 1 block-protection bits (BP0..BP3 / TB, bits 2..=5).
/// Deliberately excludes bit 6 (Macronix non-volatile QE) and bit 7 (SRWD/SRP0).
pub const SR_BP_MASK: u8 = 0x3c;

const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// Worst-case page program / WRSR / SST word program timeout (fast failure on missing clip).
const SPI_PROG_TIMEOUT: Duration = Duration::from_secs(2);
/// Worst-case full chip erase timeout for large 256Mb+ SPI NOR flash parts (~200 s datasheet max).
const SPI_ERASE_TIMEOUT: Duration = Duration::from_secs(240);

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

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

/// Encode an arbitrary slice of SPI bytes into concatenated 32-byte-aligned `CMD_SPI_STREAM` packets.
/// Every non-final packet is exactly 32 bytes (`[0xA8, 31 bytes]`) so each command sits on an
/// EP2 USB frame boundary when submitted as a single batched bulk OUT transfer.
pub fn encode_spi_batch(tx: &[u8]) -> Vec<u8> {
    let pkt_count = tx.len().div_ceil(SPI_MAX_CHUNK);
    let mut out = Vec::with_capacity(tx.len() + pkt_count);
    for chunk in tx.chunks(SPI_MAX_CHUNK) {
        out.push(CMD_SPI_STREAM);
        out.extend(chunk.iter().map(|b| b.reverse_bits()));
    }
    out
}

/// Decode CH341A SPI response bytes back to MSB-first order.
pub fn decode_spi_bytes(rx: &[u8]) -> Vec<u8> {
    rx.iter().map(|b| b.reverse_bits()).collect()
}

/// Pad a UIO command sequence to a full 32-byte USB frame so a following `CMD_SPI_STREAM`
/// packet starts cleanly on a 32-byte boundary inside a single bulk OUT transfer.
pub fn uio_padded_frame(ops: &[u8]) -> [u8; PACKET_LEN] {
    assert!(!ops.is_empty() && ops.len() < PACKET_LEN);
    let mut frame = [UIO_STM_END; PACKET_LEN];
    frame[0] = CMD_UIO_STREAM;
    frame[1..1 + ops.len()].copy_from_slice(ops);
    frame
}

/// Build a 32-byte padded UIO frame that asserts SPI CS0 low (`D0 = 0`).
pub fn uio_cs_low_frame() -> [u8; PACKET_LEN] {
    uio_padded_frame(&[UIO_STM_OUT, UIO_STM_DIR | SPI_DIR_MASK, UIO_STM_END])
}

/// Build a 32-byte padded UIO frame that deasserts CS0 high, waits `delay_us` microseconds
/// in CH341A hardware (`UIO_STM_US`, 0..=63 µs), and reasserts CS0 low for the next SPI command.
/// Used between SST25VF AAI words (`Tbp <= 10 µs`) to avoid per-word USB round trips.
pub fn uio_cs_pulse_delay_frame(delay_us: u8) -> [u8; PACKET_LEN] {
    let us = delay_us.min(63);
    uio_padded_frame(&[
        UIO_STM_OUT | 0x01,
        UIO_STM_DIR | SPI_DIR_MASK,
        0xc0 | us,
        UIO_STM_OUT,
        UIO_STM_END,
    ])
}

/// Concatenate a leading 32-byte UIO frame (e.g. CS low or CS-pulse+delay) with one or more
/// `CMD_SPI_STREAM` packets into a single bulk OUT transfer.
pub fn encode_uio_and_spi(leading_uio: [u8; PACKET_LEN], tx: &[u8]) -> Vec<u8> {
    let spi = encode_spi_batch(tx);
    let mut out = Vec::with_capacity(PACKET_LEN + spi.len());
    out.extend_from_slice(&leading_uio);
    out.extend_from_slice(&spi);
    out
}

/// Whether a SPI flash chip requires EWSR (`0x50`) before WRSR (`0x01`).
/// Only SST (JEDEC manufacturer `0xBF`, e.g. SST25VFxxx) needs `0x50`; on Winbond/GigaDevice
/// `0x50` is "Write Enable for Volatile SR", which would make BP unprotect temporary.
pub fn needs_ewsr(chip_id: u32, write_mode: SpiWriteMode) -> bool {
    if write_mode != SpiWriteMode::Page {
        return true;
    }
    let mfc_24 = (chip_id >> 16) & 0xff;
    let mfc_16 = (chip_id >> 8) & 0xff;
    mfc_24 == 0xbf || (mfc_24 == 0 && mfc_16 == 0xbf)
}

/// Compute the new Status Register 1 value to clear only block-protection bits (`SR_BP_MASK`),
/// preserving bit 6 (Macronix QE) and bit 7 (SRWD/SRP0). Returns `None` if already unprotected.
pub fn compute_unprotected_sr(sr: u8) -> Option<u8> {
    if sr & SR_BP_MASK == 0 {
        None
    } else {
        Some(sr & !SR_BP_MASK)
    }
}

/// SST25VF AAI Word Program (`0xAD`) initial packet: opcode + 24-bit address + 2 bytes.
pub fn sst_aai_word_init(addr: u32, d0: u8, d1: u8) -> [u8; 6] {
    [
        0xad,
        (addr >> 16) as u8,
        (addr >> 8) as u8,
        addr as u8,
        d0,
        d1,
    ]
}

/// SST25VF AAI Word Program (`0xAD`) continuation packet: opcode + 2 bytes (no address).
pub fn sst_aai_word_cont(d0: u8, d1: u8) -> [u8; 3] {
    [0xad, d0, d1]
}

/// SST25VF AAI Byte Program (`0xAF`) initial packet: opcode + 24-bit address + 1 byte.
pub fn sst_aai_byte_init(addr: u32, d0: u8) -> [u8; 5] {
    [
        0xaf,
        (addr >> 16) as u8,
        (addr >> 8) as u8,
        addr as u8,
        d0,
    ]
}

/// SST25VF AAI Byte Program (`0xAF`) continuation packet: opcode + 1 byte (no address).
pub fn sst_aai_byte_cont(d0: u8) -> [u8; 2] {
    [0xaf, d0]
}

/// Compute the next I2C EEPROM write chunk size so it never crosses a chip page boundary
/// and fits inside a single CH341A `CMD_I2C_STREAM` packet (`max_pkt_payload`).
pub fn i2c_write_chunk_len(
    offset: usize,
    total: usize,
    chip_page: usize,
    max_pkt_payload: usize,
) -> usize {
    let page = chip_page.max(1);
    let page_rem = page - (offset % page);
    total
        .saturating_sub(offset)
        .min(page_rem)
        .min(max_pkt_payload.max(1))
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

    /// Open the first usable CH341A/B programmer, skipping devices that fail to open
    /// and returning the last real open error if none succeeded.
    pub fn open_first() -> Result<Self> {
        let mut last_err = None;
        for dev in list()? {
            match Self::open(&dev) {
                Ok(ch) => return Ok(ch),
                Err(e) => {
                    log::warn!("skipping CH341A device: {e}");
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or(Error::NoProgrammer))
    }

    fn cancel_and_drain(&mut self) {
        self.ep_out.cancel_all();
        self.ep_in.cancel_all();
        while self.ep_out.pending() > 0 {
            if self.ep_out.wait_next_complete(Duration::from_secs(1)).is_none() {
                break;
            }
        }
        while self.ep_in.pending() > 0 {
            if self.ep_in.wait_next_complete(Duration::from_secs(1)).is_none() {
                break;
            }
        }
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

    /// Full-duplex SPI transaction: asserts CS0 low + streams `tx` (leading CS-low UIO frame
    /// concatenated into the first bulk OUT transfer), then deasserts CS0 high.
    pub fn spi_transfer(&mut self, tx: &[u8]) -> Result<Vec<u8>> {
        let res = self.spi_transfer_with_leading_uio(Some(uio_cs_low_frame()), tx);
        let _ = self.bulk_write(&uio_cs_packet(false));
        res
    }

    /// Stream `tx` over CH341A SPI using batched concurrent USB IN/OUT transfers
    /// (up to `SPI_BATCH_PACKETS` = 128 packets / 3,968 bytes per round trip).
    ///
    /// When `leading_uio` is `Some(frame)`, that 32-byte UIO packet (e.g. CS assert or
    /// CS-high + hardware µs delay + CS-low) is prepended directly to the first bulk OUT
    /// buffer so it shares the same USB transfer as the SPI stream.
    ///
    /// One 32-byte IN URB is queued per 32-byte SPI OUT packet *before* submitting OUT,
    /// because each 31-byte CH341A SPI IN reply is a short USB packet (< 32 B MPS)
    /// that completes a single URB and CH341A's internal FIFO stalls OUT if IN is
    /// not drained concurrently.
    fn spi_transfer_with_leading_uio(
        &mut self,
        mut leading_uio: Option<[u8; PACKET_LEN]>,
        tx: &[u8],
    ) -> Result<Vec<u8>> {
        if tx.is_empty() {
            if let Some(frame) = leading_uio {
                self.bulk_write(&frame)?;
            }
            return Ok(Vec::new());
        }
        let mut rx = Vec::with_capacity(tx.len());
        let batch_limit = SPI_BATCH_PACKETS * SPI_MAX_CHUNK;
        let mps = self.ep_in.max_packet_size().max(PACKET_LEN);

        for batch in tx.chunks(batch_limit) {
            let expected_lens: Vec<usize> = batch.chunks(SPI_MAX_CHUNK).map(<[u8]>::len).collect();
            let out_buf = match leading_uio.take() {
                Some(frame) => encode_uio_and_spi(frame, batch),
                None => encode_spi_batch(batch),
            };
            let out_len = out_buf.len();

            // Queue IN URBs first so the host controller drains the CH341A IN FIFO continuously.
            for _ in 0..expected_lens.len() {
                self.ep_in.submit(Buffer::new(mps));
            }
            self.ep_out.submit(Buffer::from(out_buf));

            let deadline = Instant::now() + IO_TIMEOUT;
            let mut batch_err: Option<Error> = None;

            for expected in expected_lens {
                let rem = deadline.saturating_duration_since(Instant::now());
                match self.ep_in.wait_next_complete(rem) {
                    Some(c) => {
                        if let Err(e) = c.status {
                            batch_err = Some(Error::Transfer(e));
                            break;
                        }
                        if c.actual_len < expected {
                            batch_err = Some(Error::Short {
                                expected,
                                got: c.actual_len,
                            });
                            break;
                        }
                        rx.extend(c.buffer[..expected].iter().map(|b| b.reverse_bits()));
                    }
                    None => {
                        batch_err = Some(Error::Transfer(nusb::transfer::TransferError::Cancelled));
                        break;
                    }
                }
            }

            if batch_err.is_none() {
                let rem = deadline.saturating_duration_since(Instant::now());
                match self.ep_out.wait_next_complete(rem) {
                    Some(c) => {
                        if let Err(e) = c.status {
                            batch_err = Some(Error::Transfer(e));
                        } else if c.actual_len != out_len {
                            batch_err = Some(Error::Short {
                                expected: out_len,
                                got: c.actual_len,
                            });
                        }
                    }
                    None => {
                        batch_err = Some(Error::Transfer(nusb::transfer::TransferError::Cancelled));
                    }
                }
            }

            if let Some(err) = batch_err {
                self.cancel_and_drain();
                return Err(err);
            }
        }
        Ok(rx)
    }

    fn spi_transfer_raw(&mut self, tx: &[u8]) -> Result<Vec<u8>> {
        self.spi_transfer_with_leading_uio(None, tx)
    }

    /// Send an SPI command header followed by reading `read_len` bytes in one CS cycle.
    /// Small commands (`cmd.len() + read_len <= 31`, such as RDSR `0x05` or RDID `0x9F`)
    /// execute CS-low + command + read in a single combined bulk OUT + single IN.
    pub fn spi_cmd_read(&mut self, cmd: &[u8], read_len: usize) -> Result<Vec<u8>> {
        if cmd.len() + read_len <= SPI_MAX_CHUNK {
            let mut tx = Vec::with_capacity(cmd.len() + read_len);
            tx.extend_from_slice(cmd);
            tx.resize(cmd.len() + read_len, 0xff);
            let rx = self.spi_transfer(&tx)?;
            return Ok(rx[cmd.len()..].to_vec());
        }

        let res = (|| -> Result<Vec<u8>> {
            let batch_size = SPI_BATCH_PACKETS * SPI_MAX_CHUNK;
            let first_read = read_len.min(batch_size.saturating_sub(cmd.len()));
            let mut first_tx = Vec::with_capacity(cmd.len() + first_read);
            first_tx.extend_from_slice(cmd);
            first_tx.resize(cmd.len() + first_read, 0xff);

            let first_rx =
                self.spi_transfer_with_leading_uio(Some(uio_cs_low_frame()), &first_tx)?;
            let mut out = Vec::with_capacity(read_len);
            out.extend_from_slice(&first_rx[cmd.len()..]);

            let mut rem = read_len - first_read;
            if rem > 0 {
                let dummy = vec![0xffu8; rem.min(batch_size)];
                while rem > 0 {
                    let n = rem.min(dummy.len());
                    out.extend(self.spi_transfer_raw(&dummy[..n])?);
                    rem -= n;
                }
            }
            Ok(out)
        })();
        let _ = self.bulk_write(&uio_cs_packet(false));
        res
    }

    /// Send an SPI command header followed by `payload` bytes in one CS cycle
    /// (CS-low + command + payload concatenated into a single batched bulk OUT).
    pub fn spi_cmd_write(&mut self, cmd: &[u8], payload: &[u8]) -> Result<()> {
        let mut tx = Vec::with_capacity(cmd.len() + payload.len());
        tx.extend_from_slice(cmd);
        tx.extend_from_slice(payload);
        let _ = self.spi_transfer(&tx)?;
        Ok(())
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

    pub fn spi25_wrdi(&mut self) -> Result<()> {
        let _ = self.spi_transfer(&[0x04])?;
        Ok(())
    }

    /// Clear only block-protection bits (`SR_BP_MASK` = bits 2..=5) when set, preserving
    /// bit 6 (Macronix non-volatile QE) and bit 7 (SRWD/SRP0). Skips WRSR completely when
    /// no BP bits are set. Sends EWSR (`0x50`) only when `use_ewsr` is true (SST 0xBF parts)
    /// so Winbond/GigaDevice chips perform a non-volatile WRSR instead of volatile-only.
    pub fn spi25_unlock_bp(&mut self, use_ewsr: bool, cancel: &AtomicBool) -> Result<bool> {
        let sr = self.spi25_read_sr()?;
        if sr == 0xff {
            return Err(Error::Device(
                "SPI chip not responding (SR=0xFF — check chip seating or clip connection)".into(),
            ));
        }
        let Some(new_sr) = compute_unprotected_sr(sr) else {
            return Ok(false);
        };
        if use_ewsr {
            // SST25VF parts require EWSR (0x50) before WRSR (0x01).
            let _ = self.spi_transfer(&[0x50])?;
        } else {
            self.spi25_wren()?;
        }
        let _ = self.spi_transfer(&[0x01, new_sr])?;
        self.spi25_wait_ready(cancel, 1, SPI_PROG_TIMEOUT)?;
        Ok(true)
    }

    fn spi25_wait_ready(
        &mut self,
        cancel: &AtomicBool,
        poll_ms: u64,
        timeout: Duration,
    ) -> Result<()> {
        let deadline = Instant::now() + timeout;
        let mut consecutive_err = 0u8;
        let mut last_sr: Option<u8> = None;

        loop {
            check_cancel(cancel)?;
            match self.spi25_read_sr() {
                Ok(sr) => {
                    consecutive_err = 0;
                    last_sr = Some(sr);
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
            if Instant::now() >= deadline {
                return Err(match last_sr {
                    Some(0xff) | None => Error::Device(
                        "SPI chip not responding (SR=0xFF — check chip seating or clip connection)"
                            .into(),
                    ),
                    Some(sr) => Error::Device(format!(
                        "SPI chip ready timeout after {}s (last SR=0x{sr:02x})",
                        timeout.as_secs()
                    )),
                });
            }
            if poll_ms > 0 {
                thread::sleep(Duration::from_millis(poll_ms));
            }
        }
    }

    pub fn spi25_erase(
        &mut self,
        chip: &SerialChip,
        unprotect_before: bool,
        cancel: &AtomicBool,
    ) -> Result<()> {
        if unprotect_before {
            let _ = self.spi25_unlock_bp(needs_ewsr(chip.chip_id, chip.write_mode), cancel)?;
        }
        self.spi25_wren()?;
        // Match AsProgrammer (`spi25.pas::UsbAsp25_ChipErase`): issue 0x62 (legacy Atmel),
        // 0x60 (legacy SST + standard), and 0xC7 (standard Chip Erase) back-to-back without
        // waiting between them. Whichever opcode the chip recognizes starts the erase cycle
        // and clears WEL, so subsequent opcodes are ignored while BUSY=1 (no double erase
        // on small, fast parts).
        let _ = self.spi_transfer(&[0x62])?;
        let _ = self.spi_transfer(&[0x60])?;
        let _ = self.spi_transfer(&[0xc7])?;
        self.spi25_wait_ready(cancel, 100, SPI_ERASE_TIMEOUT)
    }

    pub fn spi25_read(
        &mut self,
        chip: &SerialChip,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        let total = chip.size as usize;
        let use_4b = total > 0x0100_0000;
        // Read in ~32 KiB chunks per CS cycle (each chunk streams in 4 KB USB batches).
        let block = 32 * 1024usize;
        let mut out = Vec::with_capacity(total);
        while out.len() < total {
            check_cancel(cancel)?;
            let addr = out.len() as u32;
            let len = (total - out.len()).min(block);
            let cmd = if use_4b {
                vec![
                    0x13,
                    (addr >> 24) as u8,
                    (addr >> 16) as u8,
                    (addr >> 8) as u8,
                    addr as u8,
                ]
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
        unprotect_before: bool,
        skip_blank_pages: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        let total = chip.size as usize;
        let page = (chip.page_size as usize).max(1);
        let use_4b = total > 0x0100_0000;
        let mut buf = data.to_vec();
        buf.resize(total, 0xff);

        if unprotect_before {
            let _ = self.spi25_unlock_bp(needs_ewsr(chip.chip_id, chip.write_mode), cancel)?;
        }

        match chip.write_mode {
            SpiWriteMode::Page => {
                let mut offset = 0usize;
                while offset < total {
                    check_cancel(cancel)?;
                    let end = (offset + page).min(total);
                    let slice = &buf[offset..end];
                    // Only skip all-0xFF pages when the chip was erased in this operation;
                    // otherwise old non-0xFF bytes would remain behind.
                    if !skip_blank_pages || slice.iter().any(|&b| b != 0xff) {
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
                        self.spi25_wait_ready(cancel, 1, SPI_PROG_TIMEOUT)?;
                    }
                    offset = end;
                    progress(offset, total);
                }
            }
            SpiWriteMode::SstWord => {
                // SST25VF AAI Word Program (`0xAD`), matching AsProgrammer `main.pas`:
                // WREN + [0xAD, addr, d0, d1] for first word, then [CS high + 20µs HW delay
                // + CS low] concatenated with [0xAD, d0, d1] in one bulk OUT per word
                // (SST Tbp max is 10 µs, well under the 20 µs CH341A hardware delay and 1 ms USB frame).
                // Poll SR every 64 words to detect missing clips/faults early; WRDI (0x04) on exit.
                const SR_POLL_INTERVAL_WORDS: usize = 64;
                let mut in_aai = false;
                let mut cs_low = false;
                let res = (|| -> Result<()> {
                    let mut offset = 0usize;
                    let mut words_since_poll = 0usize;
                    while offset < total {
                        check_cancel(cancel)?;
                        if total - offset >= 2 {
                            let d0 = buf[offset];
                            let d1 = buf[offset + 1];
                            if !in_aai {
                                self.spi25_wren()?;
                                let pkt = sst_aai_word_init(offset as u32, d0, d1);
                                let _ = self
                                    .spi_transfer_with_leading_uio(Some(uio_cs_low_frame()), &pkt)?;
                                in_aai = true;
                                cs_low = true;
                            } else {
                                let pkt = sst_aai_word_cont(d0, d1);
                                let leading = if cs_low {
                                    uio_cs_pulse_delay_frame(20)
                                } else {
                                    uio_cs_low_frame()
                                };
                                let _ = self.spi_transfer_with_leading_uio(Some(leading), &pkt)?;
                                cs_low = true;
                            }
                            offset += 2;
                            words_since_poll += 1;
                            if words_since_poll >= SR_POLL_INTERVAL_WORDS || offset + 2 > total {
                                self.bulk_write(&uio_cs_packet(false))?;
                                cs_low = false;
                                self.spi25_wait_ready(cancel, 0, SPI_PROG_TIMEOUT)?;
                                words_since_poll = 0;
                            }
                        } else {
                            if cs_low {
                                self.bulk_write(&uio_cs_packet(false))?;
                                cs_low = false;
                            }
                            if in_aai {
                                self.spi25_wrdi()?;
                                in_aai = false;
                            }
                            let addr = offset as u32;
                            self.spi25_wren()?;
                            let cmd = [0x02, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8];
                            self.spi_cmd_write(&cmd, &buf[offset..offset + 1])?;
                            self.spi25_wait_ready(cancel, 0, SPI_PROG_TIMEOUT)?;
                            offset += 1;
                        }
                        if offset.is_multiple_of(128) || offset >= total {
                            progress(offset.min(total), total);
                        }
                    }
                    Ok(())
                })();
                if cs_low {
                    let _ = self.bulk_write(&uio_cs_packet(false));
                }
                if in_aai {
                    let _ = self.spi25_wrdi();
                }
                res?;
            }
            SpiWriteMode::SstByte => {
                // SST25VF AAI Byte Program (`0xAF`) with concatenated CS-pulse+20µs hardware
                // delay and periodic SR polling (every 64 bytes + end) before WRDI (0x04).
                const SR_POLL_INTERVAL_BYTES: usize = 64;
                let mut in_aai = false;
                let mut cs_low = false;
                let res = (|| -> Result<()> {
                    let mut bytes_since_poll = 0usize;
                    for (offset, &byte) in buf.iter().enumerate() {
                        check_cancel(cancel)?;
                        if !in_aai {
                            self.spi25_wren()?;
                            let pkt = sst_aai_byte_init(offset as u32, byte);
                            let _ =
                                self.spi_transfer_with_leading_uio(Some(uio_cs_low_frame()), &pkt)?;
                            in_aai = true;
                            cs_low = true;
                        } else {
                            let pkt = sst_aai_byte_cont(byte);
                            let leading = if cs_low {
                                uio_cs_pulse_delay_frame(20)
                            } else {
                                uio_cs_low_frame()
                            };
                            let _ = self.spi_transfer_with_leading_uio(Some(leading), &pkt)?;
                            cs_low = true;
                        }
                        bytes_since_poll += 1;
                        if bytes_since_poll >= SR_POLL_INTERVAL_BYTES || offset + 1 >= total {
                            self.bulk_write(&uio_cs_packet(false))?;
                            cs_low = false;
                            self.spi25_wait_ready(cancel, 0, SPI_PROG_TIMEOUT)?;
                            bytes_since_poll = 0;
                        }
                        if (offset + 1).is_multiple_of(64) || offset + 1 >= total {
                            progress(offset + 1, total);
                        }
                    }
                    Ok(())
                })();
                if cs_low {
                    let _ = self.bulk_write(&uio_cs_packet(false));
                }
                if in_aai {
                    let _ = self.spi25_wrdi();
                }
                res?;
            }
        }
        Ok(())
    }

    // --- I2C 24xx EEPROM support ---

    fn i2c_wait_ack(&mut self, dev_write_addr: u8, cancel: &AtomicBool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            check_cancel(cancel)?;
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
            check_cancel(cancel)?;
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
        let chip_page = (chip.page_size as usize).max(1);
        let mut buf = data.to_vec();
        buf.resize(total, 0xff);

        let mut offset = 0usize;
        while offset < total {
            check_cancel(cancel)?;
            let chunk_len = i2c_write_chunk_len(offset, total, chip_page, 24);
            let end = offset + chunk_len;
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

    /// Dispatch a high-level serial chip write with configurable BP unprotect and blank-page skip.
    pub fn write_chip_with_options(
        &mut self,
        chip: &SerialChip,
        data: &[u8],
        unprotect_before: bool,
        skip_blank_pages: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        match chip.bus {
            SerialBus::Spi25 => {
                self.spi_init()?;
                let r = self.spi25_write(
                    chip,
                    data,
                    unprotect_before,
                    skip_blank_pages,
                    cancel,
                    progress,
                );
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

    /// Dispatch a high-level serial chip write (safe BP-only unprotect enabled, writes all pages).
    pub fn write_chip(
        &mut self,
        chip: &SerialChip,
        data: &[u8],
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        self.write_chip_with_options(chip, data, true, false, cancel, progress)
    }

    /// Dispatch a high-level serial chip erase with configurable BP unprotect.
    pub fn erase_chip_with_options(
        &mut self,
        chip: &SerialChip,
        unprotect_before: bool,
        cancel: &AtomicBool,
    ) -> Result<()> {
        match chip.bus {
            SerialBus::Spi25 => {
                self.spi_init()?;
                let r = self.spi25_erase(chip, unprotect_before, cancel);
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

    /// Dispatch a high-level serial chip erase (safe BP-only unprotect enabled).
    pub fn erase_chip(&mut self, chip: &SerialChip, cancel: &AtomicBool) -> Result<()> {
        self.erase_chip_with_options(chip, true, cancel)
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
    fn spi_batch_aligns_on_32_byte_usb_frames() {
        let tx: Vec<u8> = (0u8..70).collect(); // 31 + 31 + 8
        let batch = encode_spi_batch(&tx);
        assert_eq!(batch.len(), 32 + 32 + 9);
        assert_eq!(batch[0], CMD_SPI_STREAM);
        assert_eq!(batch[32], CMD_SPI_STREAM);
        assert_eq!(batch[64], CMD_SPI_STREAM);
        assert_eq!(decode_spi_bytes(&batch[1..32]), &tx[0..31]);
        assert_eq!(decode_spi_bytes(&batch[33..64]), &tx[31..62]);
        assert_eq!(decode_spi_bytes(&batch[65..73]), &tx[62..70]);
    }

    #[test]
    fn uio_cs_packets_match_ch341_pins() {
        assert_eq!(uio_cs_packet(true), [0xab, 0x80, 0x69, 0x20]);
        assert_eq!(uio_cs_packet(false), [0xab, 0x81, 0x69, 0x20]);
        assert_eq!(uio_tristate_packet(), [0xab, 0x40, 0x80, 0x20]);

        // Combined UIO+SPI puts SPI on the 32-byte boundary
        let combined = encode_uio_and_spi(uio_cs_low_frame(), &[0x05, 0xff]);
        assert_eq!(combined.len(), 32 + 3);
        assert_eq!(combined[0], CMD_UIO_STREAM);
        assert_eq!(combined[31], UIO_STM_END);
        assert_eq!(combined[32], CMD_SPI_STREAM);
        assert_eq!(decode_spi_bytes(&combined[33..]), [0x05, 0xff]);

        // CS-high + 20 µs hardware delay + CS-low frame
        let pulse = uio_cs_pulse_delay_frame(20);
        assert_eq!(&pulse[..6], &[0xab, 0x81, 0x69, 0xd4, 0x80, 0x20]);
        assert_eq!(pulse[31], UIO_STM_END);
    }

    #[test]
    fn ewsr_only_for_sst_parts() {
        assert!(needs_ewsr(0xbf258e, SpiWriteMode::Page));
        assert!(needs_ewsr(0xbf41, SpiWriteMode::Page));
        assert!(needs_ewsr(0x000000, SpiWriteMode::SstWord));
        assert!(!needs_ewsr(0xef4017, SpiWriteMode::Page)); // Winbond W25Q64
        assert!(!needs_ewsr(0xc84017, SpiWriteMode::Page)); // GigaDevice GD25Q64
        assert!(!needs_ewsr(0xc22017, SpiWriteMode::Page)); // Macronix MX25L64
    }

    #[test]
    fn sr_unprotect_preserves_macronix_qe_and_srwd() {
        // QE (bit 6) set, no BP bits -> skip WRSR completely
        assert_eq!(compute_unprotected_sr(0x40), None);
        assert_eq!(compute_unprotected_sr(0x00), None);
        // QE (0x40) + SRWD (0x80) + BP0..BP3 (0x3C) -> clears only BP bits
        assert_eq!(compute_unprotected_sr(0xfc), Some(0xc0));
        // SST25VF power-up default BP0..BP2 = 0x1C -> clears to 0x00
        assert_eq!(compute_unprotected_sr(0x1c), Some(0x00));
    }

    #[test]
    fn sst_aai_packets_match_datasheet() {
        assert_eq!(
            sst_aai_word_init(0x012345, 0xaa, 0x55),
            [0xad, 0x01, 0x23, 0x45, 0xaa, 0x55]
        );
        assert_eq!(sst_aai_word_cont(0xde, 0xad), [0xad, 0xde, 0xad]);
        assert_eq!(
            sst_aai_byte_init(0x000200, 0x42),
            [0xaf, 0x00, 0x02, 0x00, 0x42]
        );
        assert_eq!(sst_aai_byte_cont(0x99), [0xaf, 0x99]);
    }

    #[test]
    fn i2c_write_chunk_never_crosses_page_boundary() {
        // 24C256: 64-byte page, max 24 B per CH341A packet -> chunks 24, 24, 16, 24, ...
        let total = 128;
        let mut offset = 0;
        let mut chunks = Vec::new();
        while offset < total {
            let n = i2c_write_chunk_len(offset, total, 64, 24);
            assert!(n > 0);
            assert_eq!(offset / 64, (offset + n - 1) / 64, "crossed 64-byte page!");
            chunks.push((offset, n));
            offset += n;
        }
        assert_eq!(
            chunks,
            vec![(0, 24), (24, 24), (48, 16), (64, 24), (88, 24), (112, 16)]
        );

        // 24C02: 8-byte page -> never exceeds 8 bytes
        assert_eq!(i2c_write_chunk_len(0, 256, 8, 24), 8);
        assert_eq!(i2c_write_chunk_len(5, 256, 8, 24), 3);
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
