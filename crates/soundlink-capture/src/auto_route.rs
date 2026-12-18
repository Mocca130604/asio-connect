//! Automatic Windows Default Playback switching using `IPolicyConfig`.
//!
//! When SoundLink ASIO runs, if the Windows default playback device is a physical
//! USB interface (e.g., `DS-ORCA MK3` locked by ASIO4ALL), we automatically switch
//! Windows default playback to a silent virtual endpoint (`CABLE Input` or
//! `Steam Streaming Speakers`), capture it via WASAPI Loopback, and restore the
//! original playback device cleanly on exit!

use std::ffi::c_void;
use windows::core::{GUID, HRESULT, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eMultimedia, eRender, ERole, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ,
};

const CLSID_POLICY_CONFIG_CLIENT: GUID =
    GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_POLICY_CONFIG: GUID =
    GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

#[repr(C)]
struct IPolicyConfigVtbl {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: unsafe extern "system" fn(this: *mut c_void) -> u32,
    _get_mix_format: *const c_void,
    _get_device_format: *const c_void,
    _reset_device_format: *const c_void,
    _set_device_format: *const c_void,
    _get_processing_period: *const c_void,
    _set_processing_period: *const c_void,
    _get_share_mode: *const c_void,
    _set_share_mode: *const c_void,
    _get_property_value: *const c_void,
    _set_property_value: *const c_void,
    set_default_endpoint:
        unsafe extern "system" fn(this: *mut c_void, device_id: PCWSTR, role: ERole) -> HRESULT,
    _set_endpoint_visibility: *const c_void,
}

#[repr(C)]
struct IPolicyConfigRaw {
    vtbl: *const IPolicyConfigVtbl,
}

/// Sets the Windows default playback device for Console, Multimedia, and Communications roles.
pub unsafe fn set_default_playback_device(device_id_utf16: &[u16]) -> Result<(), String> {
    let unk: windows::core::IUnknown =
        CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
            .map_err(|e| format!("PolicyConfig CoCreateInstance failed: {e}"))?;

    use windows::core::Interface;
    let mut raw: *mut c_void = std::ptr::null_mut();
    let hr = (unk.vtable().QueryInterface)(unk.as_raw(), &IID_POLICY_CONFIG, &mut raw);
    if hr.is_err() || raw.is_null() {
        return Err(format!("IPolicyConfig QueryInterface failed: {hr:?}"));
    }

    let cfg = raw as *mut IPolicyConfigRaw;
    let vtbl = &*(*cfg).vtbl;
    let pwstr = PCWSTR(device_id_utf16.as_ptr());

    let r1 = (vtbl.set_default_endpoint)(raw, pwstr, eConsole);
    let _ = (vtbl.set_default_endpoint)(raw, pwstr, eMultimedia);
    let _ = (vtbl.set_default_endpoint)(raw, pwstr, eCommunications);

    (vtbl.release)(raw);

    if r1.is_ok() {
        Ok(())
    } else {
        Err(format!("SetDefaultEndpoint failed: {r1:?}"))
    }
}

pub unsafe fn get_device_id_utf16(dev: &IMMDevice) -> Option<Vec<u16>> {
    let pwstr = dev.GetId().ok()?;
    let slice = pwstr.as_wide();
    let mut v = Vec::with_capacity(slice.len() + 1);
    v.extend_from_slice(slice);
    v.push(0);
    CoTaskMemFree(Some(pwstr.0 as *const _));
    Some(v)
}

unsafe fn get_friendly_name(dev: &IMMDevice) -> String {
    if let Ok(store) = dev.OpenPropertyStore(STGM_READ) {
        if let Ok(prop) = store.GetValue(&PKEY_Device_FriendlyName) {
            let s = prop.to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    String::new()
}

fn is_virtual_sink_name(lower: &str) -> u8 {
    // Higher score = better loopback sink for YouTube/PC audio.
    // Note: Steam Streaming Speakers is intentionally excluded because it attenuates/silences
    // WASAPI Loopback when Steam Remote Play is not actively streaming.
    if lower.contains("cable input") || lower.contains("vb-audio") {
        100
    } else if lower.contains("voicemeeter") {
        95
    } else if lower.contains("amd high definition audio")
        || lower.contains("nvidia high definition audio")
        || lower.contains("display audio")
    {
        85
    } else {
        0
    }
}

/// RAII guard that automatically switches Windows Default Playback to a silent virtual
/// device (e.g. `VB-Cable` or `Steam Streaming Speakers`) if the current default is a
/// physical audio interface, and restores the original device when dropped!
pub struct AutoPlaybackRouter {
    original_device_id: Option<Vec<u16>>,
    switched_to_name: Option<String>,
}

impl AutoPlaybackRouter {
    /// Attempts to switch Windows default playback away from the physical soundcard
    /// to a silent virtual playback device so YouTube never gets blocked by ASIO4ALL.
    pub unsafe fn engage(enumerator: &IMMDeviceEnumerator) -> Self {
        let Ok(current_dev) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return Self {
                original_device_id: None,
                switched_to_name: None,
            };
        };

        let current_name = get_friendly_name(&current_dev);
        if is_virtual_sink_name(&current_name.to_lowercase()) > 0 {
            // Already on a virtual device — no need to switch!
            return Self {
                original_device_id: None,
                switched_to_name: Some(current_name),
            };
        }

        let original_id = get_device_id_utf16(&current_dev);

        // Search all active render endpoints for the best silent virtual sink.
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return Self {
                original_device_id: None,
                switched_to_name: None,
            };
        };
        let count = collection.GetCount().unwrap_or(0);
        let mut best: Option<(u8, Vec<u16>, String)> = None;

        for i in 0..count {
            if let Ok(dev) = collection.Item(i) {
                let name = get_friendly_name(&dev);
                let score = is_virtual_sink_name(&name.to_lowercase());
                if score > 0 {
                    if let Some(id) = get_device_id_utf16(&dev) {
                        if best.as_ref().map_or(true, |(s, _, _)| score > *s) {
                            best = Some((score, id, name));
                        }
                    }
                }
            }
        }

        if let Some((_, target_id, target_name)) = best {
            if set_default_playback_device(&target_id).is_ok() {
                return Self {
                    original_device_id: original_id,
                    switched_to_name: Some(target_name),
                };
            }
        }

        Self {
            original_device_id: None,
            switched_to_name: None,
        }
    }

    pub fn switched_to_name(&self) -> Option<&str> {
        self.switched_to_name.as_deref()
    }
}

impl Drop for AutoPlaybackRouter {
    fn drop(&mut self) {
        if let Some(ref orig_id) = self.original_device_id {
            unsafe {
                let _ = set_default_playback_device(orig_id);
            }
        }
    }
}

/// Helper to create an `IMMDeviceEnumerator` on the current COM thread.
pub unsafe fn create_enumerator() -> Result<IMMDeviceEnumerator, String> {
    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        .map_err(|e| format!("IMMDeviceEnumerator failed: {e}"))
}
