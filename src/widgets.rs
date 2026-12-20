//! Self-drawn instrument-panel widgets: radial fan gauge, thermal bar, charge scale.
//! egui 0.31 removed Shape::arc, so arcs are approximated with Shape::line (polyline).

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, Vec2};

use crate::theme::{ACCENT, BG, MUTED, PANEL, TEXT, WARN};

/// Draw a filled arc as a polyline of short segments.
/// Angles in radians; egui y-axis points down, so canvas math uses standard atan2 with y flipped.
fn arc_points(center: Pos2, radius: f32, start: f32, end: f32, segments: usize) -> Vec<Pos2> {
    (0..=segments)
        .map(|i| {
            let t = i as f32 / segments as f32;
            let a = start + (end - start) * t;
            // negate sin so 0 rad = right, positive = counter-clockwise visually
            Pos2::new(center.x + radius * a.cos(), center.y - radius * a.sin())
        })
        .collect()
}

/// Circular fan tachometer. value/max drives the colored sweep; shows big number + unit.
pub fn fan_gauge(
    ui: &mut egui::Ui,
    size: f32,
    label: &str,
    rpm: Option<u32>,
    percent: Option<u32>,
    max_rpm: Option<u32>,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(size, size), egui::Sense::hover());
    let p = ui.painter();
    let center = rect.center();
    let radius = size * 0.38;
    // 270-degree sweep: from 225deg (bottom-left) clockwise to -45deg (bottom-right).
    // 225deg (bottom-left) sweeping counter-clockwise to -45deg (bottom-right).
    let start: f32 = std::f32::consts::PI * 1.25;
    let end: f32 = -std::f32::consts::PI * 0.25;
    let span = (end - start).abs();

    // track
    p.add(Shape::line(
        arc_points(center, radius, start, end, 48),
        Stroke::new(9.0f32, PANEL),
    ));
    // ticks
    for i in 0..=10 {
        let a = start + (end - start) * (i as f32 / 10.0);
        let inner = radius - 13.0;
        let outer = radius - 7.0;
        let p1 = Pos2::new(center.x + inner * a.cos(), center.y - inner * a.sin());
        let p2 = Pos2::new(center.x + outer * a.cos(), center.y - outer * a.sin());
        p.add(Shape::line_segment([p1, p2], Stroke::new(1.5f32, MUTED)));
    }
    // value sweep (color by load)
    if let Some(pct) = percent {
        let frac = (pct as f32 / 100.0).clamp(0.0, 1.0);
        let val_end = start + (end - start) * frac;
        let color = gauge_color(pct);
        p.add(Shape::line(
            arc_points(center, radius, start, val_end, 40),
            Stroke::new(9.0f32, color),
        ));
        // end cap dot
        let cap = Pos2::new(
            center.x + radius * val_end.cos(),
            center.y - radius * val_end.sin(),
        );
        p.add(Shape::circle_filled(cap, 5.5f32, color));
    }

    // center big number
    let big = rpm.map(|v| v.to_string()).unwrap_or_else(|| "--".into());
    p.text(
        center + Vec2::new(0.0, -6.0),
        Align2::CENTER_CENTER,
        big,
        FontId::proportional(size * 0.30),
        TEXT,
    );
    p.text(
        center + Vec2::new(0.0, size * 0.13),
        Align2::CENTER_CENTER,
        "RPM",
        FontId::proportional(11.0),
        MUTED,
    );
    // percent under center
    if let Some(pct) = percent {
        p.text(
            center + Vec2::new(0.0, size * 0.24),
            Align2::CENTER_CENTER,
            format!("{pct}%"),
            FontId::proportional(12.0),
            ACCENT,
        );
    }
    // label + max at bottom of widget
    p.text(
        Pos2::new(rect.min.x + 4.0, rect.max.y - 14.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        TEXT,
    );
    if let Some(m) = max_rpm {
        p.text(
            Pos2::new(rect.max.x - 4.0, rect.max.y - 14.0),
            Align2::RIGHT_CENTER,
            format!("/ {m}"),
            FontId::proportional(10.0),
            MUTED,
        );
    }
    let _ = span;
}

/// Color ramp: calm teal -> amber -> warning orange as load rises.
fn gauge_color(pct: u32) -> Color32 {
    match pct {
        0..=50 => ACCENT,
        51..=80 => Color32::from_rgb(232, 200, 74),
        _ => WARN,
    }
}

/// Horizontal thermal bar with numeric readout and gentle gradient segments.
pub fn thermal_bar(ui: &mut egui::Ui, width: f32, label: &str, temp: Option<u32>) {
    let height = 34.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let p = ui.painter();
    // label
    p.text(
        rect.min + Vec2::new(2.0, 6.0),
        Align2::LEFT_TOP,
        label,
        FontId::proportional(12.0),
        TEXT,
    );
    // bar track
    let bar_y = rect.min.y + 20.0;
    let bar_rect = Rect::from_min_max(
        Pos2::new(rect.min.x + 2.0, bar_y),
        Pos2::new(rect.max.x - 2.0, bar_y + 8.0),
    );
    p.rect_filled(bar_rect, 3.0f32, PANEL);
    if let Some(t) = temp {
        // 30C..100C mapped to 0..1
        let frac = ((t as f32 - 30.0) / 70.0).clamp(0.0, 1.0);
        let fill_w = bar_rect.width() * frac;
        if fill_w > 0.0 {
            let fill = Rect::from_min_max(
                bar_rect.min,
                Pos2::new(bar_rect.min.x + fill_w, bar_rect.max.y),
            );
            p.rect_filled(fill, 3.0f32, gauge_color((frac * 100.0) as u32));
        }
        p.text(
            Pos2::new(rect.max.x - 2.0, rect.min.y + 6.0),
            Align2::RIGHT_TOP,
            format!("{t}°C"),
            FontId::proportional(13.0),
            gauge_color((frac * 100.0) as u32),
        );
    } else {
        p.text(
            Pos2::new(rect.max.x - 2.0, rect.min.y + 6.0),
            Align2::RIGHT_TOP,
            "--°C",
            FontId::proportional(13.0),
            MUTED,
        );
    }
}

/// Horizontal 0-100 charge scale with start/stop markers and highlighted band.
pub fn charge_scale(ui: &mut egui::Ui, width: f32, start: i32, stop: i32) {
    let height = 52.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let p = ui.painter();
    let bar_rect = Rect::from_min_max(
        Pos2::new(rect.min.x + 2.0, rect.min.y + 14.0),
        Pos2::new(rect.max.x - 2.0, rect.min.y + 30.0),
    );
    p.rect_filled(bar_rect, 3.0f32, PANEL);
    // highlighted band [start, stop]
    let x_at =
        |v: i32| -> f32 { bar_rect.min.x + bar_rect.width() * (v.clamp(0, 100) as f32 / 100.0) };
    let band = Rect::from_min_max(
        Pos2::new(x_at(start), bar_rect.min.y),
        Pos2::new(x_at(stop), bar_rect.max.y),
    );
    p.rect_filled(
        band,
        3.0f32,
        Color32::from_rgba_unmultiplied(61, 214, 196, 90),
    );
    // ticks every 20%
    for v in (0..=100).step_by(20) {
        let x = x_at(v);
        p.add(Shape::line_segment(
            [
                Pos2::new(x, bar_rect.max.y + 2.0),
                Pos2::new(x, bar_rect.max.y + 6.0),
            ],
            Stroke::new(1.0f32, MUTED),
        ));
        p.text(
            Pos2::new(x, bar_rect.max.y + 8.0),
            Align2::CENTER_TOP,
            v.to_string(),
            FontId::proportional(9.0),
            MUTED,
        );
    }
    // start marker
    let sx = x_at(start);
    p.add(Shape::line_segment(
        [
            Pos2::new(sx, bar_rect.min.y - 3.0),
            Pos2::new(sx, bar_rect.max.y + 1.0),
        ],
        Stroke::new(2.0f32, TEXT),
    ));
    p.text(
        Pos2::new(sx, bar_rect.min.y - 4.0),
        Align2::CENTER_BOTTOM,
        format!("起 {start}"),
        FontId::proportional(10.0),
        TEXT,
    );
    // stop marker
    let ex = x_at(stop);
    p.add(Shape::line_segment(
        [
            Pos2::new(ex, bar_rect.min.y - 3.0),
            Pos2::new(ex, bar_rect.max.y + 1.0),
        ],
        Stroke::new(2.0f32, WARN),
    ));
    p.text(
        Pos2::new(ex, bar_rect.min.y - 4.0),
        Align2::CENTER_BOTTOM,
        format!("停 {stop}"),
        FontId::proportional(10.0),
        WARN,
    );
}

/// Mode selector rendered as discrete segments with the active one filled (dashboard style).
pub fn mode_buttons<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    modes: &[(T, &'static str)],
    current: T,
) -> Option<T> {
    let mut picked = None;
    ui.horizontal(|ui| {
        for (m, label) in modes {
            let active = *m == current;
            let mut txt = egui::RichText::new(*label).color(if active { BG } else { TEXT });
            if active {
                txt = txt.strong();
            }
            let btn = egui::Button::new(txt)
                .fill(if active { ACCENT } else { PANEL })
                .corner_radius(4.0);
            if ui.add(btn).clicked() {
                picked = Some(*m);
            }
        }
    });
    picked
}
