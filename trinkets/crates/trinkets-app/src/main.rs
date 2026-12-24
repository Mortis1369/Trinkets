// SPDX-License-Identifier: GPL-3.0-or-later
//! Trinkets GUI — Dark-only VS Code-style universal hardware programmer workbench.
//!
//! Credits (per Project.md):
//! - minipro (GPLv3): XGecu T48/T56/TL866II+ protocol and `infoic.xml` chip database.
//! - AsProgrammer (dregmod fork, MIT): CH341A SPI/I2C/Microwire protocol and `chiplist.xml`.
//! - NeoProgrammer (GPLv3 binary release): CH341B device coverage and flash robustness rules.

mod file_dialog;
mod hex_view;
mod theme;
mod worker;

use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText};
use trinkets_core::{
    BinaryBuffer, ChipDatabase, ChipEntry, ChipFilter, DetectedProgrammer, DiffSummary,
    ProgrammerKind,
    db::ChipRef,
    diff::compute_diff,
    hexfile::{LoadAddressMode, decode_image_with_mode, encode_intel_hex},
    programmer::WriteOptions,
};

use crate::{
    file_dialog::{BrowserMode, BrowserOutcome, DialogResult, FileBrowserModal},
    hex_view::{CompareAction, HexViewState, show_side_by_side_compare, show_single_hex},
    worker::{BufferSlot, DoneOutcome, HardwareWorker, LogLevel, WorkerCmd, WorkerEvent},
};

const VERIFY_READBACK_LABEL: &str = "Chip Readback (Verify)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    HexEditor,
    Compare,
}

#[derive(Debug, Clone)]
enum ConfirmAction {
    Erase,
    Write,
}

/// Deferred action waiting for the user to confirm discarding unsaved buffer edits.
#[derive(Debug, Clone)]
enum PendingBufferAction {
    CreateNew,
    PickOpenFile(BufferSlot),
    LoadPath(BufferSlot, PathBuf),
    ReadChip {
        chip: ChipEntry,
        target: BufferSlot,
    },
    CopyBToA,
}

impl PendingBufferAction {
    fn target_slot(&self) -> BufferSlot {
        match self {
            Self::CreateNew | Self::CopyBToA => BufferSlot::A,
            Self::PickOpenFile(slot)
            | Self::LoadPath(slot, _)
            | Self::ReadChip { target: slot, .. } => *slot,
        }
    }

    fn description(&self) -> &'static str {
        match self {
            Self::CreateNew => "create a new blank buffer",
            Self::PickOpenFile(_) | Self::LoadPath(_, _) => "load a file",
            Self::ReadChip { .. } => "read from the chip",
            Self::CopyBToA => "copy Buffer B into Buffer A",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum BrowserTarget {
    Open(BufferSlot),
    SaveA,
}

struct LogEntry {
    level: LogLevel,
    text: String,
}

struct TrinketsApp {
    worker: HardwareWorker,
    programmers: Vec<DetectedProgrammer>,
    selected_programmer: Option<usize>,
    scanning: bool,

    // Chip database selection & search cache
    chip_query: String,
    chip_filter: ChipFilter,
    search_hits: Vec<ChipRef>,
    selected_chip: Option<ChipEntry>,

    // Buffers & diff state
    buf_a: BinaryBuffer,
    buf_b: BinaryBuffer,
    diff: DiffSummary,
    view_mode: ViewMode,
    read_target: BufferSlot,
    hex_state: HexViewState,

    // Programmer & file options
    erase_before_write: bool,
    unprotect_before_write: bool,
    protect_after_write: bool,
    verify_after_write: bool,
    skip_id_check: bool,
    rebase_hex_to_lowest: bool,
    busy_label: Option<String>,
    progress: (usize, usize),

    // Modals & drawers
    show_console: bool,
    show_credits: bool,
    show_drivers: bool,
    confirm_action: Option<ConfirmAction>,
    pending_overwrite: Option<PendingBufferAction>,
    pending_verify_mismatch: Option<(DiffSummary, Vec<u8>)>,
    file_browser: Option<(FileBrowserModal, BrowserTarget)>,
    logs: Vec<LogEntry>,
}

impl TrinketsApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_dark_theme(&cc.egui_ctx);
        let db = ChipDatabase::global();
        let selected_chip = db.find_xgecu("SST27SF512@DIP28");
        let chip_filter = ChipFilter::T48;
        let search_hits = db.search("SST27SF512", chip_filter, 120);

        let worker = HardwareWorker::spawn(cc.egui_ctx.clone());
        worker.send(WorkerCmd::ScanProgrammers);

        let mut app = Self {
            worker,
            programmers: Vec::new(),
            selected_programmer: None,
            scanning: true,
            chip_query: "SST27SF512".into(),
            chip_filter,
            search_hits,
            selected_chip,
            buf_a: BinaryBuffer::empty("Untitled A"),
            buf_b: BinaryBuffer::empty("Untitled B"),
            diff: DiffSummary::default(),
            view_mode: ViewMode::HexEditor,
            read_target: BufferSlot::A,
            hex_state: HexViewState::default(),
            erase_before_write: true,
            unprotect_before_write: true,
            protect_after_write: false,
            verify_after_write: true,
            skip_id_check: false,
            rebase_hex_to_lowest: false,
            busy_label: None,
            progress: (0, 0),
            show_console: true,
            show_credits: false,
            show_drivers: false,
            confirm_action: None,
            pending_overwrite: None,
            pending_verify_mismatch: None,
            file_browser: None,
            logs: Vec::new(),
        };
        app.log(
            LogLevel::Info,
            format!(
                "Loaded embedded chip database: {} XGecu aliases ({} T48), {} CH341A/Serial chips.",
                db.xgecu_aliases.len(),
                db.t48_alias_count(),
                db.serial_chips.len()
            ),
        );
        app
    }

    fn log(&mut self, level: LogLevel, text: impl Into<String>) {
        self.logs.push(LogEntry {
            level,
            text: text.into(),
        });
        if self.logs.len() > 500 {
            self.logs.drain(0..100);
        }
    }

    fn refresh_search(&mut self) {
        let db = ChipDatabase::global();
        self.search_hits = db.search(&self.chip_query, self.chip_filter, 200);
    }

    fn recompute_diff(&mut self) {
        self.diff = compute_diff(&self.buf_a.data, &self.buf_b.data);
    }

    fn active_programmer(&self) -> Option<&DetectedProgrammer> {
        self.selected_programmer
            .and_then(|idx| self.programmers.get(idx))
            .or_else(|| self.programmers.first())
    }

    fn preferred_programmer_kind(&self) -> Option<ProgrammerKind> {
        self.selected_programmer
            .and_then(|idx| self.programmers.get(idx))
            .map(|p| p.kind)
    }

    fn slot_is_modified(&self, slot: BufferSlot) -> bool {
        match slot {
            BufferSlot::A => self.buf_a.modified,
            BufferSlot::B => self.buf_b.modified,
        }
    }

    /// Run `action` immediately if the target buffer has no unsaved edits, otherwise ask first.
    fn request_buffer_action(&mut self, action: PendingBufferAction) {
        if self.slot_is_modified(action.target_slot()) {
            self.pending_overwrite = Some(action);
        } else {
            self.execute_buffer_action(action);
        }
    }

    fn execute_buffer_action(&mut self, action: PendingBufferAction) {
        match action {
            PendingBufferAction::CreateNew => self.create_new_buffer(),
            PendingBufferAction::PickOpenFile(slot) => self.open_file_dialog(slot),
            PendingBufferAction::LoadPath(slot, path) => self.load_file_into(slot, path),
            PendingBufferAction::ReadChip { chip, target } => {
                self.busy_label = Some("Reading...".into());
                self.worker.send(WorkerCmd::Read {
                    chip,
                    target,
                    preferred: self.preferred_programmer_kind(),
                });
            }
            PendingBufferAction::CopyBToA => {
                self.buf_a = self.buf_b.clone();
                self.buf_a.modified = true;
                self.recompute_diff();
                self.log(LogLevel::Info, "Copied Buffer B into Buffer A.");
            }
        }
    }

    fn open_file_dialog(&mut self, slot: BufferSlot) {
        let title = match slot {
            BufferSlot::A => "Load Firmware Image into Buffer A",
            BufferSlot::B => "Load Firmware Image into Buffer B (Compare)",
        };
        match file_dialog::pick_open_file(title) {
            DialogResult::Selected(path) => self.load_file_into(slot, path),
            DialogResult::Cancelled => {}
            DialogResult::Unavailable => {
                self.log(
                    LogLevel::Info,
                    "Native OS file dialog unavailable; opened built-in file browser.",
                );
                self.file_browser = Some((
                    FileBrowserModal::new(title, BrowserMode::Open, None),
                    BrowserTarget::Open(slot),
                ));
            }
        }
    }

    fn load_file_into(&mut self, slot: BufferSlot, path: PathBuf) {
        let blank = self
            .selected_chip
            .as_ref()
            .map_or(0xff, ChipEntry::blank_value);
        let addr_mode = if self.rebase_hex_to_lowest {
            LoadAddressMode::RebaseToLowest
        } else {
            LoadAddressMode::Absolute
        };
        match std::fs::read(&path) {
            Ok(raw) => match decode_image_with_mode(&path, &raw, blank, addr_mode) {
                Ok(img) => {
                    let label = path
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    let len = img.data.len();
                    let fmt_label = img.format.label();
                    let rebase_note = if img.base_address != 0 {
                        format!(", rebased from 0x{:08X}", img.base_address)
                    } else {
                        String::new()
                    };
                    let buf = BinaryBuffer::from_bytes(label.clone(), Some(path), img.data);
                    match slot {
                        BufferSlot::A => self.buf_a = buf,
                        BufferSlot::B => {
                            self.buf_b = buf;
                            self.view_mode = ViewMode::Compare;
                        }
                    }
                    self.recompute_diff();
                    self.log(
                        LogLevel::Ok,
                        format!(
                            "Loaded {label} ({len} bytes, {fmt_label}{rebase_note}) into Buffer {slot:?}"
                        ),
                    );
                }
                Err(e) => self.log(
                    LogLevel::Error,
                    format!("Failed to decode {}: {e}", path.display()),
                ),
            },
            Err(e) => self.log(LogLevel::Error, format!("Failed to read file: {e}")),
        }
    }

    fn save_buffer_a(&mut self) {
        if self.buf_a.is_empty() {
            self.log(LogLevel::Warn, "Buffer A is empty; nothing to save.");
            return;
        }
        let default_name = self
            .selected_chip
            .as_ref()
            .map(|c| format!("{}.bin", c.name().replace('@', "_")))
            .unwrap_or_else(|| "dump.bin".into());
        match file_dialog::pick_save_file("Save Firmware Image", &default_name) {
            DialogResult::Selected(path) => self.write_buffer_a_to(path),
            DialogResult::Cancelled => {}
            DialogResult::Unavailable => {
                self.log(
                    LogLevel::Info,
                    "Native OS save dialog unavailable; opened built-in file browser.",
                );
                self.file_browser = Some((
                    FileBrowserModal::new(
                        "Save Firmware Image",
                        BrowserMode::Save,
                        Some(&default_name),
                    ),
                    BrowserTarget::SaveA,
                ));
            }
        }
    }

    fn write_buffer_a_to(&mut self, path: PathBuf) {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let (write_res, fmt_label) = if ext == "hex" || ext == "ihx" {
            let text = encode_intel_hex(&self.buf_a.data);
            (std::fs::write(&path, text), "Intel HEX")
        } else {
            (std::fs::write(&path, &self.buf_a.data), "Raw Binary")
        };
        match write_res {
            Ok(()) => {
                self.buf_a.path = Some(path.clone());
                if let Some(name) = path.file_name() {
                    self.buf_a.label = name.to_string_lossy().into_owned();
                }
                self.buf_a.modified = false;
                self.log(
                    LogLevel::Ok,
                    format!(
                        "Saved {} bytes ({fmt_label}) to {}",
                        self.buf_a.len(),
                        path.display()
                    ),
                );
            }
            Err(e) => self.log(LogLevel::Error, format!("Save failed: {e}")),
        }
    }

    fn create_new_buffer(&mut self) {
        let (size, blank, label) = if let Some(chip) = &self.selected_chip {
            (
                chip.capacity_bytes().max(256),
                chip.blank_value(),
                format!("New ({})", chip.name()),
            )
        } else {
            (65536, 0xff, "New (64 KiB)".into())
        };
        self.buf_a = BinaryBuffer::new_filled(label, size, blank);
        self.recompute_diff();
        self.log(
            LogLevel::Info,
            format!("Created new blank buffer ({size} bytes filled with 0x{blank:02X})."),
        );
    }

    fn apply_verify_readback(&mut self, summary: DiffSummary, readback: Vec<u8>) {
        self.buf_b = BinaryBuffer::from_bytes(VERIFY_READBACK_LABEL, None, readback);
        self.diff = summary;
        self.view_mode = ViewMode::Compare;
        if let Some(first) = self.diff.ranges.first() {
            self.hex_state.jump_to(first.start);
        }
    }

    fn poll_worker(&mut self) {
        while let Some(evt) = self.worker.try_recv() {
            match evt {
                WorkerEvent::ScanResult(Ok(list)) => {
                    self.scanning = false;
                    // Keep previously selected programmer kind if still attached; otherwise pick first ready.
                    let prev_kind = self.preferred_programmer_kind();
                    self.selected_programmer = prev_kind
                        .and_then(|k| list.iter().position(|p| p.kind == k && p.driver_ready))
                        .or_else(|| list.iter().position(|p| p.driver_ready))
                        .or_else(|| (!list.is_empty()).then_some(0));

                    if let Some(active) = self
                        .selected_programmer
                        .and_then(|idx| list.get(idx))
                    {
                        let auto_filter = active.kind.chip_filter();
                        if auto_filter != self.chip_filter {
                            self.chip_filter = auto_filter;
                            self.refresh_search();
                        }
                        for p in &list {
                            self.log(
                                if p.driver_ready {
                                    LogLevel::Ok
                                } else {
                                    LogLevel::Warn
                                },
                                format!(
                                    "Detected {} ({:04X}:{:04X}) — {}",
                                    p.kind.display_name(),
                                    p.vid,
                                    p.pid,
                                    p.details
                                ),
                            );
                        }
                    } else {
                        self.log(
                            LogLevel::Warn,
                            "No supported USB programmer detected (checked XGecu & CH341A).",
                        );
                    }
                    self.programmers = list;
                }
                WorkerEvent::ScanResult(Err(e)) => {
                    self.scanning = false;
                    self.log(LogLevel::Error, format!("USB scan failed: {e}"));
                }
                WorkerEvent::Progress { label, done, total } => {
                    self.busy_label = Some(label);
                    self.progress = (done, total);
                }
                WorkerEvent::Log { level, text } => self.log(level, text),
                WorkerEvent::ReadComplete {
                    target,
                    chip_name,
                    data,
                } => {
                    let buf = BinaryBuffer::from_bytes(format!("Chip: {chip_name}"), None, data);
                    match target {
                        BufferSlot::A => self.buf_a = buf,
                        BufferSlot::B => {
                            self.buf_b = buf;
                            self.view_mode = ViewMode::Compare;
                        }
                    }
                    self.recompute_diff();
                }
                WorkerEvent::IdComplete(res) => {
                    let lvl = if res.matches {
                        LogLevel::Ok
                    } else {
                        LogLevel::Warn
                    };
                    self.log(
                        lvl,
                        format!(
                            "ID 0x{:06X} (type {}) vs expected 0x{:06X}",
                            res.id, res.id_type, res.expected
                        ),
                    );
                }
                WorkerEvent::BlankComplete(bc) => {
                    let lvl = if bc.is_blank {
                        LogLevel::Ok
                    } else {
                        LogLevel::Warn
                    };
                    self.log(
                        lvl,
                        if bc.is_blank {
                            format!("Blank check passed (all 0x{:02X}).", bc.blank_value)
                        } else if let Some((a, b)) = bc.first_non_blank {
                            format!("Chip is NOT blank: first non-blank 0x{b:02X} at 0x{a:06X}")
                        } else {
                            "Chip is NOT blank.".into()
                        },
                    );
                }
                WorkerEvent::VerifyComplete { summary, readback } => {
                    if !summary.is_identical() {
                        let b_is_safe_to_replace = self.buf_b.is_empty()
                            || (self.buf_b.label == VERIFY_READBACK_LABEL && !self.buf_b.modified);
                        if b_is_safe_to_replace {
                            self.apply_verify_readback(summary, readback);
                        } else {
                            self.pending_verify_mismatch = Some((summary, readback));
                        }
                    }
                }
                WorkerEvent::Done { label, outcome } => {
                    self.busy_label = None;
                    self.progress = (0, 0);
                    match outcome {
                        DoneOutcome::Ok(msg) => self.log(LogLevel::Ok, format!("[{label}] {msg}")),
                        DoneOutcome::Cancelled => {
                            self.log(LogLevel::Warn, format!("[{label}] Operation cancelled."))
                        }
                        DoneOutcome::Err(e) => self.log(LogLevel::Error, format!("[{label}] {e}")),
                    }
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for (idx, path) in dropped.into_iter().enumerate() {
            let slot = if idx == 0 && self.view_mode == ViewMode::HexEditor {
                BufferSlot::A
            } else if idx >= 1 || (!self.buf_a.is_empty() && self.buf_b.is_empty()) {
                BufferSlot::B
            } else {
                BufferSlot::A
            };
            self.request_buffer_action(PendingBufferAction::LoadPath(slot, path));
        }
    }

    fn has_ready_programmer(&self) -> bool {
        if let Some(p) = self.active_programmer() {
            p.driver_ready
        } else {
            false
        }
    }

    fn draw_top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("TRINKETS")
                    .size(16.0)
                    .strong()
                    .color(theme::ACCENT_BRIGHT),
            );
            ui.label(
                RichText::new("Universal Hardware Programmer")
                    .small()
                    .color(theme::TEXT_MUTED),
            );

            ui.separator();

            // Active programmer pill
            if let Some(p) = self.active_programmer() {
                let (bg, fg) = if p.driver_ready {
                    (Color32::from_rgb(0x13, 0x33, 0x26), theme::OK_GREEN)
                } else {
                    (Color32::from_rgb(0x3a, 0x2a, 0x10), theme::WARN_AMBER)
                };
                theme::pill(
                    ui,
                    &format!("{} • {}", p.kind.display_name(), p.firmware),
                    bg,
                    fg,
                );
            } else if self.scanning {
                theme::pill(ui, "Scanning USB...", theme::BG_WIDGET, theme::TEXT_MUTED);
            } else {
                theme::pill(ui, "No Programmer", theme::BG_WIDGET, theme::TEXT_DIM);
            }

            // Selected chip pill
            if let Some(chip) = &self.selected_chip {
                theme::pill(
                    ui,
                    &format!("{} • {}", chip.name(), format_size(chip.capacity_bytes())),
                    theme::BG_SURFACE,
                    theme::TEXT_PRIMARY,
                );
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Credits").clicked() {
                    self.show_credits = true;
                }
                if ui.button("Drivers").clicked() {
                    self.show_drivers = true;
                }
                ui.separator();
                let cmp_btn = egui::Button::new(
                    RichText::new("Compare (A | B)").color(if self.view_mode == ViewMode::Compare {
                        Color32::WHITE
                    } else {
                        theme::TEXT_MUTED
                    }),
                )
                .fill(if self.view_mode == ViewMode::Compare {
                    theme::ACCENT
                } else {
                    theme::BG_WIDGET
                });
                if ui.add(cmp_btn).clicked() {
                    self.view_mode = ViewMode::Compare;
                    self.recompute_diff();
                }

                let hex_btn = egui::Button::new(
                    RichText::new("Hex View").color(if self.view_mode == ViewMode::HexEditor {
                        Color32::WHITE
                    } else {
                        theme::TEXT_MUTED
                    }),
                )
                .fill(if self.view_mode == ViewMode::HexEditor {
                    theme::ACCENT
                } else {
                    theme::BG_WIDGET
                });
                if ui.add(hex_btn).clicked() {
                    self.view_mode = ViewMode::HexEditor;
                }
            });
        });
    }

    fn draw_left_panel(&mut self, ui: &mut egui::Ui) {
        let is_busy = self.busy_label.is_some();

        // 1. Programmer Auto-Detection & Selection
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("PROGRAMMER")
                    .small()
                    .strong()
                    .color(theme::TEXT_MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!self.scanning && !is_busy, egui::Button::new("Rescan"))
                    .clicked()
                {
                    self.scanning = true;
                    self.worker.send(WorkerCmd::ScanProgrammers);
                }
            });
        });

        let mut clicked_prog: Option<usize> = None;
        if self.programmers.is_empty() {
            egui::Frame::new()
                .fill(theme::BG_SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::BORDER))
                .corner_radius(egui::CornerRadius::same(4))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Plug in a T48 or CH341A programmer and click Rescan.")
                            .small()
                            .color(theme::TEXT_DIM),
                    );
                });
        } else {
            for (idx, p) in self.programmers.iter().enumerate() {
                let is_selected = self.selected_programmer == Some(idx);
                let border = if is_selected {
                    theme::ACCENT
                } else {
                    theme::BORDER
                };
                egui::Frame::new()
                    .fill(theme::BG_SURFACE)
                    .stroke(egui::Stroke::new(1.0, border))
                    .corner_radius(egui::CornerRadius::same(4))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let dot = if p.driver_ready {
                                theme::OK_GREEN
                            } else {
                                theme::WARN_AMBER
                            };
                            ui.label(RichText::new("●").color(dot));
                            if ui
                                .selectable_label(is_selected, RichText::new(p.kind.display_name()).strong())
                                .clicked()
                            {
                                clicked_prog = Some(idx);
                            }
                        });
                        ui.label(
                            RichText::new(format!(
                                "VID:PID {:04X}:{:04X}  {}",
                                p.vid, p.pid, p.details
                            ))
                            .monospace()
                            .small()
                            .color(theme::TEXT_MUTED),
                        );
                        if !p.serial.is_empty() {
                            ui.label(
                                RichText::new(format!("SN: {}", p.serial))
                                    .monospace()
                                    .small()
                                    .color(theme::TEXT_DIM),
                            );
                        }
                    });
            }
        }
        if let Some(idx) = clicked_prog {
            self.selected_programmer = Some(idx);
            if let Some(p) = self.programmers.get(idx) {
                let filter = p.kind.chip_filter();
                if filter != self.chip_filter {
                    self.chip_filter = filter;
                    self.refresh_search();
                }
            }
        }

        ui.add_space(8.0);

        // 2. Buffer / File Operations
        ui.label(
            RichText::new("BUFFER & FILES")
                .small()
                .strong()
                .color(theme::TEXT_MUTED),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button("New").clicked() {
                self.request_buffer_action(PendingBufferAction::CreateNew);
            }
            if ui.button("Load").clicked() {
                self.request_buffer_action(PendingBufferAction::PickOpenFile(BufferSlot::A));
            }
            if ui.button("Load B").clicked() {
                self.request_buffer_action(PendingBufferAction::PickOpenFile(BufferSlot::B));
            }
            if ui.button("Save").clicked() {
                self.save_buffer_a();
            }
        });
        ui.checkbox(&mut self.rebase_hex_to_lowest, "Rebase HEX")
            .on_hover_text(
                "Shift Intel HEX / S-Record addresses so the lowest address loads at 0x0000 (e.g. STM32 0x08000000, PIC32 0x1FC00000)",
            );

        ui.add_space(8.0);

        // 3. Hardware Operations
        ui.label(
            RichText::new("DEVICE ACTIONS")
                .small()
                .strong()
                .color(theme::TEXT_MUTED),
        );
        let chip_can_erase = self
            .selected_chip
            .as_ref()
            .is_some_and(ChipEntry::can_erase);
        let can_run = !is_busy && self.selected_chip.is_some() && self.has_ready_programmer();

        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(can_run, egui::Button::new("Read ID"))
                .clicked()
                && let Some(chip) = self.selected_chip.clone()
            {
                self.busy_label = Some("Reading ID...".into());
                self.worker.send(WorkerCmd::ReadId {
                    chip,
                    preferred: self.preferred_programmer_kind(),
                });
            }
            ui.add_enabled_ui(can_run, |ui| {
                if theme::accent_button(ui, "Read Chip").clicked()
                    && let Some(chip) = self.selected_chip.clone()
                {
                    let target = if self.view_mode == ViewMode::Compare {
                        self.read_target
                    } else {
                        BufferSlot::A
                    };
                    self.request_buffer_action(PendingBufferAction::ReadChip { chip, target });
                }
            });
            if ui
                .add_enabled(can_run, egui::Button::new("Blank Check"))
                .clicked()
                && let Some(chip) = self.selected_chip.clone()
            {
                self.busy_label = Some("Blank check...".into());
                self.worker.send(WorkerCmd::BlankCheck {
                    chip,
                    preferred: self.preferred_programmer_kind(),
                });
            }
            if ui
                .add_enabled(can_run && !self.buf_a.is_empty(), egui::Button::new("Verify"))
                .clicked()
                && let Some(chip) = self.selected_chip.clone()
            {
                self.busy_label = Some("Verifying...".into());
                self.worker.send(WorkerCmd::Verify {
                    chip,
                    expected: self.buf_a.data.clone(),
                    preferred: self.preferred_programmer_kind(),
                });
            }
        });

        if self.view_mode == ViewMode::Compare {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Read target:").small().color(theme::TEXT_MUTED));
                ui.selectable_value(&mut self.read_target, BufferSlot::A, "Buffer A");
                ui.selectable_value(&mut self.read_target, BufferSlot::B, "Buffer B");
            });
        }

        ui.horizontal(|ui| {
            ui.add_enabled_ui(can_run && chip_can_erase, |ui| {
                if theme::danger_button(ui, "Erase").clicked() {
                    self.confirm_action = Some(ConfirmAction::Erase);
                }
            });
            ui.add_enabled_ui(can_run && !self.buf_a.is_empty(), |ui| {
                if theme::danger_button(ui, "Write").clicked() {
                    self.confirm_action = Some(ConfirmAction::Write);
                }
            });
            if is_busy && ui.button("Cancel").clicked() {
                self.worker.cancel();
                self.log(LogLevel::Warn, "Cancellation requested...");
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.erase_before_write, "Erase first");
            ui.checkbox(&mut self.verify_after_write, "Verify after");
            ui.checkbox(&mut self.unprotect_before_write, "Unprotect")
                .on_hover_text("Clear write-protect bits before programming (preserves QE/SRWD on SPI; uses EWSR 0x50 only on SST 0xBF parts)");
            ui.checkbox(&mut self.protect_after_write, "Protect after")
                .on_hover_text("Re-enable chip write protection after write/verify (T48 chips flagged protect_after)");
            ui.checkbox(&mut self.skip_id_check, "Skip ID check")
                .on_hover_text("Bypass chip ID verification before Erase/Write (use with caution)");
        });

        ui.add_space(8.0);
        ui.separator();

        // 4. Chip Database Browser
        ui.label(
            RichText::new("TARGET CHIP")
                .small()
                .strong()
                .color(theme::TEXT_MUTED),
        );
        ui.horizontal(|ui| {
            let mut changed = false;
            changed |= ui
                .selectable_value(&mut self.chip_filter, ChipFilter::T48, "T48")
                .changed();
            changed |= ui
                .selectable_value(&mut self.chip_filter, ChipFilter::Ch341a, "CH341A")
                .changed();
            changed |= ui
                .selectable_value(&mut self.chip_filter, ChipFilter::All, "All")
                .changed();
            if changed {
                self.refresh_search();
            }
        });

        let query_resp = ui.add(
            egui::TextEdit::singleline(&mut self.chip_query)
                .desired_width(ui.available_width())
                .hint_text("Search 33,000+ chips (e.g. SST27, W25Q64, 24C256)"),
        );
        if query_resp.changed() {
            self.refresh_search();
        }

        if let Some(chip) = &self.selected_chip {
            egui::Frame::new()
                .fill(theme::BG_SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::ACCENT))
                .corner_radius(egui::CornerRadius::same(4))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(chip.name())
                            .strong()
                            .color(theme::ACCENT_BRIGHT),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} • {} • {}",
                            chip.manufacturer(),
                            chip.family_label(),
                            format_size(chip.capacity_bytes())
                        ))
                        .small()
                        .color(theme::TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(format!(
                            "ID: 0x{:06X}  Backend: {}  Erase: {}",
                            chip.chip_id(),
                            chip.backend_label(),
                            if chip.can_erase() { "Yes" } else { "No" }
                        ))
                        .monospace()
                        .small()
                        .color(theme::TEXT_DIM),
                    );
                });
        }

        ui.add_space(4.0);
        let db = ChipDatabase::global();
        egui::ScrollArea::vertical()
            .id_salt("chip_db_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for &chip_ref in &self.search_hits {
                    let entry = db.resolve(chip_ref);
                    let is_selected = self.selected_chip.as_ref().is_some_and(|c| {
                        c.name() == entry.name() && c.backend_label() == entry.backend_label()
                    });
                    let label = format!(
                        "{}  [{}]",
                        entry.name(),
                        format_size(entry.capacity_bytes())
                    );
                    if ui.selectable_label(is_selected, label).clicked() {
                        self.selected_chip = Some(entry);
                    }
                }
            });
    }

    fn draw_bottom_panel(&mut self, ui: &mut egui::Ui) {
        // Status strip + live progress bar
        ui.horizontal(|ui| {
            let toggle = if self.show_console {
                "▼ Output"
            } else {
                "▶ Output"
            };
            if ui.small_button(toggle).clicked() {
                self.show_console = !self.show_console;
            }
            if let Some(label) = &self.busy_label {
                let (done, total) = self.progress;
                let frac = if total > 0 {
                    done as f32 / total as f32
                } else {
                    0.5
                };
                ui.add(
                    egui::ProgressBar::new(frac)
                        .desired_width(220.0)
                        .fill(theme::ACCENT)
                        .text(if total > 0 {
                            format!("{label} ({:.0}%)", frac * 100.0)
                        } else {
                            label.clone()
                        }),
                );
            } else {
                ui.label(RichText::new("Ready").small().color(theme::TEXT_MUTED));
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.buf_a.is_empty() {
                    let sha = self.buf_a.sha256_hex();
                    let mod_mark = if self.buf_a.modified { " *" } else { "" };
                    ui.label(
                        RichText::new(format!(
                            "A{mod_mark}: {} B  CRC32 {:08X}  SHA256 {}…",
                            self.buf_a.len(),
                            self.buf_a.crc32(),
                            &sha[..12]
                        ))
                        .monospace()
                        .small()
                        .color(theme::TEXT_MUTED),
                    );
                }
            });
        });

        if self.show_console {
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("console_scroll")
                .max_height(110.0)
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for entry in &self.logs {
                        let color = match entry.level {
                            LogLevel::Info => theme::TEXT_MUTED,
                            LogLevel::Ok => theme::OK_GREEN,
                            LogLevel::Warn => theme::WARN_AMBER,
                            LogLevel::Error => theme::ERR_RED,
                        };
                        ui.label(RichText::new(&entry.text).monospace().small().color(color));
                    }
                });
        }
    }

    fn draw_modals(&mut self, ctx: &egui::Context) {
        // 1. Destructive hardware confirmation (Erase / Write)
        if let Some(action) = self.confirm_action.clone() {
            let chip_name = self
                .selected_chip
                .as_ref()
                .map(|c| c.name().to_string())
                .unwrap_or_default();
            let prog_name = self
                .active_programmer()
                .map(|p| p.kind.display_name())
                .unwrap_or("Auto");
            let title = match action {
                ConfirmAction::Erase => "Confirm Chip Erase",
                ConfirmAction::Write => "Confirm Chip Write",
            };
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    match action {
                        ConfirmAction::Erase => {
                            ui.label(format!(
                                "Erase all data on '{chip_name}' via {prog_name}? This cannot be undone."
                            ));
                        }
                        ConfirmAction::Write => {
                            ui.label(format!(
                                "Write Buffer A ('{}', {} bytes, CRC32 {:08X}) to '{chip_name}' via {prog_name}?",
                                self.buf_a.label,
                                self.buf_a.len(),
                                self.buf_a.crc32()
                            ));
                            ui.label(
                                RichText::new(format!(
                                    "Erase: {}  •  Unprotect: {}  •  Verify: {}  •  Protect: {}  •  ID check: {}",
                                    self.erase_before_write,
                                    self.unprotect_before_write,
                                    self.verify_after_write,
                                    self.protect_after_write,
                                    !self.skip_id_check
                                ))
                                .small()
                                .color(theme::TEXT_MUTED),
                            );
                        }
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.confirm_action = None;
                        }
                        if theme::danger_button(ui, "Proceed").clicked() {
                            if let Some(chip) = self.selected_chip.clone() {
                                let preferred = self.preferred_programmer_kind();
                                match action {
                                    ConfirmAction::Erase => {
                                        self.busy_label = Some("Erasing...".into());
                                        self.worker.send(WorkerCmd::Erase {
                                            chip,
                                            skip_id_check: self.skip_id_check,
                                            preferred,
                                        });
                                    }
                                    ConfirmAction::Write => {
                                        self.busy_label = Some("Writing...".into());
                                        self.worker.send(WorkerCmd::Write {
                                            chip,
                                            data: self.buf_a.data.clone(),
                                            options: WriteOptions {
                                                erase_first: self.erase_before_write,
                                                unprotect_before: self.unprotect_before_write,
                                                protect_after: self.protect_after_write,
                                                verify_after: self.verify_after_write,
                                            },
                                            skip_id_check: self.skip_id_check,
                                            preferred,
                                        });
                                    }
                                }
                            }
                            self.confirm_action = None;
                        }
                    });
                });
        }

        // 2. Unsaved buffer edits confirmation
        if let Some(pending) = self.pending_overwrite.clone() {
            let slot = pending.target_slot();
            egui::Window::new("Unsaved Buffer Edits")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Buffer {slot:?} has unsaved edits. Discard changes to {}?",
                        pending.description()
                    ));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.pending_overwrite = None;
                        }
                        if theme::danger_button(ui, "Discard & Continue").clicked() {
                            self.pending_overwrite = None;
                            self.execute_buffer_action(pending);
                        }
                    });
                });
        }

        // 3. Verify mismatch when Buffer B already holds user data
        if let Some((ref summary, _)) = self.pending_verify_mismatch {
            let diff_bytes = summary.diff_bytes;
            let regions = summary.ranges.len();
            let b_label = self.buf_b.label.clone();
            let mut replace = false;
            let mut keep = false;
            egui::Window::new("Verify Mismatch — Replace Buffer B?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Verify found {diff_bytes} differing bytes across {regions} regions."
                    ));
                    ui.label(
                        RichText::new(format!(
                            "Buffer B currently holds '{b_label}'. Replace Buffer B with the chip readback to inspect diffs?"
                        ))
                        .small()
                        .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Keep Buffer B").clicked() {
                            keep = true;
                        }
                        if theme::accent_button(ui, "Load Readback into B").clicked() {
                            replace = true;
                        }
                    });
                });
            if replace {
                if let Some((summary, readback)) = self.pending_verify_mismatch.take() {
                    self.apply_verify_readback(summary, readback);
                }
            } else if keep {
                self.pending_verify_mismatch = None;
            }
        }

        // 4. Built-in egui file browser fallback
        if let Some((mut browser, target)) = self.file_browser.take() {
            match browser.show(ctx) {
                BrowserOutcome::Open => {
                    self.file_browser = Some((browser, target));
                }
                BrowserOutcome::Cancelled => {}
                BrowserOutcome::Selected(path) => match target {
                    BrowserTarget::Open(slot) => self.load_file_into(slot, path),
                    BrowserTarget::SaveA => self.write_buffer_a_to(path),
                },
            }
        }

        // 5. Credits modal
        if self.show_credits {
            egui::Window::new("Credits & Open-Source Attribution")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new("Trinkets — Universal Hardware Programmer")
                            .strong()
                            .color(theme::ACCENT_BRIGHT),
                    );
                    ui.label(
                        RichText::new("License: GNU GPL-3.0-or-later")
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(
                            "Trinkets builds upon protocol research and chip databases from:",
                        )
                        .small(),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new("• minipro (GPLv3)").strong());
                    ui.label(
                        RichText::new(
                            "  XGecu T48/T56/TL866II+ USB protocol & infoic.xml device database.",
                        )
                        .small()
                        .color(theme::TEXT_MUTED),
                    );
                    ui.label(RichText::new("• AsProgrammer — dregmod fork (MIT)").strong());
                    ui.label(
                        RichText::new(
                            "  CH341A SPI/I2C/Microwire protocol & chiplist.xml serial device table.",
                        )
                        .small()
                        .color(theme::TEXT_MUTED),
                    );
                    ui.label(RichText::new("• NeoProgrammer (GPLv3)").strong());
                    ui.label(
                        RichText::new(
                            "  CH341A/B device coverage, adapter notes, and flash robustness practices.",
                        )
                        .small()
                        .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(10.0);
                    if theme::accent_button(ui, "Close").clicked() {
                        self.show_credits = false;
                    }
                });
        }

        // 6. Drivers & Cross-Platform USB Setup modal
        if self.show_drivers {
            let udev_rules = trinkets_core::driver::udev_rules();
            let is_busy = self.busy_label.is_some();
            egui::Window::new("Drivers & Cross-Platform USB Setup")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(
                            "Pure-Rust userspace USB (nusb) — no libusb runtime required.",
                        )
                        .strong(),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new("Windows:")
                            .strong()
                            .color(theme::ACCENT_BRIGHT),
                    );
                    ui.label(
                        RichText::new(
                            "Trinkets drives every programmer through Microsoft's built-in WinUSB driver. \
                             Install binds XGecu (A466:0A53, A466:1A86) and CH341A/B (1A86:5512) to WinUSB \
                             after one administrator prompt. Programmers already on WinUSB (e.g. a T48 set \
                             up by Xgpro) are left alone. A CH341A moved off the WCH driver stops working \
                             with WCH-based tools until you click Remove.",
                        )
                        .small(),
                    );
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                cfg!(windows) && !is_busy,
                                egui::Button::new("Install WinUSB driver"),
                            )
                            .clicked()
                        {
                            self.busy_label = Some("Installing driver...".into());
                            self.worker.send(WorkerCmd::Driver { uninstall: false });
                        }
                        if ui
                            .add_enabled(
                                cfg!(windows) && !is_busy,
                                egui::Button::new("Remove Trinkets driver"),
                            )
                            .clicked()
                        {
                            self.busy_label = Some("Removing driver...".into());
                            self.worker.send(WorkerCmd::Driver { uninstall: true });
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Linux (/etc/udev/rules.d/60-trinkets.rules):")
                            .strong()
                            .color(theme::ACCENT_BRIGHT),
                    );
                    ui.code(udev_rules.as_str());
                    if ui.button("Copy udev rules").clicked() {
                        ctx.copy_text(udev_rules.clone());
                        self.log(LogLevel::Ok, "Copied Linux udev rules to clipboard.");
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("macOS:")
                            .strong()
                            .color(theme::ACCENT_BRIGHT),
                    );
                    ui.label(
                        RichText::new(
                            "• Native IOKit userspace access works without kernel extensions.",
                        )
                        .small(),
                    );
                    ui.add_space(8.0);
                    if theme::accent_button(ui, "Close").clicked() {
                        self.show_drivers = false;
                    }
                });
        }
    }
}

impl eframe::App for TrinketsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_worker();
        let ctx = ui.ctx().clone();
        self.handle_dropped_files(&ctx);

        egui::Panel::top("top_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_VOID)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| self.draw_top_bar(ui));

        egui::Panel::bottom("bottom_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_VOID)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(12, 6)),
            )
            .show(ui, |ui| self.draw_bottom_panel(ui));

        egui::Panel::left("left_sidebar")
            .default_size(295.0)
            .size_range(250.0..=420.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_PANEL)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ui, |ui| self.draw_left_panel(ui));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_VOID)
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ui, |ui| match self.view_mode {
                ViewMode::HexEditor => {
                    if show_single_hex(ui, &mut self.buf_a, &mut self.hex_state) {
                        self.recompute_diff();
                    }
                }
                ViewMode::Compare => {
                    match show_side_by_side_compare(
                        ui,
                        &self.buf_a,
                        &self.buf_b,
                        &self.diff,
                        &mut self.hex_state,
                    ) {
                        CompareAction::None => {}
                        CompareAction::LoadA => {
                            self.request_buffer_action(PendingBufferAction::PickOpenFile(
                                BufferSlot::A,
                            ));
                        }
                        CompareAction::LoadB => {
                            self.request_buffer_action(PendingBufferAction::PickOpenFile(
                                BufferSlot::B,
                            ));
                        }
                        CompareAction::SwapAB => {
                            std::mem::swap(&mut self.buf_a, &mut self.buf_b);
                            self.recompute_diff();
                        }
                        CompareAction::CopyBToA => {
                            self.request_buffer_action(PendingBufferAction::CopyBToA);
                        }
                    }
                }
            });

        self.draw_modals(&ctx);
    }
}

fn format_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{} MiB", bytes / (1024 * 1024))
    } else if bytes >= 1024 {
        format!("{} KiB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

fn main() -> eframe::Result<()> {
    // Elevated Windows driver helper (started by "Install WinUSB driver").
    if let Some(code) = trinkets_core::driver::elevated_entry() {
        std::process::exit(code);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Trinkets — Universal Hardware Programmer")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([920.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Trinkets",
        options,
        Box::new(|cc| Ok(Box::new(TrinketsApp::new(cc)))),
    )
}
