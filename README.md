# DacLock

面向外置数模转换器（Digital-to-Analog Converter, DAC）与耳放用户的 Windows 用户态动态采样率音频宿主与系统回环混音守护程序。

## 组件构成

- **`daclock`（`crates/daclock`）**：常驻系统托盘的音频宿主进程。通过 Windows 音频会话应用程序编程接口（Windows Audio Session API, WASAPI）独占模式主控物理 DAC 硬件采样率，同时通过 WASAPI 环回捕获读取固定采样率虚拟声卡（如 `VB-CABLE`）中的系统回环副流并按需执行实时异步采样率转换（Asynchronous Sample Rate Conversion, ASRC）混音；当系统副流静音时自动进入静音旁路直通状态以保证原码输出。
- **`daclock-ipc`（`crates/daclock-ipc`）**：开放的强类型本地进程间通信（Inter-Process Communication, IPC）协议库，供任意兼容的本地音频源客户端与 `daclock` 进行目标采样率握手、链路状态订阅（通过 Windows 命名管道）及低抖动脉冲编码调制（Pulse-Code Modulation, PCM）采样帧传输（通过共享内存无锁环形缓冲区）。

## 文档导航

- 领域词汇表：[CONTEXT.md](./CONTEXT.md)
- 架构决策记录：[docs/adr/](./docs/adr/)
- Windows 音频栈与动态采样率调研：[docs/research/windows-wasapi-dynamic-sample-rate.md](./docs/research/windows-wasapi-dynamic-sample-rate.md)
- Git 身份门禁说明：[docs/git-identity-guard.md](./docs/git-identity-guard.md)

## 许可证

本项目基于 [MIT License](./LICENSE) 开源。
