//! AWCC WMI control layer.
//! Ported from BOTH references (user requested cross-check):
//!   - tcc-g15 (AlexIII/tcc-g15): AWCCWmiWrapper.py, AWCCThermal.py
//!   - alien-tools AlienFan SDK v2 (T-Troll/alien-tools): alienfan-SDK.cpp
//!
//! Init sequence strictly follows AlienFan SDK v2 Probe():
//!   1. detect sysType (0 = Thermal_Information/Thermal_Control,
//!                      1 = GetThermalInfo2/SetThermalControl2)
//!   2. probe optional capabilities via GetMethod (G-Mode/TCC/XMP)
//!   3. enumerate devices via getPowerID increment (not fixed ID ranges)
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

/// wmi crate's query::<T>() uses the Rust struct name as the WMI class name.
/// MUST keep this name == the actual WMI class, otherwise it issues
/// `SELECT * FROM AwccInstance` -> WBEM_E_INVALID_CLASS (0x80041010).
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

// dev_controls[] from alienfan-controls.h
const DC_GET_POWER_ID: u8 = 0;
const DC_GET_FAN_RPM: u8 = 5;
const DC_GET_FAN_PERCENT: u8 = 6;
const DC_GET_BOOST: u8 = 0x0c;
const DC_GET_TEMP: u8 = 4;
const DC_GET_POWER: u8 = 0x0b;
const DC_SET_BOOST: u8 = 2;
const DC_SET_POWER: u8 = 1;
const DC_GET_GMODE: u8 = 2;
const DC_SET_GMODE: u8 = 1;
const DC_GET_SYSID: u8 = 2;
const DC_GET_FAN_SENSOR: u8 = 11;
const DC_GET_MAX_RPM: u8 = 9;
const DC_GET_MAX_TCC: u8 = 1;
const DC_GET_MAX_OFFSET: u8 = 2;
const DC_GET_CUR_OFFSET: u8 = 3;
const DC_SET_OFFSET: u8 = 4;
const DC_GET_XMP: u8 = 2;
const DC_SET_XMP: u8 = 3;

// commandList[] / functionID[sysType][com] from alienfan-controls.h
const CMD_THERMAL_INFO: &str = "Thermal_Information";
const CMD_THERMAL_CTRL: &str = "Thermal_Control";
const CMD_GAMESHIFT: &str = "GameShiftStatus";
const CMD_GET_FAN_SENSORS: &str = "GetFanSensors";
const CMD_GET_THERMAL_INFO2: &str = "GetThermalInfo2";
const CMD_SET_THERMAL_CTRL2: &str = "SetThermalControl2";
const CMD_TCC_CONTROL: &str = "TccControl";
const CMD_MEMORY_OC: &str = "MemoryOCControl";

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
    info_method: &'static str, // sysType==0 ? Thermal_Information : GetThermalInfo2
    ctrl_method: &'static str, // sysType==0 ? Thermal_Control : SetThermalControl2
    pub info: DeviceInfo,
    /// tcc-g15: Balanced mode may need USTT (0xA0) instead of 0x97 on some models.
    /// Probed once at init: try 0xA0, keep it if accepted.
    balanced_patch: Option<u32>,
}

impl AwccController {
    pub fn new() -> Result<Self, String> {
        let con = WMIConnection::with_namespace_path("root\\WMI")
            .map_err(|e| format!("连接 root\\WMI 失败: {e}"))?;

        // Get class definition (for GetMethod probing) and instance path.
        let class_obj = con
            .get_object("AWCCWmiMethodFunction")
            .map_err(|e| format!("获取 AWCCWmiMethodFunction 类失败: {e}"))?;

        // Use raw_query with explicit WQL so the class name is fully under our control.
        // query::<T>() derives the class from the Rust type name and would issue
        // `SELECT * FROM AwccInstance` -> WBEM_E_INVALID_CLASS (0x80041010).
        let instances: Vec<AwccInstance> = con
            .raw_query("SELECT __Path FROM AWCCWmiMethodFunction")
            .map_err(|e| format!("查询 AWCCWmiMethodFunction 实例失败: {e}"))?;
        let path = instances
            .first()
            .map(|i| i.path.clone())
            .ok_or_else(|| "未找到实例（机型不支持或需管理员权限）".to_string())?;

        // Step 1: detect sysType — probe which method set is available.
        // AlienFan: for sysType in 0..2, GetMethod(commandList[functionID[sysType][getPowerID]])
        let (info_method, ctrl_method) = if class_obj.get_method(CMD_THERMAL_INFO).is_ok() {
            (CMD_THERMAL_INFO, CMD_THERMAL_CTRL)
        } else if class_obj.get_method(CMD_GET_THERMAL_INFO2).is_ok() {
            (CMD_GET_THERMAL_INFO2, CMD_SET_THERMAL_CTRL2)
        } else {
            return Err("未找到 Thermal_Information 或 GetThermalInfo2 方法".to_string());
        };

        // Step 2: probe optional capabilities via GetMethod.
        let is_gmode = class_obj.get_method(CMD_GAMESHIFT).is_ok();
        let is_tcc = class_obj.get_method(CMD_TCC_CONTROL).is_ok();
        let is_xmp = class_obj.get_method(CMD_MEMORY_OC).is_ok();

        let mut ctrl = AwccController {
            con,
            instance_path: path,
            info_method,
            ctrl_method,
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
            balanced_patch: None,
        };

        // Step 3: system ID.
        if let Some(id) = ctrl.dev_call(DC_GET_SYSID, 2, 0) {
            ctrl.info.system_id = id;
        }

        // Step 4: TCC limits (only if TCC available).
        if is_tcc {
            if let Some(v) = ctrl.dev_call(DC_GET_MAX_TCC, 0, 0) {
                ctrl.info.max_tcc = v;
            }
            if let Some(v) = ctrl.dev_call(DC_GET_MAX_OFFSET, 0, 0) {
                ctrl.info.max_offset = v;
            }
        }

        // Step 5: enumerate devices via getPowerID increment (AlienFan Probe logic).
        // Returns 0 => end. <0xa0 => fan. 0xa0..0xff => power mode. >=0x100 => sensor.
        let mut index = 0u32;
        loop {
            let func_id = match ctrl.dev_call(DC_GET_POWER_ID, index as u8, 0) {
                Some(v) if v > 0 => v,
                _ => break,
            };
            let vkind = func_id & 0xff;
            if func_id < 0xa0 || func_id == 0x132 {
                // Fan. AlienFan also queries its related sensor via getFanSensor.
                ctrl.info.fan_ids.push(vkind);
            } else if func_id < 0x100 {
                // Power mode
                ctrl.info.power_modes.push(vkind);
            } else {
                // Sensor
                if !ctrl.info.sensor_ids.contains(&vkind) {
                    ctrl.info.sensor_ids.push(vkind);
                }
            }
            index += 1;
            if index > 256 {
                break;
            }
        }

        // Step 6: Balanced mode patch (tcc-g15 logic).
        // Try USTT_Balanced (0xA0); if accepted, use it instead of 0x97.
        let ustt_balanced = 0xA0u32;
        let probe = 0x01 | ((ustt_balanced & 0xFF) << 8);
        if matches!(
            ctrl.call(ctrl.ctrl_method, probe),
            Some(v) if v == 0
        ) {
            ctrl.balanced_patch = Some(ustt_balanced);
        }

        Ok(ctrl)
    }

    /// Low-level call: arg2 = sub | (arg1<<8) | (arg2<<16), matching
    /// ALIENFAN_INTERFACE union { byte sub, arg1, arg2, reserved }.
    fn call(&self, method: &str, packed: u32) -> Option<u32> {
        let input = InArg { arg2: packed };
        match self
            .con
            .exec_instance_method::<AwccInstance, OutArg>(&self.instance_path, method, input)
        {
            Ok(out) => {
                if out.argr == 0xFFFFFFFF {
                    None
                } else {
                    Some(out.argr)
                }
            }
            Err(_) => None,
        }
    }

    /// dev_call dispatches to the correct method set based on sysType.
    /// For sub codes 0-6 (power/fan/temp ops) use info/ctrl methods;
    /// for TCC/XMP use their dedicated methods.
    fn dev_call(&self, sub: u8, arg1: u8, arg2: u8) -> Option<u32> {
        let packed = (sub as u32) | ((arg1 as u32) << 8) | ((arg2 as u32) << 16);
        match sub {
            DC_GET_MAX_TCC | DC_GET_MAX_OFFSET | DC_GET_CUR_OFFSET | DC_SET_OFFSET => {
                self.call(CMD_TCC_CONTROL, packed)
            }
            DC_GET_XMP | DC_SET_XMP => self.call(CMD_MEMORY_OC, packed),
            s if s <= DC_SET_POWER => {
                // Get-style ops (0,5,6,0xb,0xc,9,11) -> info method;
                // Set-style ops (1,2) -> ctrl method.
                let method = if s == DC_SET_POWER || s == DC_SET_BOOST {
                    self.ctrl_method
                } else {
                    self.info_method
                };
                self.call(method, packed)
            }
            _ => self.call(self.info_method, packed),
        }
    }

    // --- Readings (AlienFan dev_controls) ---
    pub fn sensor_temperature(&self, sensor_id: u32) -> Option<u32> {
        // AlienFan bugfix: AWCC temp can return up to 5000°C garbage; filter >150.
        match self.dev_call(DC_GET_TEMP, sensor_id as u8, 0) {
            Some(t) if t <= 150 => Some(t),
            _ => None,
        }
    }

    pub fn fan_rpm(&self, fan_id: u32) -> Option<u32> {
        self.dev_call(DC_GET_FAN_RPM, fan_id as u8, 0)
    }

    pub fn fan_rpm_percent(&self, fan_id: u32) -> Option<u32> {
        self.dev_call(DC_GET_FAN_PERCENT, fan_id as u8, 0)
    }

    pub fn fan_boost(&self, fan_id: u32) -> Option<u32> {
        self.dev_call(DC_GET_BOOST, fan_id as u8, 0)
    }

    pub fn max_rpm(&self, fan_id: u32) -> Option<u32> {
        self.dev_call(DC_GET_MAX_RPM, fan_id as u8, 0)
    }

    pub fn get_power_raw(&self) -> Option<u32> {
        self.dev_call(DC_GET_POWER, 0, 0)
    }

    // --- Controls ---
    /// ApplyThermalMode: tcc-g15 encoding `(mode<<8)|1`.
    /// Cross-checked: AlienFan setPowerMode packs sub=1, arg1=level => `1 | level<<8`.
    pub fn set_mode(&self, mode: ThermalMode) -> bool {
        let code = if mode == ThermalMode::Balanced {
            self.balanced_patch.unwrap_or_else(|| mode.code())
        } else {
            mode.code()
        };
        let packed = 0x01 | ((code & 0xFF) << 8);
        matches!(self.call(self.ctrl_method, packed), Some(v) if v == 0)
    }

    /// Unlock manual fan control = SetPower(0) (AlienFan SDK: Unlock()).
    /// Must be called before manual boost changes take effect.
    pub fn unlock(&self) -> bool {
        let packed = 0x01 | ((ThermalMode::Custom.code() & 0xFF) << 8);
        matches!(self.call(self.ctrl_method, packed), Some(v) if v == 0)
    }

    pub fn set_fan_boost(&self, fan_id: u32, boost: u8) -> bool {
        // AlienFan: Unlock() first, then sub=setBoost(2), arg1=fanID, arg2=value
        let _ = self.unlock();
        self.dev_call(DC_SET_BOOST, fan_id as u8, boost).is_some()
    }

    pub fn set_fan_speed(&self, fan_id: u32, percent: u32) -> bool {
        self.set_fan_boost(fan_id, percent.min(255) as u8)
    }

    pub fn set_gmode(&self, on: bool) -> bool {
        if !self.info.is_gmode {
            return false;
        }
        if on {
            let _ = self.set_mode(ThermalMode::GMode);
        }
        // GameShiftStatus: 0x01 = toggle/set, via dedicated method
        matches!(self.call(CMD_GAMESHIFT, 0x01), Some(_))
    }

    pub fn gmode_status(&self) -> Option<u32> {
        if !self.info.is_gmode {
            return None;
        }
        self.call(CMD_GAMESHIFT, 0x02)
    }

    // --- TCC ---
    pub fn tcc(&self) -> Option<u32> {
        if !self.info.is_tcc {
            return None;
        }
        let offset = self.dev_call(DC_GET_CUR_OFFSET, 0, 0)?;
        self.info.max_tcc.checked_sub(offset)
    }

    pub fn set_tcc(&self, tcc: u8) -> bool {
        if !self.info.is_tcc {
            return false;
        }
        let offset = self.info.max_tcc.saturating_sub(tcc as u32);
        self.dev_call(DC_SET_OFFSET, offset as u8, 0).is_some()
    }

    // --- XMP ---
    pub fn xmp(&self) -> Option<u32> {
        if !self.info.is_xmp {
            return None;
        }
        self.dev_call(DC_GET_XMP, 0, 0)
    }

    pub fn set_xmp(&self, value: u8) -> bool {
        if !self.info.is_xmp {
            return false;
        }
        self.dev_call(DC_SET_XMP, value, 0).is_some()
    }
}
