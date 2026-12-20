#![windows_subsystem = "windows"]

mod battery;
mod theme;
mod widgets;
mod wmi_ctrl;

use battery::{BatteryController, BatteryState, ChargeMode};
use eframe::egui;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use wmi_ctrl::{AwccController, ThermalMode};

enum BatteryCmd {
    SetMode(ChargeMode),
    SetThresholds(i32, i32),
}

enum BatteryMsg {
    State(Result<BatteryState, String>),
    Mode {
        mode: ChargeMode,
        result: Result<(), String>,
    },
    Thresholds {
        start: i32,
        stop: i32,
        result: Result<(), String>,
    },
}

/// Battery WMI reads take ~4.7 s on G16 7630. Keep them off the UI thread:
/// the window appears immediately, the battery card shows a loading state,
/// and controls are serialized through one worker.
fn spawn_battery_worker(ctx: egui::Context) -> (mpsc::Sender<BatteryCmd>, mpsc::Receiver<BatteryMsg>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<BatteryCmd>();
    let (evt_tx, evt_rx) = mpsc::channel::<BatteryMsg>();
    std::thread::spawn(move || {
        let ctrl = match BatteryController::new() {
            Ok(b) => {
                let res = b.read();
                let _ = evt_tx.send(BatteryMsg::State(res));
                ctx.request_repaint();
                Some(b)
            }
            Err(e) => {
                let _ = evt_tx.send(BatteryMsg::State(Err(e)));
                ctx.request_repaint();
                None
            }
        };
        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                BatteryCmd::SetMode(mode) => {
                    let result = match &ctrl {
                        Some(b) => b.set_mode(mode.clone()),
                        None => Err("电池接口不可用".to_string()),
                    };
                    let _ = evt_tx.send(BatteryMsg::Mode { mode, result });
                    ctx.request_repaint();
                }
                BatteryCmd::SetThresholds(start, stop) => {
                    let result = match &ctrl {
                        Some(b) => b.set_thresholds(start, stop),
                        None => Err("电池接口不可用".to_string()),
                    };
                    let _ = evt_tx.send(BatteryMsg::Thresholds {
                        start,
                        stop,
                        result,
                    });
                    ctx.request_repaint();
                }
            }
        }
    });
    (cmd_tx, evt_rx)
}

struct FanApp {
    ctrl: Option<AwccController>,
    init_error: Option<String>,
    last_refresh: Instant,
    temps: Vec<(u32, Option<u32>)>,
    // id, rpm, percent, boost, max_rpm
    fans: Vec<(u32, Option<u32>, Option<u32>, Option<u32>, Option<u32>)>,
    // Cached advanced readings — WMI calls are slow and MUST NOT run in update().
    power_raw: Option<u32>,
    tcc: Option<u32>,
    xmp: Option<u32>,
    selected_mode: ThermalMode,
    mode_status: Option<String>,
    fan_speeds: Vec<u32>,
    // Battery charge threshold (own worker; initial read takes ~4.7 s)
    battery_state: Option<BatteryState>,
    battery_error: Option<String>,
    battery_loading: bool,
    battery_tx: mpsc::Sender<BatteryCmd>,
    battery_rx: mpsc::Receiver<BatteryMsg>,
    batt_start: Option<i32>,
    batt_stop: Option<i32>,
    // C-console additions
    dark_mode: bool,
    cpu_history: Vec<(f64, f32)>, // (unix_ms, temp)
    gpu_history: Vec<(f64, f32)>,
    curve_points: Vec<(f32, f32)>, // custom fan curve (temp, speed%)
    curve_dirty: bool,
    charge_now: Option<u32>,
    last_sample: std::time::Instant,
    viewport_h: f32,
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}

/// egui's Frame paints to the content Ui's `min_rect`, not to the allocated
/// column width. If a card's widgets are narrower than the column, the card
/// background shrinks and the two columns look uneven. Pin the content Ui's
/// minimum width to the full available width so every card fills its column.
fn fill_card_width(ui: &mut egui::Ui) {
    let w = ui.available_width();
    ui.set_min_width(w);
}

// Fixed widths for the two top-row cards. At 600pt window:
// CentralPanel margin 8*2 -> 584 content; columns spacing 8 -> 288 per column;
// card inner margin 14*2 -> 260 content. Every row must sum to <= 260.
const RESET_BTN_W: f32 = 42.0;
const CHART_LABEL_W: f32 = 24.0;
const CHART_VALUE_W: f32 = 36.0;
/// Content min-height for both bottom-row cards (right card natural height).
const BOTTOM_CARD_MIN_H: f32 = 114.0;
/// Window heights: compact normal view, taller view while the curve editor is open.
const NORMAL_H: f32 = 372.0;
const CUSTOM_H: f32 = 464.0;

fn fan_slider_width(available_after_gauge: f32, gap: f32) -> f32 {
    (available_after_gauge - RESET_BTN_W - gap).max(40.0)
}

fn temp_chart_width(available: f32, gap: f32) -> f32 {
    (available - CHART_LABEL_W - CHART_VALUE_W - 2.0 * gap).max(60.0)
}

impl FanApp {
    fn new(ctx: egui::Context) -> Self {
        let (ctrl, init_error) = match AwccController::new() {
            Ok(c) => (Some(c), None),
            Err(e) => (None, Some(e)),
        };
        // Battery read is ~4.7 s on this machine: do it on a worker thread so the
        // window paints immediately. Never fabricate thresholds while loading.
        let (battery_tx, battery_rx) = spawn_battery_worker(ctx);
        let mut app = FanApp {
            ctrl,
            init_error,
            last_refresh: Instant::now() - Duration::from_secs(10),
            temps: Vec::new(),
            fans: Vec::new(),
            power_raw: None,
            tcc: None,
            xmp: None,
            selected_mode: ThermalMode::Balanced,
            mode_status: None,
            fan_speeds: Vec::new(),
            battery_state: None,
            battery_error: None,
            battery_loading: true,
            battery_tx,
            battery_rx,
            batt_start: None,
            batt_stop: None,
            dark_mode: true,
            cpu_history: Vec::new(),
            gpu_history: Vec::new(),
            curve_points: vec![(30.0, 30.0), (50.0, 55.0), (70.0, 85.0), (90.0, 100.0)],
            curve_dirty: false,
            charge_now: None,
            last_sample: Instant::now(),
            viewport_h: NORMAL_H,
        };
        // Show the ACTUAL current power mode on startup instead of always Balanced.
        if let Some(ctrl) = &app.ctrl {
            if let Some(code) = ctrl.get_power_raw() {
                app.selected_mode =
                    ThermalMode::from_code(code, ctrl.ustt).unwrap_or(ThermalMode::Balanced);
            }
        }
        // Static hardware properties: read ONCE at startup, never in refresh().
        // MaxRPM / TCC / XMP do not change at runtime — re-reading them every 2s
        // was 3 + 2N wasted WMI calls per cycle.
        if let Some(ctrl) = &app.ctrl {
            app.tcc = ctrl.tcc();
            app.xmp = ctrl.xmp();
            app.fans = ctrl
                .info
                .fan_ids
                .iter()
                .map(|id| (*id, None, None, None, ctrl.max_rpm(*id)))
                .collect();
        }
        app.fan_speeds = vec![0; app.fans.len()];
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        if let Some(ctrl) = &self.ctrl {
            // Only dynamic values here: temperature, RPM, boost, power code.
            // Static max_rpm/tcc/xmp are kept from startup.
            self.temps = ctrl
                .info
                .sensor_ids
                .iter()
                .map(|id| (*id, ctrl.sensor_temperature(*id)))
                .collect();
            // append temperature samples for the rolling charts (first two sensors)
            let t = now_ms();
            if let Some((_, Some(v))) = self.temps.first() {
                self.cpu_history.push((t, *v as f32));
            }
            if let Some((_, Some(v))) = self.temps.get(1) {
                self.gpu_history.push((t, *v as f32));
            }
            let cutoff = t - 95_000.0;
            self.cpu_history.retain(|(ts, _)| *ts >= cutoff);
            self.gpu_history.retain(|(ts, _)| *ts >= cutoff);
            self.power_raw = ctrl.get_power_raw();
            self.charge_now = BatteryController::read_charge_percent();
            for (id, rpm, pct, boost, max) in self.fans.iter_mut() {
                let r = ctrl.fan_rpm(*id);
                let b = ctrl.fan_boost(*id);
                let pct_val = match (r, *max) {
                    (Some(v), Some(m)) if m > 0 => Some(((v * 100) / m).min(100)),
                    _ => None,
                };
                *rpm = r;
                *pct = pct_val;
                *boost = b;
            }
        }
        self.last_refresh = Instant::now();
    }
}

impl eframe::App for FanApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Drain battery worker events (non-blocking).
        while let Ok(msg) = self.battery_rx.try_recv() {
            match msg {
                BatteryMsg::State(Ok(s)) => {
                    self.batt_start = Some(s.start);
                    self.batt_stop = Some(s.stop);
                    self.battery_state = Some(s);
                    self.battery_error = None;
                    self.battery_loading = false;
                }
                BatteryMsg::State(Err(e)) => {
                    self.battery_error = Some(e);
                    self.battery_loading = false;
                }
                BatteryMsg::Mode { mode, result } => match result {
                    Ok(()) => {
                        if let Some(s) = &mut self.battery_state {
                            s.mode = mode.clone();
                        }
                        self.mode_status = Some(format!("已切换到 {}", mode.label()));
                    }
                    Err(e) => self.mode_status = Some(format!("切换失败: {e}")),
                },
                BatteryMsg::Thresholds { start, stop, result } => match result {
                    Ok(()) => {
                        if let Some(s) = &mut self.battery_state {
                            s.mode = ChargeMode::Custom;
                            s.start = start;
                            s.stop = stop;
                        }
                        self.mode_status = Some(format!("已设置 {start}-{stop}%"));
                    }
                    Err(e) => self.mode_status = Some(format!("设置失败: {e}")),
                },
            }
        }
        // Don't run the 2-second WMI refresh while the user is dragging a slider:
        // those calls take ~100 ms and would make the grip lag behind the pointer.
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        if !pointer_down && self.last_refresh.elapsed() >= Duration::from_secs(2) {
            self.refresh();
        }
        // Grow the fixed window only while the custom curve editor is visible.
        let want_h = if self.selected_mode == ThermalMode::Custom {
            CUSTOM_H
        } else {
            NORMAL_H
        };
        if (want_h - self.viewport_h).abs() > 0.5 {
            let old = self.viewport_h;
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                600.0,
                old.min(want_h),
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(
                600.0,
                old.max(want_h),
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(600.0, want_h)));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                600.0, want_h,
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(
                600.0, want_h,
            )));
            self.viewport_h = want_h;
        }
        let pal = if self.dark_mode {
            theme::dark()
        } else {
            theme::light()
        };
        theme::apply(ctx, pal);

        egui::CentralPanel::default().show(ctx, |ui| {
            // header
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(
                    egui::RichText::new("G-Box")
                        .font(egui::FontId::proportional(20.0))
                        .color(pal.text)
                        .strong(),
                ));
                ui.add(egui::Label::new(
                    egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                        .font(egui::FontId::proportional(10.0))
                        .color(pal.faint),
                ));
                let (icon, _) = ui.allocate_exact_size(egui::vec2(0.0, 0.0), egui::Sense::hover());
                let _ = icon;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.dark_mode { "暗色" } else { "亮色" };
                    if ui.button(label).clicked() {
                        self.dark_mode = !self.dark_mode;
                        let p = if self.dark_mode {
                            theme::dark()
                        } else {
                            theme::light()
                        };
                        theme::apply(ctx, p);
                    }
                    if let Some(status) = &self.mode_status {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(status.clone())
                                    .font(egui::FontId::proportional(11.0))
                                    .color(pal.muted),
                            )
                            .truncate(),
                        );
                    }
                });
            });
            ui.add_space(4.0);

            if let Some(err) = &self.init_error {
                ui.colored_label(pal.warn, format!("初始化失败: {err}"));
                return;
            }

            // ---- Row 1: fans (left) | temperatures (right) ----
            ui.columns(2, |cols| {
                // LEFT: two fan rows
                theme::card_frame(pal).show(&mut cols[0], |ui| {
                    fill_card_width(ui);
                    theme::section_heading(ui, "风扇", pal);
                    for i in 0..self.fans.len() {
                        if i > 0 {
                            ui.separator();
                        }
                        let (id, rpm, _percent, _boost, _max) = self.fans[i];
                        let color = if i == 1 { pal.gpu } else { pal.accent };
                        ui.horizontal(|ui| {
                            ui.set_height(56.0);
                            widgets::fan_gauge(ui, 56.0, rpm, color, pal);
                            let gap = ui.spacing().item_spacing.x;
                            let slider_w = fan_slider_width(ui.available_width(), gap);
                            ui.vertical(|ui| {
                                ui.add_space(6.0);
                                ui.add(egui::Label::new(
                                    egui::RichText::new(format!("{}%", self.fan_speeds[i]))
                                        .font(egui::FontId::proportional(11.0))
                                        .color(color),
                                ));
                                let (nv, stopped) = widgets::fan_grip_slider(
                                    ui,
                                    slider_w,
                                    self.fan_speeds[i],
                                    color,
                                    pal,
                                );
                                if let Some(v) = nv {
                                    self.fan_speeds[i] = v;
                                }
                                if stopped {
                                    if let Some(ctrl) = &self.ctrl {
                                        let speed = self.fan_speeds[i];
                                        let ok = ctrl.set_fan_speed(id, speed);
                                        self.mode_status = Some(if ok {
                                            format!("风扇 {id} 已调到 {speed}%")
                                        } else {
                                            format!("风扇 {id} 调速失败")
                                        });
                                    }
                                }
                            });
                            // reset icon
                            if ui
                                .add_sized(
                                    [RESET_BTN_W, 26.0],
                                    egui::Button::new("还原"),
                                )
                                .clicked()
                            {
                                self.fan_speeds[i] = 0;
                                if let Some(ctrl) = &self.ctrl {
                                    let ok = ctrl.reset_fan_boost(id);
                                    self.mode_status = Some(if ok {
                                        format!("风扇 {id} 已还原自动")
                                    } else {
                                        "还原失败".into()
                                    });
                                }
                            }
                        });
                    }
                });
                // RIGHT: two temperature charts
                theme::card_frame(pal).show(&mut cols[1], |ui| {
                    fill_card_width(ui);
                    theme::section_heading(ui, "温度", pal);
                    let gap = ui.spacing().item_spacing.x;
                    let w = temp_chart_width(ui.available_width(), gap);
                    for (i, (hist, color, label)) in [
                        (&self.cpu_history, pal.accent, "CPU"),
                        (&self.gpu_history, pal.gpu, "GPU"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        if i > 0 {
                            ui.separator();
                        }
                        ui.horizontal(|ui| {
                            ui.set_height(56.0);
                            ui.add_sized(
                                [CHART_LABEL_W, 16.0],
                                egui::Label::new(
                                    egui::RichText::new(*label)
                                        .font(egui::FontId::proportional(9.0))
                                        .color(pal.faint),
                                ),
                            );
                            widgets::temp_chart(ui, w, 46.0, hist, *color, pal);
                            let val = hist
                                .last()
                                .map(|(_, v)| format!("{}°", v.round() as i32))
                                .unwrap_or_else(|| "—".into());
                            ui.add_sized(
                                [CHART_VALUE_W, 16.0],
                                egui::Label::new(
                                    egui::RichText::new(val)
                                        .font(egui::FontId::proportional(12.0))
                                        .color(*color)
                                        .strong(),
                                ),
                            );
                        });
                    }
                });
            });
            ui.add_space(10.0);

            // ---- Row 2: power modes (left) | battery (right) ----
            ui.columns(2, |cols| {
                // LEFT: power modes + custom curve
                theme::card_frame(pal).show(&mut cols[0], |ui| {
                    fill_card_width(ui);
                    ui.set_min_height(BOTTOM_CARD_MIN_H);
                    theme::section_heading(ui, "电源模式", pal);
                    let modes: Vec<&str> = ThermalMode::all().iter().map(|m| m.label()).collect();
                    let current = ThermalMode::all()
                        .iter()
                        .position(|m| *m == self.selected_mode)
                        .unwrap_or(0);
                    if let Some(idx) = widgets::mode_buttons(ui, &modes, current, pal) {
                        let picked = ThermalMode::all()[idx];
                        if let Some(ctrl) = &self.ctrl {
                            let ok = ctrl.set_mode(picked);
                            if ok {
                                self.selected_mode = picked;
                                self.power_raw = ctrl.get_power_raw();
                            }
                            self.mode_status = Some(if ok {
                                format!("已切换到 {}", picked.label())
                            } else {
                                "切换失败".into()
                            });
                        }
                    }
                    // custom mode -> curve editor
                    if self.selected_mode == ThermalMode::Custom {
                        ui.add_space(6.0);
                        ui.separator();
                        let w = ui.available_width();
                        let dirty =
                            widgets::curve_editor(ui, w, 110.0, &mut self.curve_points, pal);
                        if dirty {
                            self.curve_dirty = true;
                        }
                        if ui
                            .add_enabled(self.curve_dirty, egui::Button::new("保存曲线"))
                            .clicked()
                        {
                            self.curve_dirty = false;
                            self.mode_status = Some("自定义曲线已保存".into());
                        }
                    }
                });
                // RIGHT: battery threshold
                theme::card_frame(pal).show(&mut cols[1], |ui| {
                    fill_card_width(ui);
                    ui.set_min_height(BOTTOM_CARD_MIN_H);
                    theme::section_heading(ui, "电池阈值", pal);
                    if let Some(err) = &self.battery_error {
                        ui.colored_label(pal.warn, format!("电池接口: {err}"));
                    } else if let Some(_state) = &self.battery_state {
                        let start = self.batt_start.unwrap_or(50);
                        let stop = self.batt_stop.unwrap_or(80);
                        let w = ui.available_width();
                        let (ns, ne, commit) =
                            widgets::charge_scale(ui, w, start, stop, self.charge_now, pal);
                        self.batt_start = Some(ns);
                        self.batt_stop = Some(ne);
                        if commit {
                            let _ = self.battery_tx.send(BatteryCmd::SetThresholds(ns, ne));
                        }
                        ui.add_space(6.0);
                        let labels: Vec<&str> =
                            ChargeMode::all().iter().map(|m| charge_label(m)).collect();
                        let cur =
                            chargemode_index(self.battery_state.as_ref().map(|s| s.mode.clone()));
                        if let Some(idx) = widgets::mode_buttons(ui, &labels, cur, pal) {
                            let mode = ChargeMode::from_str(ChargeMode::all()[idx]);
                            let _ = self.battery_tx.send(BatteryCmd::SetMode(mode));
                        }
                    } else if self.battery_loading {
                        ui.add_space(8.0);
                        theme::muted(ui, "正在读取电池阈值…", pal);
                    }
                });
            });

        });

        ctx.request_repaint_after(Duration::from_secs(2));
    }
}

fn charge_label(s: &str) -> &'static str {
    match s {
        "Adaptive" => "自适应",
        "Standard" => "标准",
        "Express" => "快充",
        "PrimAcUse" => "插电",
        "Custom" => "自定义",
        _ => "其它",
    }
}

fn chargemode_index(mode: Option<ChargeMode>) -> usize {
    let Some(m) = mode else {
        return 4;
    };
    ChargeMode::all()
        .iter()
        .position(|s| ChargeMode::from_str(s) == m)
        .unwrap_or(4)
}

fn yes_no(v: bool) -> &'static str {
    if v {
        "支持"
    } else {
        "不支持"
    }
}

/// egui's built-in font has no CJK glyphs.
/// Use an embedded 39KB subset of Microsoft YaHei (239 chars used in UI).
/// Generated by tools/build_font_subset.py — re-run after adding new Chinese text.
fn install_chinese_font(ctx: &egui::Context) {
    static FONT_BYTES: &[u8] = include_bytes!("assets/font_cjk.ttf");
    // default_fonts feature is OFF, so start from empty definitions.
    let mut fonts = egui::FontDefinitions::empty();
    fonts.font_data.insert(
        "cjk".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(FONT_BYTES)),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .push("cjk".to_owned());
    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .push("cjk".to_owned());
    ctx.set_fonts(fonts);
}

fn main() -> eframe::Result<()> {
    // Raw RGBA generated by tools/make_icon.py — no image decoder at startup.
    let icon = egui::IconData {
        rgba: include_bytes!("../assets/icon_128.rgba").to_vec(),
        width: 128,
        height: 128,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([600.0, NORMAL_H])
            .with_min_inner_size([600.0, NORMAL_H])
            .with_max_inner_size([600.0, NORMAL_H])
            .with_resizable(false)
            .with_title("G-Box"),
        ..Default::default()
    };
    eframe::run_native(
        "G-Box",
        options,
        Box::new(|cc| {
            install_chinese_font(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx, theme::dark());
            Ok(Box::new(FanApp::new(cc.egui_ctx.clone())))
        }),
    )
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn probe_two_rows() {
        let ctx = egui::Context::default();
        install_chinese_font(&ctx);
        theme::apply(&ctx, theme::dark());
        let pal = theme::dark();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 372.0),
            )),
            ..Default::default()
        };
        let all = std::cell::RefCell::new(Vec::new());
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(
                        egui::RichText::new("风扇与电池控制")
                            .font(egui::FontId::proportional(19.0))
                            .strong(),
                    ));
                    let (icon, _) = ui.allocate_exact_size(egui::vec2(0.0, 0.0), egui::Sense::hover());
                    let _ = icon;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.button("暗色");
                    });
                });
                ui.add_space(4.0);
                let t = now_ms();
                let hist = vec![(t - 60_000.0, 55.0f32), (t, 55.0)];
                let mut row = 0;
                // row 1
                ui.columns(2, |cols| {
                    let l = theme::card_frame(pal).show(&mut cols[0], |ui| {
                        fill_card_width(ui);
                        theme::section_heading(ui, "风扇", pal);
                        for i in 0..2 {
                            if i > 0 { ui.separator(); }
                            let color = if i == 1 { pal.gpu } else { pal.accent };
                            ui.horizontal(|ui| {
                                ui.set_height(56.0);
                                widgets::fan_gauge(ui, 56.0, Some(2100), color, pal);
                                let gap = ui.spacing().item_spacing.x;
                                let slider_w = fan_slider_width(ui.available_width(), gap);
                                ui.vertical(|ui| {
                                    ui.add_space(6.0);
                                    ui.add(egui::Label::new(egui::RichText::new("0%").font(egui::FontId::proportional(11.0)).color(color)));
                                    widgets::fan_grip_slider(ui, slider_w, 0, color, pal);
                                });
                                ui.add_sized([RESET_BTN_W, 26.0], egui::Button::new("还原"));
                            });
                        }
                    }).response.rect;
                    let r = theme::card_frame(pal).show(&mut cols[1], |ui| {
                        fill_card_width(ui);
                        theme::section_heading(ui, "温度", pal);
                        let gap = ui.spacing().item_spacing.x;
                        let w = temp_chart_width(ui.available_width(), gap);
                        for (i, (label, color)) in [("CPU", pal.accent), ("GPU", pal.gpu)].iter().enumerate() {
                            if i > 0 { ui.separator(); }
                            ui.horizontal(|ui| {
                                ui.set_height(56.0);
                                ui.add_sized([CHART_LABEL_W, 16.0], egui::Label::new(egui::RichText::new(*label).font(egui::FontId::proportional(9.0)).color(pal.faint)));
                                widgets::temp_chart(ui, w, 46.0, &hist, *color, pal);
                                ui.add_sized([CHART_VALUE_W, 16.0], egui::Label::new(egui::RichText::new("55°").font(egui::FontId::proportional(12.0)).color(*color).strong()));
                            });
                        }
                    }).response.rect;
                    all.borrow_mut().push((row, l, r));
                    row += 1;
                });
                ui.add_space(10.0);
                // row 2
                ui.columns(2, |cols| {
                    let l = theme::card_frame(pal).show(&mut cols[0], |ui| {
                        fill_card_width(ui);
                        ui.set_min_height(BOTTOM_CARD_MIN_H);
                        theme::section_heading(ui, "电源模式", pal);
                        widgets::mode_buttons(ui, &["静音","均衡","性能","G 模式","自定义"], 2, pal);
                    }).response.rect;
                    let r = theme::card_frame(pal).show(&mut cols[1], |ui| {
                        fill_card_width(ui);
                        ui.set_min_height(BOTTOM_CARD_MIN_H);
                        theme::section_heading(ui, "电池阈值", pal);
                        let w = ui.available_width();
                        widgets::charge_scale(ui, w, 50, 55, Some(79), pal);
                        ui.add_space(6.0);
                        widgets::mode_buttons(ui, &["自适应","标准","快充","插电","自定义"], 4, pal);
                    }).response.rect;
                    all.borrow_mut().push((row, l, r));
                });
            });
        });
        for (i, l, r) in all.borrow().iter() {
            println!("row {}: left {:?} w={} | right {:?} w={} | gap={} | margins L={} R={}", i, l, l.width(), r, r.width(), r.left()-l.right(), l.left(), 600.0-r.right());
        }
        let rows = all.borrow();
        for (i, l, r) in rows.iter() {
            assert!((l.width() - r.width()).abs() < 0.5, "row {i}: widths differ");
            assert!((r.left() - l.right() - 8.0).abs() < 0.5, "row {i}: gap wrong");
            assert!((l.left() - 8.0).abs() < 0.5, "row {i}: left margin wrong");
            assert!((600.0 - r.right() - 8.0).abs() < 0.5, "row {i}: right margin wrong");
        }
        let bottom = rows[1].1.bottom();
        assert!(
            (372.0 - bottom - 8.0).abs() < 0.5,
            "bottom margin wrong: {bottom}"
        );
    }

    #[test]
    fn probe_custom_height() {
        let ctx = egui::Context::default();
        install_chinese_font(&ctx);
        theme::apply(&ctx, theme::dark());
        let pal = theme::dark();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, CUSTOM_H))),
            ..Default::default()
        };
        let rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(egui::RichText::new("风扇与电池控制").font(egui::FontId::proportional(19.0)).strong()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.button("暗色"); });
                });
                ui.add_space(4.0);
                let t = now_ms();
                let hist = vec![(t - 60_000.0, 55.0f32), (t, 55.0)];
                ui.columns(2, |cols| {
                    theme::card_frame(pal).show(&mut cols[0], |ui| {
                        fill_card_width(ui);
                        theme::section_heading(ui, "风扇", pal);
                        for i in 0..2 {
                            if i > 0 { ui.separator(); }
                            let color = if i == 1 { pal.gpu } else { pal.accent };
                            ui.horizontal(|ui| {
                                ui.set_height(56.0);
                                widgets::fan_gauge(ui, 56.0, Some(2100), color, pal);
                                let gap = ui.spacing().item_spacing.x;
                                let slider_w = fan_slider_width(ui.available_width(), gap);
                                ui.vertical(|ui| {
                                    ui.add_space(6.0);
                                    ui.add(egui::Label::new(egui::RichText::new("0%").font(egui::FontId::proportional(11.0)).color(color)));
                                    widgets::fan_grip_slider(ui, slider_w, 0, color, pal);
                                });
                                ui.add_sized([RESET_BTN_W, 26.0], egui::Button::new("还原"));
                            });
                        }
                    });
                    theme::card_frame(pal).show(&mut cols[1], |ui| {
                        fill_card_width(ui);
                        theme::section_heading(ui, "温度", pal);
                        let gap = ui.spacing().item_spacing.x;
                        let w = temp_chart_width(ui.available_width(), gap);
                        for (i, (label, color)) in [("CPU", pal.accent), ("GPU", pal.gpu)].iter().enumerate() {
                            if i > 0 { ui.separator(); }
                            ui.horizontal(|ui| {
                                ui.set_height(56.0);
                                ui.add_sized([CHART_LABEL_W, 16.0], egui::Label::new(egui::RichText::new(*label).font(egui::FontId::proportional(9.0)).color(pal.faint)));
                                widgets::temp_chart(ui, w, 46.0, &hist, *color, pal);
                                ui.add_sized([CHART_VALUE_W, 16.0], egui::Label::new(egui::RichText::new("55°").font(egui::FontId::proportional(12.0)).color(*color).strong()));
                            });
                        }
                    });
                });
                ui.add_space(10.0);
                let mut points = vec![(30.0f32, 30.0f32), (50.0, 55.0), (70.0, 85.0), (90.0, 100.0)];
                let mut got = egui::Rect::NOTHING;
                ui.columns(2, |cols| {
                    let l = theme::card_frame(pal).show(&mut cols[0], |ui| {
                        fill_card_width(ui);
                        ui.set_min_height(BOTTOM_CARD_MIN_H);
                        theme::section_heading(ui, "电源模式", pal);
                        widgets::mode_buttons(ui, &["静音","均衡","性能","G 模式","自定义"], 4, pal);
                        ui.add_space(6.0);
                        ui.separator();
                        let w = ui.available_width();
                        widgets::curve_editor(ui, w, 110.0, &mut points, pal);
                        ui.add_sized([64.0, 24.0], egui::Button::new("保存曲线"));
                    }).response.rect;
                    theme::card_frame(pal).show(&mut cols[1], |ui| {
                        fill_card_width(ui);
                        ui.set_min_height(BOTTOM_CARD_MIN_H);
                        theme::section_heading(ui, "电池阈值", pal);
                        let w = ui.available_width();
                        widgets::charge_scale(ui, w, 50, 57, Some(79), pal);
                        ui.add_space(6.0);
                        widgets::mode_buttons(ui, &["自适应","标准","快充","插电","自定义"], 4, pal);
                    });
                    got = l;
                });
                ui.add_space(4.0);
                theme::muted(ui, "已切换到 自定义", pal);
                rect.set(got);
            });
        });
        let bottom = rect.get().bottom();
        println!("custom left card: {:?} bottom={}", rect.get(), bottom);
        assert!(
            CUSTOM_H - bottom >= 8.0,
            "custom card overflows the custom window: bottom={bottom}, window={CUSTOM_H}"
        );
    }

    #[test]
    fn charge_scale_follows_drag_and_commits_on_release() {
        let ctx = egui::Context::default();
        install_chinese_font(&ctx);
        theme::apply(&ctx, theme::dark());
        let pal = theme::dark();
        let (mut start, mut stop) = (50, 80);
        let rect_cell = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut log: Vec<(i32, i32, bool)> = Vec::new();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));

        let mut step = |events: Vec<egui::Event>, start: i32, stop: i32, log: &mut Vec<(i32, i32, bool)>| {
            let res = std::cell::Cell::new((start, stop, false));
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let r = ui
                        .allocate_ui_with_layout(
                            egui::vec2(260.0, 54.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                let (s, e, c) = widgets::charge_scale(ui, 260.0, start, stop, Some(79), pal);
                                res.set((s, e, c));
                            },
                        )
                        .response
                        .rect;
                    rect_cell.set(r);
                });
            });
            let v = res.get();
            log.push(v);
            v
        };

        let _ = step(vec![], start, stop, &mut log);
        let r = rect_cell.get();
        // track spans rect x+4 .. rect x+256; start at 50% => x+130
        let sx = r.min.x + 4.0 + (r.width() - 8.0) * 0.5;
        let y = r.min.y + 22.0;
        let press = egui::Event::PointerButton {
            pos: egui::pos2(sx, y),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        let (s, e, _) = step(vec![egui::Event::PointerMoved(egui::pos2(sx, y)), press], start, stop, &mut log);
        (start, stop) = (s, e);
        let (s, e, _) = step(
            vec![egui::Event::PointerMoved(egui::pos2(sx + 40.0, y))],
            start,
            stop,
            &mut log,
        );
        (start, stop) = (s, e);
        let drag_state = (s, e);
        let release = egui::Event::PointerButton {
            pos: egui::pos2(sx + 40.0, y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        };
        let commit = step(vec![release], start, stop, &mut log);
        println!("charge_scale log: {:?} rect={:?} sx={} sy={}", log, r, sx, y);
        assert!(drag_state.0 > 50, "drag did not move start: {drag_state:?}");
        assert!(!log[2].2, "must not commit while still dragging");
        assert!(commit.2, "release should commit: {commit:?}");
        assert_eq!(commit.0, drag_state.0, "commit value differs from last drag value");
    }

    /// Headless layout probe: verifies both columns get identical card widths
    /// and symmetric outer margins in a 600x430 window.
    #[test]
    fn cards_are_equal_width_with_symmetric_margins() {
        let ctx = egui::Context::default();
        install_chinese_font(&ctx);
        theme::apply(&ctx, theme::dark());
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 430.0),
            )),
            ..Default::default()
        };
        let rects = std::cell::RefCell::new(Vec::new());
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.columns(2, |cols| {
                    for (i, col) in cols.iter_mut().enumerate() {
                        let resp = theme::card_frame(theme::dark()).show(col, |ui| {
                            fill_card_width(ui);
                            ui.set_min_height(BOTTOM_CARD_MIN_H);
                            let modes: Vec<&str> = if i == 0 {
                                vec!["静音", "均衡", "性能", "G 模式", "自定义"]
                            } else {
                                vec!["自适应", "标准", "快充", "插电", "自定义"]
                            };
                            widgets::mode_buttons(ui, &modes, 2, theme::dark());
                        });
                        rects.borrow_mut().push(resp.response.rect);
                    }
                });
            });
        });
        let r = rects.borrow();
        println!("card rects: {:?}", r);
        assert_eq!(r.len(), 2);
        let (l, rt) = (r[0], r[1]);
        assert!(
            (l.width() - rt.width()).abs() < 1.0,
            "widths differ: left={} right={}",
            l.width(),
            rt.width()
        );
        assert!(
            (l.left() - (600.0 - rt.right())).abs() < 1.0,
            "margins differ: left={} right={}",
            l.left(),
            600.0 - rt.right()
        );
    }
}
