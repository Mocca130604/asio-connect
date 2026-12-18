//! Atomic shared-memory control block for mixer gains, mute/solo, routing matrix,
//! and real-time stereo VU peak meters.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const MAGIC_HEADER: u32 = 0x534C_4153; // "SLAS"
pub const PROTOCOL_VERSION: u32 = 1;

/// Mixer channel strip identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum ChannelId {
    GuitarDaw = 0,
    PcAudio = 1,
    StreamMix = 2,
    Master = 3,
}

/// Bitmask flags for the 3x3 Routing Matrix (Source -> Destination).
pub struct RouteMask;

impl RouteMask {
    pub const GUITAR_TO_DAW: u32 = 1 << 0;
    pub const GUITAR_TO_PHONES: u32 = 1 << 1;
    pub const GUITAR_TO_STREAM: u32 = 1 << 2;

    pub const DAW_TO_PHONES: u32 = 1 << 3;
    pub const DAW_TO_STREAM: u32 = 1 << 4;

    pub const PC_TO_DAW: u32 = 1 << 5;
    pub const PC_TO_PHONES: u32 = 1 << 6;
    pub const PC_TO_STREAM: u32 = 1 << 7;
}

/// 1-click routing presets exposed in the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutingPreset {
    GuitarAndYouTube,
    RecordOnly,
    LiveStream,
}

impl RoutingPreset {
    pub fn route_bits(self) -> u32 {
        match self {
            RoutingPreset::GuitarAndYouTube => {
                RouteMask::GUITAR_TO_DAW | RouteMask::DAW_TO_PHONES | RouteMask::PC_TO_PHONES
            }
            RoutingPreset::RecordOnly => RouteMask::GUITAR_TO_DAW | RouteMask::DAW_TO_PHONES,
            RoutingPreset::LiveStream => {
                RouteMask::GUITAR_TO_DAW
                    | RouteMask::DAW_TO_PHONES
                    | RouteMask::PC_TO_PHONES
                    | RouteMask::DAW_TO_STREAM
                    | RouteMask::PC_TO_STREAM
            }
        }
    }
}

/// `#[repr(C)]` atomic control structure shared between the ASIO driver DLL and the GUI app.
#[repr(C)]
pub struct ControlBlock {
    pub magic: AtomicU32,
    pub version: AtomicU32,

    /// Linear gain stored as `f32::to_bits()` for each of the 4 channels.
    gain_bits: [AtomicU32; 4],
    /// Bitmask: bit `i` = channel `i` muted.
    mute_mask: AtomicU32,
    /// Bitmask: bit `i` = channel `i` soloed.
    solo_mask: AtomicU32,
    /// Active routing matrix bitmask (`RouteMask::*`).
    route_mask: AtomicU32,
    /// Master soft-limiter enabled flag.
    pub limiter_enabled: AtomicBool,

    /// Engine telemetry written by the ASIO driver.
    pub sample_rate: AtomicU32,
    pub buffer_size: AtomicU32,
    pub xruns: AtomicU32,
    pub driver_active: AtomicBool,
    pub capture_active: AtomicBool,

    /// Stereo peak levels (linear `0.0..=1.0+`, stored as `f32::to_bits()`).
    peak_left: [AtomicU32; 4],
    peak_right: [AtomicU32; 4],
}

impl ControlBlock {
    pub fn init_defaults(&self) {
        self.magic.store(MAGIC_HEADER, Ordering::Release);
        self.version.store(PROTOCOL_VERSION, Ordering::Release);

        self.set_gain(ChannelId::GuitarDaw, 1.0);
        self.set_gain(ChannelId::PcAudio, 0.6); // ≈ -4.4 dB comfortable backing track level
        self.set_gain(ChannelId::StreamMix, 0.8);
        self.set_gain(ChannelId::Master, 1.0);

        // StreamMix muted by default under Guitar + YT preset.
        self.mute_mask.store(1 << (ChannelId::StreamMix as u32), Ordering::Release);
        self.solo_mask.store(0, Ordering::Release);
        self.route_mask
            .store(RoutingPreset::GuitarAndYouTube.route_bits(), Ordering::Release);
        self.limiter_enabled.store(true, Ordering::Release);

        self.sample_rate.store(48_000, Ordering::Release);
        self.buffer_size.store(128, Ordering::Release);
        self.xruns.store(0, Ordering::Release);
        self.driver_active.store(false, Ordering::Release);
        self.capture_active.store(false, Ordering::Release);

        for i in 0..4 {
            self.peak_left[i].store(0.0_f32.to_bits(), Ordering::Relaxed);
            self.peak_right[i].store(0.0_f32.to_bits(), Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn gain(&self, ch: ChannelId) -> f32 {
        f32::from_bits(self.gain_bits[ch as usize].load(Ordering::Relaxed))
    }

    #[inline]
    pub fn set_gain(&self, ch: ChannelId, linear: f32) {
        let clamped = linear.clamp(0.0, 4.0);
        self.gain_bits[ch as usize].store(clamped.to_bits(), Ordering::Relaxed);
    }

    #[inline]
    pub fn is_muted(&self, ch: ChannelId) -> bool {
        (self.mute_mask.load(Ordering::Relaxed) & (1 << (ch as u32))) != 0
    }

    #[inline]
    pub fn set_muted(&self, ch: ChannelId, muted: bool) {
        let bit = 1 << (ch as u32);
        if muted {
            self.mute_mask.fetch_or(bit, Ordering::Relaxed);
        } else {
            self.mute_mask.fetch_and(!bit, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn is_solo(&self, ch: ChannelId) -> bool {
        (self.solo_mask.load(Ordering::Relaxed) & (1 << (ch as u32))) != 0
    }

    #[inline]
    pub fn set_solo(&self, ch: ChannelId, solo: bool) {
        let bit = 1 << (ch as u32);
        if solo {
            self.solo_mask.fetch_or(bit, Ordering::Relaxed);
        } else {
            self.solo_mask.fetch_and(!bit, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn route_enabled(&self, flag: u32) -> bool {
        (self.route_mask.load(Ordering::Relaxed) & flag) != 0
    }

    #[inline]
    pub fn set_route(&self, flag: u32, enabled: bool) {
        if enabled {
            self.route_mask.fetch_or(flag, Ordering::Relaxed);
        } else {
            self.route_mask.fetch_and(!flag, Ordering::Relaxed);
        }
    }

    pub fn apply_preset(&self, preset: RoutingPreset) {
        self.route_mask.store(preset.route_bits(), Ordering::Release);
        self.set_muted(ChannelId::PcAudio, preset == RoutingPreset::RecordOnly);
        self.set_muted(ChannelId::StreamMix, preset != RoutingPreset::LiveStream);
    }

    #[inline]
    pub fn update_peak(&self, ch: ChannelId, left: f32, right: f32) {
        self.peak_left[ch as usize].store(left.to_bits(), Ordering::Relaxed);
        self.peak_right[ch as usize].store(right.to_bits(), Ordering::Relaxed);
    }

    #[inline]
    pub fn peak(&self, ch: ChannelId) -> (f32, f32) {
        (
            f32::from_bits(self.peak_left[ch as usize].load(Ordering::Relaxed)),
            f32::from_bits(self.peak_right[ch as usize].load(Ordering::Relaxed)),
        )
    }

    /// Computes nominal single-buffer latency in milliseconds.
    pub fn latency_ms(&self) -> f32 {
        let sr = self.sample_rate.load(Ordering::Relaxed).max(1) as f32;
        let bs = self.buffer_size.load(Ordering::Relaxed) as f32;
        (bs / sr) * 1000.0
    }
}
