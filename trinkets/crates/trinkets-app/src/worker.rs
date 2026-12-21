// SPDX-License-Identifier: GPL-3.0-or-later
//! Background USB/programmer worker thread so the UI never blocks during I/O.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::thread;

use trinkets_core::{
    ChipEntry, DetectedProgrammer,
    diff::{DiffSummary, compute_diff},
    programmer::{BlankCheckResult, ChipIdResult, auto_connect, detect_programmers},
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

pub enum WorkerCmd {
    ScanProgrammers,
    ReadId {
        chip: ChipEntry,
    },
    Read {
        chip: ChipEntry,
        target: BufferSlot,
    },
    BlankCheck {
        chip: ChipEntry,
    },
    Erase {
        chip: ChipEntry,
    },
    Verify {
        chip: ChipEntry,
        expected: Vec<u8>,
    },
    Write {
        chip: ChipEntry,
        data: Vec<u8>,
        erase_first: bool,
        verify_after: bool,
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
        result: Result<String, String>,
    },
}

pub struct HardwareWorker {
    tx: Sender<WorkerCmd>,
    rx: Receiver<WorkerEvent>,
    cancel: Arc<AtomicBool>,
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
                    WorkerCmd::ReadId { chip } => {
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("Reading chip ID for {}...", chip.name()),
                        });
                        let res = auto_connect()
                            .and_then(|mut p| p.read_id(&chip))
                            .map_err(|e| e.to_string());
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
                                    result: Ok(msg),
                                });
                            }
                            Err(e) => emit(WorkerEvent::Done {
                                label: "Read ID".into(),
                                result: Err(e),
                            }),
                        }
                    }
                    WorkerCmd::Read { chip, target } => {
                        let label = format!("Reading {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("{label} ({} bytes)...", chip.capacity_bytes()),
                        });
                        let res = auto_connect()
                            .and_then(|mut p| {
                                p.read(&chip, &cancel_worker, &mut |done, total| {
                                    emit(WorkerEvent::Progress {
                                        label: label.clone(),
                                        done,
                                        total,
                                    });
                                })
                            })
                            .map_err(|e| e.to_string());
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
                                    result: Ok(format!("Read {n} bytes from {}", chip.name())),
                                });
                            }
                            Err(e) => emit(WorkerEvent::Done {
                                label: "Read".into(),
                                result: Err(e),
                            }),
                        }
                    }
                    WorkerCmd::BlankCheck { chip } => {
                        let label = format!("Blank check {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("Running blank check on {}...", chip.name()),
                        });
                        let res = auto_connect()
                            .and_then(|mut p| {
                                p.blank_check(&chip, &cancel_worker, &mut |done, total| {
                                    emit(WorkerEvent::Progress {
                                        label: label.clone(),
                                        done,
                                        total,
                                    });
                                })
                            })
                            .map_err(|e| e.to_string());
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
                                    result: Ok(msg),
                                });
                            }
                            Err(e) => emit(WorkerEvent::Done {
                                label: "Blank Check".into(),
                                result: Err(e),
                            }),
                        }
                    }
                    WorkerCmd::Erase { chip } => {
                        emit(WorkerEvent::Log {
                            level: LogLevel::Warn,
                            text: format!("Erasing {}...", chip.name()),
                        });
                        emit(WorkerEvent::Progress {
                            label: format!("Erasing {}", chip.name()),
                            done: 0,
                            total: 0,
                        });
                        let res = auto_connect()
                            .and_then(|mut p| p.erase(&chip, &cancel_worker))
                            .map_err(|e| e.to_string());
                        emit(WorkerEvent::Done {
                            label: "Erase".into(),
                            result: res.map(|()| format!("Erased {}", chip.name())),
                        });
                    }
                    WorkerCmd::Verify { chip, expected } => {
                        let label = format!("Verifying {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("Verifying {} against buffer...", chip.name()),
                        });
                        let res = auto_connect()
                            .and_then(|mut p| {
                                p.read(&chip, &cancel_worker, &mut |done, total| {
                                    emit(WorkerEvent::Progress {
                                        label: label.clone(),
                                        done,
                                        total,
                                    });
                                })
                            })
                            .map_err(|e| e.to_string());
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
                                    result: Ok(msg),
                                });
                            }
                            Err(e) => emit(WorkerEvent::Done {
                                label: "Verify".into(),
                                result: Err(e),
                            }),
                        }
                    }
                    WorkerCmd::Write {
                        chip,
                        data,
                        erase_first,
                        verify_after,
                    } => {
                        let cap = chip.capacity_bytes();
                        if data.len() > cap {
                            emit(WorkerEvent::Done {
                                label: "Write".into(),
                                result: Err(format!(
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
                                "Programming {} ({} bytes, erase_first={erase_first}, verify={verify_after})...",
                                chip.name(),
                                cap
                            ),
                        });
                        let res = auto_connect()
                            .and_then(|mut p| {
                                p.write(&chip, &padded, erase_first, &cancel_worker, &mut |done, total| {
                                    emit(WorkerEvent::Progress {
                                        label: label.clone(),
                                        done,
                                        total,
                                    });
                                })?;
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
                                        return Err(trinkets_core::Error::Device(format!(
                                            "post-write verify failed: {} differing bytes (first at 0x{:06x})",
                                            diff.diff_bytes,
                                            diff.ranges.first().map(|r| r.start).unwrap_or(0)
                                        )));
                                    }
                                }
                                Ok(())
                            })
                            .map_err(|e| e.to_string());
                        emit(WorkerEvent::Done {
                            label: "Write".into(),
                            result: res.map(|()| {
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
