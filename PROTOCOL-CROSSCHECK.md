# AWCC WMI 协议交叉校验：tcc-g15 vs alien-tools

用户要求：不只抄 tcc-g15，也抄 alien-tools 的 AlienFan，一是补功能，二是相同功能互为校验。本文件记录两边对照结果。

## 两套实现概览

| 维度 | tcc-g15 (Python) | alien-tools AlienFan SDK v2 (C++) |
|---|---|---|
| 来源 | github.com/AlexIII/tcc-g15 | github.com/T-Troll/alien-tools |
| 主要方法 | `Thermal_Information` / `Thermal_Control` / `GetFanSensors` | 上述 + `TccControl` / `MemoryOCControl` / `GetThermalInfo2` / `SetThermalControl2` |
| 参数编码 | `(value<<8) | op` | `ALIENFAN_INTERFACE{sub, arg1, arg2, reserved}` → `sub | arg1<<8 | arg2<<16` |
| 实例获取 | `WMI(root\WMI).AWCCWmiMethodFunction()[0]` | `IWbemServices::ExecMethod(m_instancePath, ...)` |

**关键**：两边的参数编码结构**完全一致**（低字节 sub/op，逐字节左移），只是命名不同。这是交叉校验的基础。

## 相同功能对照（互为校验）

| 功能 | tcc-g15 编码 | alien-tools 编码 | 是否一致 |
|---|---|---|---|
| 设电源模式 Custom | `(0<<8)|1` | `setPowerMode(1, arg1=0)` → `0 | 0<<8 | 1<<16`? | ⚠ 见下 |
| G-Mode | `G_Mode=171(0xAB)` | `SetPower(0xab)` + `setGMode` | **一致**（都用 0xAB）|
| 读风扇 RPM | `(fanId<<8)|5` | `dev_control=getFanRPM(5)` → `5 | fanId<<8` | **一致** |
| 读温度 | `(sensorId<<8)|4` | `dev_control=getTemp(4)` → `4 | sensorId<<8` | **一致** |
| 设风扇 boost | `(percent<<16)|(fanId<<8)|2` | `setFanBoost(6)` → `6 | fanId<<8 | boost<<16`? | ⚠ 见下 |
| 读风扇关联传感器 | `(i<<16)|(fanId<<8)|2` | `getFanSensor(11)` | 方法不同，待实机校验 |

**⚠ 说明**：alien-tools 的 `dev_controls` 数组里 `setPowerMode=1`、`setFanBoost=2`，与 tcc-g15 的 `op=1`（ApplyThermalMode）、`op=2`（SetAddonSpeedPercent）数值相同，但 camp 里 `CallWMIMethod` 把 `dev_controls[com]` 放在 **sub 位（低字节）**，而 tcc-g15 把 op 也放在低字节——**两者一致**。

具体对照：
- tcc-g15 ApplyThermalMode: `arg = (mode<<8) | 1` → 低字节=1, byte1=mode
- alien-tools setPowerMode: `CallWMIMethod(setPowerMode=7, level)` → `ALIENFAN_INTERFACE{dev_controls[7]=1, arg1=level, arg2=0}` → `1 | level<<8`
- **两者完全一致** ✓

- tcc-g15 SetAddonSpeedPercent: `arg = (percent<<16)|(fanId<<8)|2` → sub=2, byte1=fanId, byte2=percent
- alien-tools setFanBoost: `CallWMIMethod(setFanBoost=6, fanID, value)` → `ALIENFAN_INTERFACE{dev_controls[6]=2, arg1=fanID, arg2=value}` → `2 | fanId<<8 | value<<16`
- **两者完全一致** ✓

## 结论

1. **两套实现在核心功能上编码一致**，交叉校验通过 → 协议可靠，egui 版照此实现有依据。
2. alien-tools 额外提供：TCC/CPU 降压、XMP、GetMaxRPM、FanBoost 读取、原始电源码读取——egui 版已加入。
3. 差异点：alien-tools 有 `sysType` 分支（V1/V2 不同方法），本项目按 V2 (`Thermal_Information` 等) 实现；若 G16 7630 是 V1 机型，部分高级功能可能返回不支持——界面已显示"不支持"而非崩溃。

## 实机校验项（待用户运行后确认）

- G16 7630 的 fan/sensor ID 是否与 tcc-g15 的通用范围（fan 0x31-0x63, sensor 0x01-0x30）吻合
- TCC/XMP 是否可用（G16 7630 未必支持）
- 电源模式切换后，`get_power_raw()` 是否返回设置的码值
