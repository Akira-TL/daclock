# `daclock-ipc` 控制面协议与共享内存布局规范

本文档定义 `crates/daclock-ipc` 暴露的控制面帧格式与共享内存无锁环形缓冲区内存布局，作为音频宿主与外部音频源客户端之间的唯一契约文档。

## 一、控制面帧协议

控制面在命名管道上传输以换行符（`\n`）分隔的 UTF-8 JSON 单行帧，所有请求与响应均带 `type` 字段区分消息类型（`snake_case` 命名）。

### 1. 请求帧（`ControlRequest`）

- `hello`：客户端连接握手，携带 `protocol_version` 与 `client_name`。
- `configure_stream`：申报新的**音乐主时钟流**格式（`format.sample_rate_hz`、`format.bit_depth`、`format.channels`）及对应纪元号 `generation`；采样率与声道数均不得为 `0`。
- `pause`：暂停音乐主时钟流播放（宿主保持当前硬件采样率不跳变）。
- `flush`：通知宿主清空旧缓冲并同步至指定 `generation`。
- `set_mode`：切换运行模式（`silent_bypass_bit_perfect`、`soft_limited_mixing`、`focus_exclusive`、`gaming_bypass`）。
- `set_gain_and_ducking`：设置主/副流增益（分贝）与系统发声闪避开关及衰减量；所有浮点值必须为有限数（禁止 `NaN` 或无穷大）。
- `get_signal_path`：主动查询当前**音频链路状态**快照。

### 2. 响应与状态事件帧（`ControlResponse`）

- `ack`：确认收到控制指令，回传当前 `protocol_version`。
- `signal_path`：回传或主动广播当前**音频链路状态**快照（`source_format`、`hardware_sample_rate_hz`、`integer_downsampled`、`operating_mode`、`client_connected`、`generation`）。
- `error`：携带机器错误码 `code` 与可读说明 `message`。

## 二、共享内存无锁 SPSC 环形缓冲区布局

共享内存区域按 `64` 字节对齐，头部固定占 `192` 字节（3 条独立缓存行，避免生产者与消费者在高频原子操作中产生伪共享），紧随其后为 `capacity_samples` 个 `i32` 整数采样槽位（容量须为 `>= 2` 的 2 的幂）。

| 偏移范围 | 缓存行归属 | 字段与类型 | 读写归属与内存序说明 |
| --- | --- | --- | --- |
| `0..64` | Cache Line 0（元数据与纪元） | `magic: u32`（`0x4441434C`）、`version: u32`（`1`）、`capacity_samples: u32`、`channels: u32`、`sample_rate_hz: u32`、`bit_depth: u32`（`16/24/32`）、`meta_seq: AtomicU64`、`reset_index: AtomicU64` | 仅生产者写；采用奇偶 Seqlock 序列号（偶数稳定态，`generation = meta_seq >> 1`，初始 `meta_seq = 2`；奇数表示正在更新格式与 `reset_index`）。 |
| `64..128` | Cache Line 1（生产者写指针） | `write_index: AtomicU64` | 仅生产者写（`Release` 发布新写入样本），消费者以 `Acquire` 读取。 |
| `128..192` | Cache Line 2（消费者读指针） | `read_index: AtomicU64` | 仅消费者写（`Release` 释放已读槽位或快进至 `reset_index`），生产者以 `Acquire` 读取。 |
| `192..` | 样本数据区 | `[AtomicI32; capacity_samples]` | 以 `i32` 整数容器无损携带 `16 / 24 / 32-bit` 原始 PCM 采样，静音旁路直通时按位无损传输，不经过有损浮点转换。 |

### 纪元号无锁清空与防跨纪元混读机制

切歌或跳转时，生产者调用 `reset_generation(next_format)`：先将 `meta_seq` 置为奇数，随后写入新格式字段与当前 `write_index` 到 `reset_index`，最后将 `meta_seq` 以 `Release` 语义置为下一个偶数（新 `generation = meta_seq >> 1`），全程不修改 `read_index`。

消费者每次读取时先通过 Seqlock 循环获取一致的 `(meta_seq, format, reset_index)` 快照；若纪元递增则自行将 `read_index` 快进至 `reset_index` 丢弃旧帧；完成样本读取后执行 `Acquire` 内存屏障并复核 `meta_seq`——若读取期间发生并发切歌，丢弃本次脏读并重试，从根源上防止元数据撕裂与跨纪元旧帧串音。

### 原始共享内存挂载前置条件（`init_raw_region` / `from_raw_parts`）

外部平台传输层（如 Windows `MapViewOfFile`）调用 `unsafe` 原始挂载接口时须保证：
1. `ptr` 指向有效可读写内存区域，且在全部派生的 `RingProducer` / `RingConsumer` 存活期间保持有效不被解除映射；
2. 内存区域起始地址按 `64` 字节对齐，长度不小于 `RingLayout::new(capacity_samples)?.total_bytes`；
3. 同一份共享内存同时至多存在一个 `RingProducer` 实例与一个 `RingConsumer` 实例（严格单生产者单消费者）。

## 三、Windows 原生传输层（`windows_transport`）

Windows 平台传输层直接基于微软官方 `windows` crate 调用原生 Win32 接口，不依赖任何第三方 IPC 包装库：

- **默认命名**：控制命名管道 `\\.\pipe\daclock-control-v1`；具名共享内存 `Local\daclock-pcm-ring-v1`。
- **控制面（`WindowsControlPipeServer` / `WindowsControlPipeClient`）**：通过 `CreateNamedPipeW`、`ConnectNamedPipe`、`CreateFileW` 与 `ReadFile`/`WriteFile` 传输换行分隔 JSON 帧；遇到 `ERROR_BROKEN_PIPE`、`ERROR_PIPE_NOT_CONNECTED`、`ERROR_NO_DATA` 或零字节读取时统一映射为 `TransportError::Disconnected`，供宿主即时回收会话并接受下一次连接。
- **数据面（`WindowsSharedRingHost` / `WindowsSharedRingClient`）**：通过 `CreateFileMappingW`/`OpenFileMappingW` 与 `MapViewOfFile` 映射具名共享内存，所有 Win32 句柄与视图映射均通过 RAII `Drop` 自动调用 `UnmapViewOfFile` 与 `CloseHandle` 释放。
