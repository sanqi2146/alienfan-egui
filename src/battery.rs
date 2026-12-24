//! Battery charge threshold control via Dell WMI BIOS attributes.
//! Verified on Dell G16 7630 (2026-12-20):
//!   namespace root\dcim\sysman\biosattributes
//!   attributes: PrimaryBattChargeCfg, AdvBatteryChargeCfg,
//!               CustomChargeStart, CustomChargeStop
//!   write via BIOSAttributeInterface.SetAttribute

use serde::{Deserialize, Serialize};
use wmi::WMIConnection;

const NS: &str = "root\\dcim\\sysman\\biosattributes";

pub const KBD_TIMEOUT_OPTIONS: [(&str, &str); 8] = [
    ("5s", "5秒"),
    ("10s", "10秒"),
    ("15s", "15秒"),
    ("30s", "30秒"),
    ("1m", "1分"),
    ("5m", "5分"),
    ("15m", "15分"),
    ("Never", "永不"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChargeMode {
    Adaptive,
    Standard,
    Express,
    PrimarilyAc,
    Custom,
    Other(String),
}

impl ChargeMode {
    pub fn from_str(s: &str) -> Self {
        match s {
            "Adaptive" => ChargeMode::Adaptive,
            "Standard" => ChargeMode::Standard,
            "Express" => ChargeMode::Express,
            "PrimAcUse" | "PrimarilyACUse" => ChargeMode::PrimarilyAc,
            "Custom" => ChargeMode::Custom,
            other => ChargeMode::Other(other.to_string()),
        }
    }
    pub fn as_str(&self) -> &str {
        match self {
            ChargeMode::Adaptive => "Adaptive",
            ChargeMode::Standard => "Standard",
            ChargeMode::Express => "Express",
            ChargeMode::PrimarilyAc => "PrimAcUse",
            ChargeMode::Custom => "Custom",
            ChargeMode::Other(s) => s,
        }
    }
    pub fn all() -> &'static [&'static str] {
        &["Adaptive", "Standard", "Express", "PrimAcUse", "Custom"]
    }
    pub fn label(&self) -> &str {
        match self {
            ChargeMode::Adaptive => "自适应",
            ChargeMode::Standard => "标准",
            ChargeMode::Express => "快速充电",
            ChargeMode::PrimarilyAc => "主要插电使用",
            ChargeMode::Custom => "自定义阈值",
            ChargeMode::Other(_) => "其它",
        }
    }
}

#[derive(Deserialize, Debug)]
struct EnumAttr {
    #[serde(rename = "AttributeName")]
    name: String,
    #[serde(rename = "CurrentValue")]
    current: String,
    // PossibleValue is a WMI string ARRAY (sequence), not a scalar string.
    // We don't need it — ChargeMode::all() covers the known modes.
}

#[derive(Deserialize, Debug)]
struct IntAttr {
    #[serde(rename = "AttributeName")]
    name: String,
    #[serde(rename = "CurrentValue")]
    current: i32,
    #[serde(rename = "LowerBound")]
    lower: Option<i32>,
    #[serde(rename = "UpperBound")]
    upper: Option<i32>,
}

#[derive(Serialize, Debug)]
struct SetAttrIn {
    #[serde(rename = "AttributeName")]
    attribute_name: String,
    #[serde(rename = "AttributeValue")]
    attribute_value: String,
    #[serde(rename = "SecHandle")]
    sec_handle: Vec<u8>,
    #[serde(rename = "SecHndCount")]
    sec_hnd_count: u32,
    #[serde(rename = "SecType")]
    sec_type: u32,
}

#[derive(Deserialize, Debug)]
struct SetAttrOut {
    #[serde(rename = "Status")]
    status: i32,
}

/// wmi crate's exec_instance_method uses the struct NAME (not object_path)
/// to fetch the class definition via get_object(). Must match actual WMI class.
#[derive(Deserialize, Debug)]
#[serde(rename = "BIOSAttributeInterface")]
struct Iface {
    #[serde(rename = "__Path")]
    path: String,
}

#[derive(Clone, Debug)]
pub struct BatteryState {
    pub mode: ChargeMode,
    pub start: i32,
    pub stop: i32,
    pub possible_modes: Vec<String>,
    pub start_range: (i32, i32),
    pub stop_range: (i32, i32),
    pub kbd_timeout_ac: Option<String>,
    pub kbd_timeout_batt: Option<String>,
    pub kbd_illumination: Option<bool>,
}

pub struct BatteryController {
    con: WMIConnection,
    instance_path: String,
}

impl BatteryController {
    pub fn new() -> Result<Self, String> {
        let con =
            WMIConnection::with_namespace_path(NS).map_err(|e| format!("连接 {NS} 失败: {e}"))?;
        let inst: Vec<Iface> = con
            .raw_query("SELECT __Path FROM BIOSAttributeInterface")
            .map_err(|e| format!("查询 BIOSAttributeInterface 失败: {e}"))?;
        let path = inst
            .first()
            .map(|i| i.path.clone())
            .ok_or_else(|| "未找到 BIOSAttributeInterface 实例".to_string())?;
        Ok(BatteryController {
            con,
            instance_path: path,
        })
    }

    pub fn read(&self) -> Result<BatteryState, String> {
        let enums: Vec<EnumAttr> = self
            .con
            .raw_query("SELECT AttributeName, CurrentValue FROM EnumerationAttribute WHERE AttributeName = 'PrimaryBattChargeCfg' OR AttributeName = 'KbdBacklightTimeoutAc' OR AttributeName = 'KbdBacklightTimeoutBatt' OR AttributeName = 'KeyboardIllumination'")
            .map_err(|e| format!("读取枚举属性失败: {e}"))?;
        let ints: Vec<IntAttr> = self
            .con
            .raw_query(
                "SELECT AttributeName, CurrentValue, LowerBound, UpperBound FROM IntegerAttribute WHERE AttributeName = 'CustomChargeStart' OR AttributeName = 'CustomChargeStop'",
            )
            .map_err(|e| format!("读取整数属性失败: {e}"))?;

        let mode_attr = enums
            .iter()
            .find(|a| a.name == "PrimaryBattChargeCfg")
            .ok_or("未找到 PrimaryBattChargeCfg")?;
        let kbd_timeout_ac = enums
            .iter()
            .find(|a| a.name == "KbdBacklightTimeoutAc")
            .map(|a| a.current.clone());
        let kbd_timeout_batt = enums
            .iter()
            .find(|a| a.name == "KbdBacklightTimeoutBatt")
            .map(|a| a.current.clone());
        let kbd_illumination = enums
            .iter()
            .find(|a| a.name == "KeyboardIllumination")
            .map(|a| a.current.eq_ignore_ascii_case("Bright"));
        let start_attr = ints
            .iter()
            .find(|a| a.name == "CustomChargeStart")
            .ok_or("未找到 CustomChargeStart")?;
        let stop_attr = ints
            .iter()
            .find(|a| a.name == "CustomChargeStop")
            .ok_or("未找到 CustomChargeStop")?;

        // Known modes from Dell firmware (verified on G16 7630).
        let possible: Vec<String> = ChargeMode::all().iter().map(|s| s.to_string()).collect();

        Ok(BatteryState {
            mode: ChargeMode::from_str(&mode_attr.current),
            start: start_attr.current,
            stop: stop_attr.current,
            possible_modes: possible,
            start_range: (
                start_attr.lower.unwrap_or(50),
                start_attr.upper.unwrap_or(95),
            ),
            stop_range: (
                stop_attr.lower.unwrap_or(55),
                stop_attr.upper.unwrap_or(100),
            ),
            kbd_timeout_ac,
            kbd_timeout_batt,
            kbd_illumination,
        })
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        let input = SetAttrIn {
            attribute_name: name.to_string(),
            attribute_value: value.to_string(),
            sec_handle: Vec::new(),
            sec_hnd_count: 0,
            sec_type: 0,
        };
        let out: SetAttrOut = self
            .con
            .exec_instance_method::<Iface, SetAttrOut>(&self.instance_path, "SetAttribute", input)
            .map_err(|e| format!("设置 {name} 失败: {e}"))?;
        if out.status == 0 {
            Ok(())
        } else {
            Err(format!("设置 {name} 返回 Status={}", out.status))
        }
    }

    pub fn set_mode(&self, mode: ChargeMode) -> Result<(), String> {
        self.set("PrimaryBattChargeCfg", mode.as_str())
    }

    pub fn set_kbd_timeout(&self, ac: bool, value: &str) -> Result<(), String> {
        if !KBD_TIMEOUT_OPTIONS.iter().any(|(raw, _)| *raw == value) {
            return Err("无效的背光休眠时长".to_string());
        }
        let attr = if ac {
            "KbdBacklightTimeoutAc"
        } else {
            "KbdBacklightTimeoutBatt"
        };
        self.set(attr, value)
    }

    pub fn set_kbd_illumination(&self, on: bool) -> Result<(), String> {
        self.set("KeyboardIllumination", if on { "Bright" } else { "Disabled" })
    }

    /// Read current battery charge level from root\CIMV2 Win32_Battery.
    pub fn read_charge_percent() -> Option<u32> {
        // Plain Win32 call: no COM/WMI connection per refresh (was ~20 ms).
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut st = SYSTEM_POWER_STATUS::default();
        unsafe { GetSystemPowerStatus(&mut st).ok()? };
        if st.BatteryLifePercent <= 100 {
            Some(st.BatteryLifePercent as u32)
        } else {
            None
        }
    }

    /// Set custom charge thresholds. Rules verified on G16 7630:
    /// start 50-95, stop 55-100, stop-start >= 5.
    pub fn set_thresholds(&self, start: i32, stop: i32) -> Result<(), String> {
        if !(50..=95).contains(&start) {
            return Err("起充必须在 50-95 之间".to_string());
        }
        if !(55..=100).contains(&stop) {
            return Err("停充必须在 55-100 之间".to_string());
        }
        if stop - start < 5 {
            return Err("停充与起充差值必须 >= 5".to_string());
        }
        // Ensure custom mode first (thresholds are read-only otherwise).
        self.set_mode(ChargeMode::Custom)?;
        self.set("CustomChargeStart", &start.to_string())?;
        self.set("CustomChargeStop", &stop.to_string())
    }
}
