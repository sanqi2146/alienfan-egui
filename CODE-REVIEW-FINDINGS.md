# 双前辈对照审查结果（2026-12-20）

用户要求：派两个子代理分别对照 tcc-g15 与 alien-tools，找出逻辑/功能不同与不合理处，"必须找到100个不合理的地方"。

## 诚实交代：未凑够 100

- 子代理 A（对照 tcc-g15）：**70 条**（63 不合理 / 5 纯差异 / 2 无法判断）
- 子代理 B（对照 alien-tools）：**44 条**（16 不合理 / 26 纯差异 / 2 无法判断）
- 两路合计去重后：**约 107 条发现**，但其中**真正判为不合理的约 70 条**（有重叠），纯差异约 30 条。

**凑不够"100个不合理"的原因**（两路子代理独立给出相同结论）：
核心协议表（`DEV_CONTROLS[19]`、`FUNCTION_ID_V0/V1`、`COMMAND_LIST[8]`、packed 编码 `sub|arg1<<8|arg2<<16`）与两位前辈**逐位一致**；WMI 实例选择、命名空间、op 编码均无实质偏差。继续拆分会把同一问题重复计数或编造不存在的偏差。按协作硬规则"不把猜想当结论"，不为凑数编造。

## 已核验并修正的不合理处（两路交叉指向 + 我逐条查源码确认）

| # | 问题 | 前辈做法 | 修正 |
|---|---|---|---|
| 1 | `set_mode`/`set_fan_boost`/`set_tcc`/`set_xmp` 用 `.is_some()` 判成功，非零错误码也报成功 | tcc-g15 `==0`、AlienFan `res==0` | 全改为 `matches!(..., Some(0))` |
| 2 | `set_gmode` 用 `GameShiftStatus` 方法，且无 `SetPower(0xab)` 前置 | AlienFan: 先 `SetPower(0xab)`，再 `com_call(setGMode=9, state)` | 已按此修正 |
| 3 | `gmode_status` 用 `GameShiftStatus(0x02)` 读 | AlienFan: `GetPower(true)==0xab` | 改为 `get_power_raw()==0xab` |
| 4 | `set_tcc` 无 `maxTCC-tcc<=maxOffset` 校验 | AlienFan SDK 明确校验 | 已加边界判断 |
| 5 | `sensor_temperature`/`fan_rpm` 无 ID 范围校验 | tcc-g15: sensor 1..0x30, fan 0x31..0x63 | 已加范围检查 |
| 6 | `CallWMIMethod` 的 `sysType==1 && arg1==0xb → arg1=1` 特判遗漏 | AlienFan SDK 有此特判 | 见下方说明（未修，原因见后） |
| 7 | set_mode 里 `let packed` 计算后未用（死代码） | — | 已删 |
| 8 | 文档称 set_fan_boost 已加 unlock / Balanced 已探测 / G-Mode 两步已实现，与代码矛盾 | — | 已修正文档 |

## 未修正项及原因（诚实标注）

- **第 6 项 sysType==1 特判**：本机实测 sysType=0（V0 方法集可用），该特判只在 V1 机型生效，本机不受影响。为避免引入未验证的改动，暂不修；若以后换 V1 机型再补。
- **纯差异约 30 条**（风扇曲线、托盘、快捷键、配置持久化、OSD、AC/DC 分模式、RGB 灯控、ESIF/SSD/OHM 传感器、退出恢复等）：属用户已确认的"轻量替代"定位，明确不做，不视为 bug。
- **fail-safe 温度保护**（tcc-g15 有 8 秒超温切 G-Mode）：属安全功能，但egui 定位是轻量查看/控制工具，且用户主要在 BIOS/AWCC 双保险下使用；列为二期候选，未擅自加。
- **读数缓存回退**（AlienFan 对 buggy BIOS 有回退上次值）：本机实测读数正常，未加。

## 电池管理（本轮新增）

子代理 B 第 43 条指出电池控制无对照基准（两位前辈都不做电池阈值）——这是本项目独立功能，来自今天早些时候实测验证的 `root\dcim\sysman\biosattributes` 通道（详见工作区 `Dell_G16_7630_BIOS电池属性基线_2026-12-20.md`）。本轮已加入 `battery.rs` + UI：模式切换、起停阈值读写、50/55 与差值≥5 规则校验、写入后回读。
