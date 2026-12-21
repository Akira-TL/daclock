# Windows 端到端链路验收指南

本文档用于在不依赖完整图形音乐播放器的前提下，直接在 Windows 宿主机验证 `daclock.exe` 的动态采样率切换、静音旁路直通、防削波软限幅混音、模式切换及断连恢复。

## 一、在 WSL 中一键构建 Windows 发布产物

```bash
./scripts/build-windows.sh
```

构建日志输出至 `logs/build-windows.log`，产物位于：
- `target/x86_64-pc-windows-msvc/release/daclock.exe`
- `target/x86_64-pc-windows-msvc/release/daclock-cli.exe`

## 二、Windows 宿主机端到端验收步骤

1. **前置准备**：确认已安装固定 `48 kHz` 签名虚拟声卡（如 `VB-CABLE`，端点名称包含 `CABLE Input`），并连接外置数模转换器（Digital-to-Analog Converter, DAC）。
2. **启动音频宿主**：在 PowerShell 启动 `daclock.exe`，确认系统托盘出现 `DacLock Audio Host` 图标，且 Windows 默认播放设备已切换至虚拟声卡。
3. **动态采样率与静音旁路验收**：保持系统其他应用静音，在另一个 PowerShell 窗口执行：
   ```powershell
   .\daclock-cli.exe --rates 44100,96000,192000 --bits 24 --freq 440 --seconds 4
   ```
   核对输出日志中 `hardware_sample_rate_hz` 依次切换为 `44100` → `96000` → `192000`、`operating_mode` 为 `SilentBypassBitPerfect`，且物理 DAC 面板指示灯同步变灯。
4. **系统音频并发软限幅混音验收**：在浏览器或系统播放音频的同时再次执行上述 `daclock-cli.exe` 命令，确认音乐测试音与系统声音同时清晰输出且无削波爆音。
5. **专注免打扰与游戏直通模式验收**：右键托盘切换 `Focus Exclusive Mode`（确认系统声被屏蔽、仅输出原码测试音），再切换 `Gaming Bypass Mode`（确认独占释放且 Windows 默认播放设备恢复为物理 DAC）。
6. **异常断连与退出恢复验收**：在 `daclock-cli.exe` 播放途中直接 `Ctrl+C` 强杀客户端，确认系统音频不断流；随后右键托盘选择 `Exit DacLock`，确认 Windows 默认播放设备自动还原至物理 DAC。
7. **Windows 原生 IPC 集成测试**：在 PowerShell 运行 `cargo test -p daclock-ipc --test windows_ipc_integration`（或直接运行 `cargo xwin test --no-run` 产出的 `windows_ipc_integration-*.exe`）。
