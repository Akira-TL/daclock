# `daclock.exe` Windows 音频宿主运行与平台适配说明

本文档说明 `crates/daclock/src/platform_win/` 的模块职责、线程模型与 Windows 默认播放设备恢复兜底机制。

## 线程模型与实时热路径约束

1. **实时音频渲染线程（MMCSS `Pro Audio` 优先级）**：
   - 启动时通过 `AvSetMmThreadCharacteristicsW("Pro Audio")` 提升线程调度优先级；
   - 持有 `WasapiAudioBackend` 与 `DacLockEngine`，以事件驱动 WASAPI 独占模式（`AUDCLNT_SHAREMODE_EXCLUSIVE | AUDCLNT_STREAMFLAGS_EVENTCALLBACK`）渲染至物理 DAC；
   - 通过非阻塞 `mpsc::Receiver::try_recv` 消费控制命令与托盘原子模式槽位（`AtomicU8`），从 `RingConsumer` 读取 PCM 帧后写入预分配定容缓冲，热路径零堆分配、零互斥锁、零日志 I/O。
2. **命名管道控制面线程**：
   - 监听 `\\.\pipe\daclock-control-v1`，将客户端 `ControlRequest` 转发给音频线程处理并同步回传 `ControlResponse`；
   - 捕获 `TransportError::Disconnected` 后立即通知音频线程执行 `on_client_disconnected()`，无缝回退至纯系统回环转发，并继续等待下一个客户端连接。
3. **系统托盘主线程（`Shell_NotifyIconW`）**：
   - 注册隐藏 Win32 消息窗口并挂载托盘图标与右键菜单（切换自动静音旁路/软限幅混音、专注免打扰模式、游戏直通模式与退出宿主），所有状态切换仅写原子槽位不阻塞音频线程。

## 默认播放设备托管与退出兜底

- 启动时当 `HostConfig::auto_route_default_device == true` 且检测到已签名虚拟声卡端点（默认匹配 `CABLE Input`）时，通过 `IPolicyConfig::SetDefaultEndpoint` 将默认播放设备切至虚拟声卡；
- 进入**游戏直通模式**、托盘正常退出、`Ctrl+C`（`SetConsoleCtrlHandler`）或主线程发生 `panic`（`std::panic::set_hook`）时，均自动将默认播放设备恢复为启动前记录的物理 DAC 端点。
