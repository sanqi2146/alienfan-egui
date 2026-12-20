//! AWCC WMI control layer.
//! Ported from BOTH references (user requested cross-check):
//!   - tcc-g15 (AlexIII/tcc-g15): AWCCWmiWrapper.py, AWCCThermal.py
//!   - alien-tools AlienFan SDK v2 (T-Troll/alien-tools): alienfan-SDK.cpp / alienfan-controls.h
//!
//! IMPORTANT: dispatch is by `com` (function index) via two tables, NOT by sub value.
//!   sub   = DEV_CONTROLS[com]              (byte packed into arg2 low byte)
//!   method = COMMAND_LIST[FUNCTION_ID[sysType][com]]
//! The same sub value (e.g. 2) maps to 5 different methods depending on com.
//!
//! Protocol doc: https://github.com/AlexIII/tcc-g15/blob/master/WMI-AWCC-doc.md

use serde::{Deserialize, Serialize};
use wmi::WMIConnection;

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
    /// Standard (non-USTT) mode codes from tcc-g15 doc.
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
    /// USTT mode codes from tcc-g15 doc (0xA0..0xA5).
    pub fn ustt_code(self) -> u32 {
        match self {
            ThermalMode::Custom => 0,
            ThermalMode::Balanced => 160,    // USTT_Balanced 0xA0
            ThermalMode::Performance => 161, // USTT_Performance 0xA1
            ThermalMode::FullSpeed => 164,   // USTT_FullSpeed 0xA4
            ThermalMode::Quiet => 163,       // USTT_Quiet 0xA3
            ThermalMode::GMode => 171,
        }
    }
    /// Reverse-map a raw power code to the mode, using the correct code table.
    pub fn from_code(code: u32, ustt: bool) -> Option<Self> {
        let table: &[(ThermalMode, u32)] = if ustt {
            &[
                (ThermalMode::Custom, 0),
                (ThermalMode::Balanced, 160),
                (ThermalMode::Performance, 161),
                (ThermalMode::FullSpeed, 164),
                (ThermalMode::Quiet, 163),
                (ThermalMode::GMode, 171),
            ]
        } else {
            &[
                (ThermalMode::Custom, 0),
                (ThermalMode::Quiet, 150),
                (ThermalMode::Balanced, 151),
                (ThermalMode::Performance, 152),
                (ThermalMode::FullSpeed, 153),
                (ThermalMode::GMode, 171),
            ]
        };
        table.iter().find(|(_, c)| *c == code).map(|(m, _)| *m)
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

/// wmi crate's query::<T>() uses the Rust struct name as the WMI class name.
#[derive(Deserialize, Debug)]
#[serde(rename = "AWCCWmiMethodFunction")]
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

// ===== Exact tables from alienfan-controls.h (verbatim) =====
const DEV_CONTROLS: [u8; 19] = [
    3,    // 0  getPowerID
    5,    // 1  getFanRPM
    6,    // 2  getFanPercent
    0x0c, // 3  getFanBoost
    4,    // 4  getTemp
    0x0b, // 5  getPowerMode
    2,    // 6  setFanBoost
    1,    // 7  setPowerMode
    2,    // 8  getGMode
    1,    // 9  setGMode
    2,    // 10 getSysID
    2,    // 11 getFanSensor
    9,    // 12 getMaxRPM
    1,    // 13 getMaxTCC
    2,    // 14 getMaxOffset
    3,    // 15 getCurrentOffset
    4,    // 16 setOffset
    2,    // 17 getXMP
    3,    // 18 setXMP
];

const COM_GET_POWER_ID: usize = 0;
const COM_GET_FAN_RPM: usize = 1;
const COM_GET_FAN_PERCENT: usize = 2;
const COM_GET_BOOST: usize = 3;
const COM_GET_TEMP: usize = 4;
const COM_GET_POWER: usize = 5;
const COM_SET_BOOST: usize = 6;
const COM_SET_POWER: usize = 7;
const COM_SET_GMODE: usize = 9;
const COM_GET_SYSID: usize = 10;
const COM_GET_MAX_TCC: usize = 13;
const COM_GET_MAX_OFFSET: usize = 14;
const COM_GET_CUR_OFFSET: usize = 15;
const COM_SET_OFFSET: usize = 16;
const COM_GET_XMP: usize = 17;
const COM_SET_XMP: usize = 18;

const CMD_THERMAL_INFO: &str = "Thermal_Information";
const CMD_THERMAL_CTRL: &str = "Thermal_Control";
const CMD_GAMESHIFT: &str = "GameShiftStatus";
const CMD_GET_FAN_SENSORS: &str = "GetFanSensors";
const CMD_GET_THERMAL_INFO2: &str = "GetThermalInfo2";
const CMD_SET_THERMAL_CTRL2: &str = "SetThermalControl2";
const CMD_TCC_CONTROL: &str = "TccControl";
const CMD_MEMORY_OC: &str = "MemoryOCControl";

const FUNCTION_ID_V0: [u8; 19] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 0, 3, 0, 6, 6, 6, 6, 7, 7];
const FUNCTION_ID_V1: [u8; 19] = [4, 4, 4, 4, 4, 4, 5, 5, 2, 2, 4, 3, 4, 6, 6, 6, 6, 7, 7];
const COMMAND_LIST: [&str; 8] = [
    CMD_THERMAL_INFO,
    CMD_THERMAL_CTRL,
    CMD_GAMESHIFT,
    CMD_GET_FAN_SENSORS,
    CMD_GET_THERMAL_INFO2,
    CMD_SET_THERMAL_CTRL2,
    CMD_TCC_CONTROL,
    CMD_MEMORY_OC,
];

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub fan_ids: Vec<u32>,
    pub sensor_ids: Vec<u32>,
    pub power_modes: Vec<u32>,
    pub is_gmode: bool,
    pub is_tcc: bool,
    pub is_xmp: bool,
    pub max_tcc: u32,
    pub max_offset: u32,
    pub system_id: u32,
}

pub struct AwccController {
    con: WMIConnection,
    instance_path: String,
    sys_type: usize,
    pub info: DeviceInfo,
    /// Detected USTT machine (current power code 0xA0-0xA5).
    pub ustt: bool,
}

impl AwccController {
    pub fn new() -> Result<Self, String> {
        let con = WMIConnection::with_namespace_path("root\\WMI")
            .map_err(|e| format!("连接 root\\WMI 失败: {e}"))?;

        let class_obj = con
            .get_object("AWCCWmiMethodFunction")
            .map_err(|e| format!("获取 AWCCWmiMethodFunction 类失败: {e}"))?;

        // Detect sysType: try V0 first (GetMethod on commandList[0]=Thermal_Information).
        let sys_type = if class_obj.get_method(CMD_THERMAL_INFO).is_ok() {
            0
        } else if class_obj.get_method(CMD_GET_THERMAL_INFO2).is_ok() {
            1
        } else {
            return Err("未找到 Thermal_Information 或 GetThermalInfo2 方法".to_string());
        };

        let instances: Vec<AwccInstance> = con
            .raw_query("SELECT __Path FROM AWCCWmiMethodFunction")
            .map_err(|e| format!("查询 AWCCWmiMethodFunction 实例失败: {e}"))?;
        let path = instances
            .first()
            .map(|i| i.path.clone())
            .ok_or_else(|| "未找到实例（机型不支持或需管理员权限）".to_string())?;

        let is_gmode = class_obj.get_method(CMD_GAMESHIFT).is_ok();
        let is_tcc = class_obj.get_method(CMD_TCC_CONTROL).is_ok();
        let is_xmp = class_obj.get_method(CMD_MEMORY_OC).is_ok();

        let mut ctrl = AwccController {
            con,
            instance_path: path,
            sys_type,
            info: DeviceInfo {
                fan_ids: Vec::new(),
                sensor_ids: Vec::new(),
                power_modes: Vec::new(),
                is_gmode,
                is_tcc,
                is_xmp,
                max_tcc: 0,
                max_offset: 0,
                system_id: 0,
            },
            ustt: false,
        };

        // System ID via com=10 (getSysID), arg1=2 — AlienFan: CallWMIMethod(getSysID, 2)
        if let Some(id) = ctrl.com_call(COM_GET_SYSID, 2, 0) {
            ctrl.info.system_id = id;
        }

        // TCC limits
        if is_tcc {
            if let Some(v) = ctrl.com_call(COM_GET_MAX_TCC, 0, 0) {
                ctrl.info.max_tcc = v;
            }
            if let Some(v) = ctrl.com_call(COM_GET_MAX_OFFSET, 0, 0) {
                ctrl.info.max_offset = v;
            }
        }

        // Detect USTT by reading current power code (com=5).
        if let Some(code) = ctrl.com_call(COM_GET_POWER, 0, 0) {
            ctrl.ustt = (0xA0..=0xA5).contains(&code);
        }

        // Enumerate devices via com=0 (getPowerID), incrementing arg1.
        // func_id < 0xa0 or ==0x132 => fan; 0xa0..0xff => power mode; >=0x100 => sensor.
        let mut index = 0u32;
        loop {
            let func_id = match ctrl.com_call(COM_GET_POWER_ID, index as u8, 0) {
                Some(v) if v > 0 && v != 0xFFFFFFFF => v,
                _ => break,
            };
            let vkind = func_id & 0xff;
            if func_id < 0xa0 || func_id == 0x132 {
                if !ctrl.info.fan_ids.contains(&vkind) {
                    ctrl.info.fan_ids.push(vkind);
                }
            } else if func_id < 0x100 {
                if !ctrl.info.power_modes.contains(&vkind) {
                    ctrl.info.power_modes.push(vkind);
                }
            } else {
                if !ctrl.info.sensor_ids.contains(&vkind) {
                    ctrl.info.sensor_ids.push(vkind);
                }
            }
            index += 1;
            if index > 256 {
                break;
            }
        }

        Ok(ctrl)
    }

    /// Core dispatch: method chosen by com-index tables (not by sub value).
    fn com_call(&self, com: usize, arg1: u8, arg2: u8) -> Option<u32> {
        let sub = DEV_CONTROLS[com];
        let fid = if self.sys_type == 0 {
            FUNCTION_ID_V0[com]
        } else {
            FUNCTION_ID_V1[com]
        };
        let method = COMMAND_LIST[fid as usize];
        let packed = (sub as u32) | ((arg1 as u32) << 8) | ((arg2 as u32) << 16);
        self.call(method, packed)
    }

    fn call(&self, method: &str, packed: u32) -> Option<u32> {
        let input = InArg { arg2: packed };
        match self.con.exec_instance_method::<AwccInstance, OutArg>(
            &self.instance_path,
            method,
            input,
        ) {
            // Firmware returns negative-on-error as u32 (0xFFFFFFFF=-1, 0xFFFFFFFE=-2, ...).
            // Filter anything that looks like a negative signed int.
            Ok(out) if (out.argr as i32) >= 0 => Some(out.argr),
            _ => None,
        }
    }

    // --- Readings ---
    pub fn sensor_temperature(&self, sensor_id: u32) -> Option<u32> {
        // tcc-g15: sensor ID range 0x01..0x30 (1..48).
        if !(1..=0x30).contains(&sensor_id) {
            return None;
        }
        match self.com_call(COM_GET_TEMP, sensor_id as u8, 0) {
            Some(t) if t <= 150 => Some(t),
            _ => None,
        }
    }
    pub fn fan_rpm(&self, fan_id: u32) -> Option<u32> {
        // tcc-g15: fan ID range 0x31..0x63 (49..99).
        if !(0x31..=0x63).contains(&fan_id) {
            return None;
        }
        self.com_call(COM_GET_FAN_RPM, fan_id as u8, 0)
    }
    /// Fan speed percentage. Prefer RPM / MaxRPM (always available on this machine);
    /// fall back to the getFanPercent op only if that fails.
    pub fn fan_rpm_percent(&self, fan_id: u32) -> Option<u32> {
        if let (Some(rpm), Some(max)) = (self.fan_rpm(fan_id), self.max_rpm(fan_id)) {
            if max > 0 {
                return Some(((rpm * 100) / max).min(100));
            }
        }
        self.com_call(COM_GET_FAN_PERCENT, fan_id as u8, 0)
    }
    pub fn fan_boost(&self, fan_id: u32) -> Option<u32> {
        self.com_call(COM_GET_BOOST, fan_id as u8, 0)
    }
    pub fn max_rpm(&self, fan_id: u32) -> Option<u32> {
        // com=12 getMaxRPM, but we don't have the constant; use table index 12.
        let sub = DEV_CONTROLS[12];
        let fid = if self.sys_type == 0 {
            FUNCTION_ID_V0[12]
        } else {
            FUNCTION_ID_V1[12]
        };
        let packed = (sub as u32) | ((fan_id as u32 & 0xFF) << 8);
        self.call(COMMAND_LIST[fid as usize], packed)
    }
    pub fn get_power_raw(&self) -> Option<u32> {
        self.com_call(COM_GET_POWER, 0, 0)
    }

    // --- Controls ---
    pub fn set_mode(&self, mode: ThermalMode) -> bool {
        let code = if self.ustt {
            mode.ustt_code()
        } else {
            mode.code()
        };
        // Use com=7 (setPowerMode) via the correct sysType method table.
        // tcc-g15/Sdk: success requires argr == 0, not just any non-error value.
        matches!(self.com_call(COM_SET_POWER, code as u8, 0), Some(0))
    }

    pub fn unlock(&self) -> bool {
        self.set_mode(ThermalMode::Custom)
    }

    pub fn set_fan_boost(&self, fan_id: u32, boost: u8) -> bool {
        // Do NOT call unlock() here: Unlock = SetPower(Custom) resets ALL fans to
        // defaults, which is why adjusting one fan cleared the other.
        // AlienFan calls Unlock() once when enabling manual control, not per fan.
        // Success requires argr == 0 (tcc-g15: SetAddonSpeedPercent checks ==0).
        matches!(self.com_call(COM_SET_BOOST, fan_id as u8, boost), Some(0))
    }
    pub fn set_fan_speed(&self, fan_id: u32, percent: u32) -> bool {
        self.set_fan_boost(fan_id, percent.min(255) as u8)
    }

    /// Restore firmware auto control for a fan.
    /// AlienFan MonHelper::ResetBoost(): SetFanBoost(fanID, 0) — boost=0 means auto.
    pub fn reset_fan_boost(&self, fan_id: u32) -> bool {
        matches!(self.com_call(COM_SET_BOOST, fan_id as u8, 0), Some(0))
    }

    pub fn set_gmode(&self, on: bool) -> bool {
        if !self.info.is_gmode {
            return false;
        }
        // AlienFan SetGMode: if enabling, first SetPower(0xab), then
        // CallWMIMethod(setGMode=9, state) -> com_call(9, state, 0).
        if on {
            let _ = self.com_call(COM_SET_POWER, 0xAB, 0);
        }
        matches!(
            self.com_call(COM_SET_GMODE, if on { 1 } else { 0 }, 0),
            Some(0)
        )
    }
    pub fn gmode_status(&self) -> Option<u32> {
        if !self.info.is_gmode {
            return None;
        }
        // AlienFan GetGMode: GetPower(true) == 0xab (not GameShiftStatus).
        self.get_power_raw().map(|p| if p == 0xAB { 1 } else { 0 })
    }

    // --- TCC ---
    pub fn tcc(&self) -> Option<u32> {
        if !self.info.is_tcc {
            return None;
        }
        let offset = self.com_call(COM_GET_CUR_OFFSET, 0, 0)?;
        self.info.max_tcc.checked_sub(offset)
    }
    pub fn set_tcc(&self, tcc: u8) -> bool {
        if !self.info.is_tcc {
            return false;
        }
        // AlienFan SetTCC: only apply if (maxTCC - tcc) <= maxOffset.
        let offset = self.info.max_tcc.saturating_sub(tcc as u32);
        if offset > self.info.max_offset {
            return false;
        }
        matches!(self.com_call(COM_SET_OFFSET, offset as u8, 0), Some(0))
    }

    // --- XMP ---
    pub fn xmp(&self) -> Option<u32> {
        if !self.info.is_xmp {
            return None;
        }
        self.com_call(COM_GET_XMP, 0, 0)
    }
    pub fn set_xmp(&self, value: u8) -> bool {
        if !self.info.is_xmp {
            return false;
        }
        // AlienFan SetXMP: success requires argr == 0.
        matches!(self.com_call(COM_SET_XMP, value, 0), Some(0))
    }
}
