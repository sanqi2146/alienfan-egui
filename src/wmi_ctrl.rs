//! AWCC WMI control layer.
//! Ported from tcc-g15 (AlexIII/tcc-g15) AWCCWmiWrapper.py + AWCCThermal.py.
//! Protocol doc: https://github.com/AlexIII/tcc-g15/blob/master/WMI-AWCC-doc.md

use serde::{Deserialize, Serialize};
use wmi::WMIConnection;

const SENSOR_ID_FIRST: u32 = 0x01;
const SENSOR_ID_LAST: u32 = 0x30;
const FAN_ID_FIRST: u32 = 0x31;
const FAN_ID_LAST: u32 = 0x63;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThermalMode {
    Custom,
    Quiet,
    Balanced,
    Performance,
    FullSpeed,
    GMode,
}

impl ThermalMode {
    pub fn code(self) -> u32 {
        match self {
            ThermalMode::Custom => 0,
            ThermalMode::Quiet => 150,
            ThermalMode::Balanced => 151,
            ThermalMode::Performance => 152,
            ThermalMode::FullSpeed => 153,
            ThermalMode::GMode => 171,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ThermalMode::Custom => "自定义",
            ThermalMode::Quiet => "静音",
            ThermalMode::Balanced => "均衡",
            ThermalMode::Performance => "性能",
            ThermalMode::FullSpeed => "全速",
            ThermalMode::GMode => "G 模式",
        }
    }
    pub fn all() -> &'static [ThermalMode] {
        &[
            ThermalMode::Quiet,
            ThermalMode::Balanced,
            ThermalMode::Performance,
            ThermalMode::FullSpeed,
            ThermalMode::GMode,
            ThermalMode::Custom,
        ]
    }
}

#[derive(Deserialize, Debug)]
struct AwccInstance {
    #[serde(rename = "__Path")]
    path: String,
}

#[derive(Serialize, Debug)]
struct InArg {
    arg2: u32,
}

#[derive(Deserialize, Debug)]
struct OutArg {
    argr: u32,
}

pub struct AwccController {
    con: WMIConnection,
    instance_path: String,
    pub fan_ids: Vec<u32>,
    pub sensor_ids: Vec<u32>,
}

impl AwccController {
    pub fn new() -> Result<Self, String> {
        let con = WMIConnection::with_namespace_path("root\\WMI")
            .map_err(|e| format!("连接 root\\WMI 失败: {e}"))?;

        let instances: Vec<AwccInstance> = con
            .query()
            .map_err(|e| format!("查询 AWCCWmiMethodFunction 失败: {e}"))?;
        let path = instances
            .first()
            .map(|i| i.path.clone())
            .ok_or_else(|| "未找到 AWCCWmiMethodFunction 实例（可能机型不支持或需管理员权限）".to_string())?;

        let mut ctrl = AwccController {
            con,
            instance_path: path,
            fan_ids: Vec::new(),
            sensor_ids: Vec::new(),
        };

        // Discover fans and their related sensors (same as tcc-g15).
        let mut fan_sensor_pairs: Vec<(u32, Vec<u32>)> = Vec::new();
        for fan in FAN_ID_FIRST..=FAN_ID_LAST {
            if let Some(count) = ctrl.get_fan_related_sensors_count(fan) {
                if count > 0 {
                    let ids: Vec<u32> = (0..count)
                        .filter_map(|i| ctrl.get_fan_related_sensor(fan, i))
                        .collect();
                    fan_sensor_pairs.push((fan, ids));
                }
            }
        }
        ctrl.fan_ids = fan_sensor_pairs.iter().map(|(f, _)| *f).collect();
        let mut seen = std::collections::HashSet::new();
        for (_, ids) in &fan_sensor_pairs {
            for id in ids {
                if seen.insert(*id) {
                    ctrl.sensor_ids.push(*id);
                }
            }
        }
        Ok(ctrl)
    }

    fn call(&self, method: &str, arg: u32) -> Option<u32> {
        let input = InArg { arg2: arg };
        match self.con.exec_instance_method::<AwccInstance, OutArg>(&self.instance_path, method, input) {
            Ok(out) => {
                if out.argr == 0xFFFFFFFF || out.argr == u32::MAX {
                    None
                } else {
                    Some(out.argr)
                }
            }
            Err(_) => None,
        }
    }

    // --- Thermal_Information ---
    pub fn sensor_temperature(&self, sensor_id: u32) -> Option<u32> {
        if !(SENSOR_ID_FIRST..=SENSOR_ID_LAST).contains(&sensor_id) {
            return None;
        }
        self.call("Thermal_Information", ((sensor_id & 0xFF) << 8) | 4)
    }

    pub fn fan_rpm(&self, fan_id: u32) -> Option<u32> {
        if !(FAN_ID_FIRST..=FAN_ID_LAST).contains(&fan_id) {
            return None;
        }
        self.call("Thermal_Information", ((fan_id & 0xFF) << 8) | 5)
    }

    pub fn fan_rpm_percent(&self, fan_id: u32) -> Option<u32> {
        if !(FAN_ID_FIRST..=FAN_ID_LAST).contains(&fan_id) {
            return None;
        }
        self.call("Thermal_Information", ((fan_id & 0xFF) << 8) | 6)
    }

    // --- GetFanSensors ---
    fn get_fan_related_sensors_count(&self, fan_id: u32) -> Option<u32> {
        if !(FAN_ID_FIRST..=FAN_ID_LAST).contains(&fan_id) {
            return None;
        }
        self.call("GetFanSensors", ((fan_id & 0xFF) << 8) | 1)
    }

    fn get_fan_related_sensor(&self, fan_id: u32, index: u32) -> Option<u32> {
        if !(FAN_ID_FIRST..=FAN_ID_LAST).contains(&fan_id) {
            return None;
        }
        self.call(
            "GetFanSensors",
            ((index & 0xFF) << 16) | ((fan_id & 0xFF) << 8) | 2,
        )
    }

    // --- Thermal_Control ---
    pub fn set_mode(&self, mode: ThermalMode) -> bool {
        let arg = ((mode.code() & 0xFF) << 8) | 1;
        matches!(self.call("Thermal_Control", arg), Some(0))
    }

    pub fn set_fan_speed(&self, fan_id: u32, percent: u32) -> bool {
        if !(FAN_ID_FIRST..=FAN_ID_LAST).contains(&fan_id) {
            return false;
        }
        let p = percent.min(0xFF);
        let arg = ((p & 0xFF) << 16) | ((fan_id & 0xFF) << 8) | 2;
        matches!(self.call("Thermal_Control", arg), Some(0))
    }

    // --- Game Shift (G-Mode toggle) ---
    pub fn game_shift(&self, set: bool) -> Option<u32> {
        self.call("GameShiftStatus", if set { 0x01 } else { 0x02 })
    }

    // ===== alien-tools (AlienFan SDK v2) additions =====
    // These use a different encoding: arg2 = sub | (arg1<<8) | (arg2<<16)
    // via the ALIENFAN_INTERFACE union, dispatched through
    // Thermal_Information / Thermal_Control / TccControl / MemoryOCControl.
    fn dev_call(&self, method: &str, sub: u8, arg1: u8, arg2: u8) -> Option<u32> {
        let packed = (sub as u32) | ((arg1 as u32) << 8) | ((arg2 as u32) << 16);
        self.call(method, packed)
    }

    /// Get raw power-mode code (e.g. 0x97 balanced / 0x99 performance / 0xAB G-Mode).
    pub fn get_power_raw(&self) -> Option<u32> {
        self.dev_call("Thermal_Information", 0x0b, 0, 0)
    }

    /// Get fan boost level (0-255) — alien-tools dev_control 0x0c.
    pub fn fan_boost(&self, fan_id: u32) -> Option<u32> {
        self.dev_call("Thermal_Information", 0x0c, fan_id as u8, 0)
    }

    /// Set fan boost level (0-255) — alien-tools dev_control 0x02.
    pub fn set_fan_boost(&self, fan_id: u32, boost: u8) -> bool {
        matches!(
            self.dev_call("Thermal_Control", 0x02, fan_id as u8, boost),
            Some(v) if v >= 0
        )
    }

    /// Get max RPM for a fan — alien-tools dev_control 0x09.
    pub fn max_rpm(&self, fan_id: u32) -> Option<u32> {
        self.dev_call("Thermal_Information", 0x09, fan_id as u8, 0)
    }

    /// Get TCC value (CPU undervolt) — alien-tools: maxTCC - currentOffset.
    pub fn tcc(&self) -> Option<u32> {
        let max = self.dev_call("TccControl", 0x01, 0, 0)?;
        let offset = self.dev_call("TccControl", 0x03, 0, 0)?;
        max.checked_sub(offset)
    }

    /// Set TCC value — alien-tools: setOffset(maxTCC - tccValue).
    pub fn set_tcc(&self, tcc: u8) -> bool {
        let max = match self.dev_call("TccControl", 0x01, 0, 0) {
            Some(v) => v,
            None => return false,
        };
        let offset = max.saturating_sub(tcc as u32);
        matches!(
            self.dev_call("TccControl", 0x04, offset as u8, 0),
            Some(_)
        )
    }

    /// Get XMP (memory profile) — alien-tools dev_control 0x02 on MemoryOCControl.
    pub fn xmp(&self) -> Option<u32> {
        self.dev_call("MemoryOCControl", 0x02, 0, 0)
    }

    /// Set XMP — alien-tools dev_control 0x03.
    pub fn set_xmp(&self, value: u8) -> bool {
        matches!(
            self.dev_call("MemoryOCControl", 0x03, value, 0),
            Some(_)
        )
    }
}
