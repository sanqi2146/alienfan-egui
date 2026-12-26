//! Self-drawn vector widgets matching the v1.3.0 three-tier Telemetry Command Deck.
//! Zero external image assets; area charts use egui::Mesh vertical gradients.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Vec2,
};
use std::collections::VecDeque;

use crate::lighting::LightEffect;
use crate::theme::Palette;

pub const RPM_SCALE_MAX: f32 = 5200.0;
const WINDOW_MS: f64 = 90_000.0;
const HOT_TEMP_C: f32 = 85.0;

#[inline]
fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

fn arc_points(c: Pos2, r: f32, start: f32, end: f32, segs: usize) -> Vec<Pos2> {
    (0..=segs)
        .map(|i| {
            let a = start + (end - start) * (i as f32 / segs as f32);
            Pos2::new(c.x + r * a.cos(), c.y - r * a.sin())
        })
        .collect()
}

/// Paint a vertical linear-gradient area fill under a polyline using egui::Mesh.
fn paint_area_gradient(
    painter: &egui::Painter,
    pts: &[Pos2],
    baseline_y: f32,
    top_y: f32,
    color: Color32,
    top_alpha: u8,
) {
    if pts.len() < 2 {
        return;
    }
    let h = (baseline_y - top_y).max(1.0);
    let mut mesh = Mesh::default();
    let bot_color = with_alpha(color, 3);
    for p in pts {
        let frac = ((baseline_y - p.y) / h).clamp(0.0, 1.0);
        let a = (top_alpha as f32 * frac).round().clamp(4.0, 255.0) as u8;
        mesh.colored_vertex(*p, with_alpha(color, a));
        mesh.colored_vertex(Pos2::new(p.x, baseline_y), bot_color);
    }
    for i in 0..(pts.len() - 1) {
        let b = (i * 2) as u32;
        mesh.add_triangle(b, b + 1, b + 2);
        mesh.add_triangle(b + 2, b + 1, b + 3);
    }
    painter.add(Shape::mesh(mesh));
}

/// 26×26 vector theme toggle button (sun in dark mode, crescent moon in light mode).
pub fn theme_icon_button(ui: &mut egui::Ui, dark_mode: bool, p: Palette) -> bool {
    let size = Vec2::splat(26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let paint = ui.painter();
    let fill = if hovered { p.accent_soft } else { p.panel };
    let border = if hovered { p.accent } else { p.line };
    let fg = if hovered { p.accent } else { p.muted };
    paint.rect_filled(rect, CornerRadius::same(7), fill);
    paint.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let c = rect.center();
    if dark_mode {
        // Sun icon
        paint.circle_stroke(c, 3.6, Stroke::new(1.5, fg));
        for i in 0..8 {
            let a = (i as f32) * std::f32::consts::FRAC_PI_4;
            let p1 = Pos2::new(c.x + 5.6 * a.cos(), c.y + 5.6 * a.sin());
            let p2 = Pos2::new(c.x + 7.4 * a.cos(), c.y + 7.4 * a.sin());
            paint.line_segment([p1, p2], Stroke::new(1.4, fg));
        }
    } else {
        // Crescent moon icon
        paint.circle_filled(c + Vec2::new(-0.4, 0.2), 5.6, fg);
        paint.circle_filled(c + Vec2::new(2.2, -1.7), 4.6, fill);
    }
    resp.clicked()
}

/// Draw a small 12×12 vector icon for each thermal mode inside the hero bar.
fn draw_mode_icon(paint: &egui::Painter, c: Pos2, idx: usize, color: Color32) {
    let st = Stroke::new(1.5, color);
    match idx {
        0 => {
            // Quiet: three calm wind lines
            paint.line_segment(
                [c + Vec2::new(-5.2, -3.0), c + Vec2::new(3.2, -3.0)],
                st,
            );
            paint.line_segment(
                [c + Vec2::new(-5.2, 0.2), c + Vec2::new(5.2, 0.2)],
                st,
            );
            paint.line_segment(
                [c + Vec2::new(-5.2, 3.4), c + Vec2::new(2.0, 3.4)],
                st,
            );
            paint.circle_stroke(c + Vec2::new(3.6, -4.0), 1.3, Stroke::new(1.2, color));
        }
        1 => {
            // Balanced: minimal scale/balance
            paint.line_segment([c + Vec2::new(0.0, -4.8), c + Vec2::new(0.0, 4.8)], st);
            paint.line_segment(
                [c + Vec2::new(-5.0, -2.2), c + Vec2::new(5.0, -2.2)],
                st,
            );
            paint.line_segment(
                [c + Vec2::new(-3.2, 4.8), c + Vec2::new(3.2, 4.8)],
                st,
            );
            paint.add(Shape::line(
                vec![
                    c + Vec2::new(-5.0, -2.2),
                    c + Vec2::new(-6.2, 1.4),
                    c + Vec2::new(-3.8, 1.4),
                    c + Vec2::new(-5.0, -2.2),
                ],
                Stroke::new(1.1, color),
            ));
            paint.add(Shape::line(
                vec![
                    c + Vec2::new(5.0, -2.2),
                    c + Vec2::new(3.8, 1.4),
                    c + Vec2::new(6.2, 1.4),
                    c + Vec2::new(5.0, -2.2),
                ],
                Stroke::new(1.1, color),
            ));
        }
        2 => {
            // Performance: sharp lightning bolt
            let pts = vec![
                c + Vec2::new(1.2, -5.6),
                c + Vec2::new(-4.0, 0.8),
                c + Vec2::new(-0.2, 0.8),
                c + Vec2::new(-1.4, 5.6),
                c + Vec2::new(4.2, -1.0),
                c + Vec2::new(0.4, -1.0),
                c + Vec2::new(1.2, -5.6),
            ];
            paint.add(Shape::line(pts, Stroke::new(1.4, color)));
        }
        3 => {
            // G Mode: geometric G arc
            let start = std::f32::consts::PI * 0.22;
            let end = std::f32::consts::PI * 1.98;
            paint.add(Shape::line(
                arc_points(c, 4.8, start, end, 20),
                Stroke::new(1.8, color),
            ));
            paint.line_segment(
                [c + Vec2::new(0.3, 0.2), c + Vec2::new(4.9, 0.2)],
                Stroke::new(1.8, color),
            );
        }
        _ => {
            // Custom: polyline curve with two nodes
            let pts = vec![
                c + Vec2::new(-5.4, 3.8),
                c + Vec2::new(-1.6, -0.4),
                c + Vec2::new(1.6, 1.6),
                c + Vec2::new(5.4, -3.6),
            ];
            paint.add(Shape::line(pts.clone(), Stroke::new(1.4, color)));
            paint.circle_filled(pts[1], 1.7, color);
            paint.circle_filled(pts[2], 1.7, color);
        }
    }
}

/// Full-width Hero Command Bar for thermal modes with recessed rail, vector icons
/// and a crisp 2px colored bottom indicator bar on the active item.
pub fn hero_mode_bar(
    ui: &mut egui::Ui,
    labels: &[&str],
    current: usize,
    p: Palette,
) -> Option<usize> {
    let n = labels.len();
    if n == 0 {
        return None;
    }
    let rail_h = 44.0;
    let total_w = ui.available_width();
    let (rail_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, rail_h), Sense::hover());

    // Recessed rail background
    ui.painter()
        .rect_filled(rail_rect, CornerRadius::same(8), p.well);
    ui.painter().rect_stroke(
        rail_rect,
        CornerRadius::same(8),
        Stroke::new(1.0, p.well_line),
        StrokeKind::Inside,
    );

    let pad = 4.0;
    let gap = 5.0;
    let btn_w = ((rail_rect.width() - pad * 2.0 - gap * (n as f32 - 1.0)) / n as f32).max(40.0);
    let btn_h = rail_h - pad * 2.0;
    let mut picked = None;

    for (i, label) in labels.iter().enumerate() {
        let x = rail_rect.min.x + pad + (btn_w + gap) * i as f32;
        let rect = Rect::from_min_size(Pos2::new(x, rail_rect.min.y + pad), Vec2::new(btn_w, btn_h));
        let resp = ui.interact(rect, ui.id().with(("hero_mode", i)), Sense::click());
        let active = i == current;
        let is_g = *label == "G 模式";
        let hovered = resp.hovered();

        let paint = ui.painter();
        if active {
            let fill = if is_g { p.g_mode_soft } else { p.btn_active };
            let border = if is_g {
                with_alpha(p.g_mode, 145)
            } else {
                p.line
            };
            paint.rect_filled(rect, CornerRadius::same(6), fill);
            paint.rect_stroke(
                rect,
                CornerRadius::same(6),
                Stroke::new(1.0, border),
                StrokeKind::Inside,
            );
            // Bottom 2px indicator bar
            let ind_color = if is_g { p.g_mode } else { p.accent };
            let inset_frac = if is_g { 0.12 } else { 0.16 };
            let ind_rect = Rect::from_min_max(
                Pos2::new(rect.min.x + rect.width() * inset_frac, rect.max.y - 2.4),
                Pos2::new(rect.max.x - rect.width() * inset_frac, rect.max.y - 0.4),
            );
            paint.rect_filled(ind_rect, CornerRadius::same(1), ind_color);
        } else if hovered {
            paint.rect_filled(rect, CornerRadius::same(6), p.btn_hover);
        }

        let icon_color = if active {
            if is_g {
                p.g_mode
            } else {
                p.accent
            }
        } else if hovered {
            p.text
        } else {
            p.muted
        };
        let text_color = if active || hovered { p.text } else { p.muted };

        let font = FontId::proportional(12.0);
        let galley = paint.layout_no_wrap((*label).to_owned(), font, text_color);
        let icon_w = 13.0;
        let inner_gap = 6.0;
        let group_w = icon_w + inner_gap + galley.size().x;
        let start_x = rect.center().x - group_w * 0.5;
        let icon_center = Pos2::new(start_x + icon_w * 0.5, rect.center().y - 0.5);
        draw_mode_icon(paint, icon_center, i, icon_color);
        paint.galley(
            Pos2::new(
                start_x + icon_w + inner_gap,
                rect.center().y - galley.size().y * 0.5 - 0.5,
            ),
            galley,
            text_color,
        );

        if resp.clicked() {
            picked = Some(i);
        }
    }
    picked
}

/// 56×56 precision 270° circular tachometer. Full circle = 5200 RPM.
pub fn fan_gauge(ui: &mut egui::Ui, size: f32, rpm: Option<u32>, color: Color32, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let paint = ui.painter();
    let c = rect.center();
    let r = size * 0.385;
    let start = std::f32::consts::PI * 1.25;
    let end = -std::f32::consts::PI * 0.25;

    // Base track
    paint.add(Shape::line(
        arc_points(c, r, start, end, 44),
        Stroke::new(4.5, p.track),
    ));

    // 11 subtle radial ticks
    for i in 0..=10 {
        let a = start + (end - start) * (i as f32 / 10.0);
        let major = i % 5 == 0;
        let p1 = Pos2::new(c.x + (r - 5.8) * a.cos(), c.y - (r - 5.8) * a.sin());
        let p2 = Pos2::new(c.x + (r - 3.2) * a.cos(), c.y - (r - 3.2) * a.sin());
        paint.line_segment(
            [p1, p2],
            Stroke::new(if major { 1.2 } else { 0.8 }, if major { p.muted } else { p.faint }),
        );
    }

    if let Some(rv) = rpm {
        if rv > 0 {
            let frac = (rv as f32 / RPM_SCALE_MAX).clamp(0.0, 1.0);
            let ve = start + (end - start) * frac;
            let pts = arc_points(c, r, start, ve, 38);
            // Soft outer glow layer
            paint.add(Shape::line(pts.clone(), Stroke::new(8.2, with_alpha(color, 64))));
            // Crisp primary arc
            paint.add(Shape::line(pts, Stroke::new(4.2, color)));
            // End cap dot with white core
            let cap = Pos2::new(c.x + r * ve.cos(), c.y - r * ve.sin());
            paint.circle_filled(cap, 2.4, Color32::WHITE);
            paint.circle_stroke(cap, 2.4, Stroke::new(1.4, color));
        }
    }

    let big = rpm.map(|v| v.to_string()).unwrap_or_else(|| "--".into());
    paint.text(
        c + Vec2::new(0.0, -3.0),
        Align2::CENTER_CENTER,
        big,
        FontId::proportional(size * 0.22),
        p.text,
    );
    paint.text(
        c + Vec2::new(0.0, size * 0.145),
        Align2::CENTER_CENTER,
        "RPM",
        FontId::proportional(7.5),
        p.faint,
    );
}

/// Full-width rolling 90s temperature area chart with Mesh vertical gradient,
/// soft glow line, auto Y-scale, hot-temp warning tint and hover crosshair tooltip.
pub fn temp_area_chart(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    history: &VecDeque<(f64, f32)>,
    color: Color32,
    p: Palette,
) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let paint = ui.painter();
    if history.is_empty() {
        paint.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "—",
            FontId::proportional(11.0),
            p.faint,
        );
        return;
    }

    // Anchor window to latest sample timestamp to avoid idle jitter and extra syscalls.
    let t_max = history.back().map(|(t, _)| *t).unwrap_or(0.0);
    let t_min = t_max - WINDOW_MS;

    let left = rect.min.x + 2.0;
    let right = rect.max.x - 5.0;
    let top = rect.min.y + 6.0;
    let bottom = rect.max.y - 13.0;
    let w = (right - left).max(1.0);
    let h = (bottom - top).max(1.0);

    // Single pass for visible min/max & latest value
    let mut dmin = f32::INFINITY;
    let mut dmax = f32::NEG_INFINITY;
    let mut latest = 0.0f32;
    let mut count = 0usize;
    for &(t, v) in history {
        if t >= t_min {
            dmin = dmin.min(v);
            dmax = dmax.max(v);
            latest = v;
            count += 1;
        }
    }
    if count == 0 {
        return;
    }

    let stroke_color = if latest >= HOT_TEMP_C { p.warn } else { color };
    let pad_y = ((dmax - dmin) * 0.28).max(3.0);
    let y_lo = (dmin - pad_y).floor().max(25.0);
    let y_hi = (dmax + pad_y).ceil().min(105.0);
    let y_span = (y_hi - y_lo).max(1.0);

    let x_of = |t: f64| left + w * ((t - t_min) / WINDOW_MS).clamp(0.0, 1.0) as f32;
    let y_of = |v: f32| bottom - h * ((v - y_lo) / y_span).clamp(0.0, 1.0);

    // Minimal 3 horizontal grid lines (label top & bottom only)
    for f in [0.0f32, 0.5, 1.0] {
        let v = y_lo + y_span * f;
        let y = y_of(v).round() + 0.5;
        paint.line_segment(
            [Pos2::new(left, y), Pos2::new(right, y)],
            Stroke::new(1.0, p.line_soft),
        );
        if f == 0.0 || f == 1.0 {
            let align = if f == 1.0 {
                Align2::LEFT_TOP
            } else {
                Align2::LEFT_BOTTOM
            };
            let ty = if f == 1.0 { y + 1.0 } else { y - 1.0 };
            paint.text(
                Pos2::new(left + 1.0, ty),
                align,
                format!("{}°", v.round() as i32),
                FontId::proportional(8.5),
                p.faint,
            );
        }
    }

    // Time axis micro labels
    paint.text(
        Pos2::new(left, rect.max.y),
        Align2::LEFT_BOTTOM,
        "-90s",
        FontId::proportional(8.5),
        p.faint,
    );
    paint.text(
        Pos2::new(right, rect.max.y),
        Align2::RIGHT_BOTTOM,
        "now",
        FontId::proportional(8.5),
        p.faint,
    );

    let mut pts = Vec::with_capacity(count);
    let mut vis_raw = Vec::with_capacity(count);
    for &(t, v) in history {
        if t >= t_min {
            pts.push(Pos2::new(x_of(t), y_of(v)));
            vis_raw.push((t, v));
        }
    }

    if pts.len() >= 2 {
        let top_alpha = if p.is_dark { 72 } else { 52 };
        paint_area_gradient(paint, &pts, bottom, top, stroke_color, top_alpha);
        paint.add(Shape::line(
            pts.clone(),
            Stroke::new(4.2, with_alpha(stroke_color, 62)),
        ));
        paint.add(Shape::line(pts.clone(), Stroke::new(1.8, stroke_color)));
    }

    if let Some(&last) = pts.last() {
        paint.circle_filled(last, 5.2, with_alpha(stroke_color, 62));
        paint.circle_filled(last, 2.7, stroke_color);
    }

    // Hover crosshair + rounded tooltip box
    if let Some(hp) = resp.hover_pos() {
        if hp.x >= left && hp.x <= right {
            let target_t = t_min + ((hp.x - left) / w) as f64 * WINDOW_MS;
            if let Some((idx, &(bt, bv))) = vis_raw
                .iter()
                .enumerate()
                .min_by(|a, b| (a.1 .0 - target_t).abs().total_cmp(&(b.1 .0 - target_t).abs()))
            {
                let bp = pts[idx];
                let _ = bt;
                paint.line_segment(
                    [Pos2::new(bp.x, top), Pos2::new(bp.x, bottom)],
                    Stroke::new(1.0, with_alpha(stroke_color, 165)),
                );
                paint.circle_filled(bp, 3.6, Color32::WHITE);
                paint.circle_stroke(bp, 3.6, Stroke::new(1.8, stroke_color));

                let secs = (bt / 1000.0) as u64;
                let txt = format!("{} · {:.1}°C", chrono_time(secs), bv);
                let galley = paint.layout_no_wrap(txt, FontId::proportional(9.5), Color32::WHITE);
                let pad_x = 6.0;
                let pad_y = 3.0;
                let tw = galley.size().x + pad_x * 2.0;
                let th = galley.size().y + pad_y * 2.0;
                let cx = bp
                    .x
                    .clamp(left + tw * 0.5, (right - tw * 0.5).max(left + tw * 0.5));
                let cy = (bp.y - 8.0).max(rect.min.y + th + 2.0);
                let tip_rect = Rect::from_min_max(
                    Pos2::new(cx - tw * 0.5, cy - th),
                    Pos2::new(cx + tw * 0.5, cy),
                );
                paint.rect_filled(tip_rect, CornerRadius::same(5), p.tip_bg);
                paint.rect_stroke(
                    tip_rect,
                    CornerRadius::same(5),
                    Stroke::new(1.0, p.tip_border),
                    StrokeKind::Inside,
                );
                paint.galley(
                    Pos2::new(tip_rect.min.x + pad_x, tip_rect.min.y + pad_y),
                    galley,
                    Color32::WHITE,
                );
            }
        }
    }
}

/// Simple UTC+8 clock string from unix seconds (no chrono dependency).
fn chrono_time(secs: u64) -> String {
    let s = secs % 86400;
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    format!("{:02}:{:02}:{:02}", (h + 8) % 24, m, sec)
}

/// Integrated fan control bar: [AUTO/XX%] [thick slider] [vector reset btn].
/// Returns `(new_percent_while_dragging, drag_stopped, reset_clicked)`.
pub fn fan_control_bar(
    ui: &mut egui::Ui,
    width: f32,
    value: u32,
    color: Color32,
    color_soft: Color32,
    p: Palette,
) -> (Option<u32>, bool, bool) {
    let badge_w = 44.0;
    let reset_w = 24.0;
    let gap = 9.0;
    let slider_w = (width - badge_w - reset_w - gap * 2.0).max(40.0);

    let mut new_val = None;
    let mut stopped = false;
    let mut reset_clicked = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        // Left fixed-width status badge (AUTO or XX%)
        let (brect, _) = ui.allocate_exact_size(Vec2::new(badge_w, 22.0), Sense::hover());
        let paint = ui.painter();
        paint.rect_filled(brect, CornerRadius::same(5), color_soft);
        if value > 0 {
            paint.rect_stroke(
                brect,
                CornerRadius::same(5),
                Stroke::new(1.0, color),
                StrokeKind::Inside,
            );
        }
        let btxt = if value == 0 {
            "AUTO".to_owned()
        } else {
            format!("{value}%")
        };
        paint.text(
            brect.center(),
            Align2::CENTER_CENTER,
            btxt,
            FontId::proportional(10.5),
            color,
        );

        // Middle thick rounded slider
        let (srect, sresp) =
            ui.allocate_exact_size(Vec2::new(slider_w, 24.0), Sense::click_and_drag());
        let paint = ui.painter();
        let track = Rect::from_min_max(
            Pos2::new(srect.min.x + 2.0, srect.center().y - 4.0),
            Pos2::new(srect.max.x - 2.0, srect.center().y + 4.0),
        );
        paint.rect_filled(track, CornerRadius::same(4), p.track);
        let frac = (value as f32 / 100.0).clamp(0.0, 1.0);
        let gx = track.min.x + track.width() * frac;
        if frac > 0.005 {
            let fill = Rect::from_min_max(track.min, Pos2::new(gx, track.max.y));
            paint.rect_filled(fill, CornerRadius::same(4), color);
        }
        // Thumb grip
        let thumb = Rect::from_center_size(Pos2::new(gx, srect.center().y), Vec2::new(10.0, 18.0));
        paint.rect_filled(thumb, CornerRadius::same(3), color);
        paint.rect_stroke(
            thumb,
            CornerRadius::same(3),
            Stroke::new(1.8, p.panel),
            StrokeKind::Inside,
        );

        if sresp.dragged() || sresp.clicked() {
            if let Some(pos) = sresp.interact_pointer_pos() {
                let pct = ((pos.x - track.min.x) / track.width() * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as u32;
                new_val = Some(pct);
            }
        }
        stopped = sresp.drag_stopped() || sresp.clicked();

        // Right compact vector reset button (counter-clockwise arrow)
        let (rrect, rresp) = ui.allocate_exact_size(Vec2::splat(reset_w), Sense::click());
        let hovered = rresp.hovered();
        let paint = ui.painter();
        paint.rect_filled(
            rrect,
            CornerRadius::same(6),
            if hovered { color_soft } else { p.well },
        );
        paint.rect_stroke(
            rrect,
            CornerRadius::same(6),
            Stroke::new(1.0, if hovered { color } else { p.line }),
            StrokeKind::Inside,
        );
        let fg = if hovered { p.text } else { p.faint };
        let c = rrect.center();
        let pts = arc_points(c, 5.2, std::f32::consts::PI * 0.80, -std::f32::consts::PI * 0.90, 18);
        paint.add(Shape::line(pts, Stroke::new(1.4, fg)));
        // Arrow head on top-left
        let head = Pos2::new(
            c.x + 5.2 * (std::f32::consts::PI * 0.80).cos(),
            c.y - 5.2 * (std::f32::consts::PI * 0.80).sin(),
        );
        paint.line_segment([head, head + Vec2::new(0.0, -3.2)], Stroke::new(1.4, fg));
        paint.line_segment([head, head + Vec2::new(3.2, 0.0)], Stroke::new(1.4, fg));
        reset_clicked = rresp.clicked();
    });

    (new_val, stopped, reset_clicked)
}

/// Compact pill with a vector mini battery icon + current percent.
pub fn mini_battery_pill(ui: &mut egui::Ui, charge_now: Option<u32>, p: Palette) {
    let txt = charge_now
        .map(|v| format!("{v}%"))
        .unwrap_or_else(|| "--%".into());
    let galley = ui
        .painter()
        .layout_no_wrap(txt, FontId::proportional(10.5), p.gpu);
    let total_w = 6.0 + 18.0 + 3.0 + 5.0 + galley.size().x + 8.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 20.0), Sense::hover());
    let paint = ui.painter();
    paint.rect_filled(rect, CornerRadius::same(10), p.gpu_soft);
    paint.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, with_alpha(p.gpu, 76)),
        StrokeKind::Inside,
    );

    let bx = rect.min.x + 6.0;
    let by = rect.center().y - 5.0;
    let body = Rect::from_min_size(Pos2::new(bx, by), Vec2::new(17.0, 10.0));
    paint.rect_stroke(
        body,
        CornerRadius::same(2),
        Stroke::new(1.4, p.gpu),
        StrokeKind::Inside,
    );
    // Positive terminal cap
    let cap = Rect::from_min_size(Pos2::new(body.max.x + 0.5, rect.center().y - 2.0), Vec2::new(2.0, 4.0));
    paint.rect_filled(cap, CornerRadius::same(1), p.gpu);
    // Charge fill bar
    let frac = charge_now.map(|v| (v as f32 / 100.0).clamp(0.0, 1.0)).unwrap_or(0.0);
    if frac > 0.02 {
        let inner = body.shrink(2.2);
        let fill = Rect::from_min_size(inner.min, Vec2::new(inner.width() * frac, inner.height()));
        paint.rect_filled(fill, CornerRadius::same(1), p.gpu);
    }

    paint.galley(
        Pos2::new(
            body.max.x + 7.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        p.gpu,
    );
}

/// Compact recessed segmented pills for battery charge modes.
pub fn compact_mode_pills(
    ui: &mut egui::Ui,
    labels: &[&str],
    current: usize,
    p: Palette,
) -> Option<usize> {
    let font = FontId::proportional(11.0);
    let pad_x = 9.5;
    let gap = 3.0;
    let rail_pad = 3.0;

    let widths: Vec<f32> = labels
        .iter()
        .map(|l| {
            ui.painter()
                .layout_no_wrap((*l).to_owned(), font.clone(), p.text)
                .size()
                .x
                + pad_x * 2.0
        })
        .collect();
    let total_w = rail_pad * 2.0
        + widths.iter().sum::<f32>()
        + gap * (labels.len().saturating_sub(1) as f32);
    let rail_h = 28.0;

    let (rail_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, rail_h), Sense::hover());
    ui.painter()
        .rect_filled(rail_rect, CornerRadius::same(7), p.well);
    ui.painter().rect_stroke(
        rail_rect,
        CornerRadius::same(7),
        Stroke::new(1.0, p.well_line),
        StrokeKind::Inside,
    );

    let mut x = rail_rect.min.x + rail_pad;
    let mut picked = None;
    for (i, label) in labels.iter().enumerate() {
        let bw = widths[i];
        let rect = Rect::from_min_size(
            Pos2::new(x, rail_rect.min.y + rail_pad),
            Vec2::new(bw, rail_h - rail_pad * 2.0),
        );
        let resp = ui.interact(rect, ui.id().with(("batt_mode", i)), Sense::click());
        let active = i == current;
        let hovered = resp.hovered();
        let paint = ui.painter();

        if active {
            paint.rect_filled(rect, CornerRadius::same(5), p.btn_active);
            paint.rect_stroke(
                rect,
                CornerRadius::same(5),
                Stroke::new(1.0, p.line),
                StrokeKind::Inside,
            );
        } else if hovered {
            paint.rect_filled(rect, CornerRadius::same(5), p.btn_hover);
        }
        let tc = if active {
            p.accent
        } else if hovered {
            p.text
        } else {
            p.muted
        };
        paint.text(rect.center(), Align2::CENTER_CENTER, *label, font.clone(), tc);
        if resp.clicked() {
            picked = Some(i);
        }
        x += bw + gap;
    }
    picked
}

/// Full-width battery charge threshold scale: track, highlighted band,
/// two draggable grips (start 50–95, stop 55–100, diff >= 5), green current dot and 0–100 ticks.
pub fn charge_scale(
    ui: &mut egui::Ui,
    width: f32,
    start: i32,
    stop: i32,
    current: Option<u32>,
    p: Palette,
) -> (i32, i32, bool) {
    let height = 50.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let paint = ui.painter();
    let track = Rect::from_min_max(
        Pos2::new(rect.min.x + 4.0, rect.min.y + 21.0),
        Pos2::new(rect.max.x - 4.0, rect.min.y + 30.0),
    );
    let x_at = |v: i32| track.min.x + track.width() * (v.clamp(0, 100) as f32 / 100.0);

    // Base track
    paint.rect_filled(track, CornerRadius::same(4), p.track);
    // Highlighted start..stop band
    let band = Rect::from_min_max(
        Pos2::new(x_at(start), track.min.y),
        Pos2::new(x_at(stop), track.max.y),
    );
    paint.rect_filled(band, CornerRadius::same(2), p.accent_soft);
    paint.line_segment(
        [Pos2::new(band.min.x, band.min.y + 0.5), Pos2::new(band.max.x, band.min.y + 0.5)],
        Stroke::new(1.0, p.accent),
    );
    paint.line_segment(
        [Pos2::new(band.min.x, band.max.y - 0.5), Pos2::new(band.max.x, band.max.y - 0.5)],
        Stroke::new(1.0, p.accent),
    );

    // Scale ticks 0 / 25 / 50 / 75 / 100
    for t in [0, 25, 50, 75, 100] {
        let align = match t {
            0 => Align2::LEFT_TOP,
            100 => Align2::RIGHT_TOP,
            _ => Align2::CENTER_TOP,
        };
        paint.text(
            Pos2::new(x_at(t), track.max.y + 6.0),
            align,
            t.to_string(),
            FontId::proportional(9.0),
            p.faint,
        );
    }

    // Current battery dot (green with card outline)
    if let Some(cur) = current {
        let cx = x_at(cur.clamp(0, 100) as i32);
        let cc = Pos2::new(cx, track.center().y);
        paint.circle_filled(cc, 6.2, p.panel);
        paint.circle_filled(cc, 4.6, p.gpu);
        paint.circle_stroke(cc, 6.2, Stroke::new(1.0, p.gpu));
    }

    // Grips
    let sx = x_at(start);
    let ex = x_at(stop);
    paint.rect_filled(
        Rect::from_center_size(Pos2::new(sx, track.center().y), Vec2::new(5.0, 21.0)),
        CornerRadius::same(2),
        p.accent,
    );
    paint.rect_filled(
        Rect::from_center_size(Pos2::new(ex, track.center().y), Vec2::new(5.0, 21.0)),
        CornerRadius::same(2),
        p.warn,
    );

    // Labels on opposite sides of grips so they never overlap even at diff = 5
    paint.text(
        Pos2::new(sx - 6.0, track.min.y - 4.0),
        Align2::RIGHT_BOTTOM,
        format!("起 {}%", start),
        FontId::proportional(10.0),
        p.accent,
    );
    paint.text(
        Pos2::new(ex + 6.0, track.min.y - 4.0),
        Align2::LEFT_BOTTOM,
        format!("停 {}%", stop),
        FontId::proportional(10.0),
        p.warn,
    );

    // Drag state: lock grip on press_origin, preserve offset, commit on release
    let drag_id = ui.make_persistent_id("charge_scale_drag");
    let mut ns = start;
    let mut ne = stop;
    let mut commit = false;
    if resp.drag_started() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let v = (origin.x - track.min.x) / track.width() * 100.0;
            let which: u8 = if (v - start as f32).abs() <= (v - stop as f32).abs() {
                0
            } else {
                1
            };
            let cur_x = if which == 0 { x_at(start) } else { x_at(stop) };
            let delta = origin.x - cur_x;
            let offset = if delta.abs() <= 10.0 { delta } else { 0.0 };
            ui.data_mut(|d| d.insert_temp(drag_id, (which, offset, false)));
        }
    }
    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let mut st = ui
                .data_mut(|d| d.get_temp::<(u8, f32, bool)>(drag_id))
                .unwrap_or_else(|| {
                    let v = (pos.x - track.min.x) / track.width() * 100.0;
                    let which: u8 = if (v - start as f32).abs() <= (v - stop as f32).abs() {
                        0
                    } else {
                        1
                    };
                    let cur_x = if which == 0 { x_at(start) } else { x_at(stop) };
                    (which, pos.x - cur_x, false)
                });
            let v = ((pos.x - st.1 - track.min.x) / track.width() * 100.0).round() as i32;
            if st.0 == 0 {
                ns = v.clamp(50, (stop - 5).min(95));
            } else {
                ne = v.clamp((start + 5).max(55), 100);
            }
            if ns != start || ne != stop {
                st.2 = true;
            }
            ui.data_mut(|d| d.insert_temp(drag_id, st));
        }
    }
    if resp.drag_stopped() {
        let st = ui.data_mut(|d| d.remove_temp::<(u8, f32, bool)>(drag_id));
        commit = st.map(|s| s.2).unwrap_or(false);
    }
    (ns, ne, commit)
}

/// Full-width custom fan curve editor with Mesh vertical gradient fill,
/// soft glow line, hover node halo & coordinate readout.
pub fn curve_editor(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    points: &mut [(f32, f32)],
    p: Palette,
) -> (bool, Option<(f32, f32)>) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let paint = ui.painter();
    let left = rect.min.x + 32.0;
    let right = rect.max.x - 10.0;
    let top = rect.min.y + 10.0;
    let bottom = rect.max.y - 20.0;
    let w = (right - left).max(1.0);
    let h = (bottom - top).max(1.0);
    let x_of = |t: f32| left + w * ((t - 20.0) / 80.0).clamp(0.0, 1.0);
    let y_of = |v: f32| bottom - h * (v / 100.0).clamp(0.0, 1.0);

    // Grid + axis labels
    for v in [0.0f32, 25.0, 50.0, 75.0, 100.0] {
        let y = y_of(v).round() + 0.5;
        paint.line_segment(
            [Pos2::new(left, y), Pos2::new(right, y)],
            Stroke::new(1.0, p.line_soft),
        );
        paint.text(
            Pos2::new(left - 5.0, y),
            Align2::RIGHT_CENTER,
            format!("{}%", v as i32),
            FontId::proportional(9.0),
            p.faint,
        );
    }
    for t in [30.0f32, 50.0, 70.0, 90.0] {
        let x = x_of(t);
        paint.line_segment(
            [Pos2::new(x, top), Pos2::new(x, bottom)],
            Stroke::new(1.0, p.line_soft),
        );
        paint.text(
            Pos2::new(x, bottom + 5.0),
            Align2::CENTER_TOP,
            format!("{}°", t as i32),
            FontId::proportional(9.0),
            p.faint,
        );
    }

    let poly: Vec<Pos2> = points
        .iter()
        .map(|(t, v)| Pos2::new(x_of(*t), y_of(*v)))
        .collect();
    if poly.len() >= 2 {
        let top_alpha = if p.is_dark { 74 } else { 54 };
        paint_area_gradient(paint, &poly, bottom, top, p.accent, top_alpha);
        paint.add(Shape::line(
            poly.clone(),
            Stroke::new(4.5, with_alpha(p.accent, 68)),
        ));
        paint.add(Shape::line(poly.clone(), Stroke::new(2.0, p.accent)));
    }

    let mut changed = false;
    let mut active_idx: Option<usize> = None;

    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if let Some((idx, node)) = points.iter_mut().enumerate().min_by(|a, b| {
                (x_of(a.1 .0) - pos.x)
                    .abs()
                    .total_cmp(&(x_of(b.1 .0) - pos.x).abs())
            }) {
                let nv = ((bottom - pos.y) / h * 100.0).round().clamp(0.0, 100.0);
                if (node.1 - nv).abs() > 0.5 {
                    node.1 = nv;
                    changed = true;
                }
                active_idx = Some(idx);
            }
        }
    } else if let Some(pos) = resp.hover_pos() {
        active_idx = points
            .iter()
            .enumerate()
            .min_by(|a, b| {
                let da = Pos2::new(x_of(a.1 .0), y_of(a.1 .1)).distance(pos);
                let db = Pos2::new(x_of(b.1 .0), y_of(b.1 .1)).distance(pos);
                da.total_cmp(&db)
            })
            .filter(|(_, pt)| Pos2::new(x_of(pt.0), y_of(pt.1)).distance(pos) <= 26.0)
            .map(|(i, _)| i);
    }

    for (i, (t, v)) in points.iter().enumerate() {
        let q = Pos2::new(x_of(*t), y_of(*v));
        let hot = active_idx == Some(i);
        if hot {
            paint.circle_filled(q, 9.0, with_alpha(p.accent, 64));
        }
        paint.circle_filled(q, if hot { 5.2 } else { 4.4 }, p.panel);
        paint.circle_stroke(q, if hot { 5.2 } else { 4.4 }, Stroke::new(2.0, p.accent));
    }

    let hover_coord = active_idx.map(|i| points[i]);
    (changed, hover_coord)
}

// =========================================================================
// v1.4.0 Lighting & dual-tab components
// =========================================================================

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = ((h % 360.0) + 360.0) % 360.0;
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

pub fn rgb_to_hsv(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max == 0.0 { 0.0 } else { d / max };
    let mut h = 0.0;
    if d > 0.0 {
        if (max - r).abs() < f32::EPSILON {
            h = (g - b) / d + if g < b { 6.0 } else { 0.0 };
        } else if (max - g).abs() < f32::EPSILON {
            h = (b - r) / d + 2.0;
        } else {
            h = (r - g) / d + 4.0;
        }
        h *= 60.0;
    }
    (h, s, max)
}

#[inline]
fn rgb_color(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

/// Recessed dual-tab switcher for the header: 监控 / 灯光.
pub fn top_tab_bar(ui: &mut egui::Ui, active: usize, p: Palette) -> Option<usize> {
    let labels = ["监控", "灯光"];
    let btn_w = 62.0;
    let btn_h = 24.0;
    let pad = 3.0;
    let gap = 3.0;
    let total_w = pad * 2.0 + btn_w * 2.0 + gap;
    let total_h = btn_h + pad * 2.0;
    let (rail_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());

    ui.painter()
        .rect_filled(rail_rect, CornerRadius::same(8), p.well);
    ui.painter().rect_stroke(
        rail_rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, p.well_line),
        StrokeKind::Inside,
    );

    let mut picked = None;
    for (i, label) in labels.iter().enumerate() {
        let x = rail_rect.min.x + pad + (btn_w + gap) * i as f32;
        let rect = Rect::from_min_size(Pos2::new(x, rail_rect.min.y + pad), Vec2::new(btn_w, btn_h));
        let resp = ui.interact(rect, ui.id().with(("top_tab", i)), Sense::click());
        let is_on = i == active;
        let hovered = resp.hovered();
        let paint = ui.painter();

        let ind_color = if i == 0 { p.accent } else { p.g_mode };
        if is_on {
            paint.rect_filled(rect, CornerRadius::same(6), p.btn_active);
            paint.rect_stroke(
                rect,
                CornerRadius::same(6),
                Stroke::new(1.0_f32, p.line),
                StrokeKind::Inside,
            );
            let ind = Rect::from_min_max(
                Pos2::new(rect.min.x + rect.width() * 0.20, rect.max.y - 2.2),
                Pos2::new(rect.max.x - rect.width() * 0.20, rect.max.y - 0.3),
            );
            paint.rect_filled(ind, CornerRadius::same(1), ind_color);
        } else if hovered {
            paint.rect_filled(rect, CornerRadius::same(6), p.btn_hover);
        }

        let fg = if is_on {
            p.text
        } else if hovered {
            p.text
        } else {
            p.muted
        };
        let icon_fg = if is_on { ind_color } else { fg };
        let font = FontId::proportional(11.5);
        let galley = paint.layout_no_wrap((*label).to_owned(), font, fg);
        let group_w = 12.0 + 5.0 + galley.size().x;
        let sx = rect.center().x - group_w * 0.5;
        let ic = Pos2::new(sx + 6.0, rect.center().y - 0.5);

        if i == 0 {
            // Monitor pulse icon
            let pts = vec![
                ic + Vec2::new(-5.5, 0.0),
                ic + Vec2::new(-2.8, 0.0),
                ic + Vec2::new(-1.0, -4.5),
                ic + Vec2::new(1.2, 4.5),
                ic + Vec2::new(2.8, 0.0),
                ic + Vec2::new(5.5, 0.0),
            ];
            paint.add(Shape::line(pts, Stroke::new(1.5_f32, icon_fg)));
        } else {
            // Bulb icon
            paint.circle_stroke(ic + Vec2::new(0.0, -1.2), 3.6, Stroke::new(1.4_f32, icon_fg));
            paint.line_segment(
                [ic + Vec2::new(-2.0, 3.2), ic + Vec2::new(2.0, 3.2)],
                Stroke::new(1.4_f32, icon_fg),
            );
            paint.line_segment(
                [ic + Vec2::new(-1.4, 5.0), ic + Vec2::new(1.4, 5.0)],
                Stroke::new(1.3_f32, icon_fg),
            );
        }

        paint.galley(
            Pos2::new(sx + 17.0, rect.center().y - galley.size().y * 0.5 - 0.5),
            galley,
            fg,
        );
        if resp.clicked() {
            picked = Some(i);
        }
    }
    picked
}

fn draw_effect_icon(paint: &egui::Painter, c: Pos2, idx: usize, color: Color32) {
    match idx {
        0 => {
            // Solid: filled circle
            paint.circle_filled(c, 4.0, color);
        }
        1 => {
            // Pulse: concentric breathing circles
            paint.circle_stroke(c, 2.5, Stroke::new(1.4_f32, color));
            paint.circle_stroke(c, 5.0, Stroke::new(1.1_f32, with_alpha(color, 180)));
        }
        2 => {
            // Morph: interlocking dual-color circles
            paint.circle_stroke(c + Vec2::new(-2.4, 0.0), 3.3, Stroke::new(1.4_f32, color));
            paint.circle_stroke(c + Vec2::new(2.4, 0.0), 3.3, Stroke::new(1.4_f32, color));
        }
        3 => {
            // Blink: heartbeat spike line
            let pts = vec![
                c + Vec2::new(-5.4, 0.0),
                c + Vec2::new(-2.6, 0.0),
                c + Vec2::new(-1.0, -4.6),
                c + Vec2::new(1.2, 4.6),
                c + Vec2::new(2.6, 0.0),
                c + Vec2::new(5.4, 0.0),
            ];
            paint.add(Shape::line(pts, Stroke::new(1.5_f32, color)));
        }
        4 => {
            // Spectrum: 4 vertical equalizer bars
            for (dx, half_h) in [(-4.2_f32, 2.2_f32), (-1.4, 4.4), (1.4, 3.0), (4.2, 4.8)] {
                paint.line_segment(
                    [c + Vec2::new(dx, half_h), c + Vec2::new(dx, -half_h)],
                    Stroke::new(1.6_f32, color),
                );
            }
        }
        5 => {
            // DefaultBlue: filled core with subtle outer ring
            paint.circle_stroke(c, 4.8, Stroke::new(1.2_f32, with_alpha(color, 175)));
            paint.circle_filled(c, 2.5, color);
        }
        _ => {
            // Off: power icon
            paint.add(Shape::line(
                arc_points(
                    c,
                    4.4,
                    std::f32::consts::PI * 0.28,
                    -std::f32::consts::PI * 1.28,
                    18,
                ),
                Stroke::new(1.4_f32, color),
            ));
            paint.line_segment(
                [c + Vec2::new(0.0, -5.2), c + Vec2::new(0.0, -0.4)],
                Stroke::new(1.4_f32, color),
            );
        }
    }
}

/// Full-width lighting effect row with optional trailing hardware toggle slot.
/// Returns `(picked_effect_index, toggle_clicked)`.
pub fn effect_mode_bar(
    ui: &mut egui::Ui,
    labels: &[&str],
    current: Option<usize>,
    icon_offset: usize,
    indicator_color: Color32,
    extra_toggle: Option<(&str, bool, bool)>,
    p: Palette,
) -> (Option<usize>, bool) {
    let n = labels.len() + usize::from(extra_toggle.is_some());
    if n == 0 {
        return (None, false);
    }
    let rail_h = 38.0;
    let total_w = ui.available_width();
    let (rail_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, rail_h), Sense::hover());

    ui.painter()
        .rect_filled(rail_rect, CornerRadius::same(8), p.well);
    ui.painter().rect_stroke(
        rail_rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, p.well_line),
        StrokeKind::Inside,
    );

    let pad = 4.0;
    let gap = 4.0;
    let btn_w = ((rail_rect.width() - pad * 2.0 - gap * (n as f32 - 1.0)) / n as f32).max(40.0);
    let btn_h = rail_h - pad * 2.0;
    let mut picked = None;
    let mut toggle_clicked = false;

    let leading_offset = usize::from(extra_toggle.is_some());

    if let Some((label, is_on, enabled)) = extra_toggle {
        let x = rail_rect.min.x + pad;
        let rect = Rect::from_min_size(Pos2::new(x, rail_rect.min.y + pad), Vec2::new(btn_w, btn_h));
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let resp = ui.interact(rect, ui.id().with(("eff_toggle", icon_offset)), sense);
        let hovered = enabled && resp.hovered();
        let paint = ui.painter();

        let accent = if !enabled {
            p.faint
        } else if is_on {
            p.gpu
        } else {
            p.warn
        };
        let bg = if hovered {
            p.btn_hover
        } else if enabled {
            with_alpha(accent, if is_on { 28 } else { 34 })
        } else {
            Color32::TRANSPARENT
        };
        paint.rect_filled(rect, CornerRadius::same(6), bg);
        paint.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, with_alpha(accent, if enabled { 130 } else { 60 })),
            StrokeKind::Inside,
        );

        let text_color = if enabled { p.text } else { p.faint };
        let font = FontId::proportional(11.5);
        let galley = paint.layout_no_wrap(label.to_owned(), font, text_color);
        let group_w = 10.0 + 5.0 + galley.size().x;
        let sx = rect.center().x - group_w * 0.5;
        paint.circle_filled(Pos2::new(sx + 4.0, rect.center().y - 0.5), 3.6, accent);
        paint.galley(
            Pos2::new(sx + 13.0, rect.center().y - galley.size().y * 0.5 - 0.5),
            galley,
            text_color,
        );
        if enabled && resp.clicked() {
            toggle_clicked = true;
        }
    }

    for (i, label) in labels.iter().enumerate() {
        let slot = i + leading_offset;
        let x = rail_rect.min.x + pad + (btn_w + gap) * slot as f32;
        let rect = Rect::from_min_size(Pos2::new(x, rail_rect.min.y + pad), Vec2::new(btn_w, btn_h));
        let resp = ui.interact(
            rect,
            ui.id().with(("eff_mode", icon_offset + i)),
            Sense::click(),
        );
        let active = current == Some(i);
        let hovered = resp.hovered();
        let paint = ui.painter();

        if active {
            paint.rect_filled(rect, CornerRadius::same(6), p.btn_active);
            paint.rect_stroke(
                rect,
                CornerRadius::same(6),
                Stroke::new(1.0_f32, p.line),
                StrokeKind::Inside,
            );
            let ind_rect = Rect::from_min_max(
                Pos2::new(rect.min.x + rect.width() * 0.16, rect.max.y - 2.4),
                Pos2::new(rect.max.x - rect.width() * 0.16, rect.max.y - 0.4),
            );
            paint.rect_filled(ind_rect, CornerRadius::same(1), indicator_color);
        } else if hovered {
            paint.rect_filled(rect, CornerRadius::same(6), p.btn_hover);
        }

        let icon_color = if active {
            indicator_color
        } else if hovered {
            p.text
        } else {
            p.muted
        };
        let text_color = if active || hovered { p.text } else { p.muted };
        let font = FontId::proportional(11.5);
        let galley = paint.layout_no_wrap((*label).to_owned(), font, text_color);
        let group_w = 12.0 + 5.0 + galley.size().x;
        let sx = rect.center().x - group_w * 0.5;
        draw_effect_icon(
            paint,
            Pos2::new(sx + 6.0, rect.center().y - 0.5),
            icon_offset + i,
            icon_color,
        );
        paint.galley(
            Pos2::new(sx + 17.0, rect.center().y - galley.size().y * 0.5 - 0.5),
            galley,
            text_color,
        );
        if resp.clicked() {
            picked = Some(i);
        }
    }

    (picked, toggle_clicked)
}

/// 2D HSV Saturation × Value gradient picker rendered with egui::Mesh.
/// Returns `(changed, released)`.
pub fn hsv_sv_picker(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    h: f32,
    s: &mut f32,
    v: &mut f32,
    p: Palette,
) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let paint = ui.painter();

    let cols = 12usize;
    let rows = 8usize;
    let mut mesh = Mesh::default();
    for ry in 0..=rows {
        let vf = 1.0 - (ry as f32 / rows as f32);
        let y = rect.min.y + rect.height() * (ry as f32 / rows as f32);
        for cx in 0..=cols {
            let sf = cx as f32 / cols as f32;
            let x = rect.min.x + rect.width() * sf;
            mesh.colored_vertex(Pos2::new(x, y), rgb_color(hsv_to_rgb(h, sf, vf)));
        }
    }
    let stride = (cols + 1) as u32;
    for ry in 0..rows as u32 {
        for cx in 0..cols as u32 {
            let a = ry * stride + cx;
            let b = a + 1;
            let c = a + stride;
            let d = c + 1;
            mesh.add_triangle(a, b, c);
            mesh.add_triangle(b, d, c);
        }
    }
    paint.add(Shape::mesh(mesh));
    paint.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, p.well_line),
        StrokeKind::Inside,
    );

    let mut changed = false;
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let ns = ((pos.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
            let nv = (1.0 - (pos.y - rect.min.y) / rect.height()).clamp(0.0, 1.0);
            if (*s - ns).abs() > 0.002 || (*v - nv).abs() > 0.002 {
                *s = ns;
                *v = nv;
                changed = true;
            }
        }
    }
    let released = resp.drag_stopped() || resp.clicked();

    // Reticle
    let rx = rect.min.x + (*s).clamp(0.0, 1.0) * rect.width();
    let ry = rect.min.y + (1.0 - (*v).clamp(0.0, 1.0)) * rect.height();
    let rc = Pos2::new(rx, ry);
    paint.circle_stroke(rc, 6.0, Stroke::new(2.4_f32, Color32::BLACK));
    paint.circle_stroke(rc, 6.0, Stroke::new(1.5_f32, Color32::WHITE));

    (changed, released)
}

/// 0..360° rainbow hue slider rendered with a 6-segment egui::Mesh.
/// Returns `(changed, released)`.
pub fn hsv_hue_slider(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    h: &mut f32,
    p: Palette,
) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let paint = ui.painter();

    let stops = [
        Color32::from_rgb(255, 0, 0),
        Color32::from_rgb(255, 255, 0),
        Color32::from_rgb(0, 255, 0),
        Color32::from_rgb(0, 255, 255),
        Color32::from_rgb(0, 0, 255),
        Color32::from_rgb(255, 0, 255),
        Color32::from_rgb(255, 0, 0),
    ];
    let mut mesh = Mesh::default();
    for (i, &c) in stops.iter().enumerate() {
        let x = rect.min.x + rect.width() * (i as f32 / 6.0);
        mesh.colored_vertex(Pos2::new(x, rect.min.y), c);
        mesh.colored_vertex(Pos2::new(x, rect.max.y), c);
    }
    for i in 0..6u32 {
        let b = i * 2;
        mesh.add_triangle(b, b + 1, b + 2);
        mesh.add_triangle(b + 2, b + 1, b + 3);
    }
    paint.add(Shape::mesh(mesh));
    paint.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, p.well_line),
        StrokeKind::Inside,
    );

    let mut changed = false;
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let nh = ((pos.x - rect.min.x) / rect.width()).clamp(0.0, 1.0) * 360.0;
            if (*h - nh).abs() > 0.2 {
                *h = nh;
                changed = true;
            }
        }
    }
    let released = resp.drag_stopped() || resp.clicked();

    let px = (rect.min.x + ((*h / 360.0).clamp(0.0, 1.0)) * rect.width())
        .clamp(rect.min.x + 4.0, rect.max.x - 4.0);
    let thumb = Rect::from_center_size(Pos2::new(px, rect.center().y), Vec2::new(6.0, height - 2.0));
    paint.rect_filled(thumb, CornerRadius::same(3), Color32::WHITE);
    paint.rect_stroke(
        thumb,
        CornerRadius::same(3),
        Stroke::new(1.2_f32, with_alpha(Color32::BLACK, 120)),
        StrokeKind::Inside,
    );

    (changed, released)
}

/// Live 4-row minimalist keyboard lighting preview (mirrors the HTML canvas).
/// When `direct_frame` is `Some`, renders live OpenRGB 6x24 per-key colors directly.
#[allow(clippy::too_many_arguments)]
pub fn keyboard_preview(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    effect: LightEffect,
    primary: [u8; 3],
    secondary: [u8; 3],
    brightness: u8,
    speed: u8,
    time_sec: f64,
    direct_frame: Option<&[[u8; 3]]>,
    p: Palette,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let paint = ui.painter();
    paint.rect_filled(rect, CornerRadius::same(7), p.well);
    paint.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0_f32, p.well_line),
        StrokeKind::Inside,
    );

    const ROWS: [&[f32]; 4] = [
        &[1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.4],
        &[1.35, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.05],
        &[1.6, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.8],
        &[1.1, 1.1, 1.1, 4.6, 1.1, 1.1, 1.1, 1.1, 1.1],
    ];

    let pad_x = 12.0;
    let pad_y = 14.0;
    let gap = 4.0;
    let inner_w = (rect.width() - pad_x * 2.0).max(1.0);
    let key_h = ((rect.height() - pad_y * 2.0 - gap * 3.0) / 4.0).max(4.0);
    let base_key = if p.is_dark {
        Color32::from_rgb(0x1C, 0x22, 0x2F)
    } else {
        Color32::from_rgb(0xDC, 0xE2, 0xEC)
    };
    let br = if effect == LightEffect::Off {
        0.0
    } else {
        brightness.min(100) as f32 / 100.0
    };
    let spd = 0.4 + (speed as f32 / 100.0) * 2.2;
    let t = (time_sec as f32) * spd;

    for (ry, row) in ROWS.iter().enumerate() {
        let total_units: f32 = row.iter().sum();
        let avail_w = (inner_w - gap * (row.len() as f32 - 1.0)).max(1.0);
        let mut x = rect.min.x + pad_x;
        let y = rect.min.y + pad_y + ry as f32 * (key_h + gap);

        for &unit in *row {
            let kw = (unit / total_units) * avail_w;
            let krect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(kw, key_h));
            paint.rect_filled(krect, CornerRadius::same(3), base_key);

            let nx = ((x + kw * 0.5) - (rect.min.x + pad_x)) / inner_w;
            let (mut r, mut g, mut b) = (primary[0] as f32, primary[1] as f32, primary[2] as f32);
            let amp = if let Some(frame) = direct_frame.filter(|f| !f.is_empty()) {
                let row = (ry + 1).min(5);
                let col = (nx * 23.0).round().clamp(0.0, 23.0) as usize;
                let idx = row * 24 + col;
                let [fr, fg, fb] = frame.get(idx).or_else(|| frame.first()).copied().unwrap_or([0, 0, 0]);
                r = fr as f32;
                g = fg as f32;
                b = fb as f32;
                (fr.max(fg).max(fb) as f32) / 255.0
            } else {
                match effect {
                    LightEffect::Off => 0.0,
                    LightEffect::Solid => br,
                    LightEffect::DefaultBlue => {
                        let [dr, dg, db] = crate::lighting::DEFAULT_BLUE_RGB;
                        r = dr as f32;
                        g = dg as f32;
                        b = db as f32;
                        br
                    }
                    LightEffect::Pulse => br * (0.18 + 0.82 * (0.5 + 0.5 * (t * 2.0).sin())),
                    LightEffect::Morph => {
                        let mix = 0.5 + 0.5 * (t * 1.8).sin();
                        r = r + (secondary[0] as f32 - r) * mix;
                        g = g + (secondary[1] as f32 - g) * mix;
                        b = b + (secondary[2] as f32 - b) * mix;
                        br * 0.96
                    }
                    LightEffect::Blink => {
                        let ph = (t * 0.85).fract();
                        let d = (ph - 0.16) * 6.5;
                        let pulse = (-d * d).exp();
                        br * (0.08 + 0.92 * pulse)
                    }
                    LightEffect::Spectrum => {
                        let [sr, sg, sb] = hsv_to_rgb((t * 48.0) % 360.0, 1.0, 1.0);
                        r = sr as f32;
                        g = sg as f32;
                        b = sb as f32;
                        br * 0.96
                    }
                }
            };

            if amp > 0.01 {
                let c = Color32::from_rgba_unmultiplied(
                    r.round() as u8,
                    g.round() as u8,
                    b.round() as u8,
                    (amp * 210.0).round().clamp(0.0, 255.0) as u8,
                );
                paint.rect_filled(krect, CornerRadius::same(3), c);
                let hi = Rect::from_min_size(
                    Pos2::new(krect.min.x + 2.0, krect.min.y + 1.0),
                    Vec2::new((krect.width() - 4.0).max(0.0), 1.4),
                );
                paint.rect_filled(
                    hi,
                    CornerRadius::same(1),
                    with_alpha(Color32::WHITE, (amp * 56.0).round() as u8),
                );
            }
            x += kw + gap;
        }
    }
}

/// 8 quick-select circular color preset dots.
pub fn preset_color_row(
    ui: &mut egui::Ui,
    presets: &[(&'static str, [u8; 3])],
    current: [u8; 3],
    p: Palette,
) -> Option<(&'static str, [u8; 3])> {
    let n = presets.len();
    if n == 0 {
        return None;
    }
    let total_w = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 26.0), Sense::hover());
    let dot_d = 20.0;
    let gap = if n > 1 {
        ((row_rect.width() - dot_d * n as f32) / (n - 1) as f32).max(2.0)
    } else {
        0.0
    };
    let mut picked = None;
    for (i, &(name, rgb)) in presets.iter().enumerate() {
        let cx = row_rect.min.x + dot_d * 0.5 + (dot_d + gap) * i as f32;
        let cy = row_rect.center().y;
        let crect = Rect::from_center_size(Pos2::new(cx, cy), Vec2::splat(dot_d + 4.0));
        let resp = ui.interact(crect, ui.id().with(("preset_dot", i)), Sense::click());
        let is_match = rgb == current;
        let paint = ui.painter();

        if is_match {
            paint.circle_stroke(Pos2::new(cx, cy), dot_d * 0.5 + 3.0, Stroke::new(1.8_f32, p.text));
        } else if resp.hovered() {
            paint.circle_stroke(Pos2::new(cx, cy), dot_d * 0.5 + 2.2, Stroke::new(1.2_f32, p.muted));
        }
        paint.circle_filled(Pos2::new(cx, cy), dot_d * 0.5, rgb_color(rgb));
        if resp.clicked() {
            picked = Some((name, rgb));
        }
        let _ = resp.on_hover_text(name);
    }
    picked
}

pub enum CustomPresetAction {
    Apply([u8; 3]),
    Add,
    Delete(usize, [u8; 3]),
}

/// User-saved custom color preset row aligned with `preset_color_row`.
/// Left-click a dot to apply, right-click to delete, click `+` / empty slot to save current color.
pub fn custom_preset_color_row(
    ui: &mut egui::Ui,
    presets: &[[u8; 3]],
    max_slots: usize,
    current: [u8; 3],
    p: Palette,
) -> Option<CustomPresetAction> {
    if max_slots == 0 {
        return None;
    }
    let total_w = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 26.0), Sense::hover());
    let dot_d = 20.0;
    let gap = if max_slots > 1 {
        ((row_rect.width() - dot_d * max_slots as f32) / (max_slots - 1) as f32).max(2.0)
    } else {
        0.0
    };
    let mut action = None;
    for i in 0..max_slots {
        let cx = row_rect.min.x + dot_d * 0.5 + (dot_d + gap) * i as f32;
        let cy = row_rect.center().y;
        let center = Pos2::new(cx, cy);
        let crect = Rect::from_center_size(center, Vec2::splat(dot_d + 4.0));
        let resp = ui.interact(crect, ui.id().with(("custom_preset_dot", i)), Sense::click());
        let paint = ui.painter();

        if let Some(&rgb) = presets.get(i) {
            let is_match = rgb == current;
            if is_match {
                paint.circle_stroke(center, dot_d * 0.5 + 3.0, Stroke::new(1.8_f32, p.text));
            } else if resp.hovered() {
                paint.circle_stroke(center, dot_d * 0.5 + 2.2, Stroke::new(1.2_f32, p.muted));
            }
            paint.circle_filled(center, dot_d * 0.5, rgb_color(rgb));
            if resp.secondary_clicked() {
                action = Some(CustomPresetAction::Delete(i, rgb));
            } else if resp.clicked() {
                action = Some(CustomPresetAction::Apply(rgb));
            }
            let _ = resp.on_hover_text(format!(
                "#{:02X}{:02X}{:02X} · 左键应用 / 右键删除",
                rgb[0], rgb[1], rgb[2]
            ));
        } else if i == presets.len() {
            let hovered = resp.hovered();
            if hovered {
                paint.circle_filled(center, dot_d * 0.5, with_alpha(p.accent, 36));
            }
            paint.circle_stroke(
                center,
                dot_d * 0.5 - 0.5,
                Stroke::new(1.3_f32, if hovered { p.accent } else { p.muted }),
            );
            let plus_col = if hovered { p.accent } else { p.muted };
            paint.line_segment(
                [center + Vec2::new(-4.0, 0.0), center + Vec2::new(4.0, 0.0)],
                Stroke::new(1.5_f32, plus_col),
            );
            paint.line_segment(
                [center + Vec2::new(0.0, -4.0), center + Vec2::new(0.0, 4.0)],
                Stroke::new(1.5_f32, plus_col),
            );
            if resp.clicked() {
                action = Some(CustomPresetAction::Add);
            }
            let _ = resp.on_hover_text("保存当前颜色到自定义预设");
        } else {
            let hovered = resp.hovered();
            if hovered {
                paint.circle_filled(center, dot_d * 0.5, with_alpha(p.accent, 20));
            }
            paint.circle_stroke(
                center,
                dot_d * 0.5 - 0.5,
                Stroke::new(
                    1.0_f32,
                    if hovered {
                        with_alpha(p.accent, 140)
                    } else {
                        with_alpha(p.well_line, 180)
                    },
                ),
            );
            if resp.clicked() {
                action = Some(CustomPresetAction::Add);
            }
            let _ = resp.on_hover_text("保存当前颜色到自定义预设");
        }
    }
    action
}

/// Thick rounded slider for lighting brightness / speed.
/// Returns `(new_val_if_changed, released)`.
pub fn lighting_slider(
    ui: &mut egui::Ui,
    width: f32,
    value: u8,
    min_val: u8,
    color: Color32,
    enabled: bool,
    p: Palette,
) -> (Option<u8>, bool) {
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), sense);
    let paint = ui.painter();
    let track = Rect::from_min_max(
        Pos2::new(rect.min.x + 2.0, rect.center().y - 4.0),
        Pos2::new(rect.max.x - 2.0, rect.center().y + 4.0),
    );
    paint.rect_filled(track, CornerRadius::same(4), p.track);
    let fill_col = if enabled {
        color
    } else {
        with_alpha(p.faint, 95)
    };
    let frac = (value as f32 / 100.0).clamp(0.0, 1.0);
    let gx = track.min.x + track.width() * frac;
    if frac > 0.005 {
        let fill = Rect::from_min_max(track.min, Pos2::new(gx, track.max.y));
        paint.rect_filled(fill, CornerRadius::same(4), fill_col);
    }
    let thumb = Rect::from_center_size(Pos2::new(gx, rect.center().y), Vec2::new(10.0, 18.0));
    paint.rect_filled(thumb, CornerRadius::same(3), fill_col);
    paint.rect_stroke(
        thumb,
        CornerRadius::same(3),
        Stroke::new(1.8_f32, p.panel),
        StrokeKind::Inside,
    );

    if !enabled {
        return (None, false);
    }
    let mut changed = None;
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let nv = ((pos.x - track.min.x) / track.width() * 100.0)
                .round()
                .clamp(min_val as f32, 100.0) as u8;
            if nv != value {
                changed = Some(nv);
            }
        }
    }
    (changed, resp.drag_stopped() || resp.clicked())
}
