use std::collections::VecDeque;
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_SHAREMODE_EXCLUSIVE,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    DEVICE_STATE_ACTIVE, IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    WAVEFORMATEXTENSIBLE_0, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{
    KSDATAFORMAT_SUBTYPE_PCM, SPEAKER_FRONT_LEFT, SPEAKER_FRONT_RIGHT, WAVE_FORMAT_EXTENSIBLE,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    WaitForSingleObject,
};
use windows::core::{GUID, PCWSTR};

use crate::backend::{AudioBackend, BackendError};
use crate::dsp::unit_f64_to_i32;
use crate::platform_win::policy_config;

const CANDIDATE_RATES_HZ: [u32; 8] = [
    44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000,
];
const EXCLUSIVE_WAIT_TIMEOUT_MS: u32 = 100;
const EXCLUSIVE_MIN_PERIOD_HNS: i64 = 150_000;
const JITTER_PREFILL_MS: usize = 8;
const JITTER_MAX_MS: usize = 60;
const JITTER_RESET_EMPTY_READS: u32 = 6;

pub struct EndpointInfo {
    pub id: String,
    pub friendly_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExclusiveFormatOption {
    pub sample_rate_hz: u32,
    pub bit_depth: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExclusiveSampleLayout {
    Pcm32,
    Pcm24In32,
    Pcm24Packed,
    Pcm16,
}

fn layout_bits(layout: ExclusiveSampleLayout) -> u16 {
    match layout {
        ExclusiveSampleLayout::Pcm32 => 32,
        ExclusiveSampleLayout::Pcm24In32 | ExclusiveSampleLayout::Pcm24Packed => 24,
        ExclusiveSampleLayout::Pcm16 => 16,
    }
}

fn layout_bytes_per_sample(layout: ExclusiveSampleLayout) -> usize {
    match layout {
        ExclusiveSampleLayout::Pcm32 | ExclusiveSampleLayout::Pcm24In32 => 4,
        ExclusiveSampleLayout::Pcm24Packed => 3,
        ExclusiveSampleLayout::Pcm16 => 2,
    }
}

fn preferred_layout_order(preferred_bits: u16) -> [ExclusiveSampleLayout; 4] {
    match preferred_bits {
        16 => [
            ExclusiveSampleLayout::Pcm16,
            ExclusiveSampleLayout::Pcm24In32,
            ExclusiveSampleLayout::Pcm24Packed,
            ExclusiveSampleLayout::Pcm32,
        ],
        24 => [
            ExclusiveSampleLayout::Pcm24In32,
            ExclusiveSampleLayout::Pcm24Packed,
            ExclusiveSampleLayout::Pcm32,
            ExclusiveSampleLayout::Pcm16,
        ],
        _ => [
            ExclusiveSampleLayout::Pcm32,
            ExclusiveSampleLayout::Pcm24In32,
            ExclusiveSampleLayout::Pcm24Packed,
            ExclusiveSampleLayout::Pcm16,
        ],
    }
}

fn build_exclusive_format(
    sample_rate_hz: u32,
    channels: u16,
    layout: ExclusiveSampleLayout,
) -> WAVEFORMATEXTENSIBLE {
    let (container_bits, valid_bits) = match layout {
        ExclusiveSampleLayout::Pcm32 => (32u16, 32u16),
        ExclusiveSampleLayout::Pcm24In32 => (32u16, 24u16),
        ExclusiveSampleLayout::Pcm24Packed => (24u16, 24u16),
        ExclusiveSampleLayout::Pcm16 => (16u16, 16u16),
    };
    let block_align = channels * (container_bits / 8);
    let avg_bytes_per_sec = sample_rate_hz * u32::from(block_align);
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: channels,
            nSamplesPerSec: sample_rate_hz,
            nAvgBytesPerSec: avg_bytes_per_sec,
            nBlockAlign: block_align,
            wBitsPerSample: container_bits,
            cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: valid_bits,
        },
        dwChannelMask: SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT,
        SubFormat: KSDATAFORMAT_SUBTYPE_PCM,
    }
}

fn is_layout_supported(
    client: &IAudioClient,
    sample_rate_hz: u32,
    channels: u16,
    layout: ExclusiveSampleLayout,
) -> bool {
    let fmt = build_exclusive_format(sample_rate_hz, channels, layout);
    let hr = unsafe {
        client.IsFormatSupported(
            AUDCLNT_SHAREMODE_EXCLUSIVE,
            &fmt.Format as *const WAVEFORMATEX,
            None,
        )
    };
    hr.is_ok()
}

fn find_supported_layout(
    client: &IAudioClient,
    sample_rate_hz: u32,
    channels: u16,
    preferred_bits: u16,
) -> Option<ExclusiveSampleLayout> {
    preferred_layout_order(preferred_bits)
        .into_iter()
        .find(|&layout| is_layout_supported(client, sample_rate_hz, channels, layout))
}

fn device_id_string(device: &IMMDevice) -> Result<String, BackendError> {
    unsafe {
        let raw = device
            .GetId()
            .map_err(|e| BackendError::Platform(format!("GetId failed: {e}")))?;
        let text = raw
            .to_string()
            .map_err(|e| BackendError::Platform(format!("GetId UTF-16 decode failed: {e}")))?;
        CoTaskMemFree(Some(raw.as_ptr() as *const _));
        Ok(text)
    }
}

fn device_friendly_name(device: &IMMDevice) -> String {
    unsafe {
        let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
            return String::new();
        };
        let Ok(prop) = store.GetValue(&PKEY_Device_FriendlyName) else {
            return String::new();
        };
        prop.to_string()
    }
}

pub fn init_com_multithreaded() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

pub fn enumerate_render_endpoints() -> Result<Vec<EndpointInfo>, BackendError> {
    init_com_multithreaded();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| BackendError::Platform(format!("MMDeviceEnumerator: {e}")))?;
        let collection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|e| BackendError::Platform(format!("EnumAudioEndpoints: {e}")))?;
        let count = collection
            .GetCount()
            .map_err(|e| BackendError::Platform(format!("GetCount: {e}")))?;
        let mut endpoints = Vec::with_capacity(count as usize);
        for idx in 0..count {
            if let Ok(device) = collection.Item(idx)
                && let Ok(id) = device_id_string(&device)
            {
                let friendly_name = device_friendly_name(&device);
                endpoints.push(EndpointInfo { id, friendly_name });
            }
        }
        Ok(endpoints)
    }
}

pub fn default_render_endpoint_id() -> Result<String, BackendError> {
    init_com_multithreaded();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| BackendError::Platform(format!("MMDeviceEnumerator: {e}")))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| BackendError::Platform(format!("GetDefaultAudioEndpoint: {e}")))?;
        device_id_string(&device)
    }
}

fn get_device_by_id(id: &str) -> Result<IMMDevice, BackendError> {
    let wide: Vec<u16> = OsStr::new(id).encode_wide().chain(Some(0)).collect();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| BackendError::Platform(format!("MMDeviceEnumerator: {e}")))?;
        enumerator
            .GetDevice(PCWSTR(wide.as_ptr()))
            .map_err(|e| BackendError::Platform(format!("GetDevice: {e}")))
    }
}

fn probe_supported_rates(device: &IMMDevice) -> Vec<u32> {
    let Ok(client) = (unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else {
        return Vec::new();
    };
    let mut supported = Vec::new();
    for rate in CANDIDATE_RATES_HZ {
        if find_supported_layout(&client, rate, 2, 32).is_some() {
            supported.push(rate);
        }
    }
    supported
}

pub fn probe_device_exclusive_formats(device_id: &str) -> Vec<ExclusiveFormatOption> {
    init_com_multithreaded();
    let Ok(device) = get_device_by_id(device_id) else {
        return Vec::new();
    };
    let Ok(client) = (unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else {
        return Vec::new();
    };
    let mut options = Vec::new();
    for rate in CANDIDATE_RATES_HZ {
        if is_layout_supported(&client, rate, 2, ExclusiveSampleLayout::Pcm16) {
            options.push(ExclusiveFormatOption {
                sample_rate_hz: rate,
                bit_depth: 16,
            });
        }
        if is_layout_supported(&client, rate, 2, ExclusiveSampleLayout::Pcm24In32)
            || is_layout_supported(&client, rate, 2, ExclusiveSampleLayout::Pcm24Packed)
        {
            options.push(ExclusiveFormatOption {
                sample_rate_hz: rate,
                bit_depth: 24,
            });
        }
        if is_layout_supported(&client, rate, 2, ExclusiveSampleLayout::Pcm32) {
            options.push(ExclusiveFormatOption {
                sample_rate_hz: rate,
                bit_depth: 32,
            });
        }
    }
    options
}

struct ExclusiveStream {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: HANDLE,
    buffer_frames: u32,
    layout: ExclusiveSampleLayout,
    pending: Box<[i32]>,
    pending_len: usize,
}

impl Drop for ExclusiveStream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            if !self.event.is_invalid() {
                let _ = CloseHandle(self.event);
            }
        }
    }
}

struct LoopbackJitterBuffer {
    queue: VecDeque<i32>,
    prefill_samples: usize,
    max_samples: usize,
    primed: bool,
    empty_reads: u32,
}

impl LoopbackJitterBuffer {
    fn new(sample_rate_hz: u32) -> Self {
        let samples_per_ms = (sample_rate_hz as usize * 2) / 1000;
        let prefill_samples = (samples_per_ms * JITTER_PREFILL_MS).max(256);
        let max_samples = (samples_per_ms * JITTER_MAX_MS).max(prefill_samples * 4);
        Self {
            queue: VecDeque::with_capacity(max_samples),
            prefill_samples,
            max_samples,
            primed: false,
            empty_reads: 0,
        }
    }

    fn push_stereo(&mut self, left: i32, right: i32) {
        if self.queue.len() + 2 > self.max_samples {
            let _ = self.queue.pop_front();
            let _ = self.queue.pop_front();
        }
        self.queue.push_back(left);
        self.queue.push_back(right);
        self.empty_reads = 0;
        if !self.primed && self.queue.len() >= self.prefill_samples {
            self.primed = true;
        }
    }

    fn pop_into(&mut self, output: &mut [i32]) -> usize {
        if !self.primed {
            output.fill(0);
            return output.len();
        }
        if self.queue.is_empty() {
            output.fill(0);
            self.empty_reads = self.empty_reads.saturating_add(1);
            if self.empty_reads >= JITTER_RESET_EMPTY_READS {
                self.primed = false;
                self.empty_reads = 0;
            }
            return output.len();
        }
        self.empty_reads = 0;
        if self.queue.len() < output.len() {
            let avail = self.queue.len() & !1;
            for slot in &mut output[..avail] {
                *slot = self.queue.pop_front().unwrap_or(0);
            }
            let fade_frames = (avail / 2).min(16);
            if fade_frames > 1 {
                let start = avail - fade_frames * 2;
                for frame in 0..fade_frames {
                    let scale =
                        f64::from((fade_frames - 1 - frame) as u32) / f64::from(fade_frames as u32);
                    let idx = start + frame * 2;
                    output[idx] = (f64::from(output[idx]) * scale) as i32;
                    output[idx + 1] = (f64::from(output[idx + 1]) * scale) as i32;
                }
            }
            output[avail..].fill(0);
            return output.len();
        }
        for slot in output.iter_mut() {
            *slot = self.queue.pop_front().unwrap_or(0);
        }
        output.len()
    }
}

struct LoopbackWorker {
    sample_rate_hz: u32,
    stop: Arc<AtomicBool>,
    jitter: Arc<Mutex<LoopbackJitterBuffer>>,
    join: Option<JoinHandle<()>>,
}

impl Drop for LoopbackWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

pub struct MmcssGuard {
    handle: HANDLE,
}

impl MmcssGuard {
    pub fn enter_pro_audio() -> Option<Self> {
        let wide: Vec<u16> = OsStr::new("Pro Audio")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut task_index = 0u32;
        let handle =
            unsafe { AvSetMmThreadCharacteristicsW(PCWSTR(wide.as_ptr()), &mut task_index).ok()? };
        Some(Self { handle })
    }
}

impl Drop for MmcssGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(self.handle);
            }
        }
    }
}

unsafe fn is_ieee_float_format(fmt_ptr: *const WAVEFORMATEX) -> bool {
    let fmt = unsafe { &*fmt_ptr };
    if fmt.wFormatTag == 3 {
        return true;
    }
    if fmt.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16 && fmt.cbSize >= 22 {
        let ext = unsafe { &*(fmt_ptr as *const WAVEFORMATEXTENSIBLE) };
        let sub: GUID = unsafe { std::ptr::addr_of!(ext.SubFormat).read_unaligned() };
        return sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    }
    fmt.wFormatTag != WAVE_FORMAT_PCM as u16
}

fn decode_packet_to_jitter(
    data_ptr: *const u8,
    frames_read: usize,
    channels: usize,
    is_float: bool,
    bits_per_sample: u16,
    is_silent: bool,
    jitter: &mut LoopbackJitterBuffer,
) {
    if is_silent || data_ptr.is_null() {
        for _ in 0..frames_read {
            jitter.push_stereo(0, 0);
        }
        return;
    }
    let ch = channels.max(1);
    unsafe {
        if is_float && bits_per_sample == 32 {
            let src = slice::from_raw_parts(data_ptr as *const f32, frames_read * ch);
            for frame in 0..frames_read {
                let l = unit_f64_to_i32(f64::from(src[frame * ch]));
                let r = if ch >= 2 {
                    unit_f64_to_i32(f64::from(src[frame * ch + 1]))
                } else {
                    l
                };
                jitter.push_stereo(l, r);
            }
        } else if bits_per_sample == 32 {
            let src = slice::from_raw_parts(data_ptr as *const i32, frames_read * ch);
            for frame in 0..frames_read {
                let l = src[frame * ch];
                let r = if ch >= 2 { src[frame * ch + 1] } else { l };
                jitter.push_stereo(l, r);
            }
        } else if bits_per_sample == 16 {
            let src = slice::from_raw_parts(data_ptr as *const i16, frames_read * ch);
            for frame in 0..frames_read {
                let l = i32::from(src[frame * ch]) << 16;
                let r = if ch >= 2 {
                    i32::from(src[frame * ch + 1]) << 16
                } else {
                    l
                };
                jitter.push_stereo(l, r);
            }
        } else if bits_per_sample == 24 {
            let raw = slice::from_raw_parts(data_ptr, frames_read * ch * 3);
            for frame in 0..frames_read {
                let base_l = frame * ch * 3;
                let l = ((raw[base_l + 2] as u32) << 24
                    | (raw[base_l + 1] as u32) << 16
                    | (raw[base_l] as u32) << 8) as i32;
                let r = if ch >= 2 {
                    let base_r = base_l + 3;
                    ((raw[base_r + 2] as u32) << 24
                        | (raw[base_r + 1] as u32) << 16
                        | (raw[base_r] as u32) << 8) as i32
                } else {
                    l
                };
                jitter.push_stereo(l, r);
            }
        } else {
            for _ in 0..frames_read {
                jitter.push_stereo(0, 0);
            }
        }
    }
}

fn start_loopback_worker(virtual_device_id: &str) -> Result<LoopbackWorker, BackendError> {
    let device = get_device_by_id(virtual_device_id)?;
    let (sample_rate_hz, channels, bits_per_sample, is_float) = unsafe {
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| BackendError::Platform(format!("loopback probe Activate: {e}")))?;
        let mix_ptr = client
            .GetMixFormat()
            .map_err(|e| BackendError::Platform(format!("loopback GetMixFormat: {e}")))?;
        let is_float = is_ieee_float_format(mix_ptr);
        let sample_rate_hz = (*mix_ptr).nSamplesPerSec;
        let channels = (*mix_ptr).nChannels as usize;
        let bits_per_sample = (*mix_ptr).wBitsPerSample;
        CoTaskMemFree(Some(mix_ptr as *const _));
        (sample_rate_hz, channels, bits_per_sample, is_float)
    };

    let stop = Arc::new(AtomicBool::new(false));
    let jitter = Arc::new(Mutex::new(LoopbackJitterBuffer::new(sample_rate_hz)));
    let worker_stop = Arc::clone(&stop);
    let worker_jitter = Arc::clone(&jitter);
    let dev_id = virtual_device_id.to_string();

    let join = thread::spawn(move || {
        init_com_multithreaded();
        let _mmcss = MmcssGuard::enter_pro_audio();
        let Ok(dev) = get_device_by_id(&dev_id) else {
            return;
        };
        let Ok(client) = (unsafe { dev.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else {
            return;
        };
        let Ok(mix_ptr) = (unsafe { client.GetMixFormat() }) else {
            return;
        };
        let init_res = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                1_000_000,
                0,
                mix_ptr,
                None,
            )
        };
        unsafe { CoTaskMemFree(Some(mix_ptr as *const _)) };
        if init_res.is_err() {
            return;
        }
        let Ok(capture) = (unsafe { client.GetService::<IAudioCaptureClient>() }) else {
            return;
        };
        if unsafe { client.Start() }.is_err() {
            return;
        }

        while !worker_stop.load(Ordering::Acquire) {
            let mut got_any = false;
            loop {
                let Ok(packet_frames) = (unsafe { capture.GetNextPacketSize() }) else {
                    break;
                };
                if packet_frames == 0 {
                    break;
                }
                let mut data_ptr = std::ptr::null_mut();
                let mut frames_read = 0u32;
                let mut flags = 0u32;
                let res = unsafe {
                    capture.GetBuffer(&mut data_ptr, &mut frames_read, &mut flags, None, None)
                };
                if res.is_err() {
                    break;
                }
                got_any = true;
                let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;
                if let Ok(mut guard) = worker_jitter.lock() {
                    decode_packet_to_jitter(
                        data_ptr,
                        frames_read as usize,
                        channels,
                        is_float,
                        bits_per_sample,
                        is_silent,
                        &mut guard,
                    );
                }
                let _ = unsafe { capture.ReleaseBuffer(frames_read) };
            }
            if !got_any {
                thread::sleep(Duration::from_millis(1));
            }
        }
        unsafe {
            let _ = client.Stop();
        }
    });

    Ok(LoopbackWorker {
        sample_rate_hz,
        stop,
        jitter,
        join: Some(join),
    })
}

pub struct WasapiAudioBackend {
    physical_device_id: String,
    virtual_device_id: Option<String>,
    supported_rates: Vec<u32>,
    preferred_bit_depth: u16,
    exclusive: Option<ExclusiveStream>,
    loopback: Option<LoopbackWorker>,
}

impl WasapiAudioBackend {
    pub fn new(
        physical_device_id: String,
        virtual_device_id: Option<String>,
        preferred_bit_depth: u16,
    ) -> Result<Self, BackendError> {
        init_com_multithreaded();
        let physical = get_device_by_id(&physical_device_id)?;
        let supported_rates = probe_supported_rates(&physical);
        if supported_rates.is_empty() {
            return Err(BackendError::NoSupportedRates);
        }
        let loopback = match virtual_device_id.as_deref() {
            Some(id) => Some(start_loopback_worker(id)?),
            None => None,
        };
        Ok(Self {
            physical_device_id,
            virtual_device_id,
            supported_rates,
            preferred_bit_depth,
            exclusive: None,
            loopback,
        })
    }

    pub fn physical_device_id(&self) -> &str {
        &self.physical_device_id
    }

    pub fn virtual_device_id(&self) -> Option<&str> {
        self.virtual_device_id.as_deref()
    }

    pub fn active_bit_depth(&self) -> u16 {
        self.exclusive
            .as_ref()
            .map_or(self.preferred_bit_depth, |s| layout_bits(s.layout))
    }

    pub fn exclusive_block_samples(&self) -> Option<usize> {
        self.exclusive.as_ref().map(|s| s.pending.len())
    }

    pub fn set_preferred_bit_depth(&mut self, bits: u16) {
        self.preferred_bit_depth = bits;
    }

    pub fn reconfigure_devices(
        &mut self,
        physical_device_id: String,
        virtual_device_id: Option<String>,
    ) -> Result<(), BackendError> {
        self.exclusive = None;
        self.loopback = None;
        let physical = get_device_by_id(&physical_device_id)?;
        let supported_rates = probe_supported_rates(&physical);
        if supported_rates.is_empty() {
            return Err(BackendError::NoSupportedRates);
        }
        let loopback = match virtual_device_id.as_deref() {
            Some(id) => Some(start_loopback_worker(id)?),
            None => None,
        };
        self.physical_device_id = physical_device_id;
        self.virtual_device_id = virtual_device_id;
        self.supported_rates = supported_rates;
        self.loopback = loopback;
        Ok(())
    }
}

fn init_exclusive_client(
    device: &IMMDevice,
    sample_rate_hz: u32,
    channels: u16,
    preferred_bits: u16,
) -> Result<(IAudioClient, ExclusiveSampleLayout), BackendError> {
    unsafe {
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| BackendError::Platform(format!("exclusive Activate: {e}")))?;
        let layout = find_supported_layout(&client, sample_rate_hz, channels, preferred_bits)
            .ok_or(BackendError::UnsupportedSampleRate(sample_rate_hz))?;
        let mut default_period = 0i64;
        let mut min_period = 0i64;
        client
            .GetDevicePeriod(Some(&mut default_period), Some(&mut min_period))
            .map_err(|e| BackendError::Platform(format!("GetDevicePeriod: {e}")))?;
        let base_period = default_period.max(min_period);
        let target_period = base_period.max(EXCLUSIVE_MIN_PERIOD_HNS);
        let fmt = build_exclusive_format(sample_rate_hz, channels, layout);
        match try_init_exclusive_with_period(device, client, sample_rate_hz, &fmt, target_period) {
            Ok(ready) => Ok((ready, layout)),
            Err(_) if target_period != base_period => {
                let fallback_client: IAudioClient =
                    device.Activate(CLSCTX_ALL, None).map_err(|e| {
                        BackendError::Platform(format!("exclusive fallback Activate: {e}"))
                    })?;
                let ready = try_init_exclusive_with_period(
                    device,
                    fallback_client,
                    sample_rate_hz,
                    &fmt,
                    base_period,
                )?;
                Ok((ready, layout))
            }
            Err(err) => Err(err),
        }
    }
}

unsafe fn try_init_exclusive_with_period(
    device: &IMMDevice,
    client: IAudioClient,
    sample_rate_hz: u32,
    fmt: &WAVEFORMATEXTENSIBLE,
    period: i64,
) -> Result<IAudioClient, BackendError> {
    unsafe {
        match client.Initialize(
            AUDCLNT_SHAREMODE_EXCLUSIVE,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            period,
            period,
            &fmt.Format as *const WAVEFORMATEX,
            None,
        ) {
            Ok(()) => Ok(client),
            Err(err) if err.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED => {
                let aligned_frames = client
                    .GetBufferSize()
                    .map_err(|e| BackendError::Platform(format!("GetBufferSize align: {e}")))?;
                let aligned_hns = ((10_000_000.0 * f64::from(aligned_frames)
                    / f64::from(sample_rate_hz))
                    + 0.5) as i64;
                drop(client);
                let client2: IAudioClient = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|e| BackendError::Platform(format!("exclusive re-Activate: {e}")))?;
                client2
                    .Initialize(
                        AUDCLNT_SHAREMODE_EXCLUSIVE,
                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                        aligned_hns,
                        aligned_hns,
                        &fmt.Format as *const WAVEFORMATEX,
                        None,
                    )
                    .map_err(|e| BackendError::Platform(format!("exclusive re-Initialize: {e}")))?;
                Ok(client2)
            }
            Err(err) => Err(BackendError::Platform(format!(
                "exclusive Initialize: {err}"
            ))),
        }
    }
}

fn flush_one_exclusive_buffer(stream: &mut ExclusiveStream) -> Result<(), BackendError> {
    let wait_res = unsafe { WaitForSingleObject(stream.event, EXCLUSIVE_WAIT_TIMEOUT_MS) };
    if wait_res != WAIT_OBJECT_0 {
        stream.pending_len = 0;
        return Ok(());
    }
    let frames = stream.buffer_frames;
    let total_samples = stream.pending.len();
    unsafe {
        let raw_ptr = stream
            .render
            .GetBuffer(frames)
            .map_err(|e| BackendError::Platform(format!("GetBuffer({frames}): {e}")))?;
        match stream.layout {
            ExclusiveSampleLayout::Pcm32 => {
                let dst = slice::from_raw_parts_mut(raw_ptr as *mut i32, total_samples);
                dst.copy_from_slice(&stream.pending);
            }
            ExclusiveSampleLayout::Pcm24In32 => {
                let dst = slice::from_raw_parts_mut(raw_ptr as *mut i32, total_samples);
                for (out, &src) in dst.iter_mut().zip(stream.pending.iter()) {
                    *out = src & !0xFF;
                }
            }
            ExclusiveSampleLayout::Pcm24Packed => {
                let dst = slice::from_raw_parts_mut(raw_ptr, total_samples * 3);
                for (idx, &src) in stream.pending.iter().enumerate() {
                    let bytes = src.to_le_bytes();
                    let base = idx * 3;
                    dst[base] = bytes[1];
                    dst[base + 1] = bytes[2];
                    dst[base + 2] = bytes[3];
                }
            }
            ExclusiveSampleLayout::Pcm16 => {
                let dst = slice::from_raw_parts_mut(raw_ptr as *mut i16, total_samples);
                for (out, &src) in dst.iter_mut().zip(stream.pending.iter()) {
                    *out = (src >> 16) as i16;
                }
            }
        }
        stream
            .render
            .ReleaseBuffer(frames, 0)
            .map_err(|e| BackendError::Platform(format!("ReleaseBuffer({frames}): {e}")))?;
    }
    stream.pending_len = 0;
    Ok(())
}

impl AudioBackend for WasapiAudioBackend {
    fn supported_sample_rates(&self) -> &[u32] {
        &self.supported_rates
    }

    fn loopback_sample_rate_hz(&self) -> u32 {
        self.loopback
            .as_ref()
            .map_or(48_000, |worker| worker.sample_rate_hz)
    }

    fn open_exclusive(&mut self, sample_rate_hz: u32, channels: u16) -> Result<(), BackendError> {
        if !self.supported_rates.contains(&sample_rate_hz) {
            return Err(BackendError::UnsupportedSampleRate(sample_rate_hz));
        }
        self.exclusive = None;
        let device = get_device_by_id(&self.physical_device_id)?;
        let (client, layout) =
            init_exclusive_client(&device, sample_rate_hz, channels, self.preferred_bit_depth)?;
        unsafe {
            let event = CreateEventW(None, false, false, None)
                .map_err(|e| BackendError::Platform(format!("CreateEventW: {e}")))?;
            client
                .SetEventHandle(event)
                .map_err(|e| BackendError::Platform(format!("SetEventHandle: {e}")))?;
            let buffer_frames = client
                .GetBufferSize()
                .map_err(|e| BackendError::Platform(format!("GetBufferSize: {e}")))?;
            let render: IAudioRenderClient = client
                .GetService()
                .map_err(|e| BackendError::Platform(format!("GetService render: {e}")))?;
            let prime_ptr = render
                .GetBuffer(buffer_frames)
                .map_err(|e| BackendError::Platform(format!("prime GetBuffer: {e}")))?;
            let bytes_per_sample = layout_bytes_per_sample(layout);
            std::ptr::write_bytes(
                prime_ptr,
                0,
                buffer_frames as usize * usize::from(channels) * bytes_per_sample,
            );
            render
                .ReleaseBuffer(buffer_frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
                .map_err(|e| BackendError::Platform(format!("prime ReleaseBuffer: {e}")))?;
            client
                .Start()
                .map_err(|e| BackendError::Platform(format!("exclusive Start: {e}")))?;
            let pending_cap = buffer_frames as usize * usize::from(channels);
            self.exclusive = Some(ExclusiveStream {
                client,
                render,
                event,
                buffer_frames,
                layout,
                pending: vec![0; pending_cap].into_boxed_slice(),
                pending_len: 0,
            });
        }
        Ok(())
    }

    fn release_exclusive(&mut self) -> Result<(), BackendError> {
        self.exclusive = None;
        Ok(())
    }

    fn write_exclusive_samples(&mut self, samples: &[i32]) -> Result<(), BackendError> {
        let Some(stream) = self.exclusive.as_mut() else {
            return Err(BackendError::ExclusiveReleased);
        };
        let mut offset = 0usize;
        while offset < samples.len() {
            let room = stream.pending.len() - stream.pending_len;
            let take = room.min(samples.len() - offset);
            stream.pending[stream.pending_len..stream.pending_len + take]
                .copy_from_slice(&samples[offset..offset + take]);
            stream.pending_len += take;
            offset += take;
            if stream.pending_len == stream.pending.len() {
                flush_one_exclusive_buffer(stream)?;
            }
        }
        Ok(())
    }

    fn read_system_loopback(&mut self, output: &mut [i32]) -> usize {
        let Some(worker) = self.loopback.as_ref() else {
            output.fill(0);
            return 0;
        };
        match worker.jitter.lock() {
            Ok(mut guard) => guard.pop_into(output),
            Err(_) => {
                output.fill(0);
                0
            }
        }
    }

    fn set_default_playback_to_virtual(&mut self) -> Result<(), BackendError> {
        if let Some(virtual_id) = self.virtual_device_id.as_deref() {
            policy_config::set_default_endpoint(virtual_id)
                .map_err(|e| BackendError::Platform(format!("set default virtual: {e}")))?;
        }
        Ok(())
    }

    fn restore_default_playback_to_physical(&mut self) -> Result<(), BackendError> {
        policy_config::set_default_endpoint(&self.physical_device_id)
            .map_err(|e| BackendError::Platform(format!("restore default physical: {e}")))?;
        Ok(())
    }
}
