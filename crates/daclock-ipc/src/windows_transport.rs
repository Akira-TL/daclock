use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;

use thiserror::Error;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED,
    GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::core::{Error as WinError, PCWSTR};

use crate::protocol::{
    ControlRequest, ControlResponse, ProtocolError, StreamFormat, decode_request_line,
    decode_response_line, encode_request_line, encode_response_line,
};
use crate::ring::{
    RING_HEADER_BYTES, RingConsumer, RingError, RingLayout, RingProducer, init_raw_region,
    validate_existing_raw_region,
};

const PIPE_BUFFER_BYTES: u32 = 16 * 1024;
const MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("peer disconnected")]
    Disconnected,
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("ring error: {0}")]
    Ring(#[from] RingError),
    #[error("control frame exceeded maximum allowed size")]
    FrameTooLarge,
    #[error("windows API error: {0}")]
    Windows(#[from] WinError),
}

fn to_wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

fn is_disconnect_error(err: &WinError) -> bool {
    let code = err.code();
    code == ERROR_BROKEN_PIPE.to_hresult()
        || code == ERROR_PIPE_NOT_CONNECTED.to_hresult()
        || code == ERROR_NO_DATA.to_hresult()
}

struct LocalUserSecurityAttributes {
    sd: PSECURITY_DESCRIPTOR,
    attrs: SECURITY_ATTRIBUTES,
}

impl LocalUserSecurityAttributes {
    fn create() -> Option<Self> {
        let sddl = to_wide_null("D:(A;;GA;;;AU)(A;;GA;;;BA)(A;;GA;;;SY)");
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        };
        if ok.is_err() || sd.0.is_null() {
            return None;
        }
        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        Some(Self { sd, attrs })
    }

    fn as_ptr(&self) -> *const SECURITY_ATTRIBUTES {
        &self.attrs as *const SECURITY_ATTRIBUTES
    }
}

impl Drop for LocalUserSecurityAttributes {
    fn drop(&mut self) {
        if !self.sd.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.sd.0)));
            }
        }
    }
}

struct OwnedHandle(HANDLE);

unsafe impl Send for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct MappedMemory {
    _mapping: OwnedHandle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

unsafe impl Send for MappedMemory {}

impl Drop for MappedMemory {
    fn drop(&mut self) {
        if !self.view.Value.is_null() {
            unsafe {
                let _ = UnmapViewOfFile(self.view);
            }
        }
    }
}

pub struct WindowsSharedRingHost {
    memory: MappedMemory,
    layout: RingLayout,
}

impl WindowsSharedRingHost {
    pub fn create(
        mapping_name: &str,
        capacity_samples: usize,
        format: StreamFormat,
    ) -> Result<Self, TransportError> {
        let layout = RingLayout::new(capacity_samples)?;
        let size_u64 = u64::try_from(layout.total_bytes)
            .map_err(|_| RingError::InvalidCapacity(capacity_samples))?;
        let high = (size_u64 >> 32) as u32;
        let low = size_u64 as u32;
        let wide_name = to_wide_null(mapping_name);

        let sec = LocalUserSecurityAttributes::create();
        let sec_ptr = sec.as_ref().map(|s| s.as_ptr());

        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                sec_ptr,
                PAGE_READWRITE,
                high,
                low,
                PCWSTR(wide_name.as_ptr()),
            )?
        };
        let owned = OwnedHandle(handle);
        let view = unsafe { MapViewOfFile(owned.0, FILE_MAP_ALL_ACCESS, 0, 0, layout.total_bytes) };
        if view.Value.is_null() {
            return Err(WinError::from_win32().into());
        }
        let memory = MappedMemory {
            _mapping: owned,
            view,
            len: layout.total_bytes,
        };
        unsafe {
            init_raw_region(
                memory.view.Value as *mut u8,
                memory.len,
                capacity_samples,
                format,
            )?;
        }
        Ok(Self { memory, layout })
    }

    pub fn layout(&self) -> RingLayout {
        self.layout
    }

    pub fn consumer(&self) -> Result<RingConsumer, TransportError> {
        let consumer = unsafe {
            RingConsumer::from_raw_parts(self.memory.view.Value as *mut u8, self.memory.len)?
        };
        Ok(consumer)
    }
}

pub struct WindowsSharedRingClient {
    memory: MappedMemory,
    layout: RingLayout,
}

impl WindowsSharedRingClient {
    pub fn open(mapping_name: &str) -> Result<Self, TransportError> {
        let wide_name = to_wide_null(mapping_name);
        let handle =
            unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(wide_name.as_ptr()))? };
        let owned = OwnedHandle(handle);

        let header_view =
            unsafe { MapViewOfFile(owned.0, FILE_MAP_ALL_ACCESS, 0, 0, RING_HEADER_BYTES) };
        if header_view.Value.is_null() {
            return Err(WinError::from_win32().into());
        }
        let layout = unsafe {
            let cap_ptr = (header_view.Value as *const u32).add(2);
            let cap = cap_ptr.read_volatile() as usize;
            let _ = UnmapViewOfFile(header_view);
            RingLayout::new(cap)?
        };

        let full_view =
            unsafe { MapViewOfFile(owned.0, FILE_MAP_ALL_ACCESS, 0, 0, layout.total_bytes) };
        if full_view.Value.is_null() {
            return Err(WinError::from_win32().into());
        }
        let memory = MappedMemory {
            _mapping: owned,
            view: full_view,
            len: layout.total_bytes,
        };
        unsafe {
            validate_existing_raw_region(memory.view.Value as *mut u8, memory.len)?;
        }
        Ok(Self { memory, layout })
    }

    pub fn layout(&self) -> RingLayout {
        self.layout
    }

    pub fn producer(&self) -> Result<RingProducer, TransportError> {
        let producer = unsafe {
            RingProducer::from_raw_parts(self.memory.view.Value as *mut u8, self.memory.len)?
        };
        Ok(producer)
    }
}

pub struct WindowsControlConnection {
    handle: OwnedHandle,
    is_server: bool,
    read_buf: Vec<u8>,
}

impl Drop for WindowsControlConnection {
    fn drop(&mut self) {
        if self.is_server && !self.handle.0.is_invalid() {
            unsafe {
                let _ = FlushFileBuffers(self.handle.0);
                let _ = DisconnectNamedPipe(self.handle.0);
            }
        }
    }
}

impl WindowsControlConnection {
    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TransportError> {
        let mut written_total = 0usize;
        while written_total < bytes.len() {
            let mut written_now = 0u32;
            let res = unsafe {
                WriteFile(
                    self.handle.0,
                    Some(&bytes[written_total..]),
                    Some(&mut written_now),
                    None,
                )
            };
            if let Err(err) = res {
                if is_disconnect_error(&err) {
                    return Err(TransportError::Disconnected);
                }
                return Err(err.into());
            }
            if written_now == 0 {
                return Err(TransportError::Disconnected);
            }
            written_total += written_now as usize;
        }
        Ok(())
    }

    fn read_line(&mut self) -> Result<String, TransportError> {
        loop {
            if let Some(pos) = self.read_buf.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = self.read_buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line_bytes).into_owned();
                return Ok(line);
            }
            if self.read_buf.len() >= MAX_LINE_BYTES {
                return Err(TransportError::FrameTooLarge);
            }
            let mut chunk = [0u8; 1024];
            let mut bytes_read = 0u32;
            let res =
                unsafe { ReadFile(self.handle.0, Some(&mut chunk), Some(&mut bytes_read), None) };
            if let Err(err) = res {
                if is_disconnect_error(&err) {
                    return Err(TransportError::Disconnected);
                }
                return Err(err.into());
            }
            if bytes_read == 0 {
                return Err(TransportError::Disconnected);
            }
            self.read_buf
                .extend_from_slice(&chunk[..bytes_read as usize]);
        }
    }

    pub fn send_request(&mut self, request: &ControlRequest) -> Result<(), TransportError> {
        let encoded = encode_request_line(request)?;
        self.write_all(encoded.as_bytes())
    }

    pub fn recv_request(&mut self) -> Result<ControlRequest, TransportError> {
        let line = self.read_line()?;
        Ok(decode_request_line(&line)?)
    }

    pub fn send_response(&mut self, response: &ControlResponse) -> Result<(), TransportError> {
        let encoded = encode_response_line(response)?;
        self.write_all(encoded.as_bytes())
    }

    pub fn recv_response(&mut self) -> Result<ControlResponse, TransportError> {
        let line = self.read_line()?;
        Ok(decode_response_line(&line)?)
    }
}

pub struct WindowsControlPipeServer {
    pipe_name: String,
}

impl WindowsControlPipeServer {
    pub fn new(pipe_name: impl Into<String>) -> Self {
        Self {
            pipe_name: pipe_name.into(),
        }
    }

    pub fn accept(&self) -> Result<WindowsControlConnection, TransportError> {
        let wide_name = to_wide_null(&self.pipe_name);
        let sec = LocalUserSecurityAttributes::create();
        let sec_ptr = sec.as_ref().map(|s| s.as_ptr());
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide_name.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                PIPE_BUFFER_BYTES,
                PIPE_BUFFER_BYTES,
                0,
                sec_ptr,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(WinError::from_win32().into());
        }
        let owned = OwnedHandle(handle);
        let connect_res = unsafe { ConnectNamedPipe(owned.0, None) };
        if let Err(err) = connect_res
            && err.code() != ERROR_PIPE_CONNECTED.to_hresult()
        {
            return Err(err.into());
        }
        Ok(WindowsControlConnection {
            handle: owned,
            is_server: true,
            read_buf: Vec::with_capacity(1024),
        })
    }
}

pub struct WindowsControlPipeClient;

impl WindowsControlPipeClient {
    pub fn connect(pipe_name: &str) -> Result<WindowsControlConnection, TransportError> {
        let wide_name = to_wide_null(pipe_name);
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide_name.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )?
        };
        Ok(WindowsControlConnection {
            handle: OwnedHandle(handle),
            is_server: false,
            read_buf: Vec::with_capacity(1024),
        })
    }
}
