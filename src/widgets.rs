//! Self-drawn dashboard widgets matching the C-console HTML prototype.
//! egui 0.31 has no Shape::arc — arcs are polylines; charts are painted manually.

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, Vec2,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::theme::Palette;

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}

fn arc_points(c: Pos2, r: f32, start: f32, end: f32, segs: usize) -> Vec<Pos2> {
    (0..=segs)
        .map(|i| {
            let a = start + (end - start) * (i as f32 / segs as f32);
            Pos2::new(c.x + r * a.cos(), c.y - r * a.sin())
        })
        .collect()
}

/// Circular fan tachometer (blue or green). Arc sweep = rpm / 5200 (full circle = 5200 RPM).
/// Center shows real hardware RPM; the speed % is drawn separately by the caller.
pub const RPM_SCALE_MAX: f32 = 5200.0;

pub fn fan_gauge(ui: &mut egui::Ui, size: f32, rpm: Option<u32>, color: Color32, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(size, size), Sense::hover());
    let paint = ui.painter();
    let c = rect.center();
    let r = size * 0.40;
    let start = std::f32::consts::PI * 1.25;
    let end = -std::f32::consts::PI * 0.25;
    paint.add(Shape::line(
        arc_points(c, r, start, end, 48),
        Stroke::new(5.0, p.line),
    ));
    // ticks
    for i in 0..=10 {
        let a = start + (end - start) * (i as f32 / 10.0);
        let p1 = Pos2::new(c.x + (r - 9.0) * a.cos(), c.y - (r - 9.0) * a.sin());
        let p2 = Pos2::new(c.x + (r - 4.0) * a.cos(), c.y - (r - 4.0) * a.sin());
        paint.add(Shape::line_segment([p1, p2], Stroke::new(1.0, p.faint)));
    }
    if let Some(rv) = rpm {
        let frac = (rv as f32 / RPM_SCALE_MAX).clamp(0.0, 1.0);
        let ve = start + (end - start) * frac;
        paint.add(Shape::line(
            arc_points(c, r, start, ve, 40),
            Stroke::new(5.0, color),
        ));
        let cap = Pos2::new(c.x + r * ve.cos(), c.y - r * ve.sin());
        paint.add(Shape::circle_filled(cap, 3.0, color));
    }
    let big = rpm.map(|v| v.to_string()).unwrap_or_else(|| "--".into());
    paint.text(
        c + Vec2::new(0.0, -5.0),
        Align2::CENTER_CENTER,
        big,
        FontId::proportional(size * 0.27),
        p.text,
    );
    paint.text(
        c + Vec2::new(0.0, size * 0.14),
        Align2::CENTER_CENTER,
        "RPM",
        FontId::proportional(8.0),
        p.faint,
    );
}

/// Grip-style fan speed slider (like the battery scale). Returns new percent if changed.
pub fn fan_grip_slider(
    ui: &mut egui::Ui,
    width: f32,
    value: u32,
    color: Color32,
    p: Palette,
) -> (Option<u32>, bool) {
    let height = 26.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let paint = ui.painter();
    let track = Rect::from_min_max(
        Pos2::new(rect.min.x + 2.0, rect.center().y - 2.5),
        Pos2::new(rect.max.x - 2.0, rect.center().y + 2.5),
    );
    paint.rect_filled(track, 3.0, p.line);
    let frac = (value as f32 / 100.0).clamp(0.0, 1.0);
    let gx = track.min.x + track.width() * frac;
    let fill = Rect::from_min_max(track.min, Pos2::new(gx, track.max.y));
    paint.rect_filled(fill, 3.0, color);
    // grip bar
    let grip = Rect::from_center_size(Pos2::new(gx, rect.center().y), Vec2::new(5.0, 19.0));
    paint.rect_filled(grip, 2.0, color);
    let mut new_val = None;
    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            new_val = Some(
                ((pos.x - track.min.x) / track.width() * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as u32,
            );
        }
    }
    (new_val, resp.drag_stopped())
}

/// Temperature chart with auto Y-scale (fit history), time axis, hover tooltip.
/// history: (timestamp_ms, temperature). window = 90s.
pub fn temp_chart(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    history: &[(f64, f32)],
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
    let window_ms = 90_000.0;
    let t_max = now_ms();
    let t_min = t_max - window_ms;
    let L = rect.min.x + 4.0;
    let R = rect.max.x - 4.0;
    let T = rect.min.y + 10.0;
    let B = rect.max.y - 10.0;
    let W = R - L;
    let H = B - T;

    // visible points
    let visible: Vec<&(f64, f32)> = history.iter().filter(|(t, _)| *t >= t_min).collect();
    if visible.is_empty() {
        return;
    }
    // auto Y scale with padding
    let vals: Vec<f32> = visible.iter().map(|(_, v)| *v).collect();
    let dmin = vals.iter().cloned().fold(f32::INFINITY, f32::min);
    let dmax = vals.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    let pad = (dmax - dmin).mul_add(0.18, 2.0).max(2.0);
    let ylo = dmin - pad;
    let yhi = dmax + pad;
    let x_of = |t: f64| L + W * ((t - t_min) / window_ms).clamp(0.0, 1.0) as f32;
    let y_of = |v: f32| B - H * ((v - ylo) / (yhi - ylo)).clamp(0.0, 1.0);

    // grid at 3 levels with temp labels
    for f in [0.0f32, 0.5, 1.0] {
        let v = ylo + (yhi - ylo) * f;
        let y = y_of(v);
        paint.add(Shape::line_segment(
            [Pos2::new(L, y), Pos2::new(R, y)],
            Stroke::new(0.7, p.line),
        ));
        paint.text(
            Pos2::new(L + 2.0, y - 6.0),
            Align2::LEFT_TOP,
            format!("{}°", v.round() as i32),
            FontId::proportional(8.0),
            p.faint,
        );
    }
    // time axis labels
    paint.text(
        Pos2::new(L, B + 1.0),
        Align2::LEFT_TOP,
        "-90s",
        FontId::proportional(8.0),
        p.faint,
    );
    paint.text(
        Pos2::new(L + W / 2.0, B + 1.0),
        Align2::CENTER_TOP,
        "-45s",
        FontId::proportional(8.0),
        p.faint,
    );
    paint.text(
        Pos2::new(R, B + 1.0),
        Align2::RIGHT_TOP,
        "now",
        FontId::proportional(8.0),
        p.faint,
    );
    // line
    let pts: Vec<Pos2> = visible
        .iter()
        .map(|(t, v)| Pos2::new(x_of(*t), y_of(*v)))
        .collect();
    if pts.len() >= 2 {
        paint.add(Shape::line(pts.clone(), Stroke::new(1.8, color)));
    }
    if let Some(last) = pts.last() {
        paint.add(Shape::circle_filled(*last, 2.6, color));
    }
    // hover: nearest point by x
    if let Some(hp) = resp.hover_pos() {
        if hp.x >= L && hp.x <= R {
            let target_t = t_min + ((hp.x - L) / W) as f64 * window_ms;
            let best = visible
                .iter()
                .min_by(|a, b| {
                    ((a.0 - target_t as f64).abs()).total_cmp(&(b.0 - target_t as f64).abs())
                })
                .unwrap();
            let bx = x_of(best.0);
            let by = y_of(best.1);
            paint.add(Shape::line_segment(
                [Pos2::new(bx, T), Pos2::new(bx, B)],
                Stroke::new(1.0, color),
            ));
            paint.add(Shape::circle_filled(Pos2::new(bx, by), 3.5, color));
            // tooltip
            let secs = (best.0 / 1000.0) as u64;
            let clock = chrono_time(secs);
            let txt = format!("{} · {:.1}°C", clock, best.1);
            let tip_pos = Pos2::new((bx + rect.min.x).min(R - 40.0).max(L + 40.0), by - 8.0);
            paint.text(
                tip_pos,
                Align2::CENTER_BOTTOM,
                txt,
                FontId::proportional(9.0),
                p.text,
            );
        }
    }
}

/// Simple UTC+8 clock string from unix seconds (no chrono dependency).
fn chrono_time(secs: u64) -> String {
    let s = secs % 86400;
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    format!("{:02}:{:02}:{:02}", (h + 8) % 24, m, sec)
}

/// Battery charge scale: track, highlighted band, two draggable grips + current-level dot.
/// Returns (start, stop, changed) — start/stop in 0..100, diff always >= 5.
pub fn charge_scale(
    ui: &mut egui::Ui,
    width: f32,
    start: i32,
    stop: i32,
    current: Option<u32>,
    p: Palette,
) -> (i32, i32, bool) {
    let height = 54.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let paint = ui.painter();
    let track = Rect::from_min_max(
        Pos2::new(rect.min.x + 4.0, rect.min.y + 18.0),
        Pos2::new(rect.max.x - 4.0, rect.min.y + 26.0),
    );
    let x_at = |v: i32| track.min.x + track.width() * (v.clamp(0, 100) as f32 / 100.0);
    paint.rect_filled(track, 4.0, p.line);
    let band = Rect::from_min_max(
        Pos2::new(x_at(start), track.min.y),
        Pos2::new(x_at(stop), track.max.y),
    );
    paint.rect_filled(band, 4.0, p.accent_soft);
    // current level dot (green)
    if let Some(cur) = current {
        let cx = x_at(cur.clamp(0, 100) as i32);
        paint.add(Shape::circle_filled(
            Pos2::new(cx, track.center().y),
            5.0,
            p.gpu,
        ));
        paint.text(
            Pos2::new(cx, track.max.y + 4.0),
            Align2::CENTER_TOP,
            format!("{}%", cur),
            FontId::proportional(9.0),
            p.gpu,
        );
    }
    // grips
    let sx = x_at(start);
    let ex = x_at(stop);
    paint.rect_filled(
        Rect::from_center_size(Pos2::new(sx, track.center().y), Vec2::new(4.0, 19.0)),
        2.0,
        p.accent,
    );
    paint.rect_filled(
        Rect::from_center_size(Pos2::new(ex, track.center().y), Vec2::new(4.0, 19.0)),
        2.0,
        p.warn,
    );
    // Labels on opposite sides of their grips so they never collide even at diff=5.
    paint.text(
        Pos2::new(sx - 4.0, track.min.y - 3.0),
        Align2::RIGHT_BOTTOM,
        format!("起 {}", start),
        FontId::proportional(9.0),
        p.accent,
    );
    paint.text(
        Pos2::new(ex + 4.0, track.min.y - 3.0),
        Align2::LEFT_BOTTOM,
        format!("停 {}", stop),
        FontId::proportional(9.0),
        p.warn,
    );
    // Drag: lock the grip on press, keep the grab offset so it feels 1:1 with
    // the pointer, update locally every frame, and report `commit` only on
    // release (WMI writes happen off the UI thread and are not per-frame).
    let drag_id = ui.make_persistent_id("charge_scale_drag");
    let mut ns = start;
    let mut ne = stop;
    let mut commit = false;
    if resp.drag_started() {
        if let Some(pos) = resp.interact_pointer_pos() {
            // drag_started fires only after the pointer has moved a little, so
            // pick the grip from the press origin, not the current position.
            let origin = ui
                .input(|i| i.pointer.press_origin())
                .unwrap_or(pos);
            let v = (origin.x - track.min.x) / track.width() * 100.0;
            let which: u8 = if (v - start as f32).abs() <= (v - stop as f32).abs() {
                0
            } else {
                1
            };
            let cur_x = if which == 0 { x_at(start) } else { x_at(stop) };
            let delta = origin.x - cur_x;
            // Grabbing the grip keeps the offset; clicking the track jumps it there.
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

/// Segmented mode buttons; returns picked index.
/// All buttons get the same width and span the full card content width,
/// so 5 modes are distributed evenly instead of clustering on the left.
pub fn mode_buttons(
    ui: &mut egui::Ui,
    labels: &[&str],
    current: usize,
    p: Palette,
) -> Option<usize> {
    let mut picked = None;
    // Keep text compact enough to fit the equal-width cells.
    ui.spacing_mut().button_padding = Vec2::new(3.0, 2.0);
    let gap = ui.spacing().item_spacing.x;
    let n = labels.len() as f32;
    let total = ui.available_width();
    let btn_w = ((total - gap * (n - 1.0)) / n).max(36.0);
    ui.horizontal(|ui| {
        for (i, label) in labels.iter().enumerate() {
            let active = i == current;
            let mut txt = egui::RichText::new(*label)
                .font(FontId::proportional(12.0))
                .color(if active { p.bg } else { p.text });
            if active {
                txt = txt.strong();
            }
            let active_fill = if *label == "G 模式" {
                p.g_mode // match the app icon's purple for G mode
            } else {
                p.accent
            };
            let btn = egui::Button::new(txt)
                .fill(if active { active_fill } else { p.panel })
                .corner_radius(8.0);
            if ui.add_sized(Vec2::new(btn_w, 28.0), btn).clicked() {
                picked = Some(i);
            }
        }
    });
    picked
}

/// Custom fan curve editor: draggable nodes on a temperature->speed chart.
/// points: (temperature, speed 0..100), sorted by temperature.
pub fn curve_editor(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    points: &mut [(f32, f32)],
    p: Palette,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let paint = ui.painter();
    let L = rect.min.x + 24.0;
    let R = rect.max.x - 6.0;
    let T = rect.min.y + 6.0;
    let B = rect.max.y - 16.0;
    let W = R - L;
    let H = B - T;
    let x_of = |t: f32| L + W * ((t - 20.0) / 80.0).clamp(0.0, 1.0);
    let y_of = |v: f32| B - H * (v / 100.0).clamp(0.0, 1.0);
    // grid + labels
    for v in [0.0f32, 25.0, 50.0, 75.0, 100.0] {
        let y = y_of(v);
        paint.add(Shape::line_segment(
            [Pos2::new(L, y), Pos2::new(R, y)],
            Stroke::new(0.7, p.line),
        ));
        paint.text(
            Pos2::new(L - 3.0, y),
            Align2::RIGHT_CENTER,
            format!("{}%", v as i32),
            FontId::proportional(8.0),
            p.faint,
        );
    }
    for t in [30.0f32, 50.0, 70.0, 90.0] {
        paint.text(
            Pos2::new(x_of(t), B + 2.0),
            Align2::CENTER_TOP,
            format!("{}°", t as i32),
            FontId::proportional(8.0),
            p.faint,
        );
    }
    // fill + line
    let mut poly: Vec<Pos2> = points
        .iter()
        .map(|(t, v)| Pos2::new(x_of(*t), y_of(*v)))
        .collect();
    if poly.len() >= 2 {
        let mut fill = poly.clone();
        fill.push(Pos2::new(poly.last().unwrap().x, B));
        fill.push(Pos2::new(poly[0].x, B));
        paint.add(Shape::convex_polygon(fill, p.accent_soft, Stroke::NONE));
        paint.add(Shape::line(poly.clone(), Stroke::new(2.0, p.accent)));
    }
    // nodes
    for (t, v) in points.iter() {
        let q = Pos2::new(x_of(*t), y_of(*v));
        paint.add(Shape::circle_filled(q, 4.5, p.text));
        paint.add(Shape::circle_stroke(q, 4.5, Stroke::new(2.0, p.accent)));
    }
    // drag nearest node's speed
    let mut changed = false;
    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if let Some(node) = points.iter_mut().min_by(|a, b| {
                (x_of(a.0) - pos.x)
                    .abs()
                    .total_cmp(&(x_of(b.0) - pos.x).abs())
            }) {
                let nv = ((B - pos.y) / H * 100.0).round().clamp(0.0, 100.0);
                if (node.1 - nv).abs() > 0.5 {
                    node.1 = nv;
                    changed = true;
                }
            }
        }
    }
    let _ = poly;
    changed
}
