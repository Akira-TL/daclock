# `DacLock` 核心音频引擎架构说明

本文档记录 `crates/daclock` 核心层与平台适配层的接缝边界、采样率协商策略及静音旁路机制。

## 平台接缝（`AudioBackend`）

所有 Windows WASAPI 与端点路由调用均收口在 `AudioBackend` 特征边界：
- `supported_sample_rates`：枚举物理 DAC 独占模式支持的采样率集合；
- `open_exclusive` / `release_exclusive`：按目标采样率重建或释放物理 DAC 独占会话；
- `write_exclusive_samples`：向硬件独占缓冲区提交 `i32` 样本块；
- `read_system_loopback`：从固定 `48 kHz` 虚拟声卡环回捕获系统回环副流；
- `set_default_playback_to_virtual` / `restore_default_playback_to_physical`：托管与恢复系统默认播放设备。

跨平台核心引擎通过 `MemoryAudioBackend` 在 WSL Linux 侧即可完成全量黑盒行为验证。

## 采样率协商与暂停保频

1. 目标采样率在硬件支持列表中时原生直开，`integer_downsampled = false`；
2. 超出硬件上限时，在所有满足 `rate < source_rate && source_rate % rate == 0` 的支持采样率中取最大值（例如 `384 kHz → 192 kHz`、`352.8 kHz → 176.4 kHz`），置 `integer_downsampled = true`；
3. 暂停播放时保留当前物理硬件采样率不重建流；新曲目采样率与当前硬件一致时不重复打开设备。

## 静音检测迟滞与按位无损旁路

- 任意系统回环样本绝对值超过 `silence_threshold` 时立即唤醒混音（零迟滞）；
- 系统回环连续 `silence_hysteresis_blocks` 个渲染块均低于静音阈值后进入**静音旁路直通**，直接将输入 `primary_samples` 切片送入 `write_exclusive_samples`，不经过任何浮点缩放、重采样或限幅器，确保 `16 / 24 / 32-bit` 整数样本按位完全一致。

## 异步重采样、防削波软限幅与运行模式

- **异步重采样（`LoopbackResampler`）**：基于 `rubato::SincFixedIn`（Blackman-Harris 窗）将固定 `48 kHz` 系统回环副流重采样至当前物理 DAC 主时钟采样率（当目标同为 `48 kHz` 时零重采样直通）；重采样器仅在初始化或采样率变化时重建，不在音频回调热路径分配。
- **防削波软限幅混音（`SoftLimiterMixer`）**：两路按独立分贝增益叠加后，在 `|x| <= 0.85` 区间保持 `1:1` 线性无染色，超出软拐点后以 `tanh` 平滑压限保证输出严格落于 `(-1.0, 1.0)`，杜绝硬截断削波；启用闪避时系统发声平滑压低主音乐增益、静默后平滑恢复。
- **模式切换与断连回退**：`FocusExclusive` 强制丢弃系统副流并按位直通主时钟流；`GamingBypass` 释放物理 DAC 独占句柄并在启用自动托管时恢复 Windows 默认播放设备；客户端断连后清空 `source_format` 并持续转发系统回环副流，保证电脑不断音。
