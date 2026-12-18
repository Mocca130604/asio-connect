//! User-mode 64-bit Windows COM ASIO Proxy Driver DLL (`soundlink_asio_driver.dll`).
//!
//! Wraps `ASIO4ALL v2` and mixes lock-free PC Audio from Shared Memory directly inside
//! `bufferSwitch` with zero added guitar latency and full Windows 11 Memory Integrity support.

pub mod asio_abi;
pub mod proxy;

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::Ordering;

use windows::core::{GUID, HRESULT};
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, S_FALSE, S_OK};

use crate::asio_abi::CLSID_SOUNDLINK_ASIO;
use crate::proxy::{ACTIVE_OBJECTS, CLASS_FACTORY};

/// Driver display name registered under `HKLM\SOFTWARE\ASIO\SoundLink ASIO`.
pub const DRIVER_NAME: &str = "SoundLink ASIO";

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if rclsid.is_null() || riid.is_null() || ppv.is_null() {
        return E_POINTER;
    }
    if *rclsid != CLSID_SOUNDLINK_ASIO {
        *ppv = ptr::null_mut();
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let cf = &CLASS_FACTORY as *const _ as *mut c_void;
    let vtbl = &*(CLASS_FACTORY.vtbl);
    (vtbl.query_interface)(cf, riid, ppv)
}

#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    if ACTIVE_OBJECTS.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}
