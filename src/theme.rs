//! Visual tokens — v1.3.0 three-tier Telemetry Command Deck palette.
//! Runtime-switchable dark/light theme matching G-Box-v3-redesign.html.

use eframe::egui::{self, Color32, Stroke, Visuals};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card_top: Color32,
    pub well: Color32,
    pub well_line: Color32,
    pub btn_active: Color32,
    pub btn_hover: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub line: Color32,
    pub line_soft: Color32,
    pub accent: Color32, // CPU blue
    pub accent_soft: Color32,
    pub gpu: Color32, // GPU green
    pub gpu_soft: Color32,
    pub g_mode: Color32, // icon purple
    pub g_mode_soft: Color32,
    pub warn: Color32, // orange — charge stop / hot temp
    pub warn_soft: Color32,
    pub track: Color32,
    pub tip_bg: Color32,
    pub tip_border: Color32,
    pub is_dark: bool,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

pub fn dark() -> Palette {
    Palette {
        bg: rgb(0x0B, 0x0E, 0x14),
        panel: rgb(0x13, 0x17, 0x20),
        card_top: rgba(255, 255, 255, 16),
        well: rgb(0x0D, 0x10, 0x17),
        well_line: rgb(0x1D, 0x24, 0x32),
        btn_active: rgb(0x1A, 0x21, 0x30),
        btn_hover: rgb(0x17, 0x1D, 0x29),
        text: rgb(0xED, 0xF1, 0xF7),
        muted: rgb(0x8E, 0x99, 0xAD),
        faint: rgb(0x5B, 0x65, 0x77),
        line: rgb(0x22, 0x29, 0x38),
        line_soft: rgb(0x1B, 0x22, 0x30),
        accent: rgb(0x5B, 0x8C, 0xFF),
        accent_soft: rgb(0x17, 0x24, 0x40),
        gpu: rgb(0x34, 0xD3, 0x99),
        gpu_soft: rgb(0x11, 0x29, 0x22),
        g_mode: rgb(0xA8, 0x68, 0xFF),
        g_mode_soft: rgb(0x26, 0x18, 0x3D),
        warn: rgb(0xF5, 0x9E, 0x56),
        warn_soft: rgb(0x31, 0x21, 0x15),
        track: rgb(0x1F, 0x26, 0x34),
        tip_bg: rgb(0x1C, 0x23, 0x30),
        tip_border: rgb(0x31, 0x3C, 0x52),
        is_dark: true,
    }
}

pub fn light() -> Palette {
    Palette {
        bg: rgb(0xEF, 0xF2, 0xF7),
        panel: rgb(0xFF, 0xFF, 0xFF),
        card_top: rgba(255, 255, 255, 230),
        well: rgb(0xE6, 0xEB, 0xF3),
        well_line: rgb(0xD5, 0xDD, 0xE9),
        btn_active: rgb(0xFF, 0xFF, 0xFF),
        btn_hover: rgb(0xF2, 0xF5, 0xFA),
        text: rgb(0x14, 0x1B, 0x26),
        muted: rgb(0x5A, 0x65, 0x78),
        faint: rgb(0x87, 0x92, 0xA5),
        line: rgb(0xDC, 0xE2, 0xEC),
        line_soft: rgb(0xED, 0xF1, 0xF7),
        accent: rgb(0x2F, 0x6B, 0xFF),
        accent_soft: rgb(0xE6, 0xEE, 0xFF),
        gpu: rgb(0x10, 0xA3, 0x6C),
        gpu_soft: rgb(0xDF, 0xF5, 0xEC),
        g_mode: rgb(0x8B, 0x46, 0xEB),
        g_mode_soft: rgb(0xF0, 0xE7, 0xFF),
        warn: rgb(0xE2, 0x6F, 0x26),
        warn_soft: rgb(0xFC, 0xEE, 0xE4),
        track: rgb(0xDD, 0xE3, 0xED),
        tip_bg: rgb(0x18, 0x20, 0x2C),
        tip_border: rgb(0x2C, 0x38, 0x4E),
        is_dark: false,
    }
}

pub fn apply(ctx: &egui::Context, p: Palette) {
    let mut v = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.window_fill = p.bg;
    v.panel_fill = p.bg;
    v.extreme_bg_color = p.well;
    v.faint_bg_color = p.panel;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.fg_stroke.color = p.text;
    w.noninteractive.corner_radius = egui::CornerRadius::same(7);
    w.inactive.weak_bg_fill = p.panel;
    w.inactive.bg_fill = p.panel;
    w.inactive.fg_stroke.color = p.text;
    w.inactive.corner_radius = egui::CornerRadius::same(7);
    w.inactive.bg_stroke = Stroke::new(1.0, p.line);
    w.hovered.weak_bg_fill = p.btn_hover;
    w.hovered.bg_fill = p.accent_soft;
    w.hovered.fg_stroke.color = p.text;
    w.hovered.corner_radius = egui::CornerRadius::same(7);
    w.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.weak_bg_fill = p.accent;
    w.active.bg_fill = p.accent;
    w.active.fg_stroke.color = Color32::WHITE;
    w.active.corner_radius = egui::CornerRadius::same(7);
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = p.accent;
    v.error_fg_color = p.warn;
    v.warn_fg_color = p.warn;
    ctx.set_visuals(v);
}

/// Standard card frame with 1px subtle border and 11px radius.
pub fn card_frame(p: Palette) -> egui::Frame {
    egui::Frame {
        inner_margin: egui::Margin::symmetric(14, 12),
        fill: p.panel,
        stroke: Stroke::new(1.0, p.line),
        corner_radius: egui::CornerRadius::same(11),
        ..Default::default()
    }
}

/// Compact card frame for the hero mode deck (8px inner margin).
pub fn card_frame_compact(p: Palette) -> egui::Frame {
    egui::Frame {
        inner_margin: egui::Margin::same(8),
        fill: p.panel,
        stroke: Stroke::new(1.0, p.line),
        corner_radius: egui::CornerRadius::same(11),
        ..Default::default()
    }
}

/// Compact card frame highlighted with G-Mode purple border.
pub fn card_frame_gmode(p: Palette) -> egui::Frame {
    let border = Color32::from_rgba_unmultiplied(p.g_mode.r(), p.g_mode.g(), p.g_mode.b(), 145);
    egui::Frame {
        inner_margin: egui::Margin::same(8),
        fill: p.panel,
        stroke: Stroke::new(1.0, border),
        corner_radius: egui::CornerRadius::same(11),
        ..Default::default()
    }
}

/// Paint a crisp 1px top inner highlight line along the top edge of a card.
pub fn draw_card_top_highlight(painter: &egui::Painter, rect: egui::Rect, p: Palette) {
    let inset = 10.0;
    if rect.width() <= inset * 2.0 {
        return;
    }
    let y = rect.min.y + 1.0;
    painter.line_segment(
        [
            egui::pos2(rect.min.x + inset, y),
            egui::pos2(rect.max.x - inset, y),
        ],
        Stroke::new(1.0, p.card_top),
    );
}
