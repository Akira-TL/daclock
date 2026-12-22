# DacLock — Windows 动态采样率音频宿主与开放 IPC 协议

面向外置数模转换器（Digital-to-Analog Converter, DAC）与耳放用户的 Windows 用户态音频路由守护进程及本地进程间通信（Inter-Process Communication, IPC）协议，在允许音频源客户端按曲目原始采样率动态驱动物理 DAC 原码输出的同时，保持操作系统其他应用程序的正常发声。

## 核心组件与音频流

**音频宿主（`DacLock` / `daclock`）**：
常驻系统托盘的独立守护进程，通过 Windows 音频会话应用程序编程接口（Windows Audio Session API, WASAPI）独占模式锁定物理 DAC 硬件端点，负责按需重建硬件采样率、托管系统默认输出设备路由，并将系统回环副流按目标时钟混入音乐主时钟流。
_避免混用_：内核虚拟声卡驱动、音频解码播放器

**音频源客户端（Audio Source Client）**：
任何接入 `daclock-ipc` 协议的外部音频播放或数字信号处理程序；客户端自行完成音频容器解封装与脉冲编码调制（Pulse-Code Modulation, PCM）解码，向 `DacLock` 申报目标采样率并写入实时采样帧。
_避免混用_：宿主前端、系统共享音频流

**音乐主时钟流（Primary Music Stream）**：
由音频源客户端经共享内存送入 `DacLock` 的原始 PCM 音频流；其申报的采样率决定物理 DAC 当前的独占硬件输出采样率（当超出或不被物理硬件直接支持时，由 `DacLock` 内部主动完成降采样或速率适配，暂停或空闲时保持上一次硬件频率以避免继电器或锁相环频繁跳变）。
_避免混用_：系统混音流、重采样副流

**系统回环副流（System Loopback Substream）**：
Windows 系统常规应用输出至固定采样率（`48 kHz`）已签名虚拟声卡（如 `VB-CABLE`），再由 `DacLock` 通过 WASAPI 环回捕获读取的全局系统混音流。
_避免混用_：物理声卡直通流、主时钟流

## 运行模式与链路状态

**静音旁路直通（Silent-Bypass Bit-Perfect）**：
当系统回环副流连续处于静音阈值以下时，`DacLock` 完全旁路异步采样率转换（Asynchronous Sample Rate Conversion, ASRC）与混音限幅器，将音乐主时钟流按位无损写入物理 DAC 独占缓冲区的运行状态。
_避免混用_：独占锁死模式、重采样输出

**防削波软限幅混音（Soft-Limited Mixing）**：
当音乐主时钟流与经异步重采样的系统回环副流同时非静音时，`DacLock` 默认启用的混音状态；两路各自应用独立增益后，仅在叠加峰值逼近 `0` 满刻度分贝（Decibels Full Scale, dBFS）时平滑压制限幅，并支持可选的系统发声闪避衰减。
_避免混用_：硬截断削波、固定折半衰减混音

**专注免打扰模式（Focus Exclusive Mode）**：
由用户主动开启、在 `DacLock` 侧主动屏蔽系统回环副流以强制锁定音乐主时钟流原码直通的听音模式。
_避免混用_：系统主音量静音、游戏直通模式

**游戏直通模式（Gaming Bypass Mode）**：
由用户在托盘主动切换、使 `DacLock` 暂时释放对物理 DAC 的 WASAPI 独占句柄并将 Windows 默认播放端点切回物理 DAC，从而消除环回转发缓冲延迟的挂起模式。
_避免混用_：退出宿主进程、静音旁路直通

**音频链路状态（Audio Signal Path State）**：
`DacLock` 通过控制管道向已连接客户端实时广播的端到端硬件链路快照，包含输入流格式（采样率与位深）、物理 DAC 当前独占采样率（含超限整数分频降级标记）以及当前运行模式。
_避免混用_：媒体标签元数据、播放时间轴状态
