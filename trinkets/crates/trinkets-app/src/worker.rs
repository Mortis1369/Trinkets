// SPDX-License-Identifier: GPL-3.0-or-later
//! Background USB/programmer worker thread so the UI never blocks during I/O.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::thread;

use trinkets_core::{
    ChipEntry, DetectedProgrammer, Error, ProgrammerKind,
    diff::{DiffSummary, compute_diff},
    programmer::{
        BlankCheckResult, ChipIdResult, WriteOptions, WritePhase, connect_for_chip,
        detect_programmers,
    },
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
    /// Install (or with `uninstall`, remove) the Trinkets WinUSB driver.
    Driver {
        uninstall: bool,
    },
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
        options: WriteOptions,
        skip_id_check: bool,
        preferred: Option<ProgrammerKind>,
    },
}

struct QueuedCmd {
    cmd: WorkerCmd,
    cancel: Arc<AtomicBool>,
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
    tx: Sender<QueuedCmd>,
    rx: Receiver<WorkerEvent>,
    /// Cancel token for the most recently dispatched command. Each `send()` allocates
    /// a fresh token and attaches it to the queued command, so an early `cancel()` click
    /// before the worker thread wakes up can never be cleared or lost.
    active_cancel: Mutex<Arc<AtomicBool>>,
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

/// Run the elevated Windows driver helper and forward its report to the log.
#[cfg(windows)]
fn run_driver_action(uninstall: bool, emit: &impl Fn(WorkerEvent)) -> DoneOutcome {
    use trinkets_core::driver::windows::{Action, run};
    emit(WorkerEvent::Log {
        level: LogLevel::Info,
        text: "Requesting administrator rights (UAC prompt)...".into(),
    });
    match run(if uninstall { Action::Uninstall } else { Action::Install }) {
        Ok(report) => {
            for line in &report.lines {
                let level = if line.starts_with("ERROR") {
                    LogLevel::Error
                } else if line.starts_with("warning") {
                    LogLevel::Warn
                } else {
                    LogLevel::Info
                };
                emit(WorkerEvent::Log {
                    level,
                    text: line.clone(),
                });
            }
            match (report.ok, uninstall) {
                (true, false) => DoneOutcome::Ok("WinUSB driver installed".into()),
                (true, true) => DoneOutcome::Ok("Trinkets driver packages and certificates removed".into()),
                (false, _) => DoneOutcome::Err("driver helper reported errors (see log)".into()),
            }
        }
        Err(e) => DoneOutcome::Err(e.to_string()),
    }
}

#[cfg(not(windows))]
fn run_driver_action(_uninstall: bool, _emit: &impl Fn(WorkerEvent)) -> DoneOutcome {
    DoneOutcome::Err(if cfg!(target_os = "linux") {
        "No driver install on Linux: copy the udev rule from this dialog instead".into()
    } else {
        "No driver is needed on this platform".into()
    })
}

impl HardwareWorker {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<QueuedCmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();

        thread::spawn(move || {
            let emit = |evt: WorkerEvent| {
                let _ = evt_tx.send(evt);
                ctx.request_repaint();
            };

            while let Ok(QueuedCmd { cmd, cancel }) = cmd_rx.recv() {
                match cmd {
                    WorkerCmd::ScanProgrammers => {
                        let res = detect_programmers().map_err(|e| e.to_string());
                        emit(WorkerEvent::ScanResult(res));
                    }
                    WorkerCmd::Driver { uninstall } => {
                        let label = if uninstall { "Driver removal" } else { "Driver install" };
                        let outcome = run_driver_action(uninstall, &emit);
                        emit(WorkerEvent::Done {
                            label: label.into(),
                            outcome,
                        });
                        // Bindings may have changed: refresh the programmer list.
                        emit(WorkerEvent::ScanResult(
                            detect_programmers().map_err(|e| e.to_string()),
                        ));
                    }
                    WorkerCmd::ReadId { chip, preferred } => {
                        if cancel.load(Ordering::Relaxed) {
                            emit(WorkerEvent::Done {
                                label: "Read ID".into(),
                                outcome: DoneOutcome::Cancelled,
                            });
                            continue;
                        }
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
                        if cancel.load(Ordering::Relaxed) {
                            emit(WorkerEvent::Done {
                                label: "Read".into(),
                                outcome: DoneOutcome::Cancelled,
                            });
                            continue;
                        }
                        let label = format!("Reading {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("{label} ({} bytes)...", chip.capacity_bytes()),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            p.read(&chip, &cancel, &mut |done, total| {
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
                        if cancel.load(Ordering::Relaxed) {
                            emit(WorkerEvent::Done {
                                label: "Blank Check".into(),
                                outcome: DoneOutcome::Cancelled,
                            });
                            continue;
                        }
                        let label = format!("Blank check {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("Running blank check on {}...", chip.name()),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            p.blank_check(&chip, &cancel, &mut |done, total| {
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
                        if cancel.load(Ordering::Relaxed) {
                            emit(WorkerEvent::Done {
                                label: "Erase".into(),
                                outcome: DoneOutcome::Cancelled,
                            });
                            continue;
                        }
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
                            p.erase(&chip, &cancel)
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
                        if cancel.load(Ordering::Relaxed) {
                            emit(WorkerEvent::Done {
                                label: "Verify".into(),
                                outcome: DoneOutcome::Cancelled,
                            });
                            continue;
                        }
                        let label = format!("Verifying {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("Verifying {} against buffer...", chip.name()),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            p.read(&chip, &cancel, &mut |done, total| {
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
                        options,
                        skip_id_check,
                        preferred,
                    } => {
                        if cancel.load(Ordering::Relaxed) {
                            emit(WorkerEvent::Done {
                                label: "Write".into(),
                                outcome: DoneOutcome::Cancelled,
                            });
                            continue;
                        }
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
                        let wlabel = format!("Writing {}", chip.name());
                        let vlabel = format!("Verifying {}", chip.name());
                        emit(WorkerEvent::Log {
                            level: LogLevel::Warn,
                            text: format!(
                                "Programming {} ({} bytes, erase={}, unprotect={}, verify={}, protect={})...",
                                chip.name(),
                                cap,
                                options.erase_first,
                                options.unprotect_before,
                                options.verify_after,
                                options.protect_after
                            ),
                        });
                        let res = connect_for_chip(&chip, preferred).and_then(|mut p| {
                            check_chip_id_before_destructive(&mut *p, &chip, skip_id_check, &emit)?;
                            let outcome = p.write_with_options(
                                &chip,
                                &padded,
                                options,
                                &cancel,
                                &mut |phase, done, total| {
                                    let label = match phase {
                                        WritePhase::Write => wlabel.clone(),
                                        WritePhase::Verify => vlabel.clone(),
                                    };
                                    emit(WorkerEvent::Progress { label, done, total });
                                },
                            )?;
                            if let Some((diff, readback)) = outcome.verify_mismatch {
                                let diff_bytes = diff.diff_bytes;
                                let first_off = diff.ranges.first().map(|r| r.start).unwrap_or(0);
                                emit(WorkerEvent::VerifyComplete {
                                    summary: diff,
                                    readback,
                                });
                                return Err(Error::Device(format!(
                                    "post-write verify failed: {diff_bytes} differing bytes (first at 0x{first_off:06x})"
                                )));
                            }
                            Ok(())
                        });
                        emit(WorkerEvent::Done {
                            label: "Write".into(),
                            outcome: DoneOutcome::from_result(res, |()| {
                                if options.verify_after {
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
            active_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
        }
    }

    pub fn send(&self, cmd: WorkerCmd) {
        let token = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.active_cancel.lock() {
            *guard = Arc::clone(&token);
        }
        let _ = self.tx.send(QueuedCmd { cmd, cancel: token });
    }

    pub fn cancel(&self) {
        if let Ok(guard) = self.active_cancel.lock() {
            guard.store(true, Ordering::Relaxed);
        }
    }

    pub fn try_recv(&self) -> Option<WorkerEvent> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_command_cancel_token_is_not_lost_when_cancelled_before_dequeue() {
        let (tx, rx) = mpsc::channel::<QueuedCmd>();
        let active = Mutex::new(Arc::new(AtomicBool::new(false)));

        // Simulate UI sending a command and clicking Cancel before the worker dequeues it.
        let tok1 = Arc::new(AtomicBool::new(false));
        *active.lock().unwrap() = Arc::clone(&tok1);
        tx.send(QueuedCmd {
            cmd: WorkerCmd::ScanProgrammers,
            cancel: tok1,
        })
        .unwrap();

        // User clicks Cancel while command 1 is still sitting in the channel.
        active.lock().unwrap().store(true, Ordering::Relaxed);

        // Next command gets a fresh uncancelled token.
        let tok2 = Arc::new(AtomicBool::new(false));
        *active.lock().unwrap() = Arc::clone(&tok2);
        tx.send(QueuedCmd {
            cmd: WorkerCmd::ScanProgrammers,
            cancel: tok2,
        })
        .unwrap();

        let first = rx.recv().unwrap();
        let second = rx.recv().unwrap();
        assert!(
            first.cancel.load(Ordering::Relaxed),
            "early cancel on queued command 1 must be preserved"
        );
        assert!(
            !second.cancel.load(Ordering::Relaxed),
            "subsequent command 2 must start with a clean cancel token"
        );
    }
}
