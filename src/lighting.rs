//! Pure-Rust Win32 HID lighting backend (Darfon API_V5 + Alienware AW-ELC API_V4).
//! Protocol ported from T-Troll/alien-tools AlienRGB_SDK.cpp / alienrgb-controls.h.
//! Runs on a dedicated worker thread so the UI thread never blocks on HID I/O.

use eframe::egui;
use serde::Serialize;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetFeature, HidD_GetHidGuid,
    HidD_GetInputReport, HidD_GetPreparsedData, HidD_SetFeature, HidD_SetOutputReport,
    HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_SEQUENTIAL_SCAN, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

pub const DEFAULT_BLUE_RGB: [u8; 3] = [0x00, 0x78, 0xFF];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightEffect {
    Solid,
    Pulse,
    Morph,
    Blink,
    Spectrum,
    DefaultBlue,
    Off,
}

impl LightEffect {
    pub fn all() -> &'static [LightEffect] {
        &[
            LightEffect::Solid,
            LightEffect::Pulse,
            LightEffect::Morph,
            LightEffect::Blink,
            LightEffect::Spectrum,
            LightEffect::DefaultBlue,
            LightEffect::Off,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            LightEffect::Solid => "常亮",
            LightEffect::Pulse => "脉冲",
            LightEffect::Morph => "变形",
            LightEffect::Blink => "闪烁",
            LightEffect::Spectrum => "频谱",
            LightEffect::DefaultBlue => "默认蓝",
            LightEffect::Off => "熄灭",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            LightEffect::Solid => "纯色常亮",
            LightEffect::Pulse => "柔和呼吸",
            LightEffect::Morph => "双色渐变",
            LightEffect::Blink => "节奏闪烁",
            LightEffect::Spectrum => "全色谱循环",
            LightEffect::DefaultBlue => "官方默认蓝",
            LightEffect::Off => "已熄灭",
        }
    }

    pub fn is_dynamic(self) -> bool {
        matches!(
            self,
            LightEffect::Pulse | LightEffect::Morph | LightEffect::Blink | LightEffect::Spectrum
        )
    }

    pub fn is_dual_color(self) -> bool {
        matches!(self, LightEffect::Morph)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LightConfig {
    pub effect: LightEffect,
    pub primary: [u8; 3],
    pub secondary: [u8; 3],
    pub brightness: u8, // 0..=100
    pub speed: u8,      // 1..=100
}

impl Default for LightConfig {
    fn default() -> Self {
        LightConfig {
            effect: LightEffect::Solid,
            primary: [0xA8, 0x68, 0xFF],   // G-Box purple
            secondary: [0x38, 0xBD, 0xF8], // ice cyan
            brightness: 85,
            speed: 55,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct LightDiagDevice {
    pub version: String,
    pub vid: String,
    pub pid: String,
    pub report_len: usize,
    pub last_ok: bool,
    pub last_err: Option<String>,
    pub status_byte: Option<u8>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct LightDiagSnapshot {
    pub devices: Vec<LightDiagDevice>,
    pub direct_active: bool,
    pub frames_applied: u64,
    pub last_frame_rgb0: Option<[u8; 3]>,
    pub last_frame_ms: u64,
    pub last_apply_ok: Option<bool>,
    pub last_apply_err: Option<String>,
    #[serde(skip)]
    pub last_frame: Option<Vec<[u8; 3]>>,
}

pub type SharedLightDiag = Arc<Mutex<LightDiagSnapshot>>;

pub enum LightCmd {
    Apply(LightConfig),
    DirectFrame(Vec<[u8; 3]>),
    DirectFrameSync {
        colors: Vec<[u8; 3]>,
        reply: mpsc::Sender<LightDiagSnapshot>,
    },
    Probe(mpsc::Sender<LightDiagSnapshot>),
}

pub enum LightMsg {
    Ready { count: usize },
    Unavailable(String),
    Applied(Result<(), String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ApiVersion {
    V4, // Alienware AW-ELC (OutputReport 34 bytes)
    V5, // Darfon RGB keyboard (FeatureReport 64 bytes, Report ID 0xCC)
}

struct LightDevice {
    handle: HANDLE,
    version: ApiVersion,
    vid: u16,
    pid: u16,
    report_len: usize,
}

impl Drop for LightDevice {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

impl LightDevice {
    // --- API_V5 (Darfon RGB keyboard) ---
    fn v5_send(&self, cmd: &[u8]) -> bool {
        let len = self.report_len.max(64);
        let mut buf = vec![0u8; len];
        buf[0] = 0xCC;
        let copy_n = cmd.len().min(len.saturating_sub(1));
        buf[1..1 + copy_n].copy_from_slice(&cmd[..copy_n]);
        unsafe { HidD_SetFeature(self.handle, buf.as_ptr().cast(), len as u32) }
    }

    fn v5_status(&self) -> u8 {
        let _ = self.v5_send(&[0x93]);
        let len = self.report_len.max(64);
        let mut buf = vec![0u8; len];
        buf[0] = 0xCC;
        let ok = unsafe { HidD_GetFeature(self.handle, buf.as_mut_ptr().cast(), len as u32) };
        if ok {
            buf[2]
        } else {
            0
        }
    }

    fn v5_reset(&self) -> bool {
        let ok = self.v5_send(&[0x94]);
        let _ = self.v5_status();
        ok
    }

    fn v5_update(&self) -> bool {
        self.v5_send(&[0x8B, 0x01, 0xFF])
    }

    fn v5_set_brightness(&self, b_pct: u8, commit: bool) -> bool {
        let hw = ((b_pct.min(100) as u16 * 255) / 100) as u8;
        self.v5_reset();
        let ok = self.v5_send(&[0x83, 0x38, 0x9C, hw]);
        if commit {
            let _ = self.v5_update();
        }
        ok
    }

    fn v5_apply(&self, cfg: &LightConfig) -> Result<(), String> {
        if cfg.effect == LightEffect::Off || cfg.brightness == 0 {
            if self.v5_set_brightness(0, true) {
                return Ok(());
            }
            return Err("熄灭键盘灯光失败".to_owned());
        }

        // Apply brightness before effect/color commands; V5 SetBrightness calls Reset,
        // which would wipe a running effect if sent afterward.
        if !self.v5_set_brightness(cfg.brightness, false) {
            return Err("设置键盘亮度失败".to_owned());
        }

        let tempo: u8 = (21u8
            .saturating_sub(((cfg.speed.clamp(1, 100) as u16 * 20) / 100).max(1) as u8))
            .clamp(1, 20);

        if matches!(cfg.effect, LightEffect::Solid | LightEffect::DefaultBlue) {
            // Stop any running hardware effect first.
            self.v5_reset();
            let _ = self.v5_send(&[0x80, 0x01, 0xFE, 0x00, 0x00, 0x01, 0x01, 0x01]);
            let _ = self.v5_update();

            // Set all key slots (0..144) to the same RGB color (15 keys per 64-byte packet).
            self.v5_reset();
            let [r, g, b] = if cfg.effect == LightEffect::DefaultBlue {
                DEFAULT_BLUE_RGB
            } else {
                cfg.primary
            };
            let len = self.report_len.max(64);
            let mut idx: u8 = 0;
            while idx < 144 {
                let mut buf = vec![0u8; len];
                buf[0] = 0xCC;
                buf[1] = 0x8C;
                buf[2] = 0x02;
                let mut pos = 4;
                while pos + 4 <= len && idx < 144 {
                    buf[pos] = idx.wrapping_add(1);
                    buf[pos + 1] = r;
                    buf[pos + 2] = g;
                    buf[pos + 3] = b;
                    pos += 4;
                    idx += 1;
                }
                let ok = unsafe { HidD_SetFeature(self.handle, buf.as_ptr().cast(), len as u32) };
                if !ok {
                    return Err("写入键盘颜色失败".to_owned());
                }
            }
            let _ = self.v5_send(&[0x8C, 0x13]);
            if !self.v5_update() {
                return Err("应用键盘灯光失败".to_owned());
            }
        } else {
            let (eff_type, nc): (u8, u8) = match cfg.effect {
                LightEffect::Pulse => (2, 1),
                LightEffect::Morph => (4, 2),
                LightEffect::Blink => (8, 1),
                LightEffect::Spectrum => (3, 1),
                _ => (2, 1),
            };
            let [r1, g1, b1] = cfg.primary;
            let [r2, g2, b2] = if nc == 2 { cfg.secondary } else { cfg.primary };
            self.v5_reset();
            let cmd = [
                0x80,
                eff_type,
                tempo,
                0x00,
                0x00,
                0x01,
                0x01,
                0x01,
                nc - 1,
                r1,
                g1,
                b1,
                r2,
                g2,
                b2,
            ];
            if !self.v5_send(&cmd) {
                return Err("下发动态灯效失败".to_owned());
            }
            if !self.v5_update() {
                return Err("应用动态灯效失败".to_owned());
            }
        }

        Ok(())
    }

    fn v5_apply_frame(&self, colors: &[[u8; 3]], direct_active: &mut bool) -> Result<(), String> {
        if !*direct_active {
            // Match v5_apply order: set brightness FIRST (it sends Reset), then stop effects.
            let _ = self.v5_set_brightness(100, false);
            self.v5_reset();
            let _ = self.v5_send(&[0x80, 0x01, 0xFE, 0x00, 0x00, 0x01, 0x01, 0x01]);
            let _ = self.v5_update();
            *direct_active = true;
        }
        self.v5_reset();
        let len = self.report_len.max(64);
        let mut idx: usize = 0;
        while idx < 144 {
            let mut buf = vec![0u8; len];
            buf[0] = 0xCC;
            buf[1] = 0x8C;
            buf[2] = 0x02;
            let mut pos = 4;
            while pos + 4 <= len && idx < 144 {
                let [r, g, b] = colors.get(idx).copied().unwrap_or([0, 0, 0]);
                buf[pos] = (idx as u8).wrapping_add(1);
                buf[pos + 1] = r;
                buf[pos + 2] = g;
                buf[pos + 3] = b;
                pos += 4;
                idx += 1;
            }
            let ok = unsafe { HidD_SetFeature(self.handle, buf.as_ptr().cast(), len as u32) };
            if !ok {
                let err = unsafe { GetLastError().0 };
                return Err(format!("写入逐键颜色帧失败 (idx={idx}, err={err})"));
            }
        }
        let _ = self.v5_send(&[0x8C, 0x13]);
        if !self.v5_update() {
            let err = unsafe { GetLastError().0 };
            return Err(format!("提交逐键颜色帧失败 (err={err})"));
        }
        Ok(())
    }

    // --- API_V4 (Alienware AW-ELC) ---
    fn v4_send(&self, payload: &[u8]) -> bool {
        let len = self.report_len.max(34);
        let mut buf = vec![0u8; len];
        buf[0] = 0x00;
        let copy_n = payload.len().min(len.saturating_sub(1));
        buf[1..1 + copy_n].copy_from_slice(&payload[..copy_n]);
        unsafe { HidD_SetOutputReport(self.handle, buf.as_ptr().cast(), len as u32) }
    }

    fn v4_wait_ready(&self) {
        let len = self.report_len.max(34);
        for _ in 0..15 {
            let mut buf = vec![0u8; len];
            buf[0] = 0x00;
            let ok = unsafe { HidD_GetInputReport(self.handle, buf.as_mut_ptr().cast(), len as u32) };
            if ok && buf[2] == 34 {
                // ALIENRGB_V4_BUSY
                std::thread::sleep(std::time::Duration::from_millis(10));
            } else {
                break;
            }
        }
    }

    fn v4_reset(&self) -> bool {
        self.v4_wait_ready();
        let _ = self.v4_send(&[0x03, 0x21, 0x00, 0x04, 0xFF, 0xFF]);
        self.v4_send(&[0x03, 0x21, 0x00, 0x01, 0xFF, 0xFF])
    }

    fn v4_update(&self) -> bool {
        self.v4_send(&[0x03, 0x21, 0x00, 0x03, 0xFF, 0xFF])
    }

    fn v4_set_brightness(&self, b_pct: u8) -> bool {
        // V4 encodes brightness inverted: 0x64 = off, 0x00 = full.
        let inv = 0x64u8.saturating_sub(b_pct.min(100));
        let mut pkt = vec![0x03, 0x26, inv, 0x00, 16];
        for id in 0u8..16 {
            pkt.push(id);
        }
        self.v4_send(&pkt)
    }

    fn v4_apply(&self, cfg: &LightConfig) -> Result<(), String> {
        if cfg.effect == LightEffect::Off || cfg.brightness == 0 {
            let _ = self.v4_set_brightness(0);
            return Ok(());
        }
        let _ = self.v4_set_brightness(cfg.brightness);
        let _ = self.v4_reset();

        if matches!(cfg.effect, LightEffect::Solid | LightEffect::DefaultBlue) {
            let [r, g, b] = if cfg.effect == LightEffect::DefaultBlue {
                DEFAULT_BLUE_RGB
            } else {
                cfg.primary
            };
            let mut pkt = vec![0x03, 0x27, r, g, b, 0x00, 16];
            for id in 0u8..16 {
                pkt.push(id);
            }
            let _ = self.v4_send(&pkt);
        } else {
            // Select target zones (0..16) with COMMV4_colorSel.
            let mut sel = vec![0x03, 0x23, 0x01, 0x00, 16];
            for id in 0u8..16 {
                sel.push(id);
            }
            let _ = self.v4_send(&sel);

            let tempo: u8 = (21u8
                .saturating_sub(((cfg.speed.clamp(1, 100) as u16 * 20) / 100).max(1) as u8))
                .clamp(1, 20);
            let hold: u8 = tempo.clamp(1, 10);
            let [r1, g1, b1] = cfg.primary;
            let [r2, g2, b2] = cfg.secondary;

            if cfg.effect == LightEffect::Spectrum {
                // Two 3-action packets cycle across 6 spectrum hues natively in hardware.
                let mut pkt1 = Vec::with_capacity(26);
                pkt1.extend_from_slice(&[0x03, 0x24]);
                for [r, g, b] in [[255u8, 0, 0], [255, 255, 0], [0, 255, 0]] {
                    pkt1.extend_from_slice(&[2, hold, 0xCF, 0x00, tempo, r, g, b]);
                }
                let _ = self.v4_send(&pkt1);

                let mut pkt2 = Vec::with_capacity(26);
                pkt2.extend_from_slice(&[0x03, 0x24]);
                for [r, g, b] in [[0u8, 255, 255], [0, 0, 255], [255, 0, 255]] {
                    pkt2.extend_from_slice(&[2, hold, 0xCF, 0x00, tempo, r, g, b]);
                }
                let _ = self.v4_send(&pkt2);
            } else {
                let (a1, a2) = match cfg.effect {
                    LightEffect::Pulse => (
                        [2, hold, 0xCF, 0x00, tempo, r1, g1, b1],
                        [2, hold, 0xCF, 0x00, tempo, 0, 0, 0],
                    ),
                    LightEffect::Morph => (
                        [2, hold, 0xCF, 0x00, tempo, r1, g1, b1],
                        [2, hold, 0xCF, 0x00, tempo, r2, g2, b2],
                    ),
                    LightEffect::Blink => (
                        [1, hold, 0xDC, 0x00, tempo, r1, g1, b1],
                        [1, hold, 0xDC, 0x00, tempo, 0, 0, 0],
                    ),
                    _ => (
                        [2, hold, 0xCF, 0x00, tempo, r1, g1, b1],
                        [2, hold, 0xCF, 0x00, tempo, 0, 0, 0],
                    ),
                };

                let mut pkt = Vec::with_capacity(18);
                pkt.extend_from_slice(&[0x03, 0x24]);
                pkt.extend_from_slice(&a1);
                pkt.extend_from_slice(&a2);
                let _ = self.v4_send(&pkt);
            }
        }

        let _ = self.v4_update();
        Ok(())
    }

    fn v4_apply_frame(
        &self,
        colors: &[[u8; 3]],
        last_v4: &mut Option<[[u8; 3]; 4]>,
    ) -> Result<(), String> {
        // Sample the 6x24 matrix as 4 horizontal zones (6 cols each) so rainbow/gradient
        // frames never wash out to white from a full-keyboard global average.
        let mut zones = [[0u8; 3]; 4];
        for (z, slot) in zones.iter_mut().enumerate() {
            let (mut sr, mut sg, mut sb, mut cnt) = (0u64, 0u64, 0u64, 0u64);
            let col_start = z * 6;
            for row in 0..6usize {
                for col in col_start..(col_start + 6) {
                    if let Some(&[r, g, b]) = colors.get(row * 24 + col) {
                        if r > 0 || g > 0 || b > 0 {
                            sr += r as u64;
                            sg += g as u64;
                            sb += b as u64;
                            cnt += 1;
                        }
                    }
                }
            }
            if cnt > 0 {
                *slot = [(sr / cnt) as u8, (sg / cnt) as u8, (sb / cnt) as u8];
            }
        }

        if let Some(prev) = *last_v4 {
            let unchanged = prev.iter().zip(zones.iter()).all(|(a, b)| {
                a[0].abs_diff(b[0]) < 4 && a[1].abs_diff(b[1]) < 4 && a[2].abs_diff(b[2]) < 4
            });
            if unchanged {
                return Ok(());
            }
        } else {
            let _ = self.v4_set_brightness(100);
        }
        *last_v4 = Some(zones);
        let _ = self.v4_reset();
        for (z, &[r, g, b]) in zones.iter().enumerate() {
            let pkt = [0x03, 0x27, r, g, b, 0x00, 1, z as u8];
            if !self.v4_send(&pkt) {
                let err = unsafe { GetLastError().0 };
                return Err(format!("V4 写入分区 {z} 颜色失败 (err={err})"));
            }
        }
        // Fallback fill for remaining IDs (4..16) using zone 0 so 1-zone/logo LEDs stay vivid.
        let [r0, g0, b0] = zones[0];
        let mut rest = vec![0x03, 0x27, r0, g0, b0, 0x00, 12];
        for id in 4u8..16 {
            rest.push(id);
        }
        let _ = self.v4_send(&rest);
        if !self.v4_update() {
            let err = unsafe { GetLastError().0 };
            return Err(format!("V4 提交颜色失败 (err={err})"));
        }
        Ok(())
    }

    fn probe_status(&self) -> Option<u8> {
        match self.version {
            ApiVersion::V5 => Some(self.v5_status()),
            ApiVersion::V4 => {
                let len = self.report_len.max(34);
                let mut buf = vec![0u8; len];
                buf[0] = 0x00;
                let ok = unsafe { HidD_GetInputReport(self.handle, buf.as_mut_ptr().cast(), len as u32) };
                if ok {
                    Some(buf[2])
                } else {
                    None
                }
            }
        }
    }

    fn apply(&self, cfg: &LightConfig) -> Result<(), String> {
        match self.version {
            ApiVersion::V5 => self.v5_apply(cfg),
            ApiVersion::V4 => self.v4_apply(cfg),
        }
    }
}

pub struct LightController {
    devices: Vec<LightDevice>,
}

impl LightController {
    pub fn new() -> Result<Self, String> {
        let mut devices = Vec::new();
        unsafe {
            let guid = HidD_GetHidGuid();
            let hdev = SetupDiGetClassDevsW(
                Some(&guid),
                None,
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .map_err(|e| format!("枚举 HID 设备失败: {e}"))?;

            let mut idx = 0u32;
            loop {
                let mut did = SP_DEVICE_INTERFACE_DATA {
                    cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..Default::default()
                };
                if SetupDiEnumDeviceInterfaces(hdev, None, &guid, idx, &mut did).is_err() {
                    break;
                }
                idx += 1;

                let mut req_size = 0u32;
                let _ = SetupDiGetDeviceInterfaceDetailW(
                    hdev,
                    &did,
                    None,
                    0,
                    Some(&mut req_size),
                    None,
                );
                if req_size == 0 {
                    continue;
                }
                let mut detail_buf = vec![0u8; req_size as usize];
                let cb_size: u32 = if cfg!(target_pointer_width = "64") {
                    8
                } else {
                    6
                };
                detail_buf[..4].copy_from_slice(&cb_size.to_ne_bytes());

                if SetupDiGetDeviceInterfaceDetailW(
                    hdev,
                    &did,
                    Some(detail_buf.as_mut_ptr().cast()),
                    req_size,
                    None,
                    None,
                )
                .is_err()
                {
                    continue;
                }

                let path_ptr = detail_buf.as_ptr().add(4) as *const u16;
                let handle = match CreateFileW(
                    PCWSTR(path_ptr),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_SEQUENTIAL_SCAN,
                    None,
                ) {
                    Ok(h) if !h.is_invalid() => h,
                    _ => continue,
                };

                let mut attr = HIDD_ATTRIBUTES {
                    Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
                    ..Default::default()
                };
                let mut matched = None;
                if HidD_GetAttributes(handle, &mut attr) {
                    let mut prep = PHIDP_PREPARSED_DATA::default();
                    if HidD_GetPreparsedData(handle, &mut prep) {
                        let mut caps = HIDP_CAPS::default();
                        let status = HidP_GetCaps(prep, &mut caps);
                        let _ = HidD_FreePreparsedData(prep);
                        if status.0 >= 0 {
                            if attr.VendorID == 0x0D62
                                && caps.Usage == 0x00CC
                                && caps.OutputReportByteLength == 0
                                && caps.FeatureReportByteLength >= 64
                            {
                                matched = Some((ApiVersion::V5, caps.FeatureReportByteLength as usize));
                            } else if attr.VendorID == 0x187C
                                && caps.OutputReportByteLength == 34
                            {
                                matched = Some((ApiVersion::V4, caps.OutputReportByteLength as usize));
                            }
                        }
                    }
                }

                if let Some((version, report_len)) = matched {
                    devices.push(LightDevice {
                        handle,
                        version,
                        vid: attr.VendorID,
                        pid: attr.ProductID,
                        report_len,
                    });
                } else {
                    let _ = CloseHandle(handle);
                }
            }
            let _ = SetupDiDestroyDeviceInfoList(hdev);
        }

        if devices.is_empty() {
            Err("未检测到兼容的灯光设备".to_owned())
        } else {
            Ok(LightController { devices })
        }
    }

    pub fn device_count(&self) -> usize {
        self.devices.len()
    }

    fn init_diag(&self) -> Vec<LightDiagDevice> {
        self.devices
            .iter()
            .map(|d| LightDiagDevice {
                version: format!("{:?}", d.version),
                vid: format!("0x{:04X}", d.vid),
                pid: format!("0x{:04X}", d.pid),
                report_len: d.report_len,
                last_ok: true,
                last_err: None,
                status_byte: None,
            })
            .collect()
    }

    pub fn probe_into(&self, diag: &mut LightDiagSnapshot) {
        if diag.devices.len() != self.devices.len() {
            diag.devices = self.init_diag();
        }
        for (dev, entry) in self.devices.iter().zip(diag.devices.iter_mut()) {
            entry.status_byte = dev.probe_status();
        }
    }

    pub fn apply_with_diag(&self, cfg: &LightConfig, diag: &mut LightDiagSnapshot) -> Result<(), String> {
        if diag.devices.len() != self.devices.len() {
            diag.devices = self.init_diag();
        }
        let mut any_ok = false;
        let mut last_err = None;
        for (dev, entry) in self.devices.iter().zip(diag.devices.iter_mut()) {
            match dev.apply(cfg) {
                Ok(()) => {
                    entry.last_ok = true;
                    entry.last_err = None;
                    any_ok = true;
                }
                Err(e) => {
                    entry.last_ok = false;
                    entry.last_err = Some(e.clone());
                    last_err = Some(e);
                }
            }
        }
        diag.last_apply_ok = Some(any_ok);
        diag.last_apply_err = if any_ok { None } else { last_err.clone() };
        if any_ok {
            Ok(())
        } else {
            Err(last_err.unwrap_or_else(|| "灯光设置失败".to_owned()))
        }
    }

    pub fn apply_direct_frame_with_diag(
        &self,
        colors: &[[u8; 3]],
        direct_active: &mut bool,
        last_v4: &mut Option<[[u8; 3]; 4]>,
        diag: &mut LightDiagSnapshot,
    ) -> Result<(), String> {
        if diag.devices.len() != self.devices.len() {
            diag.devices = self.init_diag();
        }
        let t0 = Instant::now();
        let mut any_ok = false;
        let mut last_err = None;
        for (dev, entry) in self.devices.iter().zip(diag.devices.iter_mut()) {
            let res = match dev.version {
                ApiVersion::V5 => dev.v5_apply_frame(colors, direct_active),
                ApiVersion::V4 => dev.v4_apply_frame(colors, last_v4),
            };
            match res {
                Ok(()) => {
                    entry.last_ok = true;
                    entry.last_err = None;
                    any_ok = true;
                }
                Err(e) => {
                    entry.last_ok = false;
                    entry.last_err = Some(e.clone());
                    last_err = Some(e);
                }
            }
        }
        diag.direct_active = *direct_active;
        diag.frames_applied = diag.frames_applied.saturating_add(1);
        diag.last_frame_rgb0 = colors.first().copied();
        diag.last_frame_ms = t0.elapsed().as_millis() as u64;
        diag.last_frame = Some(colors.to_vec());
        diag.last_apply_ok = Some(any_ok);
        diag.last_apply_err = if any_ok { None } else { last_err.clone() };
        if any_ok {
            Ok(())
        } else {
            Err(last_err.unwrap_or_else(|| "直控灯光帧失败".to_owned()))
        }
    }
}

/// Spawn a dedicated lighting worker thread.
/// Does NOT overwrite the user's current lighting on startup — only applies on demand.
pub fn spawn_light_worker(
    ctx: egui::Context,
) -> (mpsc::Sender<LightCmd>, mpsc::Receiver<LightMsg>, SharedLightDiag) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<LightCmd>();
    let (evt_tx, evt_rx) = mpsc::channel::<LightMsg>();
    let diag: SharedLightDiag = Arc::new(Mutex::new(LightDiagSnapshot::default()));
    let diag_worker = Arc::clone(&diag);

    std::thread::spawn(move || {
        let ctrl = match LightController::new() {
            Ok(c) => {
                if let Ok(mut d) = diag_worker.lock() {
                    d.devices = c.init_diag();
                }
                let _ = evt_tx.send(LightMsg::Ready {
                    count: c.device_count(),
                });
                ctx.request_repaint();
                Some(c)
            }
            Err(e) => {
                let _ = evt_tx.send(LightMsg::Unavailable(e));
                ctx.request_repaint();
                None
            }
        };

        let mut direct_active = false;
        let mut last_v4: Option<[[u8; 3]; 4]> = None;
        let mut last_ui_repaint = Instant::now() - std::time::Duration::from_millis(50);

        while let Ok(mut cmd) = cmd_rx.recv() {
            // Only coalesce consecutive async DirectFrame commands so sync Probe/Apply never get dropped.
            if matches!(cmd, LightCmd::DirectFrame(_)) {
                while let Ok(newer) = cmd_rx.try_recv() {
                    match newer {
                        LightCmd::DirectFrame(_) => cmd = newer,
                        other => {
                            if let (LightCmd::DirectFrame(colors), Some(c)) = (&cmd, &ctrl) {
                                if let Ok(mut d) = diag_worker.lock() {
                                    let _ = c.apply_direct_frame_with_diag(
                                        colors,
                                        &mut direct_active,
                                        &mut last_v4,
                                        &mut d,
                                    );
                                }
                            }
                            cmd = other;
                            break;
                        }
                    }
                }
            }
            match cmd {
                LightCmd::Apply(cfg) => {
                    direct_active = false;
                    last_v4 = None;
                    let res = match &ctrl {
                        Some(c) => {
                            if let Ok(mut d) = diag_worker.lock() {
                                d.direct_active = false;
                                d.last_frame = None;
                                c.apply_with_diag(&cfg, &mut d)
                            } else {
                                Err("诊断状态锁定失败".to_owned())
                            }
                        }
                        None => Err("灯光设备不可用".to_owned()),
                    };
                    let _ = evt_tx.send(LightMsg::Applied(res));
                    ctx.request_repaint();
                }
                LightCmd::DirectFrame(colors) => {
                    if let Some(c) = &ctrl {
                        if let Ok(mut d) = diag_worker.lock() {
                            let _ = c.apply_direct_frame_with_diag(
                                &colors,
                                &mut direct_active,
                                &mut last_v4,
                                &mut d,
                            );
                        }
                        if last_ui_repaint.elapsed() >= std::time::Duration::from_millis(33) {
                            last_ui_repaint = Instant::now();
                            ctx.request_repaint();
                        }
                    }
                }
                LightCmd::DirectFrameSync { colors, reply } => {
                    let snap = if let Ok(mut d) = diag_worker.lock() {
                        if let Some(c) = &ctrl {
                            let _ = c.apply_direct_frame_with_diag(
                                &colors,
                                &mut direct_active,
                                &mut last_v4,
                                &mut d,
                            );
                        }
                        d.clone()
                    } else {
                        LightDiagSnapshot::default()
                    };
                    if last_ui_repaint.elapsed() >= std::time::Duration::from_millis(33) {
                        last_ui_repaint = Instant::now();
                        ctx.request_repaint();
                    }
                    let _ = reply.send(snap);
                }
                LightCmd::Probe(reply) => {
                    let snap = if let Ok(mut d) = diag_worker.lock() {
                        if let Some(c) = &ctrl {
                            c.probe_into(&mut d);
                        }
                        d.clone()
                    } else {
                        LightDiagSnapshot::default()
                    };
                    let _ = reply.send(snap);
                }
            }
        }
    });

    (cmd_tx, evt_rx, diag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn awcc_effect_list_matches_official_one_zone_presets() {
        let all = LightEffect::all();
        assert_eq!(all.len(), 7);
        let labels: Vec<&str> = all.iter().map(|e| e.label()).collect();
        assert_eq!(
            labels,
            vec!["常亮", "脉冲", "变形", "闪烁", "频谱", "默认蓝", "熄灭"]
        );
        assert!(!LightEffect::Solid.is_dynamic());
        assert!(!LightEffect::DefaultBlue.is_dynamic());
        assert!(!LightEffect::Off.is_dynamic());
        assert!(LightEffect::Pulse.is_dynamic());
        assert!(LightEffect::Morph.is_dynamic());
        assert!(LightEffect::Blink.is_dynamic());
        assert!(LightEffect::Spectrum.is_dynamic());
        assert!(LightEffect::Morph.is_dual_color());
        assert!(!LightEffect::Pulse.is_dual_color());
        assert!(!LightEffect::Spectrum.is_dual_color());
        assert_eq!(DEFAULT_BLUE_RGB, [0x00, 0x78, 0xFF]);
    }
}
