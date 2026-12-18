//! 64-bit Windows Steinberg ASIO 2.3 COM ABI definitions (`IASIO` vtable, structs, constants).
//!
//! On x86_64 Windows, COM member functions use the standard `extern "system"` (win64) ABI.

use std::ffi::{c_char, c_void};
use windows::core::{GUID, HRESULT};

pub type AsioBool = i32;
pub type AsioError = i32;

pub const ASE_OK: AsioError = 0;
pub const ASE_SUCCESS: AsioError = 0x3f4847a0;
pub const ASE_NOT_PRESENT: AsioError = -1000;
pub const ASE_INVALID_PARAMETER: AsioError = -997;

pub const ASIO_TRUE: AsioBool = 1;
pub const ASIO_FALSE: AsioBool = 0;

// Common ASIO sample formats (little-endian on Windows x64)
pub const ASIOST_INT16_LSB: i32 = 16;
pub const ASIOST_INT24_LSB: i32 = 17;
pub const ASIOST_INT32_LSB: i32 = 18;
pub const ASIOST_FLOAT32_LSB: i32 = 19;
pub const ASIOST_FLOAT64_LSB: i32 = 20;

/// SoundLink ASIO COM CLSID: `{D7A9E4B2-4F81-4C3A-9E12-7B5F8A2C1D01}`
pub const CLSID_SOUNDLINK_ASIO: GUID = GUID::from_u128(0xd7a9e4b2_4f81_4c3a_9e12_7b5f8a2c1d01);

/// Default backend CLSID (`ASIO4ALL v2`): `{232685C6-6548-49D8-846D-4141A3EF7560}`
pub const CLSID_ASIO4ALL_V2: GUID = GUID::from_u128(0x232685c6_6548_49d8_846d_4141a3ef7560);

/// `IUnknown` IID: `{00000000-0000-0000-C000-000000000046}`
pub const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

/// `IClassFactory` IID: `{00000001-0000-0000-C000-000000000046}`
pub const IID_ICLASS_FACTORY: GUID = GUID::from_u128(0x00000001_0000_0000_c000_000000000046);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AsioSamples {
    pub hi: u32,
    pub lo: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AsioTimeStamp {
    pub hi: u32,
    pub lo: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AsioClockSource {
    pub index: i32,
    pub associated_channel: i32,
    pub associated_group: i32,
    pub is_current_source: AsioBool,
    pub name: [c_char; 32],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AsioChannelInfo {
    pub channel: i32,
    pub is_input: AsioBool,
    pub is_active: AsioBool,
    pub channel_group: i32,
    pub sample_type: i32,
    pub name: [c_char; 32],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AsioBufferInfo {
    pub is_input: AsioBool,
    pub channel_num: i32,
    pub buffers: [*mut c_void; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AsioCallbacks {
    pub buffer_switch: Option<unsafe extern "C" fn(double_buffer_index: i32, direct_process: AsioBool)>,
    pub sample_rate_did_change: Option<unsafe extern "C" fn(s_rate: f64)>,
    pub asio_message: Option<
        unsafe extern "C" fn(
            selector: i32,
            value: i32,
            message: *mut c_void,
            opt: *mut f64,
        ) -> i32,
    >,
    pub buffer_switch_time_info: Option<
        unsafe extern "C" fn(
            params: *mut c_void,
            double_buffer_index: i32,
            direct_process: AsioBool,
        ) -> *mut c_void,
    >,
}

/// Raw COM vtable layout for `IASIO` (Steinberg ASIO SDK).
#[repr(C)]
pub struct IAsioVtbl {
    pub query_interface:
        unsafe extern "system" fn(this: *mut c_void, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT,
    pub add_ref: unsafe extern "system" fn(this: *mut c_void) -> u32,
    pub release: unsafe extern "system" fn(this: *mut c_void) -> u32,

    pub init: unsafe extern "system" fn(this: *mut c_void, sys_handle: *mut c_void) -> AsioBool,
    pub get_driver_name: unsafe extern "system" fn(this: *mut c_void, name: *mut c_char),
    pub get_driver_version: unsafe extern "system" fn(this: *mut c_void) -> i32,
    pub get_error_message: unsafe extern "system" fn(this: *mut c_void, string: *mut c_char),
    pub start: unsafe extern "system" fn(this: *mut c_void) -> AsioError,
    pub stop: unsafe extern "system" fn(this: *mut c_void) -> AsioError,
    pub get_channels: unsafe extern "system" fn(
        this: *mut c_void,
        num_input_channels: *mut i32,
        num_output_channels: *mut i32,
    ) -> AsioError,
    pub get_latencies: unsafe extern "system" fn(
        this: *mut c_void,
        input_latency: *mut i32,
        output_latency: *mut i32,
    ) -> AsioError,
    pub get_buffer_size: unsafe extern "system" fn(
        this: *mut c_void,
        min_size: *mut i32,
        max_size: *mut i32,
        preferred_size: *mut i32,
        granularity: *mut i32,
    ) -> AsioError,
    pub can_sample_rate: unsafe extern "system" fn(this: *mut c_void, sample_rate: f64) -> AsioError,
    pub get_sample_rate: unsafe extern "system" fn(this: *mut c_void, sample_rate: *mut f64) -> AsioError,
    pub set_sample_rate: unsafe extern "system" fn(this: *mut c_void, sample_rate: f64) -> AsioError,
    pub get_clock_sources: unsafe extern "system" fn(
        this: *mut c_void,
        clocks: *mut AsioClockSource,
        num_sources: *mut i32,
    ) -> AsioError,
    pub set_clock_source: unsafe extern "system" fn(this: *mut c_void, reference: i32) -> AsioError,
    pub get_sample_position: unsafe extern "system" fn(
        this: *mut c_void,
        s_pos: *mut AsioSamples,
        t_stamp: *mut AsioTimeStamp,
    ) -> AsioError,
    pub get_channel_info:
        unsafe extern "system" fn(this: *mut c_void, info: *mut AsioChannelInfo) -> AsioError,
    pub create_buffers: unsafe extern "system" fn(
        this: *mut c_void,
        buffer_infos: *mut AsioBufferInfo,
        num_channels: i32,
        buffer_size: i32,
        callbacks: *const AsioCallbacks,
    ) -> AsioError,
    pub dispose_buffers: unsafe extern "system" fn(this: *mut c_void) -> AsioError,
    pub control_panel: unsafe extern "system" fn(this: *mut c_void) -> AsioError,
    pub future:
        unsafe extern "system" fn(this: *mut c_void, selector: i32, opt: *mut c_void) -> AsioError,
    pub output_ready: unsafe extern "system" fn(this: *mut c_void) -> AsioError,
}

/// Raw COM pointer to any `IASIO` instance.
#[repr(C)]
pub struct IAsioRaw {
    pub vtbl: *const IAsioVtbl,
}

/// Raw COM `IClassFactory` vtable.
#[repr(C)]
pub struct IClassFactoryVtbl {
    pub query_interface:
        unsafe extern "system" fn(this: *mut c_void, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT,
    pub add_ref: unsafe extern "system" fn(this: *mut c_void) -> u32,
    pub release: unsafe extern "system" fn(this: *mut c_void) -> u32,
    pub create_instance: unsafe extern "system" fn(
        this: *mut c_void,
        outer: *mut c_void,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT,
    pub lock_server: unsafe extern "system" fn(this: *mut c_void, lock: i32) -> HRESULT,
}

/// Converts a slice of native ASIO output buffer samples into `f32` (`-1.0..=1.0`).
///
/// # Safety
/// `src` must point to at least `frames` samples of `sample_type`.
pub unsafe fn read_asio_samples_to_f32(src: *const c_void, sample_type: i32, dst: &mut [f32]) {
    if src.is_null() {
        dst.fill(0.0);
        return;
    }
    let frames = dst.len();
    match sample_type {
        ASIOST_INT32_LSB => {
            let s = std::slice::from_raw_parts(src as *const i32, frames);
            const SCALE: f32 = 1.0 / 2_147_483_648.0;
            for i in 0..frames {
                dst[i] = (s[i] as f32) * SCALE;
            }
        }
        ASIOST_INT24_LSB => {
            let b = std::slice::from_raw_parts(src as *const u8, frames * 3);
            const SCALE: f32 = 1.0 / 8_388_608.0;
            for i in 0..frames {
                let lo = b[i * 3] as i32;
                let mid = (b[i * 3 + 1] as i32) << 8;
                let hi = ((b[i * 3 + 2] as i8) as i32) << 16;
                dst[i] = ((lo | mid | hi) as f32) * SCALE;
            }
        }
        ASIOST_INT16_LSB => {
            let s = std::slice::from_raw_parts(src as *const i16, frames);
            const SCALE: f32 = 1.0 / 32_768.0;
            for i in 0..frames {
                dst[i] = (s[i] as f32) * SCALE;
            }
        }
        ASIOST_FLOAT32_LSB => {
            let s = std::slice::from_raw_parts(src as *const f32, frames);
            dst.copy_from_slice(s);
        }
        ASIOST_FLOAT64_LSB => {
            let s = std::slice::from_raw_parts(src as *const f64, frames);
            for i in 0..frames {
                dst[i] = s[i] as f32;
            }
        }
        _ => dst.fill(0.0),
    }
}

/// Writes `f32` (`-1.0..=1.0`) samples back into a native ASIO output buffer.
///
/// # Safety
/// `dst` must point to at least `frames` writable samples of `sample_type`.
pub unsafe fn write_f32_to_asio_samples(src: &[f32], sample_type: i32, dst: *mut c_void) {
    if dst.is_null() {
        return;
    }
    let frames = src.len();
    match sample_type {
        ASIOST_INT32_LSB => {
            let d = std::slice::from_raw_parts_mut(dst as *mut i32, frames);
            const SCALE: f32 = 2_147_483_520.0; // max exact f32 < i32::MAX
            for i in 0..frames {
                d[i] = (src[i].clamp(-1.0, 1.0) * SCALE) as i32;
            }
        }
        ASIOST_INT24_LSB => {
            let b = std::slice::from_raw_parts_mut(dst as *mut u8, frames * 3);
            const SCALE: f32 = 8_388_607.0;
            for i in 0..frames {
                let v = (src[i].clamp(-1.0, 1.0) * SCALE) as i32;
                b[i * 3] = (v & 0xFF) as u8;
                b[i * 3 + 1] = ((v >> 8) & 0xFF) as u8;
                b[i * 3 + 2] = ((v >> 16) & 0xFF) as u8;
            }
        }
        ASIOST_INT16_LSB => {
            let d = std::slice::from_raw_parts_mut(dst as *mut i16, frames);
            const SCALE: f32 = 32_767.0;
            for i in 0..frames {
                d[i] = (src[i].clamp(-1.0, 1.0) * SCALE) as i16;
            }
        }
        ASIOST_FLOAT32_LSB => {
            let d = std::slice::from_raw_parts_mut(dst as *mut f32, frames);
            d.copy_from_slice(src);
        }
        ASIOST_FLOAT64_LSB => {
            let d = std::slice::from_raw_parts_mut(dst as *mut f64, frames);
            for i in 0..frames {
                d[i] = src[i] as f64;
            }
        }
        _ => {}
    }
}
