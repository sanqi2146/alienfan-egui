#![windows_subsystem = "windows"]

mod battery;
mod lighting;
mod mcp;
mod openrgb;
mod theme;
mod widgets;
mod wmi_ctrl;

use battery::{BatteryController, BatteryState, ChargeMode, KBD_TIMEOUT_OPTIONS};
use eframe::egui;
use lighting::{spawn_light_worker, LightCmd, LightConfig, LightEffect, LightMsg};
use mcp::{spawn_mcp_server, AppDiagSnapshot, McpAction, SharedAppSnapshot};
use openrgb::{spawn_openrgb_server, OpenRgbEvent, OpenRgbServerHandle};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wmi_ctrl::{AwccController, ThermalMode};

const WIN_W: f32 = 620.0;
const NORMAL_H: f32 = 476.0;
const CUSTOM_H: f32 = 700.0;
const HISTORY_WINDOW_MS: f64 = 95_000.0;
const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const HOT_TEMP_C: f32 = 85.0;

static ICON_RGBA: &[u8] = include_bytes!("../assets/icon_128.rgba");

const DEFAULT_CURVE: [(f32, f32); 4] = [(30.0, 30.0), (50.0, 55.0), (70.0, 85.0), (90.0, 100.0)];

enum BatteryCmd {
    SetMode(ChargeMode),
    SetThresholds(i32, i32),
    SetKbdTimeout { ac: bool, value: String },
    SetKbdIllumination(bool),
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
    KbdTimeout {
        ac: bool,
        value: String,
        result: Result<(), String>,
    },
    KbdIllumination {
        on: bool,
        result: Result<(), String>,
    },
}

enum AwccCmd {
    SetMode(ThermalMode),
    SetFanSpeed { fan_id: u32, percent: u32 },
    ResetFanBoost { fan_id: u32 },
    SetTcc(u8),
    SetCurve {
        enabled: bool,
        points: Vec<(f32, f32)>,
    },
}

enum AwccMsg {
    Ready {
        initial_mode: ThermalMode,
        fan_ids: Vec<u32>,
        tcc_supported: bool,
        max_tcc: u32,
        max_offset: u32,
        initial_tcc: Option<u32>,
    },
    InitError(String),
    Sample {
        ts_ms: f64,
        cpu_temp: Option<f32>,
        gpu_temp: Option<f32>,
        fan_rpms: Vec<(u32, Option<u32>)>,
        charge_now: Option<u32>,
    },
    Status {
        msg: String,
        tone: StatusTone,
        mode_updated: Option<ThermalMode>,
    },
    TccUpdated {
        tcc: u32,
        ok: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Monitor,
    Lighting,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusTone {
    Normal,
    Accent,
    GMode,
    Warn,
}

const MAX_CUSTOM_PRESETS: usize = 8;

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct UserPresetsFile {
    #[serde(default)]
    custom_colors: Vec<[u8; 3]>,
}

fn user_presets_path() -> std::path::PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        std::path::PathBuf::from(appdata)
            .join("G-Box")
            .join("presets.json")
    } else if let Ok(exe) = std::env::current_exe() {
        exe.parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("g-box-presets.json")
    } else {
        std::path::PathBuf::from("g-box-presets.json")
    }
}

fn load_custom_presets_from(path: &std::path::Path) -> Vec<[u8; 3]> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(mut file) = serde_json::from_str::<UserPresetsFile>(&raw) else {
        return Vec::new();
    };
    file.custom_colors.truncate(MAX_CUSTOM_PRESETS);
    file.custom_colors
}

fn save_custom_presets_to(path: &std::path::Path, colors: &[[u8; 3]]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
        }
    }
    let data = UserPresetsFile {
        custom_colors: colors.to_vec(),
    };
    let json = serde_json::to_string_pretty(&data).map_err(|e| format!("序列化失败: {e}"))?;
    std::fs::write(path, json).map_err(|e| format!("写入失败: {e}"))
}

fn add_custom_preset(colors: &mut Vec<[u8; 3]>, rgb: [u8; 3]) -> Result<(), &'static str> {
    if colors.contains(&rgb) {
        return Err("预设已存在");
    }
    if colors.len() >= MAX_CUSTOM_PRESETS {
        return Err("最多保存 8 个预设，右键可删除");
    }
    colors.push(rgb);
    Ok(())
}

const LIGHT_PRESETS: [(&str, [u8; 3]); 8] = [
    ("游匣紫", [0xA8, 0x68, 0xFF]),
    ("极光蓝", [0x5B, 0x8C, 0xFF]),
    ("翡翠绿", [0x34, 0xD3, 0x99]),
    ("冰青", [0x38, 0xBD, 0xF8]),
    ("暖橙", [0xF5, 0x9E, 0x56]),
    ("珊瑚红", [0xF4, 0x3F, 0x5E]),
    ("琥珀金", [0xFA, 0xCC, 0x15]),
    ("纯净白", [0xF8, 0xFA, 0xFC]),
];

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}

fn push_temp(hist: &mut VecDeque<(f64, f32)>, ts_ms: f64, temp: Option<f32>) {
    if let Some(v) = temp {
        hist.push_back((ts_ms, v));
    }
    let cutoff = ts_ms - HISTORY_WINDOW_MS;
    while let Some(&(front_t, _)) = hist.front() {
        if front_t < cutoff {
            hist.pop_front();
        } else {
            break;
        }
    }
}

fn peak_temp(hist: &VecDeque<(f64, f32)>) -> Option<f32> {
    hist.iter()
        .map(|(_, v)| *v)
        .reduce(f32::max)
}

/// Piecewise-linear interpolation for custom fan curve (clamped to 0..=100%).
fn eval_fan_curve(temp: f32, pts: &[(f32, f32)]) -> u32 {
    if pts.is_empty() {
        return 0;
    }
    let mut sorted: Vec<(f32, f32)> = pts.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    if temp <= sorted[0].0 {
        return sorted[0].1.round().clamp(0.0, 100.0) as u32;
    }
    for win in sorted.windows(2) {
        let (t0, s0) = win[0];
        let (t1, s1) = win[1];
        if temp <= t1 {
            let span = (t1 - t0).max(1e-3);
            let frac = ((temp - t0) / span).clamp(0.0, 1.0);
            return (s0 + (s1 - s0) * frac).round().clamp(0.0, 100.0) as u32;
        }
    }
    sorted.last().unwrap().1.round().clamp(0.0, 100.0) as u32
}

/// Build 4 evenly-spaced integer TCC target steps from `min_tcc` to `max_tcc`.
fn tcc_presets(max_tcc: u32, max_offset: u32) -> Vec<u32> {
    let min_tcc = max_tcc.saturating_sub(max_offset);
    if min_tcc >= max_tcc {
        return vec![max_tcc];
    }
    let mut out = Vec::with_capacity(4);
    for i in 0..4u32 {
        let v = min_tcc + ((max_tcc - min_tcc) * i + 1) / 3;
        if out.last().copied() != Some(v) {
            out.push(v);
        }
    }
    out
}

/// Battery WMI reads take ~4.7 s on G16 7630. Keep them off the UI thread.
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
                BatteryCmd::SetKbdTimeout { ac, value } => {
                    let result = match &ctrl {
                        Some(b) => b.set_kbd_timeout(ac, &value),
                        None => Err("BIOS 接口不可用".to_string()),
                    };
                    let _ = evt_tx.send(BatteryMsg::KbdTimeout { ac, value, result });
                    ctx.request_repaint();
                }
                BatteryCmd::SetKbdIllumination(on) => {
                    let result = match &ctrl {
                        Some(b) => b.set_kbd_illumination(on),
                        None => Err("BIOS 接口不可用".to_string()),
                    };
                    let _ = evt_tx.send(BatteryMsg::KbdIllumination { on, result });
                    ctx.request_repaint();
                }
            }
        }
    });
    (cmd_tx, evt_rx)
}

/// Dedicated AWCC worker thread: zero WMI calls on the UI thread.
/// Polls only displayed sensors (CPU/GPU), fan RPMs and Win32 battery %.
fn spawn_awcc_worker(
    ctx: egui::Context,
    paused: Arc<AtomicBool>,
) -> (mpsc::Sender<AwccCmd>, mpsc::Receiver<AwccMsg>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<AwccCmd>();
    let (evt_tx, evt_rx) = mpsc::channel::<AwccMsg>();

    std::thread::spawn(move || {
        let ctrl = match AwccController::new() {
            Ok(c) => {
                let initial_mode = c
                    .get_power_raw()
                    .and_then(|code| ThermalMode::from_code(code, c.ustt))
                    .unwrap_or(ThermalMode::Balanced);
                let fan_ids = c.info.fan_ids.clone();
                let tcc_supported = c.info.is_tcc;
                let max_tcc = c.info.max_tcc;
                let max_offset = c.info.max_offset;
                let initial_tcc = c.tcc();
                let _ = evt_tx.send(AwccMsg::Ready {
                    initial_mode,
                    fan_ids,
                    tcc_supported,
                    max_tcc,
                    max_offset,
                    initial_tcc,
                });
                ctx.request_repaint();
                Some(c)
            }
            Err(e) => {
                let _ = evt_tx.send(AwccMsg::InitError(e));
                ctx.request_repaint();
                None
            }
        };

        let send_sample = |ctrl: &Option<AwccController>| -> (Option<f32>, Option<f32>) {
            let ts_ms = now_ms();
            let (cpu_temp, gpu_temp, fan_rpms) = if let Some(c) = ctrl {
                let cpu = c
                    .info
                    .sensor_ids
                    .first()
                    .and_then(|id| c.sensor_temperature(*id))
                    .map(|v| v as f32);
                let gpu = c
                    .info
                    .sensor_ids
                    .get(1)
                    .and_then(|id| c.sensor_temperature(*id))
                    .map(|v| v as f32);
                let rpms = c
                    .info
                    .fan_ids
                    .iter()
                    .map(|id| (*id, c.fan_rpm(*id)))
                    .collect();
                (cpu, gpu, rpms)
            } else {
                (None, None, Vec::new())
            };
            let charge_now = BatteryController::read_charge_percent();
            let _ = evt_tx.send(AwccMsg::Sample {
                ts_ms,
                cpu_temp,
                gpu_temp,
                fan_rpms,
                charge_now,
            });
            ctx.request_repaint();
            (cpu_temp, gpu_temp)
        };

        let mut curve_enabled = false;
        let mut curve_points: Vec<(f32, f32)> = DEFAULT_CURVE.to_vec();
        let mut last_curve_pct: Option<u32> = None;

        let apply_curve = |ctrl: &Option<AwccController>,
                           cpu: Option<f32>,
                           gpu: Option<f32>,
                           pts: &[(f32, f32)],
                           last_pct: &mut Option<u32>| {
            let Some(c) = ctrl else { return };
            let max_temp = match (cpu, gpu) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            let Some(temp) = max_temp else { return };
            let target = eval_fan_curve(temp, pts);
            let need = last_pct.map(|p| p.abs_diff(target) >= 2).unwrap_or(true);
            if need {
                for &fid in &c.info.fan_ids {
                    let _ = c.set_fan_speed(fid, target);
                }
                *last_pct = Some(target);
            }
        };

        // Initial immediate sample
        let _ = send_sample(&ctrl);
        let mut next_sample = Instant::now() + SAMPLE_INTERVAL;

        loop {
            let wait = if !curve_enabled && paused.load(Ordering::Relaxed) {
                Duration::from_millis(250)
            } else {
                next_sample.saturating_duration_since(Instant::now())
            };

            match cmd_rx.recv_timeout(wait) {
                Ok(cmd) => {
                    match cmd {
                        AwccCmd::SetMode(mode) => {
                            if mode != ThermalMode::Custom {
                                curve_enabled = false;
                                last_curve_pct = None;
                            }
                            if let Some(c) = &ctrl {
                                let ok = c.set_mode(mode);
                                let tone = if !ok {
                                    StatusTone::Warn
                                } else if mode == ThermalMode::GMode {
                                    StatusTone::GMode
                                } else {
                                    StatusTone::Accent
                                };
                                let msg = if ok {
                                    format!("已切换至 {}", mode.label())
                                } else {
                                    "切换模式失败".to_owned()
                                };
                                let _ = evt_tx.send(AwccMsg::Status {
                                    msg,
                                    tone,
                                    mode_updated: ok.then_some(mode),
                                });
                            } else {
                                let _ = evt_tx.send(AwccMsg::Status {
                                    msg: "控制接口不可用".to_owned(),
                                    tone: StatusTone::Warn,
                                    mode_updated: None,
                                });
                            }
                        }
                        AwccCmd::SetFanSpeed { fan_id, percent } => {
                            curve_enabled = false;
                            last_curve_pct = None;
                            if let Some(c) = &ctrl {
                                let ok = c.set_fan_speed(fan_id, percent);
                                let msg = if ok {
                                    if percent == 0 {
                                        format!("风扇 {fan_id} 已恢复自动")
                                    } else {
                                        format!("风扇 {fan_id} 已调至 {percent}%")
                                    }
                                } else {
                                    format!("风扇 {fan_id} 调速失败")
                                };
                                let _ = evt_tx.send(AwccMsg::Status {
                                    msg,
                                    tone: if ok { StatusTone::Accent } else { StatusTone::Warn },
                                    mode_updated: None,
                                });
                            }
                        }
                        AwccCmd::ResetFanBoost { fan_id } => {
                            curve_enabled = false;
                            last_curve_pct = None;
                            if let Some(c) = &ctrl {
                                let ok = c.reset_fan_boost(fan_id);
                                let msg = if ok {
                                    format!("风扇 {fan_id} 已还原自动")
                                } else {
                                    "还原自动失败".to_owned()
                                };
                                let _ = evt_tx.send(AwccMsg::Status {
                                    msg,
                                    tone: if ok { StatusTone::Accent } else { StatusTone::Warn },
                                    mode_updated: None,
                                });
                            }
                        }
                        AwccCmd::SetTcc(tcc) => {
                            if let Some(c) = &ctrl {
                                let ok = c.set_tcc(tcc);
                                let cur = c.tcc().unwrap_or(tcc as u32);
                                let _ = evt_tx.send(AwccMsg::TccUpdated { tcc: cur, ok });
                                let _ = evt_tx.send(AwccMsg::Status {
                                    msg: if ok {
                                        format!("温度墙：{cur}°C")
                                    } else {
                                        "设置温度墙失败".to_owned()
                                    },
                                    tone: if ok { StatusTone::Accent } else { StatusTone::Warn },
                                    mode_updated: None,
                                });
                            }
                        }
                        AwccCmd::SetCurve { enabled, points } => {
                            curve_enabled = enabled;
                            curve_points = points;
                            last_curve_pct = None;
                            if enabled {
                                let (cpu, gpu) = send_sample(&ctrl);
                                apply_curve(&ctrl, cpu, gpu, &curve_points, &mut last_curve_pct);
                                next_sample = Instant::now() + SAMPLE_INTERVAL;
                            }
                        }
                    }
                    ctx.request_repaint();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !curve_enabled && paused.load(Ordering::Relaxed) {
                        continue;
                    }
                    let (cpu, gpu) = send_sample(&ctrl);
                    if curve_enabled {
                        apply_curve(&ctrl, cpu, gpu, &curve_points, &mut last_curve_pct);
                    }
                    next_sample = Instant::now() + SAMPLE_INTERVAL;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    (cmd_tx, evt_rx)
}

fn fill_card_width(ui: &mut egui::Ui) {
    let w = ui.available_width();
    ui.set_min_width(w);
}

fn load_app_icon_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied([128, 128], ICON_RGBA);
    ctx.load_texture("gbox_logo", image, egui::TextureOptions::LINEAR)
}

struct FanApp {
    awcc_tx: mpsc::Sender<AwccCmd>,
    awcc_rx: mpsc::Receiver<AwccMsg>,
    poll_paused: Arc<AtomicBool>,
    init_error: Option<String>,
    awcc_ready: bool,

    // Hardware state (updated from background worker)
    fans: Vec<(u32, Option<u32>)>, // (fan_id, rpm)
    fan_speeds: Vec<u32>,
    selected_mode: ThermalMode,
    cpu_history: VecDeque<(f64, f32)>,
    gpu_history: VecDeque<(f64, f32)>,
    charge_now: Option<u32>,

    // Custom curve editor
    curve_points: Vec<(f32, f32)>,
    curve_dirty: bool,
    curve_active: bool,
    curve_hover: Option<(f32, f32)>,

    // CPU TCC thermal limit
    tcc_supported: bool,
    tcc_max: u32,
    tcc_max_offset: u32,
    tcc_current: Option<u32>,

    // Battery worker
    battery_state: Option<BatteryState>,
    battery_error: Option<String>,
    battery_loading: bool,
    battery_tx: mpsc::Sender<BatteryCmd>,
    battery_rx: mpsc::Receiver<BatteryMsg>,
    batt_start: Option<i32>,
    batt_stop: Option<i32>,

    // UI state
    active_tab: ActiveTab,
    dark_mode: bool,
    status_text: Option<String>,
    status_tone: StatusTone,
    viewport_h: f32,
    icon_tex: egui::TextureHandle,

    // Lighting worker & state
    light_tx: mpsc::Sender<LightCmd>,
    light_rx: mpsc::Receiver<LightMsg>,
    light_diag: lighting::SharedLightDiag,
    light_available: bool,
    light_error: Option<String>,
    light_cfg: LightConfig,
    prev_brightness: u8,
    color_slot: usize,
    hsv_slots: [(f32, f32, f32); 2],
    custom_presets: Vec<[u8; 3]>,
    last_light_send: Instant,
    start_instant: Instant,

    // OpenRGB SDK server
    openrgb_handle: Option<OpenRgbServerHandle>,
    openrgb_tx: mpsc::Sender<OpenRgbEvent>,
    openrgb_rx: mpsc::Receiver<OpenRgbEvent>,
    openrgb_status: String,
    openrgb_running: bool,

    // MCP diagnostics server
    app_snap: SharedAppSnapshot,
    mcp_action_rx: mpsc::Receiver<McpAction>,
}

impl FanApp {
    fn new(ctx: &egui::Context) -> Self {
        let poll_paused = Arc::new(AtomicBool::new(false));
        let (awcc_tx, awcc_rx) = spawn_awcc_worker(ctx.clone(), Arc::clone(&poll_paused));
        let (battery_tx, battery_rx) = spawn_battery_worker(ctx.clone());
        let (light_tx, light_rx, light_diag) = spawn_light_worker(ctx.clone());
        let (openrgb_tx, openrgb_rx) = mpsc::channel::<OpenRgbEvent>();
        let app_snap: SharedAppSnapshot = Arc::new(Mutex::new(AppDiagSnapshot {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            ..Default::default()
        }));
        let (mcp_action_tx, mcp_action_rx) = mpsc::channel::<McpAction>();
        spawn_mcp_server(
            ctx.clone(),
            Arc::clone(&app_snap),
            Arc::clone(&light_diag),
            light_tx.clone(),
            mcp_action_tx,
        );
        let icon_tex = load_app_icon_texture(ctx);
        let light_cfg = LightConfig::default();
        let hsv_slots = [
            widgets::rgb_to_hsv(light_cfg.primary),
            widgets::rgb_to_hsv(light_cfg.secondary),
        ];

        FanApp {
            awcc_tx,
            awcc_rx,
            poll_paused,
            init_error: None,
            awcc_ready: false,
            fans: Vec::new(),
            fan_speeds: Vec::new(),
            selected_mode: ThermalMode::Balanced,
            cpu_history: VecDeque::with_capacity(64),
            gpu_history: VecDeque::with_capacity(64),
            charge_now: BatteryController::read_charge_percent(),
            curve_points: DEFAULT_CURVE.to_vec(),
            curve_dirty: false,
            curve_active: false,
            curve_hover: None,
            tcc_supported: false,
            tcc_max: 100,
            tcc_max_offset: 15,
            tcc_current: None,
            battery_state: None,
            battery_error: None,
            battery_loading: true,
            battery_tx,
            battery_rx,
            batt_start: None,
            batt_stop: None,
            active_tab: ActiveTab::Monitor,
            dark_mode: true,
            status_text: None,
            status_tone: StatusTone::Normal,
            viewport_h: NORMAL_H,
            icon_tex,
            light_tx,
            light_rx,
            light_diag,
            light_available: false,
            light_error: None,
            light_cfg,
            prev_brightness: light_cfg.brightness,
            color_slot: 0,
            hsv_slots,
            custom_presets: load_custom_presets_from(&user_presets_path()),
            last_light_send: Instant::now() - Duration::from_secs(1),
            start_instant: Instant::now(),
            openrgb_handle: None,
            openrgb_tx,
            openrgb_rx,
            openrgb_status: "未开启".to_owned(),
            openrgb_running: false,
            app_snap,
            mcp_action_rx,
        }
    }

    fn sync_app_snap(&self) {
        if let Ok(mut s) = self.app_snap.lock() {
            s.mode = format!("{:?}", self.selected_mode);
            s.cpu_temp = self.cpu_history.back().map(|(_, v)| *v);
            s.gpu_temp = self.gpu_history.back().map(|(_, v)| *v);
            s.fans = self.fans.clone();
            s.tcc_current = self.tcc_current;
            s.curve_active = self.curve_active;
            s.kbd_illumination = self.battery_state.as_ref().and_then(|b| b.kbd_illumination);
            s.kbd_timeout_ac = self
                .battery_state
                .as_ref()
                .and_then(|b| b.kbd_timeout_ac.clone());
            s.kbd_timeout_batt = self
                .battery_state
                .as_ref()
                .and_then(|b| b.kbd_timeout_batt.clone());
            s.openrgb_running = self.openrgb_running;
            s.openrgb_status = self.openrgb_status.clone();
            s.light_effect = format!("{:?}", self.light_cfg.effect);
            s.light_primary = self.light_cfg.primary;
            s.light_brightness = self.light_cfg.brightness;
            s.light_speed = self.light_cfg.speed;
        }
    }

    fn send_light_now(&mut self) {
        let _ = self.light_tx.send(LightCmd::Apply(self.light_cfg));
        self.last_light_send = Instant::now();
    }

    fn send_light_throttled(&mut self) {
        if self.last_light_send.elapsed() >= Duration::from_millis(80) {
            self.send_light_now();
        }
    }

    fn drain_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.awcc_rx.try_recv() {
            match msg {
                AwccMsg::Ready {
                    initial_mode,
                    fan_ids,
                    tcc_supported,
                    max_tcc,
                    max_offset,
                    initial_tcc,
                } => {
                    self.selected_mode = initial_mode;
                    self.fans = fan_ids.into_iter().map(|id| (id, None)).collect();
                    self.fan_speeds = vec![0; self.fans.len()];
                    self.tcc_supported = tcc_supported;
                    self.tcc_max = max_tcc;
                    self.tcc_max_offset = max_offset;
                    self.tcc_current = initial_tcc;
                    self.awcc_ready = true;
                    self.init_error = None;
                }
                AwccMsg::InitError(e) => {
                    self.init_error = Some(e);
                    self.awcc_ready = false;
                }
                AwccMsg::Sample {
                    ts_ms,
                    cpu_temp,
                    gpu_temp,
                    fan_rpms,
                    charge_now,
                } => {
                    push_temp(&mut self.cpu_history, ts_ms, cpu_temp);
                    push_temp(&mut self.gpu_history, ts_ms, gpu_temp);
                    if !fan_rpms.is_empty() {
                        if self.fans.len() != fan_rpms.len() {
                            self.fans = fan_rpms;
                            self.fan_speeds.resize(self.fans.len(), 0);
                        } else {
                            self.fans = fan_rpms;
                        }
                    }
                    self.charge_now = charge_now;
                }
                AwccMsg::Status {
                    msg,
                    tone,
                    mode_updated,
                } => {
                    if let Some(m) = mode_updated {
                        self.selected_mode = m;
                        if m != ThermalMode::Custom {
                            self.curve_active = false;
                        }
                    }
                    self.status_text = Some(msg);
                    self.status_tone = tone;
                }
                AwccMsg::TccUpdated { tcc, ok } => {
                    if ok {
                        self.tcc_current = Some(tcc);
                    }
                }
            }
        }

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
                        self.status_text = Some(format!("电池模式：{}", mode.label()));
                        self.status_tone = StatusTone::Accent;
                    }
                    Err(e) => {
                        self.status_text = Some(format!("切换失败: {e}"));
                        self.status_tone = StatusTone::Warn;
                    }
                },
                BatteryMsg::Thresholds { start, stop, result } => match result {
                    Ok(()) => {
                        if let Some(s) = &mut self.battery_state {
                            s.mode = ChargeMode::Custom;
                            s.start = start;
                            s.stop = stop;
                        }
                        self.status_text = Some(format!("已设置 {start}–{stop}%"));
                        self.status_tone = StatusTone::Accent;
                    }
                    Err(e) => {
                        self.status_text = Some(format!("设置失败: {e}"));
                        self.status_tone = StatusTone::Warn;
                    }
                },
                BatteryMsg::KbdTimeout { ac, value, result } => match result {
                    Ok(()) => {
                        if let Some(s) = &mut self.battery_state {
                            if ac {
                                s.kbd_timeout_ac = Some(value.clone());
                            } else {
                                s.kbd_timeout_batt = Some(value.clone());
                            }
                        }
                        let lbl = KBD_TIMEOUT_OPTIONS
                            .iter()
                            .find(|(raw, _)| *raw == value.as_str())
                            .map(|(_, l)| *l)
                            .unwrap_or(value.as_str());
                        self.status_text = Some(format!(
                            "{}休眠：{lbl}",
                            if ac { "插电" } else { "电池" }
                        ));
                        self.status_tone = StatusTone::GMode;
                    }
                    Err(e) => {
                        self.status_text = Some(format!("设置失败: {e}"));
                        self.status_tone = StatusTone::Warn;
                    }
                },
                BatteryMsg::KbdIllumination { on, result } => match result {
                    Ok(()) => {
                        if let Some(s) = &mut self.battery_state {
                            s.kbd_illumination = Some(on);
                        }
                        self.status_text = Some(if on {
                            "键盘背光已开启".to_owned()
                        } else {
                            "键盘背光已关闭".to_owned()
                        });
                        self.status_tone = StatusTone::GMode;
                    }
                    Err(e) => {
                        self.status_text = Some(format!("设置失败: {e}"));
                        self.status_tone = StatusTone::Warn;
                    }
                },
            }
        }

        while let Ok(msg) = self.light_rx.try_recv() {
            match msg {
                LightMsg::Ready { count } => {
                    self.light_available = count > 0;
                    self.light_error = None;
                }
                LightMsg::Unavailable(e) => {
                    self.light_available = false;
                    self.light_error = Some(e);
                }
                LightMsg::Applied(Err(e)) => {
                    self.status_text = Some(e);
                    self.status_tone = StatusTone::Warn;
                }
                LightMsg::Applied(Ok(())) => {}
            }
        }

        while let Ok(evt) = self.openrgb_rx.try_recv() {
            match evt {
                OpenRgbEvent::Listening(port) => {
                    self.openrgb_running = true;
                    self.openrgb_status = format!("监听 {port}");
                }
                OpenRgbEvent::Connected(name) => {
                    self.openrgb_running = true;
                    self.openrgb_status = format!("已连接 · {name}");
                }
                OpenRgbEvent::Disconnected => {
                    if self.openrgb_running {
                        self.openrgb_status = "监听 6742".to_owned();
                    }
                }
                OpenRgbEvent::Stopped => {
                    self.openrgb_running = false;
                    self.openrgb_status = "未开启".to_owned();
                }
                OpenRgbEvent::Error(e) => {
                    self.openrgb_running = false;
                    self.openrgb_handle = None;
                    self.openrgb_status = e.clone();
                    self.status_text = Some(e);
                    self.status_tone = StatusTone::Warn;
                }
            }
        }

        while let Ok(act) = self.mcp_action_rx.try_recv() {
            match act {
                McpAction::SetOpenRgb(want_on) => {
                    if want_on && !self.openrgb_running {
                        self.openrgb_handle = Some(spawn_openrgb_server(
                            ctx.clone(),
                            self.light_tx.clone(),
                            self.openrgb_tx.clone(),
                        ));
                        self.openrgb_running = true;
                        self.openrgb_status = "启动中…".to_owned();
                    } else if !want_on && self.openrgb_running {
                        if let Some(h) = self.openrgb_handle.take() {
                            h.stop();
                        }
                        self.openrgb_running = false;
                        self.openrgb_status = "未开启".to_owned();
                    }
                }
            }
        }

        self.sync_app_snap();
    }

    fn set_status(&mut self, msg: impl Into<String>, tone: StatusTone) {
        self.status_text = Some(msg.into());
        self.status_tone = tone;
    }

    fn draw_lighting_page(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        minimized: bool,
        pal: theme::Palette,
    ) -> f32 {
        let time_sec = self.start_instant.elapsed().as_secs_f64();
        let primary_col = egui::Color32::from_rgb(
            self.light_cfg.primary[0],
            self.light_cfg.primary[1],
            self.light_cfg.primary[2],
        );
        let indicator = match self.light_cfg.effect {
            LightEffect::Off => pal.faint,
            LightEffect::DefaultBlue => {
                let [r, g, b] = lighting::DEFAULT_BLUE_RGB;
                egui::Color32::from_rgb(r, g, b)
            }
            LightEffect::Spectrum => {
                let [r, g, b] = widgets::hsv_to_rgb(((time_sec * 48.0) as f32) % 360.0, 1.0, 1.0);
                egui::Color32::from_rgb(r, g, b)
            }
            _ => primary_col,
        };

        // Tier 1: Full-width 4+4 lighting grid (row 1: BIOS master switch + 3 effects, row 2: 4 effects)
        let hero_resp = theme::card_frame_compact(pal).show(ui, |ui| {
            fill_card_width(ui);
            ui.spacing_mut().item_spacing.y = 5.0;
            let all = LightEffect::all();
            let labels: Vec<&str> = all.iter().map(|e| e.label()).collect();
            let cur = all
                .iter()
                .position(|e| *e == self.light_cfg.effect)
                .unwrap_or(0);
            let kbd_illum = self
                .battery_state
                .as_ref()
                .and_then(|s| s.kbd_illumination);
            let master_toggle = match kbd_illum {
                Some(true) => ("背光开", true, true),
                Some(false) => ("背光关", false, true),
                None if self.battery_loading => ("读取中", false, false),
                None => ("无接口", false, false),
            };
            let mut picked_idx = None;
            let row1_cur = (cur < 3).then_some(cur);
            let (p1, toggle_hit) = widgets::effect_mode_bar(
                ui,
                &labels[..3],
                row1_cur,
                0,
                indicator,
                Some(master_toggle),
                pal,
            );
            if let Some(i) = p1 {
                picked_idx = Some(i);
            }
            if toggle_hit {
                if let Some(on) = kbd_illum {
                    let _ = self
                        .battery_tx
                        .send(BatteryCmd::SetKbdIllumination(!on));
                }
            }
            let row2_cur = (cur >= 3).then_some(cur - 3);
            let (p2, _) = widgets::effect_mode_bar(
                ui,
                &labels[3..],
                row2_cur,
                3,
                indicator,
                None,
                pal,
            );
            if let Some(i) = p2 {
                picked_idx = Some(3 + i);
            }
            if let Some(idx) = picked_idx {
                let picked = all[idx];
                if picked == LightEffect::Off && self.light_cfg.effect != LightEffect::Off {
                    self.prev_brightness = self.light_cfg.brightness.max(20);
                } else if picked != LightEffect::Off && self.light_cfg.effect == LightEffect::Off {
                    self.light_cfg.brightness = self.prev_brightness.max(20);
                }
                self.light_cfg.effect = picked;
                self.send_light_now();
                self.set_status(format!("灯效：{}", picked.label()), StatusTone::GMode);
            }
        });
        theme::draw_card_top_highlight(ui.painter(), hero_resp.response.rect, pal);

        // Tier 2: Dual color workbench cards
        let show_dual = self.light_cfg.effect.is_dual_color();
        if !show_dual && self.color_slot != 0 {
            self.color_slot = 0;
        }
        let mut left_bot = 0.0f32;
        let mut right_bot = 0.0f32;

        ui.columns(2, |cols| {
            // Left: Color picker card
            let lr = theme::card_frame(pal).show(&mut cols[0], |ui| {
                fill_card_width(ui);
                ui.spacing_mut().item_spacing.y = 7.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (bar, _) =
                        ui.allocate_exact_size(egui::vec2(3.0, 13.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar, 1.5, pal.g_mode);
                    ui.add(egui::Label::new(
                        egui::RichText::new("色彩调节")
                            .font(egui::FontId::proportional(12.5))
                            .color(pal.text)
                            .strong(),
                    ));
                    if show_dual {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for slot in [1usize, 0usize] {
                                let label = if slot == 0 { "主色" } else { "副色" };
                                let on = self.color_slot == slot;
                                let rgb = if slot == 0 {
                                    self.light_cfg.primary
                                } else {
                                    self.light_cfg.secondary
                                };
                                let btn = egui::Button::new(
                                    egui::RichText::new(label)
                                        .font(egui::FontId::proportional(10.5))
                                        .color(if on { pal.text } else { pal.muted }),
                                )
                                .fill(if on { pal.btn_active } else { pal.well })
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    if on {
                                        egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2])
                                    } else {
                                        pal.well_line
                                    },
                                ))
                                .corner_radius(5.0);
                                if ui.add(btn).clicked() {
                                    self.color_slot = slot;
                                }
                            }
                        });
                    }
                });

                let (mut h, mut s, mut v) = self.hsv_slots[self.color_slot];
                let w = ui.available_width();
                let (sv_chg, sv_rel) =
                    widgets::hsv_sv_picker(ui, w, 124.0, h, &mut s, &mut v, pal);
                let (h_chg, h_rel) = widgets::hsv_hue_slider(ui, w, 14.0, &mut h, pal);
                if sv_chg || h_chg {
                    self.hsv_slots[self.color_slot] = (h, s, v);
                    let rgb = widgets::hsv_to_rgb(h, s, v);
                    if self.color_slot == 0 {
                        self.light_cfg.primary = rgb;
                    } else {
                        self.light_cfg.secondary = rgb;
                    }
                    if matches!(
                        self.light_cfg.effect,
                        LightEffect::Off | LightEffect::DefaultBlue | LightEffect::Spectrum
                    ) {
                        if self.light_cfg.effect == LightEffect::Off {
                            self.light_cfg.brightness = self.prev_brightness.max(20);
                        }
                        self.light_cfg.effect = LightEffect::Solid;
                    }
                    self.send_light_throttled();
                }
                if sv_rel || h_rel {
                    self.send_light_now();
                }

                let cur_rgb = if self.color_slot == 0 {
                    self.light_cfg.primary
                } else {
                    self.light_cfg.secondary
                };
                let cur_col = egui::Color32::from_rgb(cur_rgb[0], cur_rgb[1], cur_rgb[2]);
                ui.horizontal(|ui| {
                    let (chip, _) =
                        ui.allocate_exact_size(egui::vec2(13.0, 13.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(chip, egui::CornerRadius::same(4), cur_col);
                    ui.painter().rect_stroke(
                        chip,
                        egui::CornerRadius::same(4),
                        egui::Stroke::new(1.0_f32, pal.line),
                        egui::StrokeKind::Inside,
                    );
                    ui.add(egui::Label::new(
                        egui::RichText::new(format!(
                            "#{:02X}{:02X}{:02X}",
                            cur_rgb[0], cur_rgb[1], cur_rgb[2]
                        ))
                        .font(egui::FontId::proportional(11.0))
                        .color(pal.text)
                        .strong(),
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(
                            egui::RichText::new(format!(
                                "R {} · G {} · B {}",
                                cur_rgb[0], cur_rgb[1], cur_rgb[2]
                            ))
                            .font(egui::FontId::proportional(10.0))
                            .color(pal.faint),
                        ));
                    });
                });
            });
            theme::draw_card_top_highlight(cols[0].painter(), lr.response.rect, pal);
            left_bot = lr.response.rect.bottom();

            // Right: Live keyboard preview & 8 presets
            let rr = theme::card_frame(pal).show(&mut cols[1], |ui| {
                fill_card_width(ui);
                ui.spacing_mut().item_spacing.y = 7.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (bar, _) =
                        ui.allocate_exact_size(egui::vec2(3.0, 13.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar, 1.5, pal.accent);
                    ui.add(egui::Label::new(
                        egui::RichText::new("实时预览")
                            .font(egui::FontId::proportional(12.5))
                            .color(pal.text)
                            .strong(),
                    ));
                    let direct_frame = self.light_diag.lock().ok().and_then(|d| {
                        if d.direct_active {
                            d.last_frame.clone()
                        } else {
                            None
                        }
                    });
                    let is_direct = direct_frame.is_some();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(
                            egui::RichText::new(if is_direct {
                                "OpenRGB 直控"
                            } else {
                                self.light_cfg.effect.desc()
                            })
                            .font(egui::FontId::proportional(10.5))
                            .color(if is_direct { pal.gpu } else { pal.faint }),
                        ));
                    });
                });

                let direct_frame = self.light_diag.lock().ok().and_then(|d| {
                    if d.direct_active {
                        d.last_frame.clone()
                    } else {
                        None
                    }
                });
                let w = ui.available_width();
                widgets::keyboard_preview(
                    ui,
                    w,
                    100.0,
                    self.light_cfg.effect,
                    self.light_cfg.primary,
                    self.light_cfg.secondary,
                    self.light_cfg.brightness,
                    self.light_cfg.speed,
                    time_sec,
                    direct_frame.as_deref(),
                    pal,
                );

                ui.add_space(4.0);
                let cur_rgb = if self.color_slot == 0 {
                    self.light_cfg.primary
                } else {
                    self.light_cfg.secondary
                };
                if let Some((name, rgb)) =
                    widgets::preset_color_row(ui, &LIGHT_PRESETS, cur_rgb, pal)
                {
                    if self.color_slot == 0 {
                        self.light_cfg.primary = rgb;
                    } else {
                        self.light_cfg.secondary = rgb;
                    }
                    self.hsv_slots[self.color_slot] = widgets::rgb_to_hsv(rgb);
                    if matches!(
                        self.light_cfg.effect,
                        LightEffect::Off | LightEffect::DefaultBlue | LightEffect::Spectrum
                    ) {
                        if self.light_cfg.effect == LightEffect::Off {
                            self.light_cfg.brightness = self.prev_brightness.max(20);
                        }
                        self.light_cfg.effect = LightEffect::Solid;
                    }
                    self.send_light_now();
                    self.set_status(format!("已应用 {name}"), StatusTone::GMode);
                }
                if let Some(act) = widgets::custom_preset_color_row(
                    ui,
                    &self.custom_presets,
                    MAX_CUSTOM_PRESETS,
                    cur_rgb,
                    pal,
                ) {
                    match act {
                        widgets::CustomPresetAction::Apply(rgb) => {
                            if self.color_slot == 0 {
                                self.light_cfg.primary = rgb;
                            } else {
                                self.light_cfg.secondary = rgb;
                            }
                            self.hsv_slots[self.color_slot] = widgets::rgb_to_hsv(rgb);
                            if matches!(
                                self.light_cfg.effect,
                                LightEffect::Off | LightEffect::DefaultBlue | LightEffect::Spectrum
                            ) {
                                if self.light_cfg.effect == LightEffect::Off {
                                    self.light_cfg.brightness = self.prev_brightness.max(20);
                                }
                                self.light_cfg.effect = LightEffect::Solid;
                            }
                            self.send_light_now();
                            self.set_status(
                                format!("已应用预设 #{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]),
                                StatusTone::GMode,
                            );
                        }
                        widgets::CustomPresetAction::Add => {
                            match add_custom_preset(&mut self.custom_presets, cur_rgb) {
                                Ok(()) => {
                                    match save_custom_presets_to(
                                        &user_presets_path(),
                                        &self.custom_presets,
                                    ) {
                                        Ok(()) => self.set_status(
                                            format!(
                                                "已保存预设 #{:02X}{:02X}{:02X}",
                                                cur_rgb[0], cur_rgb[1], cur_rgb[2]
                                            ),
                                            StatusTone::Accent,
                                        ),
                                        Err(e) => self.set_status(e, StatusTone::Warn),
                                    }
                                }
                                Err(msg) => self.set_status(msg, StatusTone::Normal),
                            }
                        }
                        widgets::CustomPresetAction::Delete(idx, rgb) => {
                            if idx < self.custom_presets.len() {
                                self.custom_presets.remove(idx);
                                match save_custom_presets_to(
                                    &user_presets_path(),
                                    &self.custom_presets,
                                ) {
                                    Ok(()) => self.set_status(
                                        format!(
                                            "已删除预设 #{:02X}{:02X}{:02X}",
                                            rgb[0], rgb[1], rgb[2]
                                        ),
                                        StatusTone::Normal,
                                    ),
                                    Err(e) => self.set_status(e, StatusTone::Warn),
                                }
                            }
                        }
                    }
                }
            });
            theme::draw_card_top_highlight(cols[1].painter(), rr.response.rect, pal);
            right_bot = rr.response.rect.bottom();
        });
        let _ = (left_bot, right_bot);

        // Tier 3: Full-width brightness & dynamic speed dock
        let dock_resp = theme::card_frame(pal).show(ui, |ui| {
            fill_card_width(ui);
            ui.columns(2, |cols| {
                // Brightness (0..=100)
                let b_pct = if self.light_cfg.effect == LightEffect::Off {
                    0
                } else {
                    self.light_cfg.brightness
                };
                cols[0].horizontal(|ui| {
                    ui.add(egui::Label::new(
                        egui::RichText::new("亮度")
                            .font(egui::FontId::proportional(11.5))
                            .color(pal.muted)
                            .strong(),
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(
                            egui::RichText::new(format!("{b_pct}%"))
                                .font(egui::FontId::proportional(11.5))
                                .color(pal.text)
                                .strong(),
                        ));
                    });
                });
                let bw = cols[0].available_width();
                let (b_chg, b_rel) =
                    widgets::lighting_slider(&mut cols[0], bw, b_pct, 0, indicator, true, pal);
                if let Some(nv) = b_chg {
                    self.light_cfg.brightness = nv;
                    if nv == 0 {
                        self.light_cfg.effect = LightEffect::Off;
                    } else {
                        self.prev_brightness = nv;
                        if self.light_cfg.effect == LightEffect::Off {
                            self.light_cfg.effect = LightEffect::Solid;
                        }
                    }
                    self.send_light_throttled();
                }
                if b_rel {
                    self.send_light_now();
                }

                // Dynamic speed (1..=100, disabled for Solid / Off)
                let spd_enabled = self.light_cfg.effect.is_dynamic();
                cols[1].horizontal(|ui| {
                    ui.add(egui::Label::new(
                        egui::RichText::new("动态速度")
                            .font(egui::FontId::proportional(11.5))
                            .color(if spd_enabled { pal.muted } else { pal.faint })
                            .strong(),
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(
                            egui::RichText::new(format!("{}%", self.light_cfg.speed))
                                .font(egui::FontId::proportional(11.5))
                                .color(if spd_enabled { pal.text } else { pal.faint })
                                .strong(),
                        ));
                    });
                });
                let sw = cols[1].available_width();
                let (s_chg, s_rel) = widgets::lighting_slider(
                    &mut cols[1],
                    sw,
                    self.light_cfg.speed,
                    1,
                    indicator,
                    spd_enabled,
                    pal,
                );
                if let Some(nv) = s_chg {
                    self.light_cfg.speed = nv;
                    self.send_light_throttled();
                }
                if s_rel {
                    self.send_light_now();
                }
            });
        });
        theme::draw_card_top_highlight(ui.painter(), dock_resp.response.rect, pal);

        // Tier 4: BIOS keyboard backlight sleep timeout (reuses battery WMI worker)
        let timeout_resp = theme::card_frame(pal).show(ui, |ui| {
            fill_card_width(ui);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (bar, _) = ui.allocate_exact_size(egui::vec2(3.0, 13.0), egui::Sense::hover());
                ui.painter().rect_filled(bar, 1.5, pal.warn);
                ui.add(egui::Label::new(
                    egui::RichText::new("背光休眠")
                        .font(egui::FontId::proportional(12.5))
                        .color(pal.text)
                        .strong(),
                ));
                if self.battery_loading {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(
                            egui::RichText::new("读取中…")
                                .font(egui::FontId::proportional(10.5))
                                .color(pal.faint),
                        ));
                    });
                }
            });

            if let Some(state) = &self.battery_state {
                let labels: Vec<&str> = KBD_TIMEOUT_OPTIONS.iter().map(|(_, l)| *l).collect();
                let cur_ac = state
                    .kbd_timeout_ac
                    .as_deref()
                    .and_then(|v| KBD_TIMEOUT_OPTIONS.iter().position(|(r, _)| *r == v))
                    .unwrap_or(4);
                let cur_batt = state
                    .kbd_timeout_batt
                    .as_deref()
                    .and_then(|v| KBD_TIMEOUT_OPTIONS.iter().position(|(r, _)| *r == v))
                    .unwrap_or(4);

                for (ac, title, cur) in [(true, "插电", cur_ac), (false, "电池", cur_batt)] {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [34.0, 24.0],
                            egui::Label::new(
                                egui::RichText::new(title)
                                    .font(egui::FontId::proportional(11.0))
                                    .color(pal.muted),
                            ),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.push_id(if ac { "kbd_to_ac" } else { "kbd_to_batt" }, |ui| {
                                if let Some(idx) =
                                    widgets::compact_mode_pills(ui, &labels, cur, pal)
                                {
                                    let val = KBD_TIMEOUT_OPTIONS[idx].0.to_owned();
                                    let _ = self
                                        .battery_tx
                                        .send(BatteryCmd::SetKbdTimeout { ac, value: val });
                                }
                            });
                        });
                    });
                }
            } else if self.battery_error.is_some() {
                ui.add(egui::Label::new(
                    egui::RichText::new("BIOS 接口不可用")
                        .font(egui::FontId::proportional(10.5))
                        .color(pal.warn),
                ));
            }

            // OpenRGB SDK Server toggle row
            let (sep_r, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter().rect_filled(sep_r, 0.0, pal.line_soft);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                ui.add(egui::Label::new(
                    egui::RichText::new("OpenRGB")
                        .font(egui::FontId::proportional(11.0))
                        .color(pal.muted)
                        .strong(),
                ));
                ui.add(egui::Label::new(
                    egui::RichText::new(&self.openrgb_status)
                        .font(egui::FontId::proportional(10.5))
                        .color(if self.openrgb_running {
                            pal.gpu
                        } else {
                            pal.faint
                        }),
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let cur = if self.openrgb_running { 0 } else { 1 };
                    ui.push_id("openrgb_toggle", |ui| {
                        if let Some(idx) =
                            widgets::compact_mode_pills(ui, &["开启", "关闭"], cur, pal)
                        {
                            let want_on = idx == 0;
                            if want_on && !self.openrgb_running {
                                self.openrgb_handle = Some(spawn_openrgb_server(
                                    ctx.clone(),
                                    self.light_tx.clone(),
                                    self.openrgb_tx.clone(),
                                ));
                                self.openrgb_running = true;
                                self.openrgb_status = "启动中…".to_owned();
                            } else if !want_on && self.openrgb_running {
                                if let Some(h) = self.openrgb_handle.take() {
                                    h.stop();
                                }
                                self.openrgb_running = false;
                                self.openrgb_status = "未开启".to_owned();
                            }
                        }
                    });
                });
            });
        });
        theme::draw_card_top_highlight(ui.painter(), timeout_resp.response.rect, pal);

        // Animate preview ONLY when lighting tab is active, dynamic mode is selected and window is visible.
        if self.light_cfg.effect.is_dynamic() && !minimized {
            ctx.request_repaint_after(Duration::from_millis(33));
        }

        timeout_resp.response.rect.bottom()
    }
}

fn draw_header(
    ui: &mut egui::Ui,
    icon_tex: &egui::TextureHandle,
    active_tab: ActiveTab,
    status_text: Option<&str>,
    status_tone: StatusTone,
    dark_mode: bool,
    pal: theme::Palette,
) -> (Option<ActiveTab>, bool) {
    let mut picked_tab = None;
    let mut toggle_theme = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add(
            egui::Image::new(icon_tex)
                .fit_to_exact_size(egui::vec2(22.0, 22.0))
                .corner_radius(egui::CornerRadius::same(5)),
        );
        ui.add(egui::Label::new(
            egui::RichText::new("G-Box")
                .font(egui::FontId::proportional(16.5))
                .color(pal.text)
                .strong(),
        ));
        // Version pill
        let ver_txt = format!("v{}", env!("CARGO_PKG_VERSION"));
        let v_galley = ui
            .painter()
            .layout_no_wrap(ver_txt, egui::FontId::proportional(10.0), pal.muted);
        let (vrect, _) = ui.allocate_exact_size(
            egui::vec2(v_galley.size().x + 12.0, 18.0),
            egui::Sense::hover(),
        );
        ui.painter()
            .rect_filled(vrect, egui::CornerRadius::same(9), pal.panel);
        ui.painter().rect_stroke(
            vrect,
            egui::CornerRadius::same(9),
            egui::Stroke::new(1.0_f32, pal.line),
            egui::StrokeKind::Inside,
        );
        ui.painter().galley(
            egui::pos2(vrect.min.x + 6.0, vrect.center().y - v_galley.size().y * 0.5),
            v_galley,
            pal.muted,
        );

        ui.add_space(18.0);
        let cur_idx = if active_tab == ActiveTab::Monitor { 0 } else { 1 };
        if let Some(i) = widgets::top_tab_bar(ui, cur_idx, pal) {
            picked_tab = Some(if i == 0 {
                ActiveTab::Monitor
            } else {
                ActiveTab::Lighting
            });
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            if widgets::theme_icon_button(ui, dark_mode, pal) {
                toggle_theme = true;
            }
            let default_status = if active_tab == ActiveTab::Monitor {
                "采样正常"
            } else {
                "灯光就绪"
            };
            let (pill_txt, dot_color, border_color, txt_color) = match status_text {
                Some(s) => {
                    let c = match status_tone {
                        StatusTone::Normal => pal.gpu,
                        StatusTone::Accent => pal.accent,
                        StatusTone::GMode => pal.g_mode,
                        StatusTone::Warn => pal.warn,
                    };
                    (s, c, c, pal.text)
                }
                None => (default_status, pal.gpu, pal.line, pal.faint),
            };
            let galley = ui.painter().layout_no_wrap(
                pill_txt.to_owned(),
                egui::FontId::proportional(10.5),
                txt_color,
            );
            let max_w = 175.0f32;
            let pw = (6.0 + 10.0 + 6.0 + galley.size().x + 10.0).min(max_w);
            let (prect, _) =
                ui.allocate_exact_size(egui::vec2(pw, 24.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(prect, egui::CornerRadius::same(12), pal.panel);
            ui.painter().rect_stroke(
                prect,
                egui::CornerRadius::same(12),
                egui::Stroke::new(1.0_f32, border_color),
                egui::StrokeKind::Inside,
            );
            ui.painter()
                .circle_filled(egui::pos2(prect.min.x + 11.0, prect.center().y), 3.0, dot_color);
            ui.painter().galley(
                egui::pos2(prect.min.x + 20.0, prect.center().y - galley.size().y * 0.5),
                galley,
                txt_color,
            );
        });
    });
    (picked_tab, toggle_theme)
}

fn draw_cooling_pod(
    ui: &mut egui::Ui,
    title: &str,
    color: egui::Color32,
    color_soft: egui::Color32,
    history: &VecDeque<(f64, f32)>,
    rpm: Option<u32>,
    fan_speed: &mut u32,
    pal: theme::Palette,
) -> (Option<u32>, bool, bool) {
    let resp = theme::card_frame(pal).show(ui, |ui| {
        fill_card_width(ui);
        ui.spacing_mut().item_spacing.y = 4.0;
        let latest = history.back().map(|(_, v)| *v);
        let peak = peak_temp(history);

        // Top row: chip label + 30pt temperature + peak | 56×56 circular RPM gauge
        ui.horizontal(|ui| {
            ui.set_height(56.0);
            ui.vertical(|ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (dr, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
                    ui.painter().circle_filled(dr.center(), 3.5, color);
                    ui.add(egui::Label::new(
                        egui::RichText::new(title)
                            .font(egui::FontId::proportional(11.5))
                            .color(pal.muted)
                            .strong(),
                    ));
                });
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let temp_txt = latest
                        .map(|v| format!("{}°", v.round() as i32))
                        .unwrap_or_else(|| "--°".to_owned());
                    let is_hot = latest.map(|v| v >= HOT_TEMP_C).unwrap_or(false);
                    ui.add(egui::Label::new(
                        egui::RichText::new(temp_txt)
                            .font(egui::FontId::proportional(29.0))
                            .color(if is_hot { pal.warn } else { pal.text })
                            .strong(),
                    ));
                    if let Some(pk) = peak {
                        ui.add(egui::Label::new(
                            egui::RichText::new(format!("峰 {}°", pk.round() as i32))
                                .font(egui::FontId::proportional(10.5))
                                .color(pal.faint),
                        ));
                    }
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::fan_gauge(ui, 56.0, rpm, color, pal);
            });
        });

        ui.add_space(4.0);

        // Middle: full-width 64px area trend chart
        let chart_w = ui.available_width();
        widgets::temp_area_chart(ui, chart_w, 64.0, history, color, pal);

        ui.add_space(4.0);
        // Subtle separator line
        let (sep_r, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(sep_r, 0.0, pal.line_soft);
        ui.add_space(5.0);

        // Bottom: integrated fan control bar
        let bar_w = ui.available_width();
        let fan_res = widgets::fan_control_bar(ui, bar_w, *fan_speed, color, color_soft, pal);
        if let Some(v) = fan_res.0 {
            *fan_speed = v;
        }
        fan_res
    });
    theme::draw_card_top_highlight(ui.painter(), resp.response.rect, pal);
    resp.inner
}

impl eframe::App for FanApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages(ctx);

        // Pause background WMI polling while minimized or while user is dragging a slider.
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        self.poll_paused
            .store(minimized || pointer_down, Ordering::Relaxed);

        let pal = if self.dark_mode {
            theme::dark()
        } else {
            theme::light()
        };

        let panel_frame = egui::Frame {
            fill: pal.bg,
            inner_margin: egui::Margin::same(12),
            ..Default::default()
        };

        egui::CentralPanel::default()
            .frame(panel_frame)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(12.0, 10.0);

                // Header
                let (picked_tab, toggle_theme) = draw_header(
                    ui,
                    &self.icon_tex,
                    self.active_tab,
                    self.status_text.as_deref(),
                    self.status_tone,
                    self.dark_mode,
                    pal,
                );
                if let Some(tab) = picked_tab {
                    self.active_tab = tab;
                    if tab == ActiveTab::Lighting && !self.light_available {
                        if let Some(err) = &self.light_error {
                            let e = err.clone();
                            self.set_status(e, StatusTone::Warn);
                        }
                    }
                }
                if toggle_theme {
                    self.dark_mode = !self.dark_mode;
                    let next_pal = if self.dark_mode {
                        theme::dark()
                    } else {
                        theme::light()
                    };
                    theme::apply(ctx, next_pal);
                    self.set_status(
                        if self.dark_mode {
                            "已切换至暗色主题"
                        } else {
                            "已切换至亮色主题"
                        },
                        StatusTone::Normal,
                    );
                }

                let content_bottom = match self.active_tab {
                    ActiveTab::Monitor => {
                        if let Some(err) = &self.init_error {
                            ui.colored_label(pal.warn, format!("初始化失败: {err}"));
                        }

                        // ---- Tier 1: Full-width Hero Performance Mode Deck ----
                let is_gmode = self.selected_mode == ThermalMode::GMode;
                let hero_frame = if is_gmode {
                    theme::card_frame_gmode(pal)
                } else {
                    theme::card_frame_compact(pal)
                };
                let hero_resp = hero_frame.show(ui, |ui| {
                    fill_card_width(ui);
                    let modes: Vec<&str> = ThermalMode::all().iter().map(|m| m.label()).collect();
                    let current = ThermalMode::all()
                        .iter()
                        .position(|m| *m == self.selected_mode)
                        .unwrap_or(1);
                    if let Some(idx) = widgets::hero_mode_bar(ui, &modes, current, pal) {
                        let picked = ThermalMode::all()[idx];
                        self.selected_mode = picked;
                        if picked != ThermalMode::Custom {
                            self.curve_active = false;
                        }
                        let _ = self.awcc_tx.send(AwccCmd::SetMode(picked));
                    }

                    // Compact CPU TCC thermal wall row
                    if self.tcc_supported {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            ui.add(egui::Label::new(
                                egui::RichText::new("温度墙")
                                    .font(egui::FontId::proportional(11.0))
                                    .color(pal.muted),
                            ));
                            let cur_txt = self
                                .tcc_current
                                .map(|v| format!("{v}°C"))
                                .unwrap_or_else(|| "--".to_owned());
                            ui.add(egui::Label::new(
                                egui::RichText::new(cur_txt)
                                    .font(egui::FontId::proportional(11.0))
                                    .color(pal.accent)
                                    .strong(),
                            ));
                            let presets = tcc_presets(self.tcc_max, self.tcc_max_offset);
                            let labels_owned: Vec<String> =
                                presets.iter().map(|v| format!("{v}°")).collect();
                            let labels: Vec<&str> =
                                labels_owned.iter().map(|s| s.as_str()).collect();
                            let cur_idx = self
                                .tcc_current
                                .and_then(|c| presets.iter().position(|&p| p == c))
                                .unwrap_or(presets.len().saturating_sub(1));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.push_id("tcc_pills", |ui| {
                                    if let Some(idx) =
                                        widgets::compact_mode_pills(ui, &labels, cur_idx, pal)
                                    {
                                        let target = presets[idx] as u8;
                                        self.tcc_current = Some(target as u32);
                                        let _ = self.awcc_tx.send(AwccCmd::SetTcc(target));
                                    }
                                });
                            });
                        });
                    }

                    // Full-width custom curve editor drawer
                    if self.selected_mode == ThermalMode::Custom {
                        ui.add_space(6.0);
                        let drawer = egui::Frame {
                            fill: pal.well,
                            stroke: egui::Stroke::new(1.0, pal.well_line),
                            corner_radius: egui::CornerRadius::same(8),
                            inner_margin: egui::Margin::symmetric(10, 9),
                            ..Default::default()
                        };
                        drawer.show(ui, |ui| {
                            fill_card_width(ui);
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(
                                    egui::RichText::new("自定义风扇曲线 · 拖拽节点调整温度与目标转速")
                                        .font(egui::FontId::proportional(11.0))
                                        .color(pal.muted),
                                ));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let coord_txt = self
                                            .curve_hover
                                            .map(|(t, s)| format!("{}° → {}%", t as i32, s as i32))
                                            .unwrap_or_else(|| "悬停节点查看".to_owned());
                                        ui.add(egui::Label::new(
                                            egui::RichText::new(coord_txt)
                                                .font(egui::FontId::proportional(10.5))
                                                .color(pal.accent),
                                        ));
                                    },
                                );
                            });
                            ui.add_space(4.0);
                            let cw = ui.available_width();
                            let (dirty, hover_coord) = widgets::curve_editor(
                                ui,
                                cw,
                                120.0,
                                &mut self.curve_points,
                                pal,
                            );
                            if dirty {
                                self.curve_dirty = true;
                            }
                            self.curve_hover = hover_coord;
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let apply_label = if self.curve_active {
                                    "更新曲线"
                                } else {
                                    "启用曲线"
                                };
                                let can_apply = self.curve_dirty || !self.curve_active;
                                let save_btn = egui::Button::new(
                                    egui::RichText::new(apply_label)
                                        .font(egui::FontId::proportional(11.0))
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(if can_apply { pal.accent } else { pal.track })
                                .corner_radius(6.0);
                                if ui.add_enabled(can_apply, save_btn).clicked() {
                                    self.curve_dirty = false;
                                    self.curve_active = true;
                                    let _ = self.awcc_tx.send(AwccCmd::SetCurve {
                                        enabled: true,
                                        points: self.curve_points.clone(),
                                    });
                                    self.set_status("自定义风扇曲线已启用", StatusTone::Accent);
                                }
                                if ui
                                    .add_enabled(
                                        self.curve_active,
                                        egui::Button::new(
                                            egui::RichText::new("停用曲线")
                                                .font(egui::FontId::proportional(11.0))
                                                .color(if self.curve_active {
                                                    pal.warn
                                                } else {
                                                    pal.faint
                                                }),
                                        )
                                        .fill(pal.panel)
                                        .corner_radius(6.0),
                                    )
                                    .clicked()
                                {
                                    self.curve_active = false;
                                    let _ = self.awcc_tx.send(AwccCmd::SetCurve {
                                        enabled: false,
                                        points: self.curve_points.clone(),
                                    });
                                    let fan_ids: Vec<u32> =
                                        self.fans.iter().map(|(id, _)| *id).collect();
                                    for fid in fan_ids {
                                        let _ = self
                                            .awcc_tx
                                            .send(AwccCmd::ResetFanBoost { fan_id: fid });
                                    }
                                    self.set_status("已停用曲线，还原自动", StatusTone::Normal);
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("重置")
                                                .font(egui::FontId::proportional(11.0))
                                                .color(pal.text),
                                        )
                                        .fill(pal.panel)
                                        .corner_radius(6.0),
                                    )
                                    .clicked()
                                {
                                    self.curve_points = DEFAULT_CURVE.to_vec();
                                    self.curve_dirty = true;
                                    self.set_status("曲线已重置为默认值", StatusTone::Normal);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let (note, nc) = if self.curve_dirty {
                                            ("有未保存更改", pal.warn)
                                        } else if self.curve_active {
                                            ("自动温控中", pal.gpu)
                                        } else {
                                            ("未启用", pal.faint)
                                        };
                                        ui.add(egui::Label::new(
                                            egui::RichText::new(note)
                                                .font(egui::FontId::proportional(10.5))
                                                .color(nc),
                                        ));
                                    },
                                );
                            });
                        });
                    }
                });
                theme::draw_card_top_highlight(ui.painter(), hero_resp.response.rect, pal);

                // ---- Tier 2: Dual CPU / GPU Independent Cooling Pods ----
                ui.columns(2, |cols| {
                    let cpu_fan_id = self.fans.first().map(|(id, _)| *id);
                    let cpu_rpm = self.fans.first().and_then(|(_, r)| *r);
                    let mut cpu_speed = self.fan_speeds.first().copied().unwrap_or(0);
                    let (_, cpu_commit, cpu_reset) = draw_cooling_pod(
                        &mut cols[0],
                        "CPU",
                        pal.accent,
                        pal.accent_soft,
                        &self.cpu_history,
                        cpu_rpm,
                        &mut cpu_speed,
                        pal,
                    );
                    if let Some(s) = self.fan_speeds.first_mut() {
                        *s = cpu_speed;
                    }
                    if let Some(fid) = cpu_fan_id {
                        if cpu_reset {
                            self.curve_active = false;
                            if let Some(s) = self.fan_speeds.first_mut() {
                                *s = 0;
                            }
                            let _ = self.awcc_tx.send(AwccCmd::ResetFanBoost { fan_id: fid });
                        } else if cpu_commit {
                            self.curve_active = false;
                            let _ = self.awcc_tx.send(AwccCmd::SetFanSpeed {
                                fan_id: fid,
                                percent: cpu_speed,
                            });
                        }
                    }

                    let gpu_fan_id = self.fans.get(1).map(|(id, _)| *id);
                    let gpu_rpm = self.fans.get(1).and_then(|(_, r)| *r);
                    let mut gpu_speed = self.fan_speeds.get(1).copied().unwrap_or(0);
                    let (_, gpu_commit, gpu_reset) = draw_cooling_pod(
                        &mut cols[1],
                        "GPU",
                        pal.gpu,
                        pal.gpu_soft,
                        &self.gpu_history,
                        gpu_rpm,
                        &mut gpu_speed,
                        pal,
                    );
                    if let Some(s) = self.fan_speeds.get_mut(1) {
                        *s = gpu_speed;
                    }
                    if let Some(fid) = gpu_fan_id {
                        if gpu_reset {
                            self.curve_active = false;
                            if let Some(s) = self.fan_speeds.get_mut(1) {
                                *s = 0;
                            }
                            let _ = self.awcc_tx.send(AwccCmd::ResetFanBoost { fan_id: fid });
                        } else if gpu_commit {
                            self.curve_active = false;
                            let _ = self.awcc_tx.send(AwccCmd::SetFanSpeed {
                                fan_id: fid,
                                percent: gpu_speed,
                            });
                        }
                    }
                });

                // ---- Tier 3: Full-width Battery Dock ----
                let batt_resp = theme::card_frame(pal).show(ui, |ui| {
                    fill_card_width(ui);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        let (bar, _) =
                            ui.allocate_exact_size(egui::vec2(3.0, 13.0), egui::Sense::hover());
                        ui.painter().rect_filled(bar, 1.5, pal.warn);
                        ui.add(egui::Label::new(
                            egui::RichText::new("电池养护")
                                .font(egui::FontId::proportional(12.5))
                                .color(pal.text)
                                .strong(),
                        ));
                        widgets::mini_battery_pill(ui, self.charge_now, pal);

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let labels: Vec<&str> =
                                ChargeMode::all().iter().map(|m| charge_label(m)).collect();
                            let cur = chargemode_index(
                                self.battery_state.as_ref().map(|s| s.mode.clone()),
                            );
                            if let Some(idx) = widgets::compact_mode_pills(ui, &labels, cur, pal) {
                                let mode = ChargeMode::from_str(ChargeMode::all()[idx]);
                                let _ = self.battery_tx.send(BatteryCmd::SetMode(mode));
                            }
                        });
                    });

                    ui.add_space(6.0);

                    if let Some(err) = &self.battery_error {
                        ui.colored_label(pal.warn, format!("电池接口: {err}"));
                    } else if self.battery_state.is_some() {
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
                    } else if self.battery_loading {
                        ui.add_space(10.0);
                        ui.add(egui::Label::new(
                            egui::RichText::new("正在读取电池阈值…")
                                .font(egui::FontId::proportional(11.0))
                                .color(pal.muted),
                        ));
                        ui.add_space(10.0);
                    }
                });
                theme::draw_card_top_highlight(ui.painter(), batt_resp.response.rect, pal);
                batt_resp.response.rect.bottom()
                    }
                    ActiveTab::Lighting => self.draw_lighting_page(ui, ctx, minimized, pal),
                };

                // Fit fixed window height to actual rendered bottom edge + 12pt margin.
                let want_h = (content_bottom + 12.0).ceil().clamp(380.0, 780.0);
                if (want_h - self.viewport_h).abs() >= 2.0 {
                    let old = self.viewport_h;
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                        WIN_W,
                        old.min(want_h),
                    )));
                    ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(
                        WIN_W,
                        old.max(want_h),
                    )));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        WIN_W, want_h,
                    )));
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                        WIN_W, want_h,
                    )));
                    ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(
                        WIN_W, want_h,
                    )));
                    self.viewport_h = want_h;
                }
            });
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

/// Embedded 39KB subset of Microsoft YaHei.
/// Generated by tools/build_font_subset.py — re-run after adding new Chinese text.
fn install_chinese_font(ctx: &egui::Context) {
    static FONT_BYTES: &[u8] = include_bytes!("assets/font_cjk.ttf");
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
    let icon = egui::IconData {
        rgba: ICON_RGBA.to_vec(),
        width: 128,
        height: 128,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([WIN_W, NORMAL_H])
            .with_min_inner_size([WIN_W, NORMAL_H])
            .with_max_inner_size([WIN_W, NORMAL_H])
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
            Ok(Box::new(FanApp::new(&cc.egui_ctx)))
        }),
    )
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn sample_hist(base: f32) -> VecDeque<(f64, f32)> {
        let mut q = VecDeque::with_capacity(32);
        let t0 = now_ms() - 60_000.0;
        for i in 0..30 {
            q.push_back((t0 + i as f64 * 2000.0, base + ((i as f32 * 0.4).sin() * 2.5)));
        }
        q
    }

    fn run_deck(custom: bool, win_h: f32) -> (egui::Rect, egui::Rect, egui::Rect, egui::Rect) {
        let ctx = egui::Context::default();
        install_chinese_font(&ctx);
        theme::apply(&ctx, theme::dark());
        let icon_tex = load_app_icon_texture(&ctx);
        let pal = theme::dark();
        let cpu_h = sample_hist(56.0);
        let gpu_h = sample_hist(46.0);
        let mut points = DEFAULT_CURVE.to_vec();

        let hero_r = std::cell::Cell::new(egui::Rect::NOTHING);
        let left_r = std::cell::Cell::new(egui::Rect::NOTHING);
        let right_r = std::cell::Cell::new(egui::Rect::NOTHING);
        let batt_r = std::cell::Cell::new(egui::Rect::NOTHING);

        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIN_W, win_h),
            )),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            let panel_frame = egui::Frame {
                fill: pal.bg,
                inner_margin: egui::Margin::same(12),
                ..Default::default()
            };
            egui::CentralPanel::default()
                .frame(panel_frame)
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 10.0);
                    let _ = draw_header(
                        &mut *ui,
                        &icon_tex,
                        ActiveTab::Monitor,
                        None,
                        StatusTone::Normal,
                        true,
                        pal,
                    );

                    let hr = theme::card_frame_compact(pal).show(ui, |ui| {
                        fill_card_width(ui);
                        widgets::hero_mode_bar(
                            ui,
                            &["静音", "均衡", "性能", "G 模式", "自定义"],
                            if custom { 4 } else { 1 },
                            pal,
                        );
                        if custom {
                            ui.add_space(6.0);
                            egui::Frame {
                                fill: pal.well,
                                stroke: egui::Stroke::new(1.0, pal.well_line),
                                corner_radius: egui::CornerRadius::same(8),
                                inner_margin: egui::Margin::symmetric(10, 9),
                                ..Default::default()
                            }
                            .show(ui, |ui| {
                                fill_card_width(ui);
                                ui.label("自定义风扇曲线 · 拖拽节点调整温度与目标转速");
                                ui.add_space(4.0);
                                let cw = ui.available_width();
                                let _ = widgets::curve_editor(ui, cw, 120.0, &mut points, pal);
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    let _ = ui.button("保存曲线");
                                    let _ = ui.button("重置");
                                });
                            });
                        }
                    });
                    hero_r.set(hr.response.rect);

                    ui.columns(2, |cols| {
                        let mut s0 = 0u32;
                        let mut s1 = 0u32;
                        let lr = cols[0].available_rect_before_wrap();
                        let _ = draw_cooling_pod(
                            &mut cols[0],
                            "CPU",
                            pal.accent,
                            pal.accent_soft,
                            &cpu_h,
                            Some(2140),
                            &mut s0,
                            pal,
                        );
                        left_r.set(egui::Rect::from_min_max(
                            lr.min,
                            egui::pos2(lr.max.x, cols[0].min_rect().max.y),
                        ));
                        let rr = cols[1].available_rect_before_wrap();
                        let _ = draw_cooling_pod(
                            &mut cols[1],
                            "GPU",
                            pal.gpu,
                            pal.gpu_soft,
                            &gpu_h,
                            Some(1980),
                            &mut s1,
                            pal,
                        );
                        right_r.set(egui::Rect::from_min_max(
                            rr.min,
                            egui::pos2(rr.max.x, cols[1].min_rect().max.y),
                        ));
                    });

                    let br = theme::card_frame(pal).show(ui, |ui| {
                        fill_card_width(ui);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            ui.label("电池养护");
                            widgets::mini_battery_pill(ui, Some(79), pal);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                widgets::compact_mode_pills(
                                    ui,
                                    &["自适应", "标准", "快充", "插电", "自定义"],
                                    4,
                                    pal,
                                );
                            });
                        });
                        ui.add_space(6.0);
                        let w = ui.available_width();
                        widgets::charge_scale(ui, w, 50, 80, Some(79), pal);
                    });
                    batt_r.set(br.response.rect);
                });
        });

        (hero_r.get(), left_r.get(), right_r.get(), batt_r.get())
    }

    #[test]
    fn probe_three_tier_layout() {
        let (hero, left, right, batt) = run_deck(false, NORMAL_H);
        println!(
            "NORMAL ({}x{}): hero={:?} | left={:?} w={} | right={:?} w={} | batt={:?} bottom_margin={}",
            WIN_W,
            NORMAL_H,
            hero,
            left,
            left.width(),
            right,
            right.width(),
            batt,
            NORMAL_H - batt.bottom()
        );
        assert!((hero.left() - 12.0).abs() < 1.0, "hero left margin");
        assert!((WIN_W - hero.right() - 12.0).abs() < 1.0, "hero right margin");
        assert!((left.width() - right.width()).abs() < 1.0, "pod widths differ");
        assert!((batt.left() - 12.0).abs() < 1.0, "batt left margin");
        assert!((WIN_W - batt.right() - 12.0).abs() < 1.0, "batt right margin");
        assert!(
            NORMAL_H - batt.bottom() >= 8.0,
            "normal bottom overflow: bottom={} h={}",
            batt.bottom(),
            NORMAL_H
        );
    }

    #[test]
    fn probe_custom_height() {
        let (_hero, _left, _right, batt) = run_deck(true, CUSTOM_H);
        println!(
            "CUSTOM ({}x{}): batt={:?} bottom_margin={}",
            WIN_W,
            CUSTOM_H,
            batt,
            CUSTOM_H - batt.bottom()
        );
        assert!(
            CUSTOM_H - batt.bottom() >= 8.0,
            "custom bottom overflow: bottom={} h={}",
            batt.bottom(),
            CUSTOM_H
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
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WIN_W, 400.0));

        let step =
            |events: Vec<egui::Event>, start: i32, stop: i32, log: &mut Vec<(i32, i32, bool)>| {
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
                                egui::vec2(560.0, 50.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    let (s, e, c) =
                                        widgets::charge_scale(ui, 560.0, start, stop, Some(79), pal);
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
        let sx = r.min.x + 4.0 + (r.width() - 8.0) * 0.5;
        let y = r.min.y + 25.0;
        let press = egui::Event::PointerButton {
            pos: egui::pos2(sx, y),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        let (s, e, _) = step(
            vec![egui::Event::PointerMoved(egui::pos2(sx, y)), press],
            start,
            stop,
            &mut log,
        );
        (start, stop) = (s, e);
        let (s, e, _) = step(
            vec![egui::Event::PointerMoved(egui::pos2(sx + 60.0, y))],
            start,
            stop,
            &mut log,
        );
        (start, stop) = (s, e);
        let drag_state = (s, e);
        let release = egui::Event::PointerButton {
            pos: egui::pos2(sx + 60.0, y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        };
        let commit = step(vec![release], start, stop, &mut log);
        assert!(drag_state.0 > 50, "drag did not move start: {drag_state:?}");
        assert!(!log[2].2, "must not commit while still dragging");
        assert!(commit.2, "release should commit: {commit:?}");
        assert_eq!(commit.0, drag_state.0);
    }

    #[test]
    fn fan_curve_interpolation_and_bounds() {
        let pts = [(30.0, 20.0), (60.0, 50.0), (90.0, 100.0)];
        assert_eq!(eval_fan_curve(10.0, &pts), 20);
        assert_eq!(eval_fan_curve(30.0, &pts), 20);
        assert_eq!(eval_fan_curve(45.0, &pts), 35);
        assert_eq!(eval_fan_curve(60.0, &pts), 50);
        assert_eq!(eval_fan_curve(75.0, &pts), 75);
        assert_eq!(eval_fan_curve(105.0, &pts), 100);
        // Unsorted input should behave identically
        let unsorted = [(90.0, 100.0), (30.0, 20.0), (60.0, 50.0)];
        assert_eq!(eval_fan_curve(45.0, &unsorted), 35);
        assert_eq!(eval_fan_curve(50.0, &[]), 0);
    }

    #[test]
    fn tcc_presets_evenly_spaced() {
        assert_eq!(tcc_presets(100, 15), vec![85, 90, 95, 100]);
        assert_eq!(tcc_presets(100, 0), vec![100]);
    }

    #[test]
    fn custom_color_presets_roundtrip_and_dedup() {
        let path = std::env::temp_dir().join("gbox_test_presets.json");
        let _ = std::fs::remove_file(&path);

        let mut colors = Vec::new();
        assert!(add_custom_preset(&mut colors, [1, 2, 3]).is_ok());
        assert!(add_custom_preset(&mut colors, [1, 2, 3]).is_err()); // dedup
        for i in 1..MAX_CUSTOM_PRESETS {
            assert!(add_custom_preset(&mut colors, [i as u8, 20, 30]).is_ok());
        }
        assert!(add_custom_preset(&mut colors, [200, 200, 200]).is_err()); // cap = 8
        assert_eq!(colors.len(), MAX_CUSTOM_PRESETS);

        save_custom_presets_to(&path, &colors).expect("save presets");
        let loaded = load_custom_presets_from(&path);
        assert_eq!(loaded, colors);

        let mut trimmed = loaded;
        trimmed.remove(0);
        save_custom_presets_to(&path, &trimmed).expect("save after delete");
        assert_eq!(load_custom_presets_from(&path), trimmed);

        let _ = std::fs::remove_file(&path);
    }
}
