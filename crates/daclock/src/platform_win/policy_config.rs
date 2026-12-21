use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Media::Audio::{ERole, eCommunications, eConsole, eMultimedia};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{GUID, HRESULT, IUnknown, Interface, PCWSTR, Result as WinResult};

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870a_f99c_171d_4f9e_af0d_e63d_f40c_2bc9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf867_9f50_850a_41cf_9c72_430f_2902_90c8);

#[repr(C)]
struct PolicyConfigVtbl {
    base: windows::core::IUnknown_Vtbl,
    get_mix_format: usize,
    get_device_format: usize,
    reset_device_format: usize,
    set_device_format: usize,
    get_processing_period: usize,
    set_processing_period: usize,
    get_share_mode: usize,
    set_share_mode: usize,
    get_property_value: usize,
    set_property_value: usize,
    set_default_endpoint:
        unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, ERole) -> HRESULT,
    set_endpoint_visibility: usize,
}

#[repr(transparent)]
#[derive(Clone)]
struct IPolicyConfig(IUnknown);

unsafe impl Interface for IPolicyConfig {
    type Vtable = PolicyConfigVtbl;
    const IID: GUID = IID_POLICY_CONFIG;
}

fn to_wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

pub fn set_default_endpoint(device_id: &str) -> WinResult<()> {
    let wide = to_wide_null(device_id);
    unsafe {
        let policy: IPolicyConfig =
            CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        let raw_ptr = policy.as_raw();
        let vtbl = *(raw_ptr as *const *const PolicyConfigVtbl);
        for role in [eConsole, eMultimedia, eCommunications] {
            let hr = ((*vtbl).set_default_endpoint)(raw_ptr, PCWSTR(wide.as_ptr()), role);
            hr.ok()?;
        }
    }
    Ok(())
}
