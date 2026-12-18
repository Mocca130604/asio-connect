//! Windows PC Audio Capture engine for SoundLink ASIO.
//!
//! Smart DAW-triggered Auto-Switch:
//! - When no DAW is active (`driver_active == false`), Windows default playback stays
//!   untouched on the user's physical soundcard (`DS-ORCA MK3`) so PC audio works normally.
//! - The moment a DAW opens `SoundLink ASIO` (`driver_active == true`), `AutoPlaybackRouter`
//!   automatically switches Windows default playback to a silent virtual sink
//!   (`VB-Cable` or `Steam Streaming Speakers`), captures all PC Audio via WASAPI Loopback,
//!   and streams it lock-free into the ASIO callback.
//! - When the DAW closes (`driver_active == false`) or `SoundLink ASIO` exits,
//!   Windows default playback is automatically restored to the original soundcard!

pub mod auto_route;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use auto_route::AutoPlaybackRouter;
use soundlink_core::SharedMemoryHandle;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE,
    WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT = {00000003-0000-0010-8000-00aa00389b71}
const SUBTYPE_IEEE_FLOAT: windows::core::GUID =
    windows::core::GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// Capture mode for the PC Audio channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureSource {
    /// Automatically switch Windows default playback to VB-Cable / Steam Streaming Speakers
    /// only while DAW/ASIO is active, and restore when DAW closes.
    AllPcAuto,
    /// Capture from VB-Cable Output (`CABLE Output`) whenever DAW/ASIO is active.
    VbCable,
    /// Capture all Windows system audio via WASAPI System Loopback while DAW/ASIO is active.
    SystemLoopback,
}

impl CaptureSource {
    pub fn label(self) -> &'static str {
        match self {
            CaptureSource::AllPcAuto => "All PC Audio (Auto)",
            CaptureSource::VbCable => "All PC Audio (VB-Cable)",
            CaptureSource::SystemLoopback => "All PC Audio (Loopback)",
        }
    }
}

/// Active capture thread handle. Stops cleanly and restores Windows audio on drop.
pub struct CaptureEngine {
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
    active_device_name: Arc<std::sync::Mutex<String>>,
    last_error: Arc<std::sync::Mutex<Option<String>>>,
}

impl CaptureEngine {
    pub fn start(source: CaptureSource, shm: Arc<SharedMemoryHandle>) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let active_device_name =
            Arc::new(std::sync::Mutex::new(String::from("Standby (Waiting for DAW)")));
        let dev_name_clone = Arc::clone(&active_device_name);
        let last_error = Arc::new(std::sync::Mutex::new(None));
        let err_clone = Arc::clone(&last_error);

        let join_handle = thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            run_auto_switch_supervisor(source, &shm, &stop_clone, &dev_name_clone, &err_clone);
            shm.block()
                .control
                .capture_active
                .store(false, Ordering::Release);
            unsafe {
                CoUninitialize();
            }
        });

        Self {
            stop_flag,
            join_handle: Some(join_handle),
            active_device_name,
            last_error,
        }
    }

    pub fn active_device_name(&self) -> String {
        self.active_device_name
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(h) = self.join_handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for CaptureEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set_status(slot: &std::sync::Mutex<String>, msg: impl Into<String>) {
    if let Ok(mut g) = slot.lock() {
        *g = msg.into();
    }
}

fn set_err(slot: &std::sync::Mutex<Option<String>>, err: Option<String>) {
    if let Ok(mut g) = slot.lock() {
        *g = err;
    }
}

/// Supervises standby vs active DAW capture so Windows default playback is ONLY
/// switched while a DAW/Amp Sim is actively using `SoundLink ASIO`.
fn run_auto_switch_supervisor(
    source: CaptureSource,
    shm: &SharedMemoryHandle,
    stop: &AtomicBool,
    dev_name_out: &std::sync::Mutex<String>,
    err_out: &std::sync::Mutex<Option<String>>,
) {
    let block = shm.block();

    while !stop.load(Ordering::Acquire) {
        if !block.control.driver_active.load(Ordering::Acquire) {
            block.control.capture_active.store(false, Ordering::Release);
            set_status(dev_name_out, "Standby — PC Audio normal (Open DAW to auto-route)");
            thread::sleep(Duration::from_millis(30));
            continue;
        }

        // DAW just activated SoundLink ASIO -> engage auto-route & capture until DAW stops!
        set_err(err_out, None);
        if let Err(e) = run_active_capture_session(source, shm, stop, dev_name_out) {
            set_err(err_out, Some(e));
            set_status(dev_name_out, "Capture error (retrying...)");
            thread::sleep(Duration::from_millis(400));
        }
        block.control.capture_active.store(false, Ordering::Release);
    }
}

unsafe fn get_device_friendly_name(dev: &IMMDevice) -> String {
    if let Ok(store) = dev.OpenPropertyStore(STGM_READ) {
        if let Ok(prop) = store.GetValue(&PKEY_Device_FriendlyName) {
            let s = prop.to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    String::from("Windows Audio Device")
}

unsafe fn find_vb_cable_device(enumerator: &IMMDeviceEnumerator) -> Option<(IMMDevice, String)> {
    let collection = enumerator
        .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
        .ok()?;
    let count = collection.GetCount().ok()?;
    for i in 0..count {
        if let Ok(dev) = collection.Item(i) {
            let name = get_device_friendly_name(&dev);
            let lower = name.to_lowercase();
            if lower.contains("cable output") || lower.contains("vb-audio") {
                return Some((dev, name));
            }
        }
    }
    None
}

fn run_active_capture_session(
    source: CaptureSource,
    shm: &SharedMemoryHandle,
    stop: &AtomicBool,
    dev_name_out: &std::sync::Mutex<String>,
) -> Result<(), String> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("IMMDeviceEnumerator failed: {e}"))?;

        // Automatically switch Windows default playback away from physical soundcard
        // to silent virtual sink (VB-Cable or Steam Streaming Speakers).
        // Automatically restores original soundcard when `_auto_router` drops!
        let _auto_router =
            if matches!(source, CaptureSource::AllPcAuto | CaptureSource::SystemLoopback) {
                let router = AutoPlaybackRouter::engage(&enumerator);
                thread::sleep(Duration::from_millis(100));
                Some(router)
            } else {
                None
            };

        let (device, is_loopback, friendly_name) = match source {
            CaptureSource::VbCable => {
                let (d, n) = find_vb_cable_device(&enumerator)
                    .ok_or_else(|| "VB-Cable (CABLE Output) tidak ditemukan".to_string())?;
                (d, false, n)
            }
            CaptureSource::SystemLoopback => {
                let d = enumerator
                    .GetDefaultAudioEndpoint(eRender, eConsole)
                    .map_err(|e| format!("Default playback endpoint error: {e}"))?;
                let n = format!("Auto-Routed: {}", get_device_friendly_name(&d));
                (d, true, n)
            }
            CaptureSource::AllPcAuto => {
                if let Some((d, n)) = find_vb_cable_device(&enumerator) {
                    (d, false, format!("Auto-Routed: {n}"))
                } else {
                    let d = enumerator
                        .GetDefaultAudioEndpoint(eRender, eConsole)
                        .map_err(|e| format!("Default playback endpoint error: {e}"))?;
                    let n = format!("Auto-Routed: {}", get_device_friendly_name(&d));
                    (d, true, n)
                }
            }
        };

        set_status(dev_name_out, friendly_name);

        let audio_client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("IAudioClient Activate failed: {e}"))?;

        let mix_fmt_ptr = audio_client
            .GetMixFormat()
            .map_err(|e| format!("GetMixFormat failed: {e}"))?;

        let fmt = *mix_fmt_ptr;
        let channels = fmt.nChannels as usize;
        let src_rate = fmt.nSamplesPerSec;
        let bits = fmt.wBitsPerSample;
        let is_float = if fmt.wFormatTag == WAVE_FORMAT_IEEE_FLOAT {
            true
        } else if fmt.wFormatTag == WAVE_FORMAT_EXTENSIBLE {
            let ext = *(mix_fmt_ptr as *const WAVEFORMATEXTENSIBLE);
            let sub = ext.SubFormat;
            sub == SUBTYPE_IEEE_FLOAT
        } else {
            false
        };

        let flags = if is_loopback {
            AUDCLNT_STREAMFLAGS_LOOPBACK
        } else {
            0
        };

        let hns_buffer_duration: i64 = 200_000; // 20 ms
        let init_res = audio_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            hns_buffer_duration,
            0,
            mix_fmt_ptr,
            None,
        );
        CoTaskMemFree(Some(mix_fmt_ptr as *const _));
        init_res.map_err(|e| format!("IAudioClient Initialize failed: {e}"))?;

        let capture_client: IAudioCaptureClient = audio_client
            .GetService()
            .map_err(|e| format!("GetService(IAudioCaptureClient) failed: {e}"))?;

        audio_client
            .Start()
            .map_err(|e| format!("IAudioClient Start failed: {e}"))?;

        let block = shm.block();
        block.pc_to_asio.flush();
        block.control.capture_active.store(true, Ordering::Release);

        let mut stereo_buf: Vec<f32> = Vec::with_capacity(4096);
        let mut resampled_buf: Vec<f32> = Vec::with_capacity(4096);

        // Stream PC audio while DAW is active; exit cleanly as soon as DAW stops or app closes!
        while !stop.load(Ordering::Acquire) && block.control.driver_active.load(Ordering::Acquire) {
            let mut packet_len = capture_client.GetNextPacketSize().unwrap_or(0);
            if packet_len == 0 {
                thread::sleep(Duration::from_millis(3));
                continue;
            }

            while packet_len > 0
                && !stop.load(Ordering::Acquire)
                && block.control.driver_active.load(Ordering::Acquire)
            {
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames: u32 = 0;
                let mut buf_flags: u32 = 0;

                if capture_client
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut buf_flags, None, None)
                    .is_err()
                {
                    break;
                }

                let frames = num_frames as usize;
                stereo_buf.clear();

                let silent = (buf_flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0
                    || data_ptr.is_null();

                if silent {
                    stereo_buf.resize(frames * 2, 0.0);
                } else {
                    decode_to_stereo_f32(data_ptr, frames, channels, bits, is_float, &mut stereo_buf);
                }

                let _ = capture_client.ReleaseBuffer(num_frames);

                let dst_rate = block.control.sample_rate.load(Ordering::Relaxed).max(8_000);
                let out_slice: &[f32] = if src_rate != dst_rate && !stereo_buf.is_empty() {
                    linear_resample_stereo(&stereo_buf, src_rate, dst_rate, &mut resampled_buf);
                    &resampled_buf
                } else {
                    &stereo_buf
                };

                let _ = block.pc_to_asio.push_interleaved(out_slice);

                packet_len = capture_client.GetNextPacketSize().unwrap_or(0);
            }
        }

        let _ = audio_client.Stop();
        // `_auto_router` drops here -> restores original Windows default playback device!
        Ok(())
    }
}

unsafe fn decode_to_stereo_f32(
    data: *const u8,
    frames: usize,
    channels: usize,
    bits: u16,
    is_float: bool,
    out: &mut Vec<f32>,
) {
    if channels == 0 || frames == 0 {
        return;
    }
    out.reserve(frames * 2);

    if is_float && bits == 32 {
        let samples = std::slice::from_raw_parts(data as *const f32, frames * channels);
        for f in 0..frames {
            let l = samples[f * channels];
            let r = if channels > 1 {
                samples[f * channels + 1]
            } else {
                l
            };
            out.push(l);
            out.push(r);
        }
    } else if !is_float && bits == 16 {
        let samples = std::slice::from_raw_parts(data as *const i16, frames * channels);
        const SCALE: f32 = 1.0 / 32_768.0;
        for f in 0..frames {
            let l = samples[f * channels] as f32 * SCALE;
            let r = if channels > 1 {
                samples[f * channels + 1] as f32 * SCALE
            } else {
                l
            };
            out.push(l);
            out.push(r);
        }
    } else if !is_float && bits == 32 {
        let samples = std::slice::from_raw_parts(data as *const i32, frames * channels);
        const SCALE: f32 = 1.0 / 2_147_483_648.0;
        for f in 0..frames {
            let l = samples[f * channels] as f32 * SCALE;
            let r = if channels > 1 {
                samples[f * channels + 1] as f32 * SCALE
            } else {
                l
            };
            out.push(l);
            out.push(r);
        }
    } else {
        out.resize(frames * 2, 0.0);
    }
}

/// Fast linear stereo resampler for matching browser/PC sample rate (e.g. 44.1 kHz) to ASIO (48 kHz).
fn linear_resample_stereo(input: &[f32], src_rate: u32, dst_rate: u32, out: &mut Vec<f32>) {
    out.clear();
    let in_frames = input.len() / 2;
    if in_frames < 2 || src_rate == 0 || dst_rate == 0 {
        out.extend_from_slice(input);
        return;
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_frames = ((in_frames as f64) / ratio).round() as usize;
    out.reserve(out_frames * 2);

    for i in 0..out_frames {
        let pos = (i as f64) * ratio;
        let idx = (pos as usize).min(in_frames - 2);
        let frac = (pos - idx as f64) as f32;

        let l0 = input[idx * 2];
        let r0 = input[idx * 2 + 1];
        let l1 = input[(idx + 1) * 2];
        let r1 = input[(idx + 1) * 2 + 1];

        out.push(l0 + (l1 - l0) * frac);
        out.push(r0 + (r1 - r0) * frac);
    }
}
