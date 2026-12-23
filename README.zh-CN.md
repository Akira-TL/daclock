<div align="center">

<img src="assets/daclock.svg" width="112" height="112" alt="DacLock Logo" />

# DacLock

**Windows 用户态动态采样率 WASAPI 独占音频宿主**

基于 **Rust + Win32 + WASAPI 独占输出 + 无锁共享内存 IPC** 构建  
原码无损自动切频 · 虚拟声卡无感混音 · 无托盘纯后台静默常驻

[English](./README.md) | **简体中文**

[![License: MIT](https://img.shields.io/badge/License-MIT-10b981?style=flat-square)](./LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-ea580c?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0284c7?style=flat-square)](#为何专注-windows)
[![UI i18n](https://img.shields.io/badge/UI-%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87%20%7C%20English-6366f1?style=flat-square)](#-核心特性)

[核心特性](#-核心特性) · [系统架构](#-系统架构) · [硬件测试范围与欢迎贡献](#-硬件测试范围与社区共建) · [快速上手](#-快速上手) · [从源码构建](#-从源码构建)

</div>

---

## 🎯 为什么需要 DacLock？

在 Windows 上听高解析度无损音乐，长期存在一个两难问题：
- **WASAPI 共享模式**：所有软件可以同时出声，但系统混音器会把所有音乐强制重采样到单一固定采样率（如 48 kHz），破坏原码直通；
- **WASAPI 独占模式**：DAC 可以跟随曲目自动切换真实采样率，但一旦独占，浏览器、聊天软件、系统提示音和游戏会全部静音。

**DacLock 在纯用户态彻底解决这个矛盾**：它接管物理 DAC 的 WASAPI 独占输出，自动跟随音乐播放器实时切换硬件采样率（44.1 / 48 / 88.2 / 96 / 176.4 / 192 / 352.8 / 384 kHz），同时在后台监听已签名的虚拟声卡（如 **VB-CABLE**），仅在系统其他软件发声时进行高精度重采样与防削波软限幅混音。

### 为何专注 Windows？
- **Linux** 已有原生的 **PipeWire** 动态采样率协商（`default.clock.allowed-rates`）与 ALSA `hw` 直通，无需虚拟声卡中转；
- **macOS** 已有原生的 **CoreAudio HAL Hog Mode** 与系统级 Process Tap（macOS 14.2+）；
- 因此 **DacLock 专注深耕 Windows 10/11**，把 WASAPI 独占切频、虚拟声卡混音与轻量后台常驻做到极致。

---

## ✨ 核心特性

- **默认自动模式**：自动跟随播放器下发的权威采样率（超出 DAC 上限时自动整数分频降级），并自动混合虚拟声卡声音，无需手动干预。
- **静音旁路原码直通**：当系统无声且音乐主音量为 `0 dB` 时，主音频流零 DSP 触碰原码直通物理 DAC，完整支持 **32-bit**、**24-bit in 32-bit**、**24-bit packed（3 字节打包）** 与 **16-bit** 独占格式。
- **防削波软限幅混音与逐样本闪避**：系统发声时通过 `rubato` 高精度 Sinc 重采样对齐硬件时钟，支持平滑无拉链噪声的逐样本自动闪避（`-12 dB`）与 tanh 软限幅防削波。
- **全模式独立增益控制**：音乐主音量（`-24 dB ~ 0 dB`）与系统副音量（`-36 dB ~ 0 dB`）在直通、混音与待机状态下均实时生效。
- **无托盘纯后台静默常驻**：支持在控制面板或托盘右键菜单中一键隐藏右下角托盘图标并转入后台常驻；随时再次运行 `daclock.exe` 即可通过单实例机制重新唤起控制面板。
- **中英文双语原生界面**：默认跟随 Windows 系统语言，支持在控制面板与托盘右键菜单中即时切换简体中文 / English。
- **异常安全还原**：切换至安全待机/游戏直通或退出时自动释放独占锁并还原 Windows 默认播放设备（含 panic 异常兜底钩子）。

---

## 🏗️ 系统架构

```mermaid
flowchart LR
  Player["音乐播放器（如 BitAria）"] -->|"命名管道（JSON-Lines 控制通道）"| Host["DacLock 音频宿主引擎"]
  Player -->|"无锁共享内存 SPSC 环形缓冲（i32 PCM）"| Host
  Apps["其他 Windows 应用（浏览器 / 游戏 / 聊天）"] -->|"Windows 默认播放设备"| VBCable["虚拟声卡（VB-CABLE）"]
  VBCable -->|"WASAPI 共享环回采集"| Resampler["Sinc 重采样 + 抗抖动缓冲"]
  Resampler --> Host
  Host -->|"系统无声且 0 dB：原码直通<br/>系统发声：软限幅混音 + 闪避"| DAC["物理 DAC（WASAPI 独占）"]
```

### 仓库模块总览

| 目录 / Crate | 职责说明 |
| :--- | :--- |
| `crates/daclock-ipc` | 缓存行对齐的无锁 SPSC 共享内存 PCM 环形缓冲与命名管道控制协议（`daclock-ipc`） |
| `crates/daclock` | 核心采样率协商引擎、`rubato` Sinc 重采样、软限幅/逐样本闪避混音器、WASAPI 独占与环回后端、Win32 原生控制面板与托盘 |
| `assets/` | 专属矢量图标（`daclock.svg` / 多尺寸 `.ico`）与 Windows Common Controls v6 / PerMonitorV2 DPI 清单 |
| `docs/` | 架构决策记录（ADR）、IPC 协议规范与 Windows WASAPI 动态采样率调研文档 |

---

## 🤝 硬件测试范围与社区共建

> [!IMPORTANT]
> **手头测试设备有限，诚挚欢迎社区实机测试与 PR 贡献！**
>
> 受限于个人持有的硬件条件，目前我们仅在常规桌面双声道 USB DAC 与标准 Windows 环境下完成了实机验证。像 **杜比全景声（Dolby Atmos）/ Windows 空间音效、多声道 HDMI / AVR 功放、DSD/DoP 链路、各类发烧级 USB / I2S 解码器与特殊声卡驱动** 等场景，我们非常希望能逐一适配与实测，但目前确实有心无力。
>
> 如果你手头有这些设备，或在特定声卡/驱动上遇到兼容问题：
> - 非常欢迎提交 **Issue** 反馈你的设备型号、驱动版本与测试表现；
> - 更欢迎直接提交 **Pull Request** 一起完善硬件适配与实机验证！

---

## 🚀 快速上手

1. 安装 **VB-CABLE** 虚拟声卡（[vb-audio.com/Cable](https://vb-audio.com/Cable/)），或直接使用 **BitAria** Windows 一键离线安装器（已内置 DacLock 与 VB-CABLE）。
2. 运行 `daclock.exe`（传入 `--background` 可直接静默后台启动）。
3. DacLock 会自动识别物理 DAC 与 `CABLE Input`，默认进入**自动模式**，并在以下通道等待播放器接入：
   - 控制管道：`\\.\pipe\daclock-control-v1`
   - 共享内存：`Local\daclock-pcm-ring-v1`
4. 右键右下角托盘图标可快速切换模式、切换中英文，或点击**隐藏托盘图标（后台静默常驻）**；隐藏后随时再次运行 `daclock.exe` 即可重新打开控制面板。

---

## 🛠️ 从源码构建

```bash
# 运行核心引擎、DSP 混音与 IPC 协议单元测试
cargo test --workspace

# 在 Linux 上交叉编译 Windows x64 发布版（需 cargo-xwin 与 llvm-rc）
./scripts/build-windows.sh

# 在 Windows 原生构建
cargo build --release -p daclock
```

---

## 📚 相关文档与许可证

- [IPC 协议规范](./docs/ipc-protocol.md)
- [核心引擎架构](./docs/engine-architecture.md)
- [Windows 宿主实现说明](./docs/windows-host.md)
- [架构决策记录（ADR）](./docs/adr/)

本项目基于 [MIT License](./LICENSE) 开源。
