# Windows 动态采样率独占输出与系统音频共存架构调研

## 1. 调研问题边界

针对外置数模转换器（Digital-to-Analog Converter, DAC）与耳放场景，核查以下两个核心工程问题：

1. Windows 现有软件生态是否已能同时满足：**物理 DAC 随音频源采样率动态切换硬件时钟**、**操作系统常规应用正常发声不断流**、**主音频流与系统音频按需实时混音且空闲时自动原码直通**。
2. 在现代 Windows 音频架构与内核驱动签名约束下，何种自研工程架构兼具最低合规壁垒、高实时稳定性与开放扩展能力。

---

## 2. Windows 音频架构底层约束（一手来源核查）

### 2.1 共享模式与独占模式的原生互斥

根据微软 Windows 音频会话应用程序编程接口（Windows Audio Session API, WASAPI）官方文档中 `IAudioClient::Initialize` 的契约说明：

- **共享模式（`AUDCLNT_SHAREMODE_SHARED`）**：所有应用流统一进入 Windows 音频引擎（`audiodg.exe`），按控制面板设定的固定混合格式（通过 `IAudioClient::GetMixFormat` 查询，如 `24-bit / 48000 Hz`）混音；不一致的输入采样率由系统采样率转换（Sample Rate Conversion, SRC）统一重采样，物理硬件时钟保持固定。
  - 来源：Microsoft Learn, *IAudioClient::Initialize method (`audioclient.h`)* (`https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclient-initialize`)
- **独占模式（`AUDCLNT_SHAREMODE_EXCLUSIVE`）**：应用绕过 `audiodg.exe` 与系统音频处理对象（Audio Processing Object, APO），直接以目标脉冲编码调制（Pulse-Code Modulation, PCM）采样率驱动硬件时钟实现原码直通；但独占期间硬件端点被锁定，其他系统应用无法写入该端点。
  - 来源：Microsoft Learn, *Exclusive-Mode Streams* (`https://learn.microsoft.com/en-us/windows/win32/coreaudio/exclusive-mode-streams`)

### 2.2 用户态组件无法独立注册标准系统声卡端点

Windows 播放端点由系统 `AudioEndpointBuilder` 服务枚举内核流类别 `KSCATEGORY_AUDIO` 下的 Windows 驱动程序模型（Windows Driver Model, WDM）/ `PortCls` 拓扑桥接引脚生成；纯用户态驱动程序框架（User-Mode Driver Framework, UMDF）组件不能凭空向系统注册虚拟声卡端点。
- 来源：Microsoft Learn, *Audio Endpoint Builder Algorithm* (`https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-endpoint-builder-algorithm`)

### 2.3 硬件自带多客户端驱动（`Thesycon` 等）的跨时钟域局限

外置 USB DAC 常见的 `Thesycon` USB Audio Class 2.0 驱动虽允许音频流输入输出（Audio Stream Input/Output, ASIO）与 `WDM` 并发打开，但驱动层不内置高质量异步采样率转换（Asynchronous Sample Rate Conversion, ASRC）。当 `ASIO` 客户端将硬件切换至非系统默认采样率时，`WDM` 系统音频会出现占用失败、静音或音高/语速失真。
- 来源：Thesycon Systemsoftware & Consulting GmbH, *TUSBAudio - USB Audio Class 2.0 Driver for Windows* (`https://www.thesycon.de/eng/usb_audiodriver.shtml`)

---

## 3. 现成软件方案核查对比

| 方案类别 | 代表软件 | 同时听系统声音与主音频 | 物理 DAC 随曲目动态切采样率 | 绕过 `audiodg.exe` 混音器 | 核心局限 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| 虚拟音频矩阵 / 调音台 | `VB-Audio Matrix`、`Voicemeeter` | 支持 | **不支持**（固定主时钟） | 输出端支持 `ASIO` / `WASAPI` 独占 | 物理设备固定在单一主时钟频率，高解析音源被重采样至该频率 |
| 自带虚拟声卡的数字信号处理（Digital Signal Processing, DSP）或播放宿主 | `JRiver Media Center`、`CamillaDSP` | **不支持动态采样率主音源与虚拟声卡直播流并发混音** | 仅单路播放时支持 | 输出端支持 `ASIO` / `WASAPI` 独占 | `JRiver` 内部播放与 `WDM` 直播输入互斥；`CamillaDSP` 采样率由静态配置固定 |
| 共享模式格式热切换器 | `WindowsLosslessSwitcher` | 支持 | **支持**（改共享格式） | **否**（仍走 `WASAPI` 共享模式） | 依赖未公开 COM 接口 `IPolicyConfig::SetDeviceFormat`，切频瞬间重建全局音频管线 |

- 来源：
  - VB-Audio Software, *VB-Audio Matrix User Manual* (`https://vb-audio.com/Matrix/index.htm`)
  - JRiver Wiki, *WDM Driver* (`https://wiki.jriver.com/index.php/WDM_Driver`)
  - Henrik Enquist, *CamillaDSP Documentation* (`https://henquist.github.io/`)
  - GitHub `jordanmgibson/WindowsLosslessSwitcher` (`https://github.com/jordanmgibson/WindowsLosslessSwitcher`)

---

## 4. 内核签名成本与用户态宿主架构结论

1. **内核驱动签名门槛**：基于微软 `SysVAD` 编译 `.sys` 虚拟声卡驱动，在启用安全启动的 Windows 10/11 上必须持有企业级扩展验证（Extended Validation, EV）证书并通过微软合作伙伴中心见证签名（Attestation Signing）或 Windows 硬件质量实验室（Windows Hardware Quality Labs, WHQL）认证。
   - 来源：Microsoft Learn, *Attestation signing a kernel driver for public release* (`https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/attestation-signing-a-kernel-driver-for-public-release`)
2. **用户态宿主 + 开放 IPC 结论**：复用已签名虚拟声卡固定在 `48 kHz` 承接系统音频，由纯 `Rust` 编写的 `DacLock` 通过 `AUDCLNT_STREAMFLAGS_LOOPBACK` 环回捕获系统副流、以 WASAPI 独占模式驱动物理 DAC，并对外部音频源客户端暴露命名管道控制面与共享内存无锁数据面，无需内核驱动即可实现系统不断流与动态采样率原码直通。
