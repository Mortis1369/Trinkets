// SPDX-License-Identifier: GPL-3.0-or-later
//! Unified programmer abstraction and automatic USB hardware detection.

use std::sync::atomic::{AtomicBool, Ordering};

use nusb::MaybeFuture;

use crate::{
    Error, Result,
    ch341a::{self, Ch341a},
    db::{ChipEntry, ChipFilter, SerialBus},
    xgecu::{self, Link, Model, t48::T48},
};

pub const TL866A_VID: u16 = 0x04d8;
pub const TL866A_PID: u16 = 0xe11c;
pub const T76_VID: u16 = 0xa466;
pub const T76_PID: u16 = 0x1a86;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgrammerKind {
    XgecuT48,
    XgecuTl866iiPlus,
    XgecuT56,
    XgecuT76,
    XgecuTl866A,
    Ch341a,
}

impl ProgrammerKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::XgecuT48 => "XGecu T48",
            Self::XgecuTl866iiPlus => "XGecu TL866II+",
            Self::XgecuT56 => "XGecu T56",
            Self::XgecuT76 => "XGecu T76",
            Self::XgecuTl866A => "MiniPro TL866A/CS",
            Self::Ch341a => "WCH CH341A/B",
        }
    }

    pub fn chip_filter(self) -> ChipFilter {
        match self {
            Self::XgecuT48 => ChipFilter::T48,
            Self::Ch341a => ChipFilter::Ch341a,
            Self::XgecuTl866iiPlus | Self::XgecuT56 | Self::XgecuT76 | Self::XgecuTl866A => {
                ChipFilter::XgecuAll
            }
        }
    }

    pub fn is_driver_implemented(self) -> bool {
        matches!(self, Self::XgecuT48 | Self::Ch341a)
    }
}

/// Summary of a detected USB programmer (safe to send across threads to the GUI).
#[derive(Debug, Clone)]
pub struct DetectedProgrammer {
    pub kind: ProgrammerKind,
    pub vid: u16,
    pub pid: u16,
    pub firmware: String,
    pub serial: String,
    pub details: String,
    pub driver_ready: bool,
}

/// Result of reading a chip ID.
#[derive(Debug, Clone)]
pub struct ChipIdResult {
    pub id: u32,
    pub expected: u32,
    pub id_type: u8,
    pub matches: bool,
}

/// Blank-check result.
#[derive(Debug, Clone)]
pub struct BlankCheckResult {
    pub is_blank: bool,
    pub first_non_blank: Option<(usize, u8)>,
    pub blank_value: u8,
}

/// Unified operations supported by any connected Trinkets programmer driver.
pub trait Programmer {
    fn info(&self) -> &DetectedProgrammer;

    fn read_id(&mut self, chip: &ChipEntry) -> Result<ChipIdResult>;

    fn read(
        &mut self,
        chip: &ChipEntry,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<u8>>;

    fn blank_check(
        &mut self,
        chip: &ChipEntry,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<BlankCheckResult> {
        let data = self.read(chip, cancel, progress)?;
        let blank_value = chip.blank_value();
        let first_non_blank = data
            .iter()
            .enumerate()
            .find(|&(_, &b)| b != blank_value)
            .map(|(i, &b)| (i, b));
        Ok(BlankCheckResult {
            is_blank: first_non_blank.is_none(),
            first_non_blank,
            blank_value,
        })
    }

    fn erase(&mut self, chip: &ChipEntry, cancel: &AtomicBool) -> Result<()>;

    fn write(
        &mut self,
        chip: &ChipEntry,
        data: &[u8],
        erase_first: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()>;
}

/// Scan USB buses and report all recognized hardware programmers.
pub fn detect_programmers() -> Result<Vec<DetectedProgrammer>> {
    let mut found = Vec::new();
    let devices: Vec<nusb::DeviceInfo> = nusb::list_devices().wait()?.collect();

    for d in devices {
        let vid = d.vendor_id();
        let pid = d.product_id();
        match (vid, pid) {
            (xgecu::VID, xgecu::PID) => {
                // Probe system_info to distinguish T48 / T56 / TL866II+.
                match Link::open(&d).and_then(|mut l| l.system_info()) {
                    Ok(si) => {
                        let kind = match si.model {
                            Model::T48 => ProgrammerKind::XgecuT48,
                            Model::T56 => ProgrammerKind::XgecuT56,
                            Model::Tl866iiPlus => ProgrammerKind::XgecuTl866iiPlus,
                            Model::T76 => ProgrammerKind::XgecuT76,
                            Model::Unknown(_) => ProgrammerKind::XgecuT48,
                        };
                        let speed = if si.usb_speed == 1 { "HS" } else { "FS" };
                        let mut details = format!("VUSB {:.2} V, USB {}", si.vusb, speed);
                        if si.bootloader {
                            details.push_str(" [BOOTLOADER]");
                        }
                        found.push(DetectedProgrammer {
                            kind,
                            vid,
                            pid,
                            firmware: format!("{} (0x{:04x})", si.firmware_str, si.firmware),
                            serial: si.serial,
                            details,
                            driver_ready: kind.is_driver_implemented() && !si.bootloader,
                        });
                    }
                    Err(e) => {
                        found.push(DetectedProgrammer {
                            kind: ProgrammerKind::XgecuT48,
                            vid,
                            pid,
                            firmware: "unavailable".into(),
                            serial: String::new(),
                            details: format!("detected on USB (open failed: {e})"),
                            driver_ready: false,
                        });
                    }
                }
            }
            (T76_VID, T76_PID) => {
                found.push(DetectedProgrammer {
                    kind: ProgrammerKind::XgecuT76,
                    vid,
                    pid,
                    firmware: String::new(),
                    serial: String::new(),
                    details: "detected (driver planned)".into(),
                    driver_ready: false,
                });
            }
            (TL866A_VID, TL866A_PID) => {
                found.push(DetectedProgrammer {
                    kind: ProgrammerKind::XgecuTl866A,
                    vid,
                    pid,
                    firmware: String::new(),
                    serial: String::new(),
                    details: "detected (driver planned)".into(),
                    driver_ready: false,
                });
            }
            (ch341a::VID, ch341a::PID) => {
                let details = match Ch341a::open(&d) {
                    Ok(c) => format!("IC rev 0x{:02x}, SPI/I2C mode", c.ic_version),
                    Err(e) => format!("detected on USB (WinUSB/permission needed: {e})"),
                };
                let ready = !details.contains("needed");
                found.push(DetectedProgrammer {
                    kind: ProgrammerKind::Ch341a,
                    vid,
                    pid,
                    firmware: "CH341A/B".into(),
                    serial: String::new(),
                    details,
                    driver_ready: ready,
                });
            }
            _ => {}
        }
    }

    Ok(found)
}

/// Active driver adapter for XGecu T48 (wraps `xgecu::t48::T48`).
pub struct T48Programmer {
    inner: T48,
    info: DetectedProgrammer,
}

impl T48Programmer {
    pub fn open_first() -> Result<Self> {
        let inner = T48::open_first()?;
        let si = &inner.info;
        let speed = if si.usb_speed == 1 { "HS" } else { "FS" };
        let info = DetectedProgrammer {
            kind: ProgrammerKind::XgecuT48,
            vid: xgecu::VID,
            pid: xgecu::PID,
            firmware: format!("{} (0x{:04x})", si.firmware_str, si.firmware),
            serial: si.serial.clone(),
            details: format!("VUSB {:.2} V, USB {}", si.vusb, speed),
            driver_ready: true,
        };
        Ok(Self { inner, info })
    }

    fn with_transaction<T>(
        &mut self,
        chip: &ChipEntry,
        f: impl FnOnce(&mut T48, &crate::ChipParams) -> Result<T>,
    ) -> Result<T> {
        let ChipEntry::Xgecu { record, .. } = chip else {
            return Err(Error::Device(
                "Selected chip is a Serial/CH341A entry; choose an XGecu chip for T48".into(),
            ));
        };
        if !record.supports_t48() {
            return Err(Error::Device(format!(
                "Chip '{}' is not marked T48-compatible in the database",
                chip.name()
            )));
        }
        let params = record.to_chip_params();
        if let Err(e) = self.inner.begin(&params) {
            // Always send END_TRANS if begin tripped OVC so socket power is cut cleanly.
            let _ = self.inner.end();
            return Err(e);
        }
        let res = f(&mut self.inner, &params);
        let end_res = self.inner.end();
        match (res, end_res) {
            (Ok(val), Ok(())) => Ok(val),
            (Err(e), _) => Err(e),
            (Ok(_), Err(e)) => Err(e),
        }
    }
}

impl Programmer for T48Programmer {
    fn info(&self) -> &DetectedProgrammer {
        &self.info
    }

    fn read_id(&mut self, chip: &ChipEntry) -> Result<ChipIdResult> {
        self.with_transaction(chip, |t48, params| {
            let (ty, id) = t48.read_id(params)?;
            Ok(ChipIdResult {
                id,
                expected: params.chip_id,
                id_type: ty,
                matches: !params.has_chip_id() || id == params.chip_id,
            })
        })
    }

    fn read(
        &mut self,
        chip: &ChipEntry,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        self.with_transaction(chip, |t48, params| {
            let total = params.code_memory_size as usize;
            let bs = (params.read_buffer_size as usize).min(total).max(1);
            let mut out = Vec::with_capacity(total);
            while out.len() < total {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Error::Device("operation cancelled".into()));
                }
                let addr = out.len() as u32;
                let req = (total - out.len()).min(bs);
                out.extend(t48.read_code_block(addr, req)?);
                if t48.status()?.overcurrent {
                    return Err(Error::OverCurrent);
                }
                progress(out.len().min(total), total);
            }
            out.truncate(total);
            Ok(out)
        })
    }

    fn erase(&mut self, chip: &ChipEntry, cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Device("operation cancelled".into()));
        }
        self.with_transaction(chip, |t48, params| {
            if !params.can_erase() {
                return Err(Error::Device("chip is not electrically erasable".into()));
            }
            t48.erase(0, 0)
        })
    }

    fn write(
        &mut self,
        chip: &ChipEntry,
        data: &[u8],
        erase_first: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        self.with_transaction(chip, |t48, params| {
            if erase_first && params.can_erase() {
                t48.erase(0, 0)?;
            }
            let total = params.code_memory_size as usize;
            let bs = (params.write_buffer_size as usize).max(1);
            let mut buf = data.to_vec();
            buf.resize(total, params.blank_value);
            for (i, block) in buf.chunks(bs).enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Error::Device("operation cancelled".into()));
                }
                let mut b = block.to_vec();
                b.resize(bs, params.blank_value);
                t48.write_code_block((i * bs) as u32, &b)?;
                let st = t48.status()?;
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
        })
    }
}

/// Active driver adapter for CH341A/B.
pub struct Ch341aProgrammer {
    inner: Ch341a,
    info: DetectedProgrammer,
}

impl Ch341aProgrammer {
    pub fn open_first() -> Result<Self> {
        let inner = Ch341a::open_first()?;
        let info = DetectedProgrammer {
            kind: ProgrammerKind::Ch341a,
            vid: ch341a::VID,
            pid: ch341a::PID,
            firmware: format!("IC rev 0x{:02x}", inner.ic_version),
            serial: String::new(),
            details: "SPI 25xx / I2C 24xx".into(),
            driver_ready: true,
        };
        Ok(Self { inner, info })
    }
}

impl Programmer for Ch341aProgrammer {
    fn info(&self) -> &DetectedProgrammer {
        &self.info
    }

    fn read_id(&mut self, chip: &ChipEntry) -> Result<ChipIdResult> {
        let ChipEntry::Serial { chip: sc, .. } = chip else {
            return Err(Error::Device(
                "Selected chip is an XGecu entry; choose a CH341A/Serial chip".into(),
            ));
        };
        if sc.bus != SerialBus::Spi25 {
            return Ok(ChipIdResult {
                id: 0,
                expected: sc.chip_id,
                id_type: 0,
                matches: true,
            });
        }
        self.inner.spi_init()?;
        let id = self.inner.spi25_read_jedec_id();
        let _ = self.inner.deinit_pins();
        let id = id?;
        if id == 0 || id == 0x00ff_ffff {
            return Err(Error::Device(format!(
                "invalid SPI JEDEC ID 0x{id:06x}: check chip seating/orientation"
            )));
        }
        Ok(ChipIdResult {
            id,
            expected: sc.chip_id,
            id_type: 0x9f,
            matches: sc.chip_id == 0 || id == sc.chip_id,
        })
    }

    fn read(
        &mut self,
        chip: &ChipEntry,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        let ChipEntry::Serial { chip: sc, .. } = chip else {
            return Err(Error::Device("choose a CH341A/Serial chip".into()));
        };
        self.inner.read_chip(sc, cancel, progress)
    }

    fn erase(&mut self, chip: &ChipEntry, cancel: &AtomicBool) -> Result<()> {
        let ChipEntry::Serial { chip: sc, .. } = chip else {
            return Err(Error::Device("choose a CH341A/Serial chip".into()));
        };
        self.inner.erase_chip(sc, cancel)
    }

    fn write(
        &mut self,
        chip: &ChipEntry,
        data: &[u8],
        erase_first: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        let ChipEntry::Serial { chip: sc, .. } = chip else {
            return Err(Error::Device("choose a CH341A/Serial chip".into()));
        };
        if erase_first {
            self.inner.erase_chip(sc, cancel)?;
        }
        self.inner.write_chip(sc, data, cancel, progress)
    }
}

/// Automatically open the first ready, supported programmer connected to the host.
pub fn auto_connect() -> Result<Box<dyn Programmer + Send>> {
    if let Ok(t48) = T48Programmer::open_first() {
        return Ok(Box::new(t48));
    }
    if let Ok(ch) = Ch341aProgrammer::open_first() {
        return Ok(Box::new(ch));
    }
    Err(Error::NoProgrammer)
}
