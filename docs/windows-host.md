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
3. **纯 Win32 原生控制面板与系统托盘主线程（`Shell_NotifyIconW`）**：
   - 使用 Windows 原生控件渲染轻量控制窗口（零第三方 GUI 依赖、零 GPU 上下文），支持物理 DAC / 虚拟声卡下拉选择与刷新、实时链路状态看板、运行模式切换、主/副流分贝增益滑块与闪避开关，以及一键打开 `VB-CABLE` 官方下载页引导；
   - 配置自动持久化于 `%APPDATA%\DacLock\config.json`；点击窗口关闭最小化至托盘，单击/双击托盘图标重新呼出，右键托盘退出时自动释放独占并还原系统默认播放设备。

## 防静音安全待机与退出兜底

- 启动时若未检测到可用虚拟声卡（默认匹配 `CABLE Input`），宿主自动进入**安全待机（`GamingBypass`）**，绝不锁死物理 DAC 导致系统失声，待用户在控制面板完成虚拟声卡安装并点击“应用并接管”后再启用独占与环回混音；
- 当 `HostConfig::auto_route_default_device == true` 且已选定虚拟声卡时，接管后通过 `IPolicyConfig::SetDefaultEndpoint` 将默认播放设备切至虚拟声卡；进入**游戏直通模式**、托盘正常退出、`Ctrl+C` 或主线程发生 `panic` 时均自动恢复物理 DAC 为默认播放设备。
