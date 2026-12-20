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

## 初始化时序（用户要求"时序也要参照前辈"，已按 AlienFan SDK v2 Probe() 重写）

前辈 `Control::Probe()` 的时序（`alienfan-SDK.cpp:135-235`），本项目逐条对齐：

1. **sysType 探测**：`for sysType = 0..2`，用 `GetMethod(commandList[functionID[sysType][getPowerID]])` 试探哪套方法可用。
   - sysType=0 → `Thermal_Information` / `Thermal_Control`
   - sysType=1 → `GetThermalInfo2` / `SetThermalControl2`
   - 本项目：用 `get_method()` 探测，不再假定某一套。
2. **能力探测**：用 `GetMethod` 检查 `GameShiftStatus`(G-Mode)、`TccControl`、`MemoryOCControl` 是否存在，不存在则不提供对应 UI。
   - 本项目：`is_gmode` / `is_tcc` / `is_xmp` 三个开关，界面显示"支持/不支持"。
3. **System ID**：`CallWMIMethod(getSysID, 2)`。
4. **TCC 上限**：若 TCC 可用，读 `maxTCC` / `maxOffset`（`GetMethod` 之后才读）。
5. **设备枚举**：`while ((funcID = CallWMIMethod(getPowerID, fIndex)) > 0)` 递增枚举，按返回值分类：
   - `< 0xa0` 或 `== 0x132` → 风扇
   - `0xa0..0xff` → 电源模式
   - `>= 0x100` → 传感器
   - 本项目：**不再遍历固定 ID 范围**，严格按此分类和递增终止。

**我之前的错误**（已修正）：第一版直接假定 V2 方法集、用固定 ID 范围遍历、无脑调用 TCC/XMP——这是"想当然瞎填"，正是用户指出的问题。现全部按前辈时序实现。

## 第二轮对齐（用户要求"继续读两家前辈，尽量一次成功"）

又从两家源码发现并修复了 4 个细节：

1. **Unlock 时序**（AlienFan SDK `Unlock()`）：手动调速前需要 `SetPower(0)` 解锁。**修正**：不能在每次 `set_fan_boost()` 里调 `unlock()`——那会重置所有风扇（用户实测"调一个另一个恢复默认"）。正确做法是切到「自定义」模式时统一解锁（切模式=SetPower(Custom)），单次调速不再重复 unlock。
2. **温度垃圾值过滤**（AlienFan `GetTempValue`）：`awt > 150 ? -1 : awt`——AWCC 温度偶尔返回高达 5000°C 的无效值。`sensor_temperature()` 已加 `t <= 150` 过滤。
3. **Balanced mode patch**（tcc-g15 `ApplyThermalMode`）：部分机型均衡模式需用 USTT(0xA0) 而非 0x97。初始化时试探一次，`set_mode(Balanced)` 用探测到的值。
4. **G-Mode 两步时序**（AlienFan `SetGMode`）：先 `SetPower(0xab)` 再 `CallWMIMethod(setGMode)`。已实现。

### 已知差异（不强制对齐，标注原因）

- **DoStopAWCC**：AlienFan 启动会按需禁用 AWCC 服务避免冲突（配置项 `awcc_disable`）。本项目**不做**——停服务属于外部副作用，且用户 AWCC 正常在用。若实机发现冲突，再考虑加可选开关。
- **ESIF/SSD/OHM 额外传感器**：AlienFan 还从 `EsifDeviceInformation`、`MSFT_PhysicalDiskToStorageReliabilityCounter`、OpenHardwareMonitor 读温度。本项目只用 AWCC 传感器——egui 版定位是轻量替代，不接第三方监控源。
- **Fan curve 自动调速**：AlienFan GUI 有风扇曲线（按温度自动调速）+ `CheckFanOverboost` 后台线程。本项目只提供手动调速 + 模式切换，曲线属二期功能。
- **AC 供电状态**：AlienFan 读 `GetSystemPowerStatus`。本项目未显示，非核心。

## 实机测试第一轮（用户截图）发现的两个问题（已修）

### 1. 中文方块（□□□□）

**原因**：egui 内置字体（ProggyClean）不含 CJK 字形。这不是编码问题——C++ 版的 MBCS 问题换技术栈后已不存在，但 egui 默认字体本身没有中文字形。

**修复**：运行时从 `C:\Windows\Fonts\msyh.ttc`（微软雅黑）加载字体到 `FontDefinitions`，Proportional 和 Monospace 都设为首选。不内嵌字体（避免 exe 膨胀 ~20MB）。API 来源：egui 0.31 FontDefinitions 文档。

### 2. `HRESULT Call failed with: 0x80041010`（WBEM_E_INVALID_CLASS）

**原因**：`wmi` crate 的 `query::<T>()` 用 **Rust 结构体名**生成 WQL（`SELECT * FROM AwccInstance`），而实际 WMI 类名是 `AWCCWmiMethodFunction` → 类不存在。

**修复**：改用 `raw_query("SELECT __Path FROM AWCCWmiMethodFunction")`，类名完全显式控制，不依赖 crate 内部的类型名推导。

## 实机测试第二轮（用户截图）——发现的三个问题（已修）

### 1. 设备枚举错误：风扇 0 个、传感器 254(0xFE)

**根因（重大 bug）**：我的 `dev_call` 按 **sub 值**分发 WMI 方法，但前辈是按 **com 功能索引**查 `functionID[sysType][com]` 选方法。sub=2 这一个值，在 com=6(setFanBoost)/8(getGMode)/10(getSysID)/11(getFanSensor)/14(getMaxOffset)/17(getXMP) 六处对应**六个不同方法**——按 sub 分发根本分不清。

另外两个常量把索引当成了 sub 码：
- `getPowerID`：索引 0，实际 sub 码是 `dev_controls[0]=3`（我写成 0）
- `getFanSensor`：索引 11，实际 sub 码是 `dev_controls[11]=2`（我写成 11）

**修复**：完整照抄两张表：
- `DEV_CONTROLS[19]` = dev_controls[] 原文
- `FUNCTION_ID_V0[19]` / `FUNCTION_ID_V1[19]` = functionID[][] 原文
- `COMMAND_LIST[8]` = commandList[] 原文
- `com_call(com, arg1, arg2)`：`sub=DEV_CONTROLS[com]`、`method=COMMAND_LIST[FUNCTION_ID[sys][com]]`、`packed=sub|arg1<<8|arg2<<16`

### 2. 静音/性能/全速点了报"机型不支持"

**根因**：当前电源码读到 `0xA0`（USTT_Balanced），System ID=0x0F——这是 **USTT 机型**。我用的是标准码（Quiet=150/Performance=152/FullSpeed=153），USTT 机型要用 USTT 系列（0xA0-0xA5）：
- Balanced=0xA0(160) / Performance=0xA1(161) / FullSpeed=0xA4(164) / Quiet=0xA3(163)

**修复**：初始化时读当前电源码，落在 0xA0-0xA5 则 `ustt=true`，`set_mode` 用 `ustt_code()`。界面显示"模式表: USTT/标准 + 当前电源码"。

注：均衡/G模式/自定义原本能切——均衡恰好之前 USTT patch 猜中 0xA0，G模式 0xAB 是通用码，自定义 0 通用。

### 3. 每次打开弹黑框

**根因**：Rust 默认 bin 是 console 子系统。
**修复**：main.rs 首行 `#![windows_subsystem = "windows"]`。

## 静态检查（用户要求"以后先静态检查"，2026-12-20 执行）

- 本地执行 `cargo check --target x86_64-pc-windows-msvc`：**通过**（exit 0，35.88s）。
- 结果：0 error，6 warning（未使用的常量 `CMD_GET_FAN_SENSORS` 与方法 `set_gmode`/`gmode_status`/`set_tcc`/`set_xmp` 等——均为预留接口，不影响功能）。
- 第一次尝试用 90s timeout 被 SIGTERM(143) 中断，属依赖首次编译耗时，非代码错误；依赖缓存后重跑通过。
- 云端 Actions 同步编译 success（run 50607570333, head 52cc58a），与本地静态检查代码一致。

## 实机校验项（待用户运行后确认）

- G16 7630 的 fan/sensor ID 是否与 tcc-g15 的通用范围（fan 0x31-0x63, sensor 0x01-0x30）吻合
- TCC/XMP 是否可用（G16 7630 未必支持）
- 电源模式切换后，`get_power_raw()` 是否返回设置的码值
