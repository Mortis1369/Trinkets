// SPDX-License-Identifier: GPL-3.0-or-later
//! High-performance virtualized Hex/ASCII editor and Side-by-Side Diff viewer.

use egui::{Color32, FontId, RichText, ScrollArea, Sense, Stroke, Ui};
use trinkets_core::diff::{BinaryBuffer, DiffSummary, byte_differs};

use crate::theme;

const BYTES_PER_ROW: usize = 16;
const ROW_HEIGHT: f32 = 20.0;

pub struct HexViewState {
    pub selected_offset: Option<usize>,
    pub goto_input: String,
    pub edit_hex_input: String,
    /// When set, the next frame scrolls directly to this byte offset's row.
    pub scroll_to_offset: Option<usize>,
}

impl Default for HexViewState {
    fn default() -> Self {
        Self {
            selected_offset: None,
            goto_input: String::new(),
            edit_hex_input: String::new(),
            scroll_to_offset: None,
        }
    }
}

impl HexViewState {
    pub fn jump_to(&mut self, offset: usize) {
        self.selected_offset = Some(offset);
        self.scroll_to_offset = Some(offset);
    }
}

fn ascii_char(b: u8) -> char {
    if (0x20..=0x7e).contains(&b) {
        b as char
    } else {
        '.'
    }
}

/// Render the single-buffer virtualized Hex + ASCII editor.
pub fn show_single_hex(ui: &mut Ui, buf: &mut BinaryBuffer, state: &mut HexViewState) -> bool {
    let mut edited = false;

    // Toolbar above the hex table: Go-to-address + inline byte editor.
    ui.horizontal(|ui| {
        ui.label(RichText::new("Go to 0x:").color(theme::TEXT_MUTED).small());
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.goto_input)
                .desired_width(82.0)
                .font(FontId::monospace(12.5))
                .hint_text("0000"),
        );
        if (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            || ui.button("Jump").clicked()
        {
            let trimmed = state.goto_input.trim().trim_start_matches("0x").trim_start_matches("0X");
            if let Ok(off) = usize::from_str_radix(trimmed, 16) {
                if !buf.is_empty() {
                    let clamped = off.min(buf.len() - 1);
                    state.jump_to(clamped);
                    state.edit_hex_input = format!("{:02X}", buf.data[clamped]);
                }
            }
        }

        ui.separator();

        if let Some(off) = state.selected_offset.filter(|&o| o < buf.len()) {
            let cur = buf.data[off];
            ui.label(
                RichText::new(format!("@ 0x{off:06X}:"))
                    .monospace()
                    .color(theme::ACCENT_BRIGHT),
            );
            let edit_resp = ui.add(
                egui::TextEdit::singleline(&mut state.edit_hex_input)
                    .desired_width(36.0)
                    .font(FontId::monospace(12.5)),
            );
            if (edit_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                || ui.button("Set Byte").clicked()
            {
                if let Ok(v) = u8::from_str_radix(state.edit_hex_input.trim(), 16) {
                    if buf.data[off] != v {
                        buf.data[off] = v;
                        buf.modified = true;
                        edited = true;
                    }
                }
            }
            ui.label(
                RichText::new(format!("dec {cur:3}  bin {cur:08b}  '{}'", ascii_char(cur)))
                    .monospace()
                    .small()
                    .color(theme::TEXT_MUTED),
            );
        } else {
            ui.label(
                RichText::new("Click any byte to inspect or edit")
                    .small()
                    .color(theme::TEXT_DIM),
            );
        }
    });

    ui.separator();

    if buf.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.label(
                    RichText::new("No Binary Loaded")
                        .size(18.0)
                        .color(theme::TEXT_MUTED)
                        .strong(),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Click Load, New, or Read in the left panel — or drag and drop a .bin file here.",
                    )
                    .color(theme::TEXT_DIM),
                );
            });
        });
        return edited;
    }

    // Column header
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new("OFFSET    00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F   ASCII")
                .monospace()
                .size(12.5)
                .color(theme::ACCENT_BRIGHT),
        );
    });
    ui.separator();

    let total_rows = buf.len().div_ceil(BYTES_PER_ROW);
    let mut scroll = ScrollArea::vertical()
        .id_salt("single_hex_scroll")
        .auto_shrink([false, false]);
    if let Some(off) = state.scroll_to_offset.take() {
        let row = off / BYTES_PER_ROW;
        scroll = scroll.vertical_scroll_offset(row as f32 * (ROW_HEIGHT + 2.0));
    }

    scroll.show_rows(ui, ROW_HEIGHT, total_rows, |ui, row_range| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for row in row_range {
            let base = row * BYTES_PER_ROW;
            let end = (base + BYTES_PER_ROW).min(buf.len());
            let slice = &buf.data[base..end];

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("{base:08X}"))
                        .monospace()
                        .size(12.5)
                        .color(theme::TEXT_DIM),
                );
                ui.add_space(8.0);

                for col in 0..BYTES_PER_ROW {
                    if col == 8 {
                        ui.add_space(6.0);
                    }
                    let off = base + col;
                    if let Some(&byte) = slice.get(col) {
                        let selected = state.selected_offset == Some(off);
                        let (bg, fg) = if selected {
                            (theme::ACCENT_CELL_BG, Color32::WHITE)
                        } else if byte == 0xff {
                            (Color32::TRANSPARENT, theme::TEXT_DIM)
                        } else if byte == 0x00 {
                            (Color32::TRANSPARENT, Color32::from_rgb(0x78, 0x78, 0x8c))
                        } else {
                            (Color32::TRANSPARENT, theme::TEXT_PRIMARY)
                        };

                        let resp = egui::Frame::new()
                            .fill(bg)
                            .corner_radius(egui::CornerRadius::same(2))
                            .inner_margin(egui::Margin::symmetric(2, 0))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("{byte:02X}"))
                                            .monospace()
                                            .size(12.5)
                                            .color(fg),
                                    )
                                    .sense(Sense::click()),
                                )
                            })
                            .inner;
                        if resp.clicked() {
                            state.selected_offset = Some(off);
                            state.edit_hex_input = format!("{byte:02X}");
                        }
                    } else {
                        ui.label(
                            RichText::new("  ")
                                .monospace()
                                .size(12.5)
                                .color(theme::TEXT_DIM),
                        );
                    }
                }

                ui.add_space(10.0);
                let ascii: String = slice.iter().map(|&b| ascii_char(b)).collect();
                ui.label(
                    RichText::new(ascii)
                        .monospace()
                        .size(12.5)
                        .color(theme::TEXT_MUTED),
                );
            });
        }
    });

    edited
}

/// Actions triggered by buttons in the Side-by-Side Compare toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareAction {
    None,
    LoadA,
    LoadB,
    SwapAB,
    CopyBToA,
}

/// Render synchronized Side-by-Side Hex Compare view highlighting every difference in `#791EEF`.
pub fn show_side_by_side_compare(
    ui: &mut Ui,
    buf_a: &BinaryBuffer,
    buf_b: &BinaryBuffer,
    diff: &DiffSummary,
    state: &mut HexViewState,
) -> CompareAction {
    let mut action = CompareAction::None;

    // Diff summary & navigation toolbar
    ui.horizontal_wrapped(|ui| {
        if buf_a.is_empty() && buf_b.is_empty() {
            theme::pill(ui, "Load two binaries to compare", theme::BG_WIDGET, theme::TEXT_MUTED);
        } else if diff.is_identical() {
            theme::pill(
                ui,
                &format!("IDENTICAL ({} B)", diff.len_a),
                Color32::from_rgb(0x12, 0x33, 0x26),
                theme::OK_GREEN,
            );
        } else {
            theme::pill(
                ui,
                &format!(
                    "{} DIFF BYTES ({} regions)",
                    diff.diff_bytes,
                    diff.ranges.len()
                ),
                theme::ACCENT,
                Color32::WHITE,
            );
            if diff.len_a != diff.len_b {
                theme::pill(
                    ui,
                    &format!("Size Δ: A={} B, B={} B", diff.len_a, diff.len_b),
                    Color32::from_rgb(0x3a, 0x2a, 0x10),
                    theme::WARN_AMBER,
                );
            }
        }

        ui.separator();

        let has_diffs = !diff.ranges.is_empty();
        if ui
            .add_enabled(has_diffs, egui::Button::new("◀ Prev Diff"))
            .clicked()
        {
            let cur = state.selected_offset.unwrap_or(0);
            if let Some(target) = diff.prev_diff_before(cur) {
                state.jump_to(target);
            }
        }
        if ui
            .add_enabled(has_diffs, egui::Button::new("Next Diff ▶"))
            .clicked()
        {
            let cur = state.selected_offset.unwrap_or(0);
            if let Some(target) = diff.next_diff_after(cur) {
                state.jump_to(target);
            }
        }

        ui.separator();
        if ui.button("Load A").clicked() {
            action = CompareAction::LoadA;
        }
        if ui.button("Load B").clicked() {
            action = CompareAction::LoadB;
        }
        if ui.button("Swap A ↔ B").clicked() {
            action = CompareAction::SwapAB;
        }
        if ui
            .add_enabled(!buf_b.is_empty(), egui::Button::new("Copy B → A"))
            .clicked()
        {
            action = CompareAction::CopyBToA;
        }
    });

    ui.separator();

    // Buffer A vs Buffer B headers
    ui.columns(2, |cols| {
        cols[0].horizontal(|ui| {
            theme::pill(ui, "A", theme::ACCENT, Color32::WHITE);
            ui.label(RichText::new(&buf_a.label).strong());
            ui.label(
                RichText::new(format!("{} B  CRC {:08X}", buf_a.len(), buf_a.crc32()))
                    .monospace()
                    .small()
                    .color(theme::TEXT_MUTED),
            );
        });
        cols[1].horizontal(|ui| {
            theme::pill(ui, "B", theme::BG_WIDGET_HOVER, theme::ACCENT_BRIGHT);
            ui.label(RichText::new(&buf_b.label).strong());
            ui.label(
                RichText::new(format!("{} B  CRC {:08X}", buf_b.len(), buf_b.crc32()))
                    .monospace()
                    .small()
                    .color(theme::TEXT_MUTED),
            );
        });
    });

    ui.separator();

    if diff.max_len == 0 {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("Use 'Load A' and 'Load B' (or Read Chip) to compare two binaries side by side.")
                    .color(theme::TEXT_DIM),
            );
        });
        return action;
    }

    let total_rows = diff.max_len.div_ceil(BYTES_PER_ROW);
    let mut scroll = ScrollArea::vertical()
        .id_salt("compare_hex_scroll")
        .auto_shrink([false, false]);
    if let Some(off) = state.scroll_to_offset.take() {
        let row = off / BYTES_PER_ROW;
        scroll = scroll.vertical_scroll_offset(row as f32 * (ROW_HEIGHT + 2.0));
    }

    // Single synchronized virtualized ScrollArea renders A and B side-by-side in lockstep.
    scroll.show_rows(ui, ROW_HEIGHT, total_rows, |ui, row_range| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for row in row_range {
            let base = row * BYTES_PER_ROW;
            let row_has_diff = (0..BYTES_PER_ROW)
                .any(|col| base + col < diff.max_len && byte_differs(&buf_a.data, &buf_b.data, base + col));

            let row_bg = if row_has_diff {
                theme::ACCENT_ROW_TINT
            } else {
                Color32::TRANSPARENT
            };

            egui::Frame::new().fill(row_bg).show(ui, |ui| {
                ui.columns(2, |cols| {
                    render_compare_half(
                        &mut cols[0],
                        base,
                        &buf_a.data,
                        &buf_b.data,
                        diff.max_len,
                        state,
                    );
                    render_compare_half(
                        &mut cols[1],
                        base,
                        &buf_b.data,
                        &buf_a.data,
                        diff.max_len,
                        state,
                    );
                });
            });
        }
    });

    action
}

fn render_compare_half(
    ui: &mut Ui,
    base: usize,
    primary: &[u8],
    other: &[u8],
    max_len: usize,
    state: &mut HexViewState,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.label(
            RichText::new(format!("{base:06X}"))
                .monospace()
                .size(11.5)
                .color(theme::TEXT_DIM),
        );
        ui.add_space(4.0);

        for col in 0..BYTES_PER_ROW {
            if col == 8 {
                ui.add_space(4.0);
            }
            let off = base + col;
            if off >= max_len {
                break;
            }
            let is_diff = byte_differs(primary, other, off);
            let is_sel = state.selected_offset == Some(off);
            let text = match primary.get(off) {
                Some(&b) => format!("{b:02X}"),
                None => "--".into(),
            };
            let (bg, fg, stroke) = if is_sel {
                (theme::ACCENT_HOVER, Color32::WHITE, Stroke::new(1.0, Color32::WHITE))
            } else if is_diff {
                (theme::ACCENT_CELL_BG, Color32::WHITE, Stroke::NONE)
            } else if primary.get(off) == Some(&0xff) {
                (Color32::TRANSPARENT, theme::TEXT_DIM, Stroke::NONE)
            } else {
                (Color32::TRANSPARENT, theme::TEXT_PRIMARY, Stroke::NONE)
            };

            let resp = egui::Frame::new()
                .fill(bg)
                .stroke(stroke)
                .corner_radius(egui::CornerRadius::same(2))
                .inner_margin(egui::Margin::symmetric(1, 0))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(text).monospace().size(11.5).color(fg),
                        )
                        .sense(Sense::click()),
                    )
                })
                .inner;
            if resp.clicked() {
                state.selected_offset = Some(off);
            }
        }

        ui.add_space(5.0);
        let mut ascii = String::with_capacity(BYTES_PER_ROW);
        for col in 0..BYTES_PER_ROW {
            let off = base + col;
            if let Some(&b) = primary.get(off) {
                ascii.push(ascii_char(b));
            }
        }
        ui.label(
            RichText::new(ascii)
                .monospace()
                .size(11.5)
                .color(theme::TEXT_MUTED),
        );
    });
}
