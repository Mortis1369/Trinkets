// SPDX-License-Identifier: GPL-3.0-or-later
//! Dark-only theme for Trinkets: deep blacks, neutral greys, and violet `#791EEF`.

use egui::{Color32, CornerRadius, Stroke, Style, Visuals};

/// Primary violet accent mandated by Project.md (`#791EEF`).
pub const ACCENT: Color32 = Color32::from_rgb(0x79, 0x1e, 0xef);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x8e, 0x3b, 0xf7);
pub const ACCENT_BRIGHT: Color32 = Color32::from_rgb(0xb8, 0x86, 0xff);
pub const ACCENT_ROW_TINT: Color32 = Color32::from_rgb(0x21, 0x16, 0x33);
pub const ACCENT_CELL_BG: Color32 = Color32::from_rgb(0x79, 0x1e, 0xef);

/// Blacks and greys (VS Code dark workbench palette).
pub const BG_VOID: Color32 = Color32::from_rgb(0x0c, 0x0c, 0x0f);
pub const BG_PANEL: Color32 = Color32::from_rgb(0x13, 0x13, 0x18);
pub const BG_SURFACE: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x22);
pub const BG_WIDGET: Color32 = Color32::from_rgb(0x22, 0x22, 0x2c);
pub const BG_WIDGET_HOVER: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x38);
pub const BORDER: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x3b);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xe6, 0xe6, 0xee);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x94, 0x94, 0xa6);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x5f, 0x5f, 0x70);

pub const OK_GREEN: Color32 = Color32::from_rgb(0x34, 0xd3, 0x99);
pub const WARN_AMBER: Color32 = Color32::from_rgb(0xf5, 0x9e, 0x0b);
pub const ERR_RED: Color32 = Color32::from_rgb(0xef, 0x44, 0x44);

pub fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_SURFACE;
    visuals.extreme_bg_color = BG_VOID;
    visuals.faint_bg_color = Color32::from_rgb(0x16, 0x16, 0x1d);
    visuals.code_bg_color = BG_VOID;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.hyperlink_color = ACCENT_BRIGHT;
    visuals.warn_fg_color = WARN_AMBER;
    visuals.error_fg_color = ERR_RED;

    visuals.widgets.noninteractive.bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);

    visuals.widgets.inactive.bg_fill = BG_WIDGET;
    visuals.widgets.inactive.weak_bg_fill = BG_WIDGET;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

    visuals.widgets.hovered.bg_fill = BG_WIDGET_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_WIDGET_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_BRIGHT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);

    visuals.widgets.open.bg_fill = BG_WIDGET_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT);

    let mut style = Style {
        visuals,
        ..Style::default()
    };
    style.spacing.item_spacing = egui::vec2(6.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.scroll.bar_width = 10.0;
    ctx.set_global_style(style);
}

/// Primary violet-accent action button.
pub fn accent_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).color(Color32::WHITE).strong())
        .fill(ACCENT)
        .stroke(Stroke::new(1.0, ACCENT_HOVER))
        .corner_radius(CornerRadius::same(4));
    ui.add(btn)
}

/// Destructive action button (Erase / Write) with subtle red border until hovered.
pub fn danger_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).color(TEXT_PRIMARY).strong())
        .fill(Color32::from_rgb(0x2a, 0x17, 0x1c))
        .stroke(Stroke::new(1.0, Color32::from_rgb(0x88, 0x2c, 0x36)))
        .corner_radius(CornerRadius::same(4));
    ui.add(btn)
}

/// Compact status pill badge.
pub fn pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).color(fg).small().strong());
        });
}
