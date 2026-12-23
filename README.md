<div align="center">

<img src="assets/daclock.svg" width="112" height="112" alt="DacLock Logo" />

# DacLock

**Windows User-Mode Dynamic Sample-Rate WASAPI Exclusive Audio Host**

Built with **Rust + Win32 + WASAPI Exclusive + Lock-Free Shared Memory IPC**  
Bit-Perfect Auto Rate Switching · Seamless Virtual-Cable System Mixing · Zero-Tray Silent Background Mode

**English** | [简体中文](./README.zh-CN.md)

[![License: MIT](https://img.shields.io/badge/License-MIT-10b981?style=flat-square)](./LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-ea580c?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0284c7?style=flat-square)](#why-windows-only)
[![UI i18n](https://img.shields.io/badge/UI-English%20%7C%20%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-6366f1?style=flat-square)](#-features)

[Features](#-features) · [Architecture](#-architecture) · [Hardware Testing & PRs Welcome](#-hardware-coverage--contributions-welcome) · [Quick Start](#-quick-start) · [Build from Source](#-build-from-source)

</div>

---

## 🎯 Why DacLock?

On Windows, audiophiles have long been forced into an uncomfortable trade-off:
- **WASAPI Shared Mode** mixes all apps smoothly, but resamples every lossless/Hi-Res track to a single fixed Windows mixer rate (e.g., 48 kHz).
- **WASAPI Exclusive Mode** delivers bit-perfect dynamic sample-rate switching to your DAC, but silences every other application on your PC (browser, Discord, notifications, games).

**DacLock solves this cleanly in user mode**: it holds exclusive access to your physical DAC, automatically locks the hardware sample rate to match your music player (44.1 / 48 / 88.2 / 96 / 176.4 / 192 / 352.8 / 384 kHz), and transparently captures and mixes system audio routed through a signed virtual cable (such as **VB-CABLE**) whenever system audio is active.

### Why Windows-Only?
- **Linux** already supports native per-stream dynamic sample-rate negotiation via **PipeWire** (`default.clock.allowed-rates`) and direct ALSA `hw` passthrough without needing a virtual sound card.
- **macOS** natively supports **CoreAudio HAL Hog Mode** and Process Tap (macOS 14.2+).
- Therefore, **DacLock is laser-focused on Windows 10/11**, perfecting WASAPI Exclusive output, virtual-cable loopback mixing, and lightweight background operation.

---

## ✨ Features

- **Auto Mode by Default**: Automatically follows the connected player's authoritative sample rate (with integer-divisor fallback when a track exceeds DAC limits) and automatically mixes virtual-cable system audio.
- **Bit-Perfect Silent Bypass**: When system audio is silent and primary music gain is `0 dB`, PCM samples pass straight to your DAC untouched (supports **32-bit**, **24-bit in 32-bit**, **24-bit packed**, and **16-bit** WASAPI Exclusive layouts).
- **Soft-Limited Mixing & Per-Sample Ducking**: When system audio plays, DacLock resamples virtual-cable loopback via high-precision Sinc interpolation (`rubato`), applies smooth per-sample ducking (optional `-12 dB`), and prevents digital hard clipping with a smooth tanh soft limiter.
- **Independent Music & System Gain**: Adjust primary music gain (`-24 dB` to `0 dB`) and system loopback gain (`-36 dB` to `0 dB`) in real time across all modes.
- **Silent Background Resident Mode**: Hide the system tray icon from either the control panel or the grouped tray right-click menu; relaunch `daclock.exe` anytime to bring the control panel back via single-instance wakeup.
- **Bilingual Native UI (English & 简体中文)**: Automatically follows Windows system language with instant live switching in the panel or tray menu.
- **Safe Recovery**: Switching to Standby/Gaming Bypass or exiting DacLock automatically releases the exclusive lock and restores your physical DAC as the Windows default playback device (including panic hooks).

---

## 🏗️ Architecture

```mermaid
flowchart LR
  Player["Music Player (e.g. BitAria)"] -->|"Named Pipe (JSON-Lines Control)"| Host["DacLock Host Engine"]
  Player -->|"Shared Memory Lock-Free SPSC Ring (i32 PCM)"| Host
  Apps["Other Windows Apps (Browser / Games / Chat)"] -->|"Windows Default Device"| VBCable["Virtual Cable (VB-CABLE)"]
  VBCable -->|"WASAPI Shared Loopback"| Resampler["Sinc Resampler + Jitter Buffer"]
  Resampler --> Host
  Host -->|"Silent & 0 dB: Bit-Perfect Bypass<br/>Active System: Soft-Limited Mix + Ducking"| DAC["Physical DAC (WASAPI Exclusive)"]
```

### Workspace Layout

| Crate / Path | Responsibility |
| :--- | :--- |
| `crates/daclock-ipc` | Lock-free cache-line-aligned SPSC shared-memory PCM ring buffer & Named Pipe JSON-Lines control protocol (`daclock-ipc`) |
| `crates/daclock` | Core rate negotiation engine, `rubato` Sinc resampler, soft-limiter/ducking mixer, WASAPI Exclusive/Loopback backend, and native Win32 control panel/tray |
| `assets/` | Custom vector icon (`daclock.svg` / multi-size `.ico`) and Windows Common Controls v6 + PerMonitorV2 DPI manifest |
| `docs/` | Architecture Decision Records (ADRs), IPC protocol spec, and WASAPI dynamic sample-rate research notes |

---

## 🤝 Hardware Coverage & Contributions Welcome

> [!IMPORTANT]
> **Limited Test Hardware — Community Testing & PRs Are Warmly Welcome!**
>
> As an independent open-source project, we only have access to a small number of desktop stereo USB DACs and standard Windows setups. We would love to test and optimize **Dolby Atmos / Windows Spatial Sound, multi-channel HDMI / AVR receivers, DSD/DoP pipelines, ASIO bridges, and exotic high-rate USB/I2S DACs**, but we simply do not own that hardware.
>
> If you own any of these devices or encounter quirks with specific drivers/DACs:
> - Please open an **Issue** with your DAC model, driver version, and supported WASAPI formats;
> - Even better, **Pull Requests** with fixes, driver workarounds, or hardware test reports are hugely appreciated!

---

## 🚀 Quick Start

1. Install **VB-CABLE** from [vb-audio.com/Cable](https://vb-audio.com/Cable/) (or use the one-click **BitAria** Windows installer, which bundles both DacLock and VB-CABLE).
2. Run `daclock.exe` (or `daclock.exe --background` to launch silently).
3. DacLock automatically detects your physical DAC and `CABLE Input`, enters **Auto Mode**, and begins listening on:
   - Control Pipe: `\\.\pipe\daclock-control-v1`
   - Shared Memory Ring: `Local\daclock-pcm-ring-v1`
4. Right-click the tray icon to switch modes, switch language (`English` / `简体中文`), or select **Hide Tray Icon (Run Silently)** for zero-clutter background operation. Launch `daclock.exe` again anytime to reopen the panel.

---

## 🛠️ Build from Source

```bash
# Run cross-platform core engine, DSP, and IPC contract tests
cargo test --workspace

# Cross-compile Windows x64 release binaries from Linux (requires cargo-xwin + llvm-rc)
./scripts/build-windows.sh

# Native Windows build
cargo build --release -p daclock
```

---

## 📚 Documentation & License

- [IPC Protocol Specification](./docs/ipc-protocol.md)
- [Engine Architecture](./docs/engine-architecture.md)
- [Windows Host Design](./docs/windows-host.md)
- [ADRs](./docs/adr/)

Released under the [MIT License](./LICENSE).
