#![windows_subsystem = "windows"]

mod wmi_ctrl;

use eframe::egui;
use std::time::{Duration, Instant};
use wmi_ctrl::{AwccController, ThermalMode};

struct FanApp {
    ctrl: Option<AwccController>,
    init_error: Option<String>,
    last_refresh: Instant,
    temps: Vec<(u32, Option<u32>)>,
    fans: Vec<(u32, Option<u32>, Option<u32>)>, // id, rpm, percent
    selected_mode: ThermalMode,
    mode_status: Option<String>,
    fan_speeds: Vec<u32>,
}

impl FanApp {
    fn new() -> Self {
        let (ctrl, init_error) = match AwccController::new() {
            Ok(c) => (Some(c), None),
            Err(e) => (None, Some(e)),
        };
        let mut app = FanApp {
            ctrl,
            init_error,
            last_refresh: Instant::now() - Duration::from_secs(10),
            temps: Vec::new(),
            fans: Vec::new(),
            selected_mode: ThermalMode::Balanced,
            mode_status: None,
            fan_speeds: Vec::new(),
        };
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        if let Some(ctrl) = &self.ctrl {
            self.temps = ctrl
                .info
                .sensor_ids
                .iter()
                .map(|id| (*id, ctrl.sensor_temperature(*id)))
                .collect();
            self.fans = ctrl
                .info
                .fan_ids
                .iter()
                .map(|id| (*id, ctrl.fan_rpm(*id), ctrl.fan_rpm_percent(*id)))
                .collect();
            if self.fan_speeds.len() != self.fans.len() {
                self.fan_speeds = vec![0; self.fans.len()];
            }
        }
        self.last_refresh = Instant::now();
    }
}

impl eframe::App for FanApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.last_refresh.elapsed() >= Duration::from_secs(2) {
            self.refresh();
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Alienware 风扇控制");
            ui.separator();

            if let Some(err) = &self.init_error {
                ui.colored_label(egui::Color32::RED, format!("初始化失败: {err}"));
                ui.label("请以管理员身份运行，并确认机型支持 AWCC WMI 接口。");
                return;
            }

            ui.horizontal(|ui| {
                if ui.button("刷新").clicked() {
                    self.refresh();
                }
                ui.label(format!(
                    "风扇 {} / 传感器 {} / 电源模式 {}",
                    self.fans.len(),
                    self.temps.len(),
                    self.ctrl
                        .as_ref()
                        .map(|c| c.info.power_modes.len())
                        .unwrap_or(0)
                ));
            });
            if let Some(ctrl) = &self.ctrl {
                ui.label(format!(
                    "探测: System ID=0x{:02X} | G-Mode={} | TCC={} | XMP={}",
                    ctrl.info.system_id,
                    yes_no(ctrl.info.is_gmode),
                    yes_no(ctrl.info.is_tcc),
                    yes_no(ctrl.info.is_xmp)
                ));
                ui.label(format!(
                    "模式表: {} | 当前电源码: 0x{:02X}",
                    if ctrl.ustt { "USTT" } else { "标准" },
                    ctrl.get_power_raw().unwrap_or(0)
                ));
            }

            ui.separator();
            ui.label("电源模式:");
            ui.horizontal_wrapped(|ui| {
                for mode in ThermalMode::all() {
                    let selected = self.selected_mode == *mode;
                    if ui.selectable_label(selected, mode.label()).clicked() {
                        self.selected_mode = *mode;
                        if let Some(ctrl) = &self.ctrl {
                            let ok = ctrl.set_mode(*mode);
                            self.mode_status = Some(if ok {
                                format!("已切换到: {}", mode.label())
                            } else {
                                format!(
                                    "切换失败: {}（可能需要管理员权限或机型不支持）",
                                    mode.label()
                                )
                            });
                        }
                    }
                }
            });
            if let Some(status) = &self.mode_status {
                ui.label(status);
            }

            ui.separator();
            ui.label("温度传感器:");
            egui::Grid::new("temps")
                .num_columns(2)
                .striped(true)
                .show(ui, |ui| {
                    for (id, temp) in &self.temps {
                        ui.label(format!("传感器 {id}"));
                        ui.label(match temp {
                            Some(t) => format!("{t} °C"),
                            None => "—".to_string(),
                        });
                        ui.end_row();
                    }
                });

            ui.separator();
            ui.label("风扇:");
            for (i, (id, rpm, percent)) in self.fans.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "风扇 {id}: {} RPM / {}%",
                        rpm.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                        percent.map(|v| v.to_string()).unwrap_or_else(|| "—".into())
                    ));
                });
                ui.horizontal(|ui| {
                    ui.label("手动调速:");
                    ui.add(egui::Slider::new(&mut self.fan_speeds[i], 0..=100).suffix("%"));
                    if ui.button("应用").clicked() {
                        if let Some(ctrl) = &self.ctrl {
                            let speed = self.fan_speeds[i];
                            let ok = ctrl.set_fan_speed(*id, speed);
                            self.mode_status = Some(if ok {
                                format!("风扇 {id} 调速到 {speed}% 已下发")
                            } else {
                                format!("风扇 {id} 调速失败（可能需要 Custom 模式或管理员权限）")
                            });
                        }
                    }
                });
            }

            ui.separator();
            ui.label("高级控制（来自 AlienFan SDK）:");
            ui.horizontal(|ui| {
                ui.label("当前电源码:");
                ui.label(
                    self.ctrl
                        .as_ref()
                        .and_then(|c| c.get_power_raw())
                        .map(|v| format!("0x{v:02X}"))
                        .unwrap_or_else(|| "—".into()),
                );
            });
            ui.horizontal(|ui| {
                ui.label("TCC (CPU 降压):");
                ui.label(
                    self.ctrl
                        .as_ref()
                        .and_then(|c| c.tcc())
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "不支持".into()),
                );
                if ui.button("读取 TCC").clicked() {
                    self.last_refresh = Instant::now() - Duration::from_secs(10);
                }
            });
            ui.horizontal(|ui| {
                ui.label("XMP (内存配置):");
                ui.label(
                    self.ctrl
                        .as_ref()
                        .and_then(|c| c.xmp())
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "不支持".into()),
                );
            });
            for (id, _) in self.fans.iter().enumerate() {
                let fan_id = self.fans[id].0;
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "风扇 {fan_id} 加速档: {}",
                        self.ctrl
                            .as_ref()
                            .and_then(|c| c.fan_boost(fan_id))
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "—".into())
                    ));
                    ui.label(format!(
                        "最大 {} RPM",
                        self.ctrl
                            .as_ref()
                            .and_then(|c| c.max_rpm(fan_id))
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "—".into())
                    ));
                });
            }

            ui.separator();
            ui.label("说明: 基于 AWCC WMI 接口，与 Alienware Command Center 使用同一通道。");
            ui.label("核心功能对照 tcc-g15；高级功能对照 alien-tools AlienFan SDK。");
            ui.label("手动调速通常需先切到「自定义」模式才生效。");
        });

        ctx.request_repaint_after(Duration::from_secs(2));
    }
}

fn yes_no(v: bool) -> &'static str {
    if v {
        "支持"
    } else {
        "不支持"
    }
}

/// egui's built-in font has no CJK glyphs -> tofu boxes.
/// Load Microsoft YaHei from the Windows system font dir at runtime (no embedding).
fn install_chinese_font(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyhbd.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ];
    let path = candidates.iter().find(|p| std::path::Path::new(p).exists());
    let Some(path) = path else { return };
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };

    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cjk".to_owned(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
    );
    if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        f.insert(0, "cjk".to_owned());
    }
    if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        f.insert(0, "cjk".to_owned());
    }
    ctx.set_fonts(fonts);
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([560.0, 720.0])
            .with_title("Alienware 风扇控制"),
        ..Default::default()
    };
    eframe::run_native(
        "Alienware 风扇控制",
        options,
        Box::new(|cc| {
            install_chinese_font(&cc.egui_ctx);
            Ok(Box::new(FanApp::new()))
        }),
    )
}
