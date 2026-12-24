// SPDX-License-Identifier: GPL-3.0-or-later
//! Background USB/programmer worker thread so the UI never blocks during I/O.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::thread;

use trinkets_core::{
    ChipEntry, DetectedProgrammer, Error, ProgrammerKind,
    diff::{DiffSummary, compute_diff},
    programmer::{BlankCheckResult, ChipIdResult, connect_for_chip, detect_programmers},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferSlot {
    A,
    B,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Ok,
    Warn,
    Error,
}

pub enum DoneOutcome {
    Ok(String),
    Cancelled,
    Err(String),
}

impl DoneOutcome {
    fn from_result<T>(res: trinkets_core::Result<T>, ok_msg: impl FnOnce(T) -> String) -> Self {
        match res {
            Ok(v) => Self::Ok(ok_msg(v)),
            Err(Error::Cancelled) => Self::Cancelled,
            Err(e) => Self::Err(e.to_string()),
        }
    }
}

pub enum WorkerCmd {
    ScanProgrammers,
    ReadId {
        chip: ChipEntry,
        preferred: Option<ProgrammerKind>,
    },
    Read {
        chip: ChipEntry,
        target: BufferSlot,
        preferred: Option<ProgrammerKind>,
    },
    BlankCheck {
        chip: ChipEntry,
        preferred: Option<ProgrammerKind>,
    },
    Erase {
        chip: ChipEntry,
        skip_id_check: bool,
        preferred: Option<ProgrammerKind>,
    },
    Verify {
        chip: ChipEntry,
        expected: Vec<u8>,
        preferred: Option<ProgrammerKind>,
    },
    Write {
        chip: ChipEntry,
        data: Vec<u8>,
        erase_first: bool,
        unprotect_before: bool,
        verify_after: bool,
        skip_id_check: bool,
        preferred: Option<ProgrammerKind>,
    },
}

pub enum WorkerEvent {
    ScanResult(Result<Vec<DetectedProgrammer>, String>),
    Progress {
        label: String,
        done: usize,
        total: usize,
    },
    Log {
        level: LogLevel,
        text: String,
    },
    ReadComplete {
        target: BufferSlot,
        chip_name: String,
        data: Vec<u8>,
    },
    IdComplete(ChipIdResult),
    BlankComplete(BlankCheckResult),
    VerifyComplete {
        summary: DiffSummary,
        readback: Vec<u8>,
    },
    Done {
        label: String,
        outcome: DoneOutcome,
    },
}

pub struct HardwareWorker {
    tx: Sender<WorkerCmd>,
    rx: Receiver<WorkerEvent>,
    cancel: Arc<AtomicBool>,
}

/// Verify chip ID before destructive operations (Erase / Write) unless skipped.
fn check_chip_id_before_destructive(
    p: &mut dyn trinkets_core::Programmer,
    chip: &ChipEntry,
    skip_id_check: bool,
    emit: &impl Fn(WorkerEvent),
) -> trinkets_core::Result<()> {
    if skip_id_check || !chip.has_chip_id() {
        return Ok(());
    }
    let id_res = p.read_id(chip)?;
    emit(WorkerEvent::IdComplete(id_res.clone()));
    if !id_res.matches {
        return Err(Error::Device(format!(
            "chip ID mismatch: got 0x{:06x}, expected 0x{:06x} — check chip seating/orientation (or enable 'Skip ID check' to override)",
            id_res.id, id_res.expected
        )));
    }
    Ok(())
}

impl HardwareWorker {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);

        thread::spawn(move || {
            let emit = |evt: WorkerEvent| {
                let _ = evt_tx.send(evt);
                ctx.request_repaint();
            };

            while let Ok(cmd) = cmd_rx.recv() {
                cancel_worker.store(false, Ordering::Relaxed);
                match cmd {
                    WorkerCmd::ScanProgrammers => {
                        let res = detect_programmers().map_err(|e| e.to_string());
                        emit(WorkerEvent::ScanResult(res));
                    }
                    WorkerCmd::ReadId { chip, preferred } => {
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("Reading chip ID for {}...", chip.name()),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| p.read_id(&chip));
                        match res {
                            Ok(id_res) => {
                                let msg = format!(
                                    "Chip ID: 0x{:06x} (expected 0x{:06x}, type {}) — {}",
                                    id_res.id,
                                    id_res.expected,
                                    id_res.id_type,
                                    if id_res.matches { "MATCH" } else { "MISMATCH" }
                                );
                                emit(WorkerEvent::IdComplete(id_res));
                                emit(WorkerEvent::Done {
                                    label: "Read ID".into(),
                                    outcome: DoneOutcome::Ok(msg),
                                });
                            }
                            Err(e) => emit(WorkerEvent::Done {
                                label: "Read ID".into(),
                                outcome: DoneOutcome::from_result::<()>(Err(e), |_| String::new()),
                            }),
                        }
                    }
                    WorkerCmd::Read {
                        chip,
                        target,
                        preferred,
                    } => {
                        let label = format!("Reading {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("{label} ({} bytes)...", chip.capacity_bytes()),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            p.read(&chip, &cancel_worker, &mut |done, total| {
                                emit(WorkerEvent::Progress {
                                    label: label.clone(),
                                    done,
                                    total,
                                });
                            })
                        });
                        match res {
                            Ok(data) => {
                                let n = data.len();
                                emit(WorkerEvent::ReadComplete {
                                    target,
                                    chip_name: chip.name().to_string(),
                                    data,
                                });
                                emit(WorkerEvent::Done {
                                    label: "Read".into(),
                                    outcome: DoneOutcome::Ok(format!(
                                        "Read {n} bytes from {}",
                                        chip.name()
                                    )),
                                });
                            }
                            Err(e) => emit(WorkerEvent::Done {
                                label: "Read".into(),
                                outcome: DoneOutcome::from_result::<()>(Err(e), |_| String::new()),
                            }),
                        }
                    }
                    WorkerCmd::BlankCheck { chip, preferred } => {
                        let label = format!("Blank check {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("Running blank check on {}...", chip.name()),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            p.blank_check(&chip, &cancel_worker, &mut |done, total| {
                                emit(WorkerEvent::Progress {
                                    label: label.clone(),
                                    done,
                                    total,
                                });
                            })
                        });
                        match res {
                            Ok(bc) => {
                                let msg = if bc.is_blank {
                                    format!("Chip is blank (all 0x{:02x})", bc.blank_value)
                                } else if let Some((addr, val)) = bc.first_non_blank {
                                    format!("Not blank: 0x{val:02x} at 0x{addr:06x}")
                                } else {
                                    "Not blank".into()
                                };
                                emit(WorkerEvent::BlankComplete(bc));
                                emit(WorkerEvent::Done {
                                    label: "Blank Check".into(),
                                    outcome: DoneOutcome::Ok(msg),
                                });
                            }
                            Err(e) => emit(WorkerEvent::Done {
                                label: "Blank Check".into(),
                                outcome: DoneOutcome::from_result::<()>(Err(e), |_| String::new()),
                            }),
                        }
                    }
                    WorkerCmd::Erase {
                        chip,
                        skip_id_check,
                        preferred,
                    } => {
                        emit(WorkerEvent::Log {
                            level: LogLevel::Warn,
                            text: format!("Erasing {}...", chip.name()),
                        });
                        emit(WorkerEvent::Progress {
                            label: format!("Erasing {}", chip.name()),
                            done: 0,
                            total: 0,
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            check_chip_id_before_destructive(&mut *p, &chip, skip_id_check, &emit)?;
                            p.erase(&chip, &cancel_worker)
                        });
                        emit(WorkerEvent::Done {
                            label: "Erase".into(),
                            outcome: DoneOutcome::from_result(res, |()| {
                                format!("Erased {}", chip.name())
                            }),
                        });
                    }
                    WorkerCmd::Verify {
                        chip,
                        expected,
                        preferred,
                    } => {
                        let label = format!("Verifying {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("Verifying {} against buffer...", chip.name()),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            p.read(&chip, &cancel_worker, &mut |done, total| {
                                emit(WorkerEvent::Progress {
                                    label: label.clone(),
                                    done,
                                    total,
                                });
                            })
                        });
                        match res {
                            Ok(readback) => {
                                let mut exp = expected;
                                exp.resize(readback.len(), chip.blank_value());
                                let summary = compute_diff(&exp, &readback);
                                let msg = if summary.is_identical() {
                                    format!("Verify OK ({} bytes identical)", readback.len())
                                } else {
                                    format!(
                                        "Verify MISMATCH: {} differing bytes across {} regions",
                                        summary.diff_bytes,
                                        summary.ranges.len()
                                    )
                                };
                                emit(WorkerEvent::VerifyComplete { summary, readback });
                                emit(WorkerEvent::Done {
                                    label: "Verify".into(),
                                    outcome: DoneOutcome::Ok(msg),
                                });
                            }
                            Err(e) => emit(WorkerEvent::Done {
                                label: "Verify".into(),
                                outcome: DoneOutcome::from_result::<()>(Err(e), |_| String::new()),
                            }),
                        }
                    }
                    WorkerCmd::Write {
                        chip,
                        data,
                        erase_first,
                        unprotect_before,
                        verify_after,
                        skip_id_check,
                        preferred,
                    } => {
                        let cap = chip.capacity_bytes();
                        if data.len() > cap {
                            emit(WorkerEvent::Done {
                                label: "Write".into(),
                                outcome: DoneOutcome::Err(format!(
                                    "Buffer ({} B) exceeds chip capacity ({} B)",
                                    data.len(),
                                    cap
                                )),
                            });
                            continue;
                        }
                        let mut padded = data;
                        padded.resize(cap, chip.blank_value());
                        let label = format!("Writing {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Warn,
                            text: format!(
                                "Programming {} ({} bytes, erase={erase_first}, unprotect={unprotect_before}, verify={verify_after})...",
                                chip.name(),
                                cap
                            ),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            check_chip_id_before_destructive(&mut *p, &chip, skip_id_check, &emit)?;
                            p.write(
                                &chip,
                                &padded,
                                erase_first,
                                unprotect_before,
                                &cancel_worker,
                                &mut |done, total| {
                                    emit(WorkerEvent::Progress {
                                        label: label.clone(),
                                        done,
                                        total,
                                    });
                                },
                            )?;
                            if verify_after {
                                let vlabel = format!("Verifying {}", chip.name());
                                let back = p.read(&chip, &cancel_worker, &mut |done, total| {
                                    emit(WorkerEvent::Progress {
                                        label: vlabel.clone(),
                                        done,
                                        total,
                                    });
                                })?;
                                let diff = compute_diff(&padded, &back);
                                if !diff.is_identical() {
                                    emit(WorkerEvent::VerifyComplete {
                                        summary: diff.clone(),
                                        readback: back,
                                    });
                                    return Err(Error::Device(format!(
                                        "post-write verify failed: {} differing bytes (first at 0x{:06x})",
                                        diff.diff_bytes,
                                        diff.ranges.first().map(|r| r.start).unwrap_or(0)
                                    )));
                                }
                            }
                            Ok(())
                        });
                        emit(WorkerEvent::Done {
                            label: "Write".into(),
                            outcome: DoneOutcome::from_result(res, |()| {
                                if verify_after {
                                    format!("Programmed and verified {} ({cap} bytes)", chip.name())
                                } else {
                                    format!("Programmed {} ({cap} bytes)", chip.name())
                                }
                            }),
                        });
                    }
                }
            }
        });

        Self {
            tx: cmd_tx,
            rx: evt_rx,
            cancel,
        }
    }

    pub fn send(&self, cmd: WorkerCmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn try_recv(&self) -> Option<WorkerEvent> {
        self.rx.try_recv().ok()
    }
}
