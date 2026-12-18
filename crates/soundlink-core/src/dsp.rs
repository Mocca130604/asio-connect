//! Real-time, zero-allocation DSP routines for SoundLink ASIO.

use crate::control::{ChannelId, ControlBlock, RouteMask};

/// Converts decibels to linear amplitude (`<= -96 dB` snaps to `0.0`).
#[inline]
pub fn db_to_linear(db: f32) -> f32 {
    if db <= -96.0 {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

/// Converts linear amplitude to decibels (clamped at `-96.0 dB`).
#[inline]
pub fn linear_to_db(linear: f32) -> f32 {
    if linear <= 1e-5 {
        -96.0
    } else {
        20.0 * linear.log10()
    }
}

/// Smooth soft-limiter using a knee at `0.85` and `tanh` saturation above it.
/// Prevents harsh digital clipping when summing guitar + backing track.
#[inline]
pub fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.85;
    const CEILING: f32 = 0.99;
    let abs = x.abs();
    if abs <= KNEE {
        x
    } else {
        let sign = x.signum();
        let headroom = CEILING - KNEE;
        let excess = (abs - KNEE) / headroom;
        sign * (KNEE + headroom * excess.tanh())
    }
}

/// Mixes planar stereo DAW output and PC Audio into Master Out (headphones)
/// and optional Stream Mix buffers, obeying the `ControlBlock` gains, mute/solo,
/// routing matrix, and soft limiter. Zero heap allocations.
#[allow(clippy::too_many_arguments)]
pub fn mix_stereo_buffers(
    ctrl: &ControlBlock,
    daw_l: &[f32],
    daw_r: &[f32],
    pc_l: &[f32],
    pc_r: &[f32],
    out_l: &mut [f32],
    out_r: &mut [f32],
    mut stream_out: Option<(&mut [f32], &mut [f32])>,
) {
    let frames = out_l
        .len()
        .min(out_r.len())
        .min(daw_l.len())
        .min(daw_r.len())
        .min(pc_l.len())
        .min(pc_r.len());

    let any_solo = ctrl.is_solo(ChannelId::GuitarDaw) || ctrl.is_solo(ChannelId::PcAudio);

    let daw_audible = !ctrl.is_muted(ChannelId::GuitarDaw)
        && (!any_solo || ctrl.is_solo(ChannelId::GuitarDaw));
    let pc_audible =
        !ctrl.is_muted(ChannelId::PcAudio) && (!any_solo || ctrl.is_solo(ChannelId::PcAudio));

    let daw_gain = if daw_audible {
        ctrl.gain(ChannelId::GuitarDaw)
    } else {
        0.0
    };
    let pc_gain = if pc_audible {
        ctrl.gain(ChannelId::PcAudio)
    } else {
        0.0
    };
    let master_gain = if ctrl.is_muted(ChannelId::Master) {
        0.0
    } else {
        ctrl.gain(ChannelId::Master)
    };
    let stream_gain = if ctrl.is_muted(ChannelId::StreamMix) {
        0.0
    } else {
        ctrl.gain(ChannelId::StreamMix)
    };

    let daw_to_phones = ctrl.route_enabled(RouteMask::DAW_TO_PHONES);
    let pc_to_phones = ctrl.route_enabled(RouteMask::PC_TO_PHONES);
    let daw_to_stream = ctrl.route_enabled(RouteMask::DAW_TO_STREAM);
    let pc_to_stream = ctrl.route_enabled(RouteMask::PC_TO_STREAM);
    let use_limiter = ctrl.limiter_enabled.load(std::sync::atomic::Ordering::Relaxed);

    let mut pk_daw = (0.0_f32, 0.0_f32);
    let mut pk_pc = (0.0_f32, 0.0_f32);
    let mut pk_master = (0.0_f32, 0.0_f32);
    let mut pk_stream = (0.0_f32, 0.0_f32);

    for i in 0..frames {
        let dl = daw_l[i] * daw_gain;
        let dr = daw_r[i] * daw_gain;
        let pl = pc_l[i] * pc_gain;
        let pr = pc_r[i] * pc_gain;

        pk_daw.0 = pk_daw.0.max(dl.abs());
        pk_daw.1 = pk_daw.1.max(dr.abs());
        pk_pc.0 = pk_pc.0.max(pl.abs());
        pk_pc.1 = pk_pc.1.max(pr.abs());

        let mut ml = 0.0_f32;
        let mut mr = 0.0_f32;
        if daw_to_phones {
            ml += dl;
            mr += dr;
        }
        if pc_to_phones {
            ml += pl;
            mr += pr;
        }
        ml *= master_gain;
        mr *= master_gain;

        if use_limiter {
            ml = soft_limit(ml);
            mr = soft_limit(mr);
        }

        out_l[i] = ml;
        out_r[i] = mr;
        pk_master.0 = pk_master.0.max(ml.abs());
        pk_master.1 = pk_master.1.max(mr.abs());

        if let Some((ref mut sl_buf, ref mut sr_buf)) = stream_out {
            if i < sl_buf.len() && i < sr_buf.len() {
                let mut sl = 0.0_f32;
                let mut sr = 0.0_f32;
                if daw_to_stream {
                    sl += dl;
                    sr += dr;
                }
                if pc_to_stream {
                    sl += pl;
                    sr += pr;
                }
                sl *= stream_gain;
                sr *= stream_gain;
                if use_limiter {
                    sl = soft_limit(sl);
                    sr = soft_limit(sr);
                }
                sl_buf[i] = sl;
                sr_buf[i] = sr;
                pk_stream.0 = pk_stream.0.max(sl.abs());
                pk_stream.1 = pk_stream.1.max(sr.abs());
            }
        }
    }

    ctrl.update_peak(ChannelId::GuitarDaw, pk_daw.0, pk_daw.1);
    ctrl.update_peak(ChannelId::PcAudio, pk_pc.0, pk_pc.1);
    ctrl.update_peak(ChannelId::Master, pk_master.0, pk_master.1);
    ctrl.update_peak(ChannelId::StreamMix, pk_stream.0, pk_stream.1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shm::SharedMemoryHandle;

    #[test]
    fn soft_limiter_keeps_unity_below_knee_and_bounds_peaks() {
        assert!((soft_limit(0.5) - 0.5).abs() < 1e-6);
        assert!((soft_limit(-0.8) - (-0.8)).abs() < 1e-6);
        assert!(soft_limit(3.0) < 1.0);
        assert!(soft_limit(-3.0) > -1.0);
    }

    #[test]
    fn mixer_sums_guitar_and_pc_audio_and_tracks_peaks() {
        let shm = SharedMemoryHandle::new_local();
        let ctrl = &shm.block().control;
        ctrl.set_gain(ChannelId::GuitarDaw, 1.0);
        ctrl.set_gain(ChannelId::PcAudio, 0.5);
        ctrl.set_gain(ChannelId::Master, 1.0);

        let daw_l = [0.4_f32; 4];
        let daw_r = [0.2_f32; 4];
        let pc_l = [0.4_f32; 4];
        let pc_r = [0.6_f32; 4];
        let mut out_l = [0.0_f32; 4];
        let mut out_r = [0.0_f32; 4];

        mix_stereo_buffers(ctrl, &daw_l, &daw_r, &pc_l, &pc_r, &mut out_l, &mut out_r, None);

        // 0.4 + (0.4 * 0.5) = 0.6, 0.2 + (0.6 * 0.5) = 0.5 (below 0.85 knee)
        assert!((out_l[0] - 0.6).abs() < 1e-5);
        assert!((out_r[0] - 0.5).abs() < 1e-5);

        let (ml, mr) = ctrl.peak(ChannelId::Master);
        assert!((ml - 0.6).abs() < 1e-5);
        assert!((mr - 0.5).abs() < 1e-5);
    }
}
