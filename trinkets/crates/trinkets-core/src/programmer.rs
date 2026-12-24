// SPDX-License-Identifier: GPL-3.0-or-later
//! Unified programmer abstraction and automatic USB hardware detection.

use std::sync::atomic::{AtomicBool, Ordering};

use nusb::MaybeFuture;

use crate::{
    ChipParams, Error, Result,
    ch341a::{self, Ch341a},
    db::{ChipEntry, ChipFilter, SerialBus},
    diff::{DiffSummary, compute_diff},
    xgecu::{
        self, Link, Model,
        t48::{Phase as T48Phase, T48, Verify as T48Verify},
    },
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
    XgecuUnknown(u8),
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
            Self::XgecuUnknown(0) => "XGecu (Unidentified)",
            Self::XgecuUnknown(_) => "XGecu (Unknown Model)",
            Self::Ch341a => "WCH CH341A/B",
        }
    }

    pub fn chip_filter(self) -> ChipFilter {
        match self {
            Self::XgecuT48 => ChipFilter::T48,
            Self::Ch341a => ChipFilter::Ch341a,
            Self::XgecuTl866iiPlus
            | Self::XgecuT56
            | Self::XgecuT76
            | Self::XgecuTl866A
            | Self::XgecuUnknown(_) => ChipFilter::XgecuAll,
        }
    }

    pub fn is_driver_implemented(self) -> bool {
        matches!(self, Self::XgecuT48 | Self::Ch341a)
    }

    pub fn matches_chip(self, chip: &ChipEntry) -> bool {
        match (self, chip) {
            (Self::XgecuT48, ChipEntry::Xgecu { record, .. }) => record.supports_t48(),
            (Self::Ch341a, ChipEntry::Serial { .. }) => true,
            _ => false,
        }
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

/// Options for `Programmer::write_with_options`.
#[derive(Debug, Clone, Copy)]
pub struct WriteOptions {
    pub erase_first: bool,
    pub unprotect_before: bool,
    pub protect_after: bool,
    pub verify_after: bool,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self {
            erase_first: true,
            unprotect_before: true,
            protect_after: false,
            verify_after: true,
        }
    }
}

/// Phase reported during `Programmer::write_with_options`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritePhase {
    Write,
    Verify,
}

/// Outcome of `Programmer::write_with_options`.
#[derive(Debug, Clone)]
pub struct WriteOutcome {
    /// Populated when a post-write verify found mismatches and the driver returned readback bytes.
    pub verify_mismatch: Option<(DiffSummary, Vec<u8>)>,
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

    fn write_with_options(
        &mut self,
        chip: &ChipEntry,
        data: &[u8],
        opts: WriteOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(WritePhase, usize, usize),
    ) -> Result<WriteOutcome>;
}

/// Explain why a recognised device could not be opened: a missing WinUSB
/// binding (fixable from Drivers → Install) or another error (busy, permissions).
fn open_failure_hint(d: &nusb::DeviceInfo, err: &str) -> String {
    match crate::driver::binding(d) {
        crate::driver::Binding::NeedsDriver(current) => format!(
            "needs the WinUSB driver (currently {}): Drivers → Install WinUSB driver",
            current.as_deref().unwrap_or("none")
        ),
        crate::driver::Binding::Ready => format!("detected on USB (open failed: {err})"),
    }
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
                            Model::Unknown(code) => ProgrammerKind::XgecuUnknown(code),
                        };
                        let speed = if si.usb_speed == 1 { "HS" } else { "FS" };
                        let mut details = match si.model {
                            Model::Unknown(code) => format!("unsupported model byte 0x{code:02x}"),
                            _ => format!("VUSB {:.2} V, USB {}", si.vusb, speed),
                        };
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
                        // VID A466 / PID 0A53 is shared by TL866II+, T48, and T56; without a
                        // successful system_info probe we cannot identify the exact model.
                        found.push(DetectedProgrammer {
                            kind: ProgrammerKind::XgecuUnknown(0),
                            vid,
                            pid,
                            firmware: "unavailable".into(),
                            serial: String::new(),
                            details: open_failure_hint(&d, &e.to_string()),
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
                let (details, driver_ready) = match Ch341a::open(&d) {
                    Ok(c) => (format!("IC rev 0x{:02x}, SPI/I2C mode", c.ic_version), true),
                    Err(e) => (
                        open_failure_hint(&d, &e.to_string()),
                        false,
                    ),
                };
                found.push(DetectedProgrammer {
                    kind: ProgrammerKind::Ch341a,
                    vid,
                    pid,
                    firmware: "CH341A/B".into(),
                    serial: String::new(),
                    details,
                    driver_ready,
                });
            }
            _ => {}
        }
    }

    Ok(found)
}

/// Active driver adapter for XGecu T48 (delegates to `xgecu::t48::T48`).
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

    fn chip_params(&self, chip: &ChipEntry) -> Result<ChipParams> {
        let ChipEntry::Xgecu { name, record, .. } = chip else {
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
        Ok(record.to_chip_params_named(name.clone()))
    }
}

impl Programmer for T48Programmer {
    fn info(&self) -> &DetectedProgrammer {
        &self.info
    }

    fn read_id(&mut self, chip: &ChipEntry) -> Result<ChipIdResult> {
        let params = self.chip_params(chip)?;
        let mut session = self.inner.session(&params)?;
        let (ty, id) = session.read_id(&params)?;
        session.finish()?;
        Ok(ChipIdResult {
            id,
            expected: params.chip_id,
            id_type: ty,
            matches: !params.has_chip_id() || id == params.chip_id,
        })
    }

    fn read(
        &mut self,
        chip: &ChipEntry,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        let params = self.chip_params(chip)?;
        let mut session = self.inner.session(&params)?;
        let data = session.read_code(&params, cancel, progress)?;
        session.finish()?;
        Ok(data)
    }

    fn erase(&mut self, chip: &ChipEntry, cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let params = self.chip_params(chip)?;
        if !params.can_erase() {
            return Err(Error::Device("chip is not electrically erasable".into()));
        }
        let mut session = self.inner.session(&params)?;
        session.erase(0, 0)?;
        session.finish()
    }

    fn write_with_options(
        &mut self,
        chip: &ChipEntry,
        data: &[u8],
        opts: WriteOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(WritePhase, usize, usize),
    ) -> Result<WriteOutcome> {
        let params = self.chip_params(chip)?;
        self.inner.options.unprotect_before_write = opts.unprotect_before;
        self.inner.options.protect_after_write = opts.protect_after;
        let mut session = self.inner.session(&params)?;
        if opts.verify_after {
            // Single-session minipro order: erase -> restart -> unprotect -> write ->
            // restart -> verify -> protect (so PROTECT_ON never runs before verify).
            let verdict = session.program_verified(data, opts.erase_first, cancel, |ph, d, t| {
                let phase = match ph {
                    T48Phase::Write => WritePhase::Write,
                    T48Phase::Verify => WritePhase::Verify,
                };
                progress(phase, d, t);
            })?;
            if let T48Verify::Mismatch { readback, .. } = verdict {
                session.finish()?;
                let mut expected = data.to_vec();
                expected.resize(readback.len(), params.blank_value);
                let summary = compute_diff(&expected, &readback);
                return Ok(WriteOutcome {
                    verify_mismatch: Some((summary, readback)),
                });
            }
        } else {
            session.program(data, opts.erase_first, cancel, |d, t| {
                progress(WritePhase::Write, d, t);
            })?;
        }
        session.finish()?;
        Ok(WriteOutcome {
            verify_mismatch: None,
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

    fn write_with_options(
        &mut self,
        chip: &ChipEntry,
        data: &[u8],
        opts: WriteOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(WritePhase, usize, usize),
    ) -> Result<WriteOutcome> {
        let ChipEntry::Serial { chip: sc, .. } = chip else {
            return Err(Error::Device("choose a CH341A/Serial chip".into()));
        };
        if opts.erase_first {
            self.inner
                .erase_chip_with_options(sc, opts.unprotect_before, cancel)?;
        }
        self.inner.write_chip_with_options(
            sc,
            data,
            opts.unprotect_before && !opts.erase_first,
            opts.erase_first,
            cancel,
            &mut |d, t| progress(WritePhase::Write, d, t),
        )?;
        if opts.verify_after {
            let back = self.inner.read_chip(sc, cancel, &mut |d, t| {
                progress(WritePhase::Verify, d, t);
            })?;
            let mut expected = data.to_vec();
            expected.resize(back.len(), chip.blank_value());
            let summary = compute_diff(&expected, &back);
            if !summary.is_identical() {
                return Ok(WriteOutcome {
                    verify_mismatch: Some((summary, back)),
                });
            }
        }
        Ok(WriteOutcome {
            verify_mismatch: None,
        })
    }
}

/// Open the programmer matching `chip` (honoring `preferred` if set), surfacing real open errors
/// (e.g. device busy / bootloader / permissions) instead of collapsing them into `NoProgrammer`.
pub fn connect_for_chip(
    chip: &ChipEntry,
    preferred: Option<ProgrammerKind>,
) -> Result<Box<dyn Programmer + Send>> {
    if let Some(kind) = preferred
        && !kind.matches_chip(chip)
    {
        return Err(Error::Device(format!(
            "Selected programmer '{}' does not match chip '{}' ({})",
            kind.display_name(),
            chip.name(),
            chip.backend_label()
        )));
    }
    match chip {
        ChipEntry::Xgecu { .. } => Ok(Box::new(T48Programmer::open_first()?)),
        ChipEntry::Serial { .. } => Ok(Box::new(Ch341aProgrammer::open_first()?)),
    }
}

/// Automatically open the first ready, supported programmer connected to the host,
/// preserving the first real open error if a programmer is present but unusable.
pub fn auto_connect() -> Result<Box<dyn Programmer + Send>> {
    let mut first_err: Option<Error> = None;
    match T48Programmer::open_first() {
        Ok(t48) => return Ok(Box::new(t48)),
        Err(Error::NoProgrammer) => {}
        Err(e) => first_err = Some(e),
    }
    match Ch341aProgrammer::open_first() {
        Ok(ch) => return Ok(Box::new(ch)),
        Err(Error::NoProgrammer) => {}
        Err(e) => {
            if first_err.is_none() {
                first_err = Some(e);
            }
        }
    }
    Err(first_err.unwrap_or(Error::NoProgrammer))
}
