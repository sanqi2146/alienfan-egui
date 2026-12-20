//! Visual design tokens for the fan control tool.
//! Aesthetic: calm instrumentation panel — not a generic SaaS card kit.
//! Single accent (cool teal), restrained palette, hierarchy through type and space.

use eframe::egui::{self, Color32, FontId, RichText, Stroke, Visuals};

// Palette (named, 6 values)
pub const BG: Color32 = Color32::from_rgb(18, 21, 26); // #12151A
pub const PANEL: Color32 = Color32::from_rgb(28, 32, 40); // #1C2028
pub const TEXT: Color32 = Color32::from_rgb(230, 233, 239); // #E6E9EF
pub const MUTED: Color32 = Color32::from_rgb(139, 149, 167); // #8B95A7
pub const ACCENT: Color32 = Color32::from_rgb(61, 214, 196); // #3DD6C4
pub const WARN: Color32 = Color32::from_rgb(232, 148, 74); // #E8944A

pub fn apply(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.window_fill = BG;
    visuals.panel_fill = BG;
    visuals.extreme_bg_color = PANEL;
    visuals.faint_bg_color = PANEL;

    let btn = &mut visuals.widgets.noninteractive;
    btn.bg_fill = PANEL;
    btn.fg_stroke.color = TEXT;
    btn.corner_radius = egui::CornerRadius::same(4);

    let inactive = &mut visuals.widgets.inactive;
    inactive.weak_bg_fill = PANEL;
    inactive.fg_stroke.color = TEXT;
    inactive.corner_radius = egui::CornerRadius::same(4);
    inactive.bg_stroke = Stroke::new(0.5_f32, MUTED);

    let hovered = &mut visuals.widgets.hovered;
    hovered.bg_fill = Color32::from_rgb(38, 44, 54);
    hovered.fg_stroke.color = TEXT;
    hovered.corner_radius = egui::CornerRadius::same(4);

    let active = &mut visuals.widgets.active;
    active.bg_fill = ACCENT;
    active.fg_stroke.color = BG;
    active.corner_radius = egui::CornerRadius::same(4);

    visuals.selection.bg_fill = ACCENT;
    // egui's selectable_label sets fg_stroke = selection.stroke.color when selected.
    // Must contrast with the ACCENT background -> use dark BG, not ACCENT (invisible).
    visuals.selection.stroke = Stroke::new(1.0_f32, BG);
    visuals.hyperlink_color = ACCENT;
    visuals.error_fg_color = WARN;
    visuals.warn_fg_color = WARN;

    ctx.set_visuals(visuals);
}

/// Section heading: small, medium weight, with a leading accent bar.
pub fn section_heading(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.paint_highlight_rect();
        ui.add(egui::Label::new(
            RichText::new(title)
                .font(FontId::proportional(13.0))
                .color(ACCENT)
                .strong(),
        ));
    });
    ui.add_space(4.0);
}

/// Small muted secondary line — for probe/diagnostic info.
pub fn muted(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(
        RichText::new(text.into())
            .font(FontId::proportional(11.0))
            .color(MUTED),
    ));
}

trait HighlightRect {
    fn paint_highlight_rect(&mut self);
}
impl HighlightRect for egui::Ui {
    fn paint_highlight_rect(&mut self) {
        let (rect, _) = self.allocate_exact_size(egui::vec2(3.0, 13.0), egui::Sense::hover());
        self.painter().rect_filled(rect, 1.0, ACCENT);
    }
}
