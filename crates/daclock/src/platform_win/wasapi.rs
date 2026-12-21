use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::slice;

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

pub struct EndpointInfo {
    pub id: String,
    pub friendly_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExclusiveSampleLayout {
    Pcm32,
    Pcm24In32,
    Pcm16,
}

fn build_exclusive_format(
    sample_rate_hz: u32,
    channels: u16,
    layout: ExclusiveSampleLayout,
) -> WAVEFORMATEXTENSIBLE {
    let (container_bits, valid_bits) = match layout {
        ExclusiveSampleLayout::Pcm32 => (32u16, 32u16),
        ExclusiveSampleLayout::Pcm24In32 => (32u16, 24u16),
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

fn find_supported_layout(
    client: &IAudioClient,
    sample_rate_hz: u32,
    channels: u16,
) -> Option<ExclusiveSampleLayout> {
    for layout in [
        ExclusiveSampleLayout::Pcm32,
        ExclusiveSampleLayout::Pcm24In32,
        ExclusiveSampleLayout::Pcm16,
    ] {
        let fmt = build_exclusive_format(sample_rate_hz, channels, layout);
        let hr = unsafe {
            client.IsFormatSupported(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                &fmt.Format as *const WAVEFORMATEX,
                None,
            )
        };
        if hr.is_ok() {
            return Some(layout);
        }
    }
    None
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
        if find_supported_layout(&client, rate, 2).is_some() {
            supported.push(rate);
        }
    }
    supported
}

pub fn probe_device_exclusive_rates(device_id: &str) -> Vec<u32> {
    init_com_multithreaded();
    let Ok(device) = get_device_by_id(device_id) else {
        return Vec::new();
    };
    probe_supported_rates(&device)
}

struct ExclusiveStream {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: HANDLE,
    buffer_frames: u32,
    channels: u16,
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

struct LoopbackStream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    sample_rate_hz: u32,
    channels: u16,
    is_float: bool,
    bits_per_sample: u16,
}

impl Drop for LoopbackStream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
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

pub struct WasapiAudioBackend {
    physical_device_id: String,
    virtual_device_id: Option<String>,
    supported_rates: Vec<u32>,
    exclusive: Option<ExclusiveStream>,
    loopback: Option<LoopbackStream>,
}

impl WasapiAudioBackend {
    pub fn new(
        physical_device_id: String,
        virtual_device_id: Option<String>,
    ) -> Result<Self, BackendError> {
        init_com_multithreaded();
        let physical = get_device_by_id(&physical_device_id)?;
        let supported_rates = probe_supported_rates(&physical);
        if supported_rates.is_empty() {
            return Err(BackendError::NoSupportedRates);
        }
        let loopback = match virtual_device_id.as_deref() {
            Some(id) => Some(open_loopback_stream(id)?),
            None => None,
        };
        Ok(Self {
            physical_device_id,
            virtual_device_id,
            supported_rates,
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
            Some(id) => Some(open_loopback_stream(id)?),
            None => None,
        };
        self.physical_device_id = physical_device_id;
        self.virtual_device_id = virtual_device_id;
        self.supported_rates = supported_rates;
        self.loopback = loopback;
        Ok(())
    }
}

fn is_ieee_float_format(fmt: &WAVEFORMATEX) -> bool {
    if fmt.wFormatTag == 3 {
        return true;
    }
    if fmt.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16 && fmt.cbSize >= 22 {
        let ext = unsafe { &*(fmt as *const WAVEFORMATEX as *const WAVEFORMATEXTENSIBLE) };
        let sub: GUID = unsafe { std::ptr::addr_of!(ext.SubFormat).read_unaligned() };
        return sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    }
    fmt.wFormatTag != WAVE_FORMAT_PCM as u16
}

fn open_loopback_stream(virtual_device_id: &str) -> Result<LoopbackStream, BackendError> {
    let device = get_device_by_id(virtual_device_id)?;
    unsafe {
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| BackendError::Platform(format!("loopback Activate: {e}")))?;
        let mix_ptr = client
            .GetMixFormat()
            .map_err(|e| BackendError::Platform(format!("loopback GetMixFormat: {e}")))?;
        let mix = *mix_ptr;
        let sample_rate_hz = mix.nSamplesPerSec;
        let channels = mix.nChannels;
        let bits_per_sample = mix.wBitsPerSample;
        let is_float = is_ieee_float_format(&mix);
        let hns_duration = 1_000_000i64;
        let init_res = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            hns_duration,
            0,
            mix_ptr,
            None,
        );
        CoTaskMemFree(Some(mix_ptr as *const _));
        init_res.map_err(|e| BackendError::Platform(format!("loopback Initialize: {e}")))?;
        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| BackendError::Platform(format!("loopback GetService: {e}")))?;
        client
            .Start()
            .map_err(|e| BackendError::Platform(format!("loopback Start: {e}")))?;
        Ok(LoopbackStream {
            client,
            capture,
            sample_rate_hz,
            channels,
            is_float,
            bits_per_sample,
        })
    }
}

fn init_exclusive_client(
    device: &IMMDevice,
    sample_rate_hz: u32,
    channels: u16,
) -> Result<(IAudioClient, ExclusiveSampleLayout), BackendError> {
    unsafe {
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| BackendError::Platform(format!("exclusive Activate: {e}")))?;
        let layout = find_supported_layout(&client, sample_rate_hz, channels)
            .ok_or(BackendError::UnsupportedSampleRate(sample_rate_hz))?;
        let mut default_period = 0i64;
        let mut min_period = 0i64;
        client
            .GetDevicePeriod(Some(&mut default_period), Some(&mut min_period))
            .map_err(|e| BackendError::Platform(format!("GetDevicePeriod: {e}")))?;
        let period = default_period.max(min_period);
        let fmt = build_exclusive_format(sample_rate_hz, channels, layout);
        match client.Initialize(
            AUDCLNT_SHAREMODE_EXCLUSIVE,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            period,
            period,
            &fmt.Format as *const WAVEFORMATEX,
            None,
        ) {
            Ok(()) => Ok((client, layout)),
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
                Ok((client2, layout))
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
            ExclusiveSampleLayout::Pcm32 | ExclusiveSampleLayout::Pcm24In32 => {
                let dst = slice::from_raw_parts_mut(raw_ptr as *mut i32, total_samples);
                dst.copy_from_slice(&stream.pending);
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
            .map_or(48_000, |stream| stream.sample_rate_hz)
    }

    fn open_exclusive(&mut self, sample_rate_hz: u32, channels: u16) -> Result<(), BackendError> {
        if !self.supported_rates.contains(&sample_rate_hz) {
            return Err(BackendError::UnsupportedSampleRate(sample_rate_hz));
        }
        self.exclusive = None;
        let device = get_device_by_id(&self.physical_device_id)?;
        let (client, layout) = init_exclusive_client(&device, sample_rate_hz, channels)?;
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
            let bytes_per_sample = if layout == ExclusiveSampleLayout::Pcm16 {
                2usize
            } else {
                4usize
            };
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
                channels,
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
        let _ = stream.channels;
        Ok(())
    }

    fn read_system_loopback(&mut self, output: &mut [i32]) -> usize {
        let Some(stream) = self.loopback.as_mut() else {
            return 0;
        };
        let channels = usize::from(stream.channels).max(1);
        let mut written = 0usize;
        unsafe {
            while written < output.len() {
                let Ok(packet_frames) = stream.capture.GetNextPacketSize() else {
                    break;
                };
                if packet_frames == 0 {
                    break;
                }
                let mut data_ptr = std::ptr::null_mut();
                let mut frames_read = 0u32;
                let mut flags = 0u32;
                if stream
                    .capture
                    .GetBuffer(&mut data_ptr, &mut frames_read, &mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                let sample_count = (frames_read as usize * channels).min(output.len() - written);
                let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;
                if is_silent || data_ptr.is_null() {
                    output[written..written + sample_count].fill(0);
                } else if stream.is_float && stream.bits_per_sample == 32 {
                    let src = slice::from_raw_parts(data_ptr as *const f32, sample_count);
                    for (dst, &val) in output[written..written + sample_count].iter_mut().zip(src) {
                        *dst = unit_f64_to_i32(f64::from(val));
                    }
                } else if stream.bits_per_sample == 32 {
                    let src = slice::from_raw_parts(data_ptr as *const i32, sample_count);
                    output[written..written + sample_count].copy_from_slice(src);
                } else if stream.bits_per_sample == 16 {
                    let src = slice::from_raw_parts(data_ptr as *const i16, sample_count);
                    for (dst, &val) in output[written..written + sample_count].iter_mut().zip(src) {
                        *dst = i32::from(val) << 16;
                    }
                } else if stream.bits_per_sample == 24 {
                    let raw = slice::from_raw_parts(data_ptr, sample_count * 3);
                    for (idx, dst) in output[written..written + sample_count]
                        .iter_mut()
                        .enumerate()
                    {
                        let b0 = raw[idx * 3] as u32;
                        let b1 = raw[idx * 3 + 1] as u32;
                        let b2 = raw[idx * 3 + 2] as u32;
                        *dst = ((b2 << 24) | (b1 << 16) | (b0 << 8)) as i32;
                    }
                } else {
                    output[written..written + sample_count].fill(0);
                }
                let _ = stream.capture.ReleaseBuffer(frames_read);
                written += sample_count;
            }
        }
        written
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
