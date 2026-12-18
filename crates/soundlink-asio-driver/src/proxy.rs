//! `SoundLinkAsio` COM proxy driver wrapping an underlying ASIO backend (default: `ASIO4ALL v2`)
//! and mixing lock-free PC Audio from Shared Memory directly inside `bufferSwitch`.

use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use soundlink_core::{mix_stereo_buffers, SharedMemoryHandle};
use windows::core::{GUID, HRESULT};
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_NOINTERFACE, E_POINTER, S_OK};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

use crate::asio_abi::*;

/// Global pointer to the currently active `SoundLinkAsio` instance for C callbacks.
/// (Steinberg ASIO callbacks do not take a user-data pointer.)
static ACTIVE_PROXY: AtomicPtr<SoundLinkAsio> = AtomicPtr::new(ptr::null_mut());

/// Global COM object lock counter for `DllCanUnloadNow`.
pub static ACTIVE_OBJECTS: AtomicU32 = AtomicU32::new(0);

#[repr(C)]
pub struct SoundLinkAsio {
    vtbl: *const IAsioVtbl,
    ref_count: AtomicU32,
    backend: *mut IAsioRaw,
    shm: Option<SharedMemoryHandle>,

    host_callbacks: Option<AsioCallbacks>,
    proxy_callbacks: AsioCallbacks,

    buffer_size: usize,
    /// Tracks whether `process_mix` has already run for the current `bufferSwitch` cycle
    /// (needed because DAWs like Guitar Rig call `ASIOOutputReady()` *inside* `bufferSwitch`!).
    current_buffer_index: i32,
    mixed_this_cycle: bool,
    /// Active output channel pairs: `(left_bufs, left_type, right_bufs, right_type)`.
    out_pairs: Vec<([*mut c_void; 2], i32, [*mut c_void; 2], i32)>,

    // Pre-allocated scratch buffers (allocated in `create_buffers`, zero alloc in `bufferSwitch`).
    daw_l: Vec<f32>,
    daw_r: Vec<f32>,
    pc_l: Vec<f32>,
    pc_r: Vec<f32>,
    mix_l: Vec<f32>,
    mix_r: Vec<f32>,
    stream_l: Vec<f32>,
    stream_r: Vec<f32>,
    stream_interleaved: Vec<f32>,
}

static SOUNDLINK_ASIO_VTBL: IAsioVtbl = IAsioVtbl {
    query_interface: asio_query_interface,
    add_ref: asio_add_ref,
    release: asio_release,
    init: asio_init,
    get_driver_name: asio_get_driver_name,
    get_driver_version: asio_get_driver_version,
    get_error_message: asio_get_error_message,
    start: asio_start,
    stop: asio_stop,
    get_channels: asio_get_channels,
    get_latencies: asio_get_latencies,
    get_buffer_size: asio_get_buffer_size,
    can_sample_rate: asio_can_sample_rate,
    get_sample_rate: asio_get_sample_rate,
    set_sample_rate: asio_set_sample_rate,
    get_clock_sources: asio_get_clock_sources,
    set_clock_source: asio_set_clock_source,
    get_sample_position: asio_get_sample_position,
    get_channel_info: asio_get_channel_info,
    create_buffers: asio_create_buffers,
    dispose_buffers: asio_dispose_buffers,
    control_panel: asio_control_panel,
    future: asio_future,
    output_ready: asio_output_ready,
};

impl SoundLinkAsio {
    pub fn new_boxed() -> *mut Self {
        ACTIVE_OBJECTS.fetch_add(1, Ordering::AcqRel);
        let obj = Box::new(Self {
            vtbl: &SOUNDLINK_ASIO_VTBL,
            ref_count: AtomicU32::new(1),
            backend: ptr::null_mut(),
            shm: None,
            host_callbacks: None,
            proxy_callbacks: AsioCallbacks {
                buffer_switch: Some(proxy_buffer_switch),
                sample_rate_did_change: Some(proxy_sample_rate_did_change),
                asio_message: Some(proxy_asio_message),
                buffer_switch_time_info: Some(proxy_buffer_switch_time_info),
            },
            buffer_size: 0,
            current_buffer_index: 0,
            mixed_this_cycle: false,
            out_pairs: Vec::new(),
            daw_l: Vec::new(),
            daw_r: Vec::new(),
            pc_l: Vec::new(),
            pc_r: Vec::new(),
            mix_l: Vec::new(),
            mix_r: Vec::new(),
            stream_l: Vec::new(),
            stream_r: Vec::new(),
            stream_interleaved: Vec::new(),
        });
        Box::into_raw(obj)
    }

    /// Mixes PC Audio from shared memory into the backend ASIO output buffers in-place.
    unsafe fn process_mix(&mut self, double_buffer_index: i32) {
        let idx = (double_buffer_index & 1) as usize;
        let frames = self.buffer_size;
        if frames == 0 {
            return;
        }

        let Some(ref shm) = self.shm else {
            return;
        };
        if self.out_pairs.is_empty() {
            return;
        }
        let block = shm.block();

        // 1. Pop PC Audio (YouTube / System / VB-Cable) ONCE per callback.
        if block.pc_to_asio.available_read() >= frames {
            block
                .pc_to_asio
                .pop_planar(&mut self.pc_l[..frames], &mut self.pc_r[..frames]);
        } else {
            self.pc_l[..frames].fill(0.0);
            self.pc_r[..frames].fill(0.0);
        }

        // 2. Apply Guitar/DAW fader + mix PC Audio into EVERY active stereo output pair.
        for (pair_idx, &(l_bufs, l_type, r_bufs, r_type)) in self.out_pairs.iter().enumerate() {
            let out_l_ptr = l_bufs[idx];
            let out_r_ptr = r_bufs[idx];
            if out_l_ptr.is_null() && out_r_ptr.is_null() {
                continue;
            }

            read_asio_samples_to_f32(out_l_ptr, l_type, &mut self.daw_l[..frames]);
            read_asio_samples_to_f32(out_r_ptr, r_type, &mut self.daw_r[..frames]);

            let stream_opt = if pair_idx == 0 {
                Some((&mut self.stream_l[..frames], &mut self.stream_r[..frames]))
            } else {
                None
            };

            mix_stereo_buffers(
                &block.control,
                &self.daw_l[..frames],
                &self.daw_r[..frames],
                &self.pc_l[..frames],
                &self.pc_r[..frames],
                &mut self.mix_l[..frames],
                &mut self.mix_r[..frames],
                stream_opt,
            );

            write_f32_to_asio_samples(&self.mix_l[..frames], l_type, out_l_ptr);
            write_f32_to_asio_samples(&self.mix_r[..frames], r_type, out_r_ptr);
        }

        // 3. Push stream mix to `asio_to_stream` if OBS/Stream bus is unmuted.
        if !block.control.is_muted(soundlink_core::ChannelId::StreamMix) {
            for i in 0..frames {
                self.stream_interleaved[i * 2] = self.stream_l[i];
                self.stream_interleaved[i * 2 + 1] = self.stream_r[i];
            }
            let _ = block
                .asio_to_stream
                .push_interleaved(&self.stream_interleaved[..frames * 2]);
        }

        // Update XRun counter from ring buffer underruns if capture is active.
        if block.control.capture_active.load(Ordering::Relaxed) {
            block
                .control
                .xruns
                .store(block.pc_to_asio.underruns(), Ordering::Relaxed);
        }
    }
}

impl Drop for SoundLinkAsio {
    fn drop(&mut self) {
        if let Some(ref shm) = self.shm {
            shm.block()
                .control
                .driver_active
                .store(false, Ordering::Release);
        }
        let self_ptr = self as *mut Self;
        let _ = ACTIVE_PROXY.compare_exchange(
            self_ptr,
            ptr::null_mut(),
            Ordering::AcqRel,
            Ordering::Relaxed,
        );
        if !self.backend.is_null() {
            unsafe {
                ((*(*self.backend).vtbl).release)(self.backend as *mut c_void);
            }
            self.backend = ptr::null_mut();
        }
        ACTIVE_OBJECTS.fetch_sub(1, Ordering::AcqRel);
    }
}

// ============================================================================
// Proxy ASIO Callbacks (invoked by ASIO4ALL on the real-time audio thread)
// ============================================================================

unsafe extern "C" fn proxy_buffer_switch(double_buffer_index: i32, direct_process: AsioBool) {
    let ptr = ACTIVE_PROXY.load(Ordering::Acquire);
    if ptr.is_null() {
        return;
    }
    let me = &mut *ptr;
    me.current_buffer_index = double_buffer_index;
    me.mixed_this_cycle = false;
    if let Some(cb) = me.host_callbacks.and_then(|c| c.buffer_switch) {
        cb(double_buffer_index, direct_process);
    }
    if !me.mixed_this_cycle {
        me.process_mix(double_buffer_index);
        me.mixed_this_cycle = true;
    }
}

unsafe extern "C" fn proxy_buffer_switch_time_info(
    params: *mut c_void,
    double_buffer_index: i32,
    direct_process: AsioBool,
) -> *mut c_void {
    let ptr = ACTIVE_PROXY.load(Ordering::Acquire);
    if ptr.is_null() {
        return params;
    }
    let me = &mut *ptr;
    me.current_buffer_index = double_buffer_index;
    me.mixed_this_cycle = false;
    let res = if let Some(cb) = me.host_callbacks.and_then(|c| c.buffer_switch_time_info) {
        cb(params, double_buffer_index, direct_process)
    } else if let Some(cb) = me.host_callbacks.and_then(|c| c.buffer_switch) {
        cb(double_buffer_index, direct_process);
        params
    } else {
        params
    };
    if !me.mixed_this_cycle {
        me.process_mix(double_buffer_index);
        me.mixed_this_cycle = true;
    }
    res
}

unsafe extern "C" fn proxy_sample_rate_did_change(s_rate: f64) {
    let ptr = ACTIVE_PROXY.load(Ordering::Acquire);
    if ptr.is_null() {
        return;
    }
    let me = &mut *ptr;
    if let Some(ref shm) = me.shm {
        shm.block()
            .control
            .sample_rate
            .store(s_rate.round() as u32, Ordering::Release);
    }
    if let Some(cb) = me.host_callbacks.and_then(|c| c.sample_rate_did_change) {
        cb(s_rate);
    }
}

unsafe extern "C" fn proxy_asio_message(
    selector: i32,
    value: i32,
    message: *mut c_void,
    opt: *mut f64,
) -> i32 {
    let ptr = ACTIVE_PROXY.load(Ordering::Acquire);
    if ptr.is_null() {
        return 0;
    }
    let me = &mut *ptr;
    if let Some(cb) = me.host_callbacks.and_then(|c| c.asio_message) {
        cb(selector, value, message, opt)
    } else {
        0
    }
}

// ============================================================================
// IASIO VTable Implementation
// ============================================================================

unsafe extern "system" fn asio_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    let iid = *riid;
    if iid == IID_IUNKNOWN || iid == CLSID_SOUNDLINK_ASIO {
        *ppv = this;
        asio_add_ref(this);
        S_OK
    } else {
        *ppv = ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn asio_add_ref(this: *mut c_void) -> u32 {
    let me = &*(this as *const SoundLinkAsio);
    me.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn asio_release(this: *mut c_void) -> u32 {
    let me = &*(this as *const SoundLinkAsio);
    let prev = me.ref_count.fetch_sub(1, Ordering::Release);
    if prev == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this as *mut SoundLinkAsio));
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn asio_init(this: *mut c_void, sys_handle: *mut c_void) -> AsioBool {
    let me = &mut *(this as *mut SoundLinkAsio);

    if me.shm.is_none() {
        me.shm = SharedMemoryHandle::open_or_create().ok();
    }

    // Signal `driver_active = true` BEFORE initializing ASIO4ALL so `soundlink-app`
    // switches Windows default playback away from DS-ORCA MK3 FIRST, preventing
    // Chrome/YouTube from getting killed by ASIO4ALL's exclusive device lock!
    if let Some(ref shm) = me.shm {
        let ctrl = &shm.block().control;
        ctrl.driver_active.store(true, Ordering::Release);
        for _ in 0..35 {
            if ctrl.capture_active.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Small grace period for Windows/Chrome to finish migrating off DS-ORCA MK3.
        std::thread::sleep(std::time::Duration::from_millis(80));
    }

    // Instantiate underlying ASIO4ALL v2 COM driver.
    if me.backend.is_null() {
        let mut raw_backend: *mut c_void = ptr::null_mut();
        let hr = CoCreateInstance::<_, windows::core::IUnknown>(
            &CLSID_ASIO4ALL_V2,
            None,
            CLSCTX_INPROC_SERVER,
        );
        match hr {
            Ok(unk) => {
                use windows::core::Interface;
                let q = (unk.vtable().QueryInterface)(
                    unk.as_raw(),
                    &CLSID_ASIO4ALL_V2,
                    &mut raw_backend,
                );
                if q.is_ok() && !raw_backend.is_null() {
                    me.backend = raw_backend as *mut IAsioRaw;
                }
            }
            Err(_) => {
                if let Some(ref shm) = me.shm {
                    shm.block()
                        .control
                        .driver_active
                        .store(false, Ordering::Release);
                }
                return ASIO_FALSE;
            }
        }
    }

    if me.backend.is_null() {
        if let Some(ref shm) = me.shm {
            shm.block()
                .control
                .driver_active
                .store(false, Ordering::Release);
        }
        return ASIO_FALSE;
    }

    ACTIVE_PROXY.store(me as *mut SoundLinkAsio, Ordering::Release);
    let ok = ((*(*me.backend).vtbl).init)(me.backend as *mut c_void, sys_handle);
    if ok != ASIO_FALSE {
        if let Some(ref shm) = me.shm {
            let mut sr = 48_000.0_f64;
            if ((*(*me.backend).vtbl).get_sample_rate)(me.backend as *mut c_void, &mut sr) == ASE_OK
            {
                shm.block()
                    .control
                    .sample_rate
                    .store(sr.round() as u32, Ordering::Release);
            }
        }
    } else if let Some(ref shm) = me.shm {
        shm.block()
            .control
            .driver_active
            .store(false, Ordering::Release);
    }
    ok
}

unsafe extern "system" fn asio_get_driver_name(_this: *mut c_void, name: *mut c_char) {
    if name.is_null() {
        return;
    }
    let bytes = b"SoundLink ASIO\0";
    ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, name, bytes.len());
}

unsafe extern "system" fn asio_get_driver_version(_this: *mut c_void) -> i32 {
    100 // v1.0.0
}

unsafe extern "system" fn asio_get_error_message(this: *mut c_void, string: *mut c_char) {
    let me = &*(this as *const SoundLinkAsio);
    if !me.backend.is_null() {
        ((*(*me.backend).vtbl).get_error_message)(me.backend as *mut c_void, string);
    } else if !string.is_null() {
        let msg = b"ASIO4ALL v2 backend not available\0";
        ptr::copy_nonoverlapping(msg.as_ptr() as *const c_char, string, msg.len());
    }
}

unsafe extern "system" fn asio_start(this: *mut c_void) -> AsioError {
    let me = &mut *(this as *mut SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    if let Some(ref shm) = me.shm {
        shm.block().pc_to_asio.flush();
        shm.block()
            .control
            .driver_active
            .store(true, Ordering::Release);
    }
    ((*(*me.backend).vtbl).start)(me.backend as *mut c_void)
}

unsafe extern "system" fn asio_stop(this: *mut c_void) -> AsioError {
    let me = &mut *(this as *mut SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    let err = ((*(*me.backend).vtbl).stop)(me.backend as *mut c_void);
    if let Some(ref shm) = me.shm {
        shm.block()
            .control
            .driver_active
            .store(false, Ordering::Release);
    }
    err
}

unsafe extern "system" fn asio_get_channels(
    this: *mut c_void,
    num_in: *mut i32,
    num_out: *mut i32,
) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).get_channels)(me.backend as *mut c_void, num_in, num_out)
}

unsafe extern "system" fn asio_get_latencies(
    this: *mut c_void,
    in_lat: *mut i32,
    out_lat: *mut i32,
) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).get_latencies)(me.backend as *mut c_void, in_lat, out_lat)
}

unsafe extern "system" fn asio_get_buffer_size(
    this: *mut c_void,
    min_sz: *mut i32,
    max_sz: *mut i32,
    pref_sz: *mut i32,
    gran: *mut i32,
) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).get_buffer_size)(me.backend as *mut c_void, min_sz, max_sz, pref_sz, gran)
}

unsafe extern "system" fn asio_can_sample_rate(this: *mut c_void, sr: f64) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).can_sample_rate)(me.backend as *mut c_void, sr)
}

unsafe extern "system" fn asio_get_sample_rate(this: *mut c_void, sr: *mut f64) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).get_sample_rate)(me.backend as *mut c_void, sr)
}

unsafe extern "system" fn asio_set_sample_rate(this: *mut c_void, sr: f64) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    let err = ((*(*me.backend).vtbl).set_sample_rate)(me.backend as *mut c_void, sr);
    if err == ASE_OK {
        if let Some(ref shm) = me.shm {
            shm.block()
                .control
                .sample_rate
                .store(sr.round() as u32, Ordering::Release);
        }
    }
    err
}

unsafe extern "system" fn asio_get_clock_sources(
    this: *mut c_void,
    clocks: *mut AsioClockSource,
    num: *mut i32,
) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).get_clock_sources)(me.backend as *mut c_void, clocks, num)
}

unsafe extern "system" fn asio_set_clock_source(this: *mut c_void, reference: i32) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).set_clock_source)(me.backend as *mut c_void, reference)
}

unsafe extern "system" fn asio_get_sample_position(
    this: *mut c_void,
    s_pos: *mut AsioSamples,
    t_stamp: *mut AsioTimeStamp,
) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).get_sample_position)(me.backend as *mut c_void, s_pos, t_stamp)
}

unsafe extern "system" fn asio_get_channel_info(
    this: *mut c_void,
    info: *mut AsioChannelInfo,
) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).get_channel_info)(me.backend as *mut c_void, info)
}

unsafe extern "system" fn asio_create_buffers(
    this: *mut c_void,
    buffer_infos: *mut AsioBufferInfo,
    num_channels: i32,
    buffer_size: i32,
    callbacks: *const AsioCallbacks,
) -> AsioError {
    let me = &mut *(this as *mut SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    if buffer_infos.is_null() || callbacks.is_null() || buffer_size <= 0 || num_channels <= 0 {
        return ASE_INVALID_PARAMETER;
    }

    me.host_callbacks = Some(*callbacks);
    let err = ((*(*me.backend).vtbl).create_buffers)(
        me.backend as *mut c_void,
        buffer_infos,
        num_channels,
        buffer_size,
        &me.proxy_callbacks,
    );
    if err != ASE_OK && err != ASE_SUCCESS {
        return err;
    }

    // Record ALL active output channel pairs (so even if DS-ORCA MK3 is channels 2-3 or 4-5,
    // the Guitar/DAW fader and YouTube mix are always applied to it).
    let frames = buffer_size as usize;
    me.buffer_size = frames;
    me.out_pairs.clear();

    let infos = std::slice::from_raw_parts(buffer_infos, num_channels as usize);
    let mut outputs: Vec<([*mut c_void; 2], i32)> = Vec::new();
    for info in infos {
        if info.is_input == ASIO_FALSE {
            let mut ch_info = AsioChannelInfo {
                channel: info.channel_num,
                is_input: ASIO_FALSE,
                is_active: ASIO_FALSE,
                channel_group: 0,
                sample_type: ASIOST_INT32_LSB,
                name: [0; 32],
            };
            let _ = ((*(*me.backend).vtbl).get_channel_info)(
                me.backend as *mut c_void,
                &mut ch_info,
            );
            outputs.push((info.buffers, ch_info.sample_type));
        }
    }
    for pair in outputs.chunks(2) {
        let (lb, lt) = pair[0];
        let (rb, rt) = if pair.len() > 1 {
            pair[1]
        } else {
            ([ptr::null_mut(); 2], lt)
        };
        me.out_pairs.push((lb, lt, rb, rt));
    }

    // Pre-allocate scratch buffers so `bufferSwitch` is 100% allocation-free.
    me.daw_l.resize(frames, 0.0);
    me.daw_r.resize(frames, 0.0);
    me.pc_l.resize(frames, 0.0);
    me.pc_r.resize(frames, 0.0);
    me.mix_l.resize(frames, 0.0);
    me.mix_r.resize(frames, 0.0);
    me.stream_l.resize(frames, 0.0);
    me.stream_r.resize(frames, 0.0);
    me.stream_interleaved.resize(frames * 2, 0.0);

    if let Some(ref shm) = me.shm {
        shm.block()
            .control
            .buffer_size
            .store(buffer_size as u32, Ordering::Release);
    }

    err
}

unsafe extern "system" fn asio_dispose_buffers(this: *mut c_void) -> AsioError {
    let me = &mut *(this as *mut SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    me.buffer_size = 0;
    me.out_pairs.clear();
    ((*(*me.backend).vtbl).dispose_buffers)(me.backend as *mut c_void)
}

unsafe extern "system" fn asio_control_panel(this: *mut c_void) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).control_panel)(me.backend as *mut c_void)
}

unsafe extern "system" fn asio_future(
    this: *mut c_void,
    selector: i32,
    opt: *mut c_void,
) -> AsioError {
    let me = &*(this as *const SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    ((*(*me.backend).vtbl).future)(me.backend as *mut c_void, selector, opt)
}

unsafe extern "system" fn asio_output_ready(this: *mut c_void) -> AsioError {
    let me = &mut *(this as *mut SoundLinkAsio);
    if me.backend.is_null() {
        return ASE_NOT_PRESENT;
    }
    // CRITICAL: DAWs like Guitar Rig 7 call `ASIOOutputReady()` *inside* `bufferSwitch`
    // before returning! Mix PC Audio + apply faders BEFORE forwarding `output_ready()`
    // to ASIO4ALL so ASIO4ALL sends the mixed buffer to the hardware!
    if !me.mixed_this_cycle {
        me.process_mix(me.current_buffer_index);
        me.mixed_this_cycle = true;
    }
    ((*(*me.backend).vtbl).output_ready)(me.backend as *mut c_void)
}

// ============================================================================
// COM Class Factory
// ============================================================================

#[repr(C)]
pub struct SoundLinkClassFactory {
    pub vtbl: *const IClassFactoryVtbl,
}

static CLASS_FACTORY_VTBL: IClassFactoryVtbl = IClassFactoryVtbl {
    query_interface: cf_query_interface,
    add_ref: cf_add_ref,
    release: cf_release,
    create_instance: cf_create_instance,
    lock_server: cf_lock_server,
};

pub static CLASS_FACTORY: SoundLinkClassFactory = SoundLinkClassFactory {
    vtbl: &CLASS_FACTORY_VTBL,
};

unsafe impl Sync for SoundLinkClassFactory {}

unsafe extern "system" fn cf_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    let iid = *riid;
    if iid == IID_IUNKNOWN || iid == IID_ICLASS_FACTORY {
        *ppv = this;
        S_OK
    } else {
        *ppv = ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn cf_add_ref(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn cf_release(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn cf_create_instance(
    _this: *mut c_void,
    outer: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    if !outer.is_null() {
        *ppv = ptr::null_mut();
        return CLASS_E_NOAGGREGATION;
    }
    let instance = SoundLinkAsio::new_boxed() as *mut c_void;
    let hr = asio_query_interface(instance, riid, ppv);
    asio_release(instance);
    hr
}

unsafe extern "system" fn cf_lock_server(_this: *mut c_void, lock: i32) -> HRESULT {
    if lock != 0 {
        ACTIVE_OBJECTS.fetch_add(1, Ordering::AcqRel);
    } else {
        ACTIVE_OBJECTS.fetch_sub(1, Ordering::AcqRel);
    }
    S_OK
}
