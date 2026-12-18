//! Lock-free Single-Producer Single-Consumer (SPSC) stereo audio ring buffer
//! stored directly inside `#[repr(C)]` shared memory.
//!
//! Designed for zero-allocation, wait-free reads inside the real-time ASIO audio callback.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Must be a power of two. 16,384 stereo frames ≈ 341 ms @ 48 kHz.
pub const RING_CAPACITY_FRAMES: usize = 16_384;
const RING_MASK: usize = RING_CAPACITY_FRAMES - 1;

/// Fixed-size stereo `f32` ring buffer layout safe for cross-process shared memory.
#[repr(C)]
pub struct SharedAudioRing {
    /// Monotonically increasing write frame index (producer-owned).
    write_pos: AtomicU64,
    /// Monotonically increasing read frame index (consumer-owned).
    read_pos: AtomicU64,
    /// Number of frames dropped because buffer was full.
    overruns: AtomicU32,
    /// Number of frames padded with silence because buffer was empty.
    underruns: AtomicU32,
    /// Interleaved stereo samples `[L0, R0, L1, R1, ...]`.
    samples: UnsafeCell<[f32; RING_CAPACITY_FRAMES * 2]>,
}

// SAFETY: SPSC protocol guarantees producer only writes to slots between `write_pos`
// and `read_pos + capacity`, and consumer only reads slots between `read_pos` and `write_pos`,
// synchronized with Acquire/Release atomic orderings.
unsafe impl Sync for SharedAudioRing {}
unsafe impl Send for SharedAudioRing {}

impl SharedAudioRing {
    /// Initializes a zeroed `SharedAudioRing` in-place (used when creating fresh shared memory).
    pub fn init_in_place(&self) {
        self.write_pos.store(0, Ordering::Release);
        self.read_pos.store(0, Ordering::Release);
        self.overruns.store(0, Ordering::Release);
        self.underruns.store(0, Ordering::Release);
        // SAFETY: Called once during initialization before concurrent readers/writers attach.
        unsafe {
            (*self.samples.get()).fill(0.0);
        }
    }

    /// Number of stereo frames currently available to read.
    #[inline]
    pub fn available_read(&self) -> usize {
        let w = self.write_pos.load(Ordering::Acquire);
        let r = self.read_pos.load(Ordering::Relaxed);
        w.saturating_sub(r) as usize
    }

    /// Number of stereo frames currently free to write.
    #[inline]
    pub fn available_write(&self) -> usize {
        let w = self.write_pos.load(Ordering::Relaxed);
        let r = self.read_pos.load(Ordering::Acquire);
        RING_CAPACITY_FRAMES.saturating_sub(w.saturating_sub(r) as usize)
    }

    /// Pushes interleaved stereo frames (`[L, R, L, R, ...]`).
    /// Returns the number of stereo frames actually written.
    pub fn push_interleaved(&self, interleaved: &[f32]) -> usize {
        let frames_in = interleaved.len() / 2;
        let w = self.write_pos.load(Ordering::Relaxed);
        let r = self.read_pos.load(Ordering::Acquire);
        let free = RING_CAPACITY_FRAMES.saturating_sub(w.saturating_sub(r) as usize);

        let to_write = frames_in.min(free);
        if to_write < frames_in {
            self.overruns
                .fetch_add((frames_in - to_write) as u32, Ordering::Relaxed);
        }

        // SAFETY: Producer exclusively owns indices `[w, w + to_write)`.
        unsafe {
            let buf = &mut *self.samples.get();
            for i in 0..to_write {
                let slot = ((w as usize + i) & RING_MASK) * 2;
                buf[slot] = interleaved[i * 2];
                buf[slot + 1] = interleaved[i * 2 + 1];
            }
        }

        self.write_pos
            .store(w.wrapping_add(to_write as u64), Ordering::Release);
        to_write
    }

    /// Pops stereo frames into separate `left` and `right` slices (matching ASIO planar buffers).
    /// If fewer frames are available than requested, remaining samples are zero-filled and
    /// `underruns` is incremented. Returns the number of real frames read.
    pub fn pop_planar(&self, left: &mut [f32], right: &mut [f32]) -> usize {
        let frames_req = left.len().min(right.len());
        let r = self.read_pos.load(Ordering::Relaxed);
        let w = self.write_pos.load(Ordering::Acquire);
        let avail = w.saturating_sub(r) as usize;

        let to_read = frames_req.min(avail);

        // SAFETY: Consumer exclusively reads indices `[r, r + to_read)`.
        unsafe {
            let buf = &*self.samples.get();
            for i in 0..to_read {
                let slot = ((r as usize + i) & RING_MASK) * 2;
                left[i] = buf[slot];
                right[i] = buf[slot + 1];
            }
        }

        if to_read < frames_req {
            left[to_read..frames_req].fill(0.0);
            right[to_read..frames_req].fill(0.0);
            self.underruns
                .fetch_add((frames_req - to_read) as u32, Ordering::Relaxed);
        }

        self.read_pos
            .store(r.wrapping_add(to_read as u64), Ordering::Release);
        to_read
    }

    /// Resets read pointer to match write pointer (flushes stale audio).
    pub fn flush(&self) {
        let w = self.write_pos.load(Ordering::Acquire);
        self.read_pos.store(w, Ordering::Release);
    }

    #[inline]
    pub fn overruns(&self) -> u32 {
        self.overruns.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn underruns(&self) -> u32 {
        self.underruns.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    fn make_ring() -> Box<SharedAudioRing> {
        let ring = Box::new(SharedAudioRing {
            write_pos: AtomicU64::new(0),
            read_pos: AtomicU64::new(0),
            overruns: AtomicU32::new(0),
            underruns: AtomicU32::new(0),
            samples: UnsafeCell::new([0.0; RING_CAPACITY_FRAMES * 2]),
        });
        ring.init_in_place();
        ring
    }

    #[test]
    fn push_and_pop_planar_roundtrip() {
        let ring = make_ring();
        let input = [0.25_f32, -0.25, 0.5, -0.5, 0.75, -0.75, 1.0, -1.0];
        assert_eq!(ring.push_interleaved(&input), 4);
        assert_eq!(ring.available_read(), 4);

        let mut l = [0.0_f32; 4];
        let mut r = [0.0_f32; 4];
        assert_eq!(ring.pop_planar(&mut l, &mut r), 4);
        assert_eq!(l, [0.25, 0.5, 0.75, 1.0]);
        assert_eq!(r, [-0.25, -0.5, -0.75, -1.0]);
        assert_eq!(ring.underruns(), 0);
        assert_eq!(ring.overruns(), 0);
    }

    #[test]
    fn underrun_pads_with_silence() {
        let ring = make_ring();
        assert_eq!(ring.push_interleaved(&[0.5, -0.5]), 1);

        let mut l = [9.0_f32; 4];
        let mut r = [9.0_f32; 4];
        assert_eq!(ring.pop_planar(&mut l, &mut r), 1);
        assert_eq!(l, [0.5, 0.0, 0.0, 0.0]);
        assert_eq!(r, [-0.5, 0.0, 0.0, 0.0]);
        assert_eq!(ring.underruns(), 3);
    }

    #[test]
    fn concurrent_spsc_integrity() {
        let ring: Arc<SharedAudioRing> = Arc::from(make_ring());
        let prod = Arc::clone(&ring);
        let cons = Arc::clone(&ring);

        let total_frames = 50_000usize;
        let producer = thread::spawn(move || {
            let mut sent = 0usize;
            let mut chunk = [0.0_f32; 256];
            while sent < total_frames {
                let batch = (total_frames - sent).min(128);
                for i in 0..batch {
                    let v = (sent + i) as f32;
                    chunk[i * 2] = v;
                    chunk[i * 2 + 1] = -v;
                }
                let wrote = prod.push_interleaved(&chunk[..batch * 2]);
                sent += wrote;
                if wrote == 0 {
                    thread::yield_now();
                }
            }
        });

        let consumer = thread::spawn(move || {
            let mut received = 0usize;
            let mut l = [0.0_f32; 64];
            let mut r = [0.0_f32; 64];
            while received < total_frames {
                let avail = cons.available_read().min(64);
                if avail == 0 {
                    thread::yield_now();
                    continue;
                }
                let got = cons.pop_planar(&mut l[..avail], &mut r[..avail]);
                for i in 0..got {
                    let expected = (received + i) as f32;
                    assert_eq!(l[i], expected);
                    assert_eq!(r[i], -expected);
                }
                received += got;
            }
        });

        producer.join().unwrap();
        consumer.join().unwrap();
    }
}
