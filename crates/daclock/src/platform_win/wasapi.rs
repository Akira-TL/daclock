use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::slice;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE, IAudioCaptureClient, IAudioClient,
    IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eConsole, eRender,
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
const LOOPBACK_RATE_HZ: u32 = 48_000;
const EXCLUSIVE_WAIT_TIMEOUT_MS: u32 = 50;

pub struct EndpointInfo {
    pub id: String,
    pub friendly_name: String,
}

fn build_pcm32_format(sample_rate_hz: u32, channels: u16) -> WAVEFORMATEXTENSIBLE {
    let bits_per_sample: u16 = 32;
    let block_align = channels * (bits_per_sample / 8);
    let avg_bytes_per_sec = sample_rate_hz * u32::from(block_align);
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: channels,
            nSamplesPerSec: sample_rate_hz,
            nAvgBytesPerSec: avg_bytes_per_sec,
            nBlockAlign: block_align,
            wBitsPerSample: bits_per_sample,
            cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: bits_per_sample,
        },
        dwChannelMask: SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT,
        SubFormat: KSDATAFORMAT_SUBTYPE_PCM,
    }
}

fn device_id_string(device: &IMMDevice) -> Result<String, BackendError> {
    unsafe {
        let raw = device.GetId().map_err(|_| BackendError::NoSupportedRates)?;
        let text = raw
            .to_string()
            .map_err(|_| BackendError::NoSupportedRates)?;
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
                .map_err(|_| BackendError::NoSupportedRates)?;
        let collection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|_| BackendError::NoSupportedRates)?;
        let count = collection
            .GetCount()
            .map_err(|_| BackendError::NoSupportedRates)?;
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
                .map_err(|_| BackendError::NoSupportedRates)?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|_| BackendError::NoSupportedRates)?;
        device_id_string(&device)
    }
}

fn get_device_by_id(id: &str) -> Result<IMMDevice, BackendError> {
    let wide: Vec<u16> = OsStr::new(id).encode_wide().chain(Some(0)).collect();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|_| BackendError::NoSupportedRates)?;
        enumerator
            .GetDevice(PCWSTR(wide.as_ptr()))
            .map_err(|_| BackendError::NoSupportedRates)
    }
}

fn probe_supported_rates(device: &IMMDevice) -> Vec<u32> {
    let Ok(client) = (unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else {
        return Vec::new();
    };
    let mut supported = Vec::new();
    for rate in CANDIDATE_RATES_HZ {
        let fmt = build_pcm32_format(rate, 2);
        let hr = unsafe {
            client.IsFormatSupported(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                &fmt.Format as *const WAVEFORMATEX,
                None,
            )
        };
        if hr.is_ok() {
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
        let loopback = virtual_device_id
            .as_deref()
            .and_then(|id| open_loopback_stream(id).ok());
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
        self.physical_device_id = physical_device_id;
        self.virtual_device_id = virtual_device_id.clone();
        self.supported_rates = supported_rates;
        self.loopback = virtual_device_id
            .as_deref()
            .and_then(|id| open_loopback_stream(id).ok());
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
            .map_err(|_| BackendError::NoSupportedRates)?;
        let mix_ptr = client
            .GetMixFormat()
            .map_err(|_| BackendError::NoSupportedRates)?;
        let mix = *mix_ptr;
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
        init_res.map_err(|_| BackendError::UnsupportedSampleRate(LOOPBACK_RATE_HZ))?;
        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|_| BackendError::NoSupportedRates)?;
        client.Start().map_err(|_| BackendError::NoSupportedRates)?;
        Ok(LoopbackStream {
            client,
            capture,
            channels,
            is_float,
            bits_per_sample,
        })
    }
}

impl AudioBackend for WasapiAudioBackend {
    fn supported_sample_rates(&self) -> &[u32] {
        &self.supported_rates
    }

    fn open_exclusive(&mut self, sample_rate_hz: u32, channels: u16) -> Result<(), BackendError> {
        if !self.supported_rates.contains(&sample_rate_hz) {
            return Err(BackendError::UnsupportedSampleRate(sample_rate_hz));
        }
        self.exclusive = None;
        let device = get_device_by_id(&self.physical_device_id)?;
        unsafe {
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|_| BackendError::UnsupportedSampleRate(sample_rate_hz))?;
            let mut default_period = 0i64;
            let mut min_period = 0i64;
            client
                .GetDevicePeriod(Some(&mut default_period), Some(&mut min_period))
                .map_err(|_| BackendError::UnsupportedSampleRate(sample_rate_hz))?;
            let period = default_period.max(min_period);
            let fmt = build_pcm32_format(sample_rate_hz, channels);
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    period,
                    period,
                    &fmt.Format as *const WAVEFORMATEX,
                    None,
                )
                .map_err(|_| BackendError::UnsupportedSampleRate(sample_rate_hz))?;
            let event = CreateEventW(None, false, false, None)
                .map_err(|_| BackendError::UnsupportedSampleRate(sample_rate_hz))?;
            client
                .SetEventHandle(event)
                .map_err(|_| BackendError::UnsupportedSampleRate(sample_rate_hz))?;
            let buffer_frames = client
                .GetBufferSize()
                .map_err(|_| BackendError::UnsupportedSampleRate(sample_rate_hz))?;
            let render: IAudioRenderClient = client
                .GetService()
                .map_err(|_| BackendError::UnsupportedSampleRate(sample_rate_hz))?;
            client
                .Start()
                .map_err(|_| BackendError::UnsupportedSampleRate(sample_rate_hz))?;
            self.exclusive = Some(ExclusiveStream {
                client,
                render,
                event,
                buffer_frames,
                channels,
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
        let channels = usize::from(stream.channels).max(1);
        let mut offset = 0usize;
        while offset < samples.len() {
            let wait_res = unsafe { WaitForSingleObject(stream.event, EXCLUSIVE_WAIT_TIMEOUT_MS) };
            if wait_res != WAIT_OBJECT_0 {
                continue;
            }
            let frames_available = stream.buffer_frames as usize;
            let remaining_frames = (samples.len() - offset) / channels;
            let frames_to_write = frames_available.min(remaining_frames);
            if frames_to_write == 0 {
                break;
            }
            unsafe {
                let raw_ptr = stream
                    .render
                    .GetBuffer(frames_to_write as u32)
                    .map_err(|_| BackendError::ExclusiveReleased)?;
                let dst =
                    slice::from_raw_parts_mut(raw_ptr as *mut i32, frames_to_write * channels);
                dst.copy_from_slice(&samples[offset..offset + frames_to_write * channels]);
                stream
                    .render
                    .ReleaseBuffer(frames_to_write as u32, 0)
                    .map_err(|_| BackendError::ExclusiveReleased)?;
            }
            offset += frames_to_write * channels;
        }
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
                if stream.is_float && stream.bits_per_sample == 32 && !data_ptr.is_null() {
                    let src = slice::from_raw_parts(data_ptr as *const f32, sample_count);
                    for (dst, &val) in output[written..written + sample_count].iter_mut().zip(src) {
                        *dst = unit_f64_to_i32(f64::from(val));
                    }
                } else if stream.bits_per_sample == 32 && !data_ptr.is_null() {
                    let src = slice::from_raw_parts(data_ptr as *const i32, sample_count);
                    output[written..written + sample_count].copy_from_slice(src);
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
                .map_err(|_| BackendError::NoSupportedRates)?;
        }
        Ok(())
    }

    fn restore_default_playback_to_physical(&mut self) -> Result<(), BackendError> {
        policy_config::set_default_endpoint(&self.physical_device_id)
            .map_err(|_| BackendError::NoSupportedRates)?;
        Ok(())
    }
}
