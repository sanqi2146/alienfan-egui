//! Visual tokens — C-console design: blue (CPU/fan0) + green (GPU/fan1) dual palette.
//! Runtime-switchable light/dark theme.

use eframe::egui::{self, Color32, FontId, RichText, Stroke, Visuals};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub line: Color32,
    pub accent: Color32, // blue — CPU / fan 50
    pub accent_soft: Color32,
    pub gpu: Color32,  // green — GPU / fan 51
    pub warn: Color32, // orange — charge stop
    pub ok: Color32,
    pub g_mode: Color32, // icon purple — selected G mode
}

pub fn dark() -> Palette {
    Palette {
        bg: C(15, 17, 21),
        panel: C(24, 27, 33),
        text: C(232, 235, 240),
        muted: C(154, 161, 171),
        faint: C(99, 107, 119),
        line: C(42, 47, 56),
        accent: C(91, 140, 255),
        accent_soft: C(27, 39, 64),
        gpu: C(52, 211, 153),
        warn: C(240, 138, 69),
        ok: C(46, 201, 138),
        g_mode: C(168, 104, 255),
    }
}

pub fn light() -> Palette {
    Palette {
        bg: C(244, 245, 247),
        panel: C(255, 255, 255),
        text: C(28, 32, 36),
        muted: C(107, 114, 128),
        faint: C(154, 161, 171),
        line: C(230, 232, 236),
        accent: C(47, 107, 255),
        accent_soft: C(234, 240, 255),
        gpu: C(22, 163, 74),
        warn: C(232, 114, 44),
        ok: C(26, 157, 104),
        g_mode: C(168, 104, 255),
    }
}

const fn C(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub fn apply(ctx: &egui::Context, p: Palette) {
    let mut v = Visuals::dark();
    v.window_fill = p.bg;
    v.panel_fill = p.bg;
    v.extreme_bg_color = p.panel;
    v.faint_bg_color = p.panel;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.fg_stroke.color = p.text;
    w.noninteractive.corner_radius = egui::CornerRadius::same(8);
    w.inactive.weak_bg_fill = p.panel;
    w.inactive.fg_stroke.color = p.text;
    w.inactive.corner_radius = egui::CornerRadius::same(8);
    w.inactive.bg_stroke = Stroke::new(0.5, p.line);
    w.hovered.bg_fill = p.accent_soft;
    w.hovered.fg_stroke.color = p.text;
    w.hovered.corner_radius = egui::CornerRadius::same(8);
    w.active.bg_fill = p.accent;
    w.active.fg_stroke.color = p.bg;
    w.active.corner_radius = egui::CornerRadius::same(8);
    v.selection.bg_fill = p.accent;
    // selectable_label sets fg_stroke = selection.stroke.color -> must contrast w/ accent bg
    v.selection.stroke = Stroke::new(1.0, p.bg);
    v.hyperlink_color = p.accent;
    v.error_fg_color = p.warn;
    v.warn_fg_color = p.warn;
    ctx.set_visuals(v);
}

/// Card frame — subtle border, no heavy shadow (egui has no shadow primitive).
pub fn card_frame(p: Palette) -> egui::Frame {
    egui::Frame {
        inner_margin: egui::Margin::symmetric(14, 12),
        fill: p.panel,
        stroke: Stroke::new(1.0, p.line),
        corner_radius: egui::CornerRadius::same(12),
        ..Default::default()
    }
}

pub fn section_heading(ui: &mut egui::Ui, title: &str, p: Palette) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(3.0, 13.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 1.0, p.accent);
        ui.add(egui::Label::new(
            RichText::new(title)
                .font(FontId::proportional(13.0))
                .color(p.text)
                .strong(),
        ));
    });
}

pub fn muted(ui: &mut egui::Ui, text: impl Into<String>, p: Palette) {
    ui.add(egui::Label::new(
        RichText::new(text.into())
            .font(FontId::proportional(11.0))
            .color(p.muted),
    ));
}
