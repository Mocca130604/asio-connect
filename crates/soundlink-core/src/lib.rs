//! Core lock-free shared-memory IPC, ring buffer, routing state, and real-time DSP
//! for SoundLink ASIO.

pub mod control;
pub mod dsp;
pub mod ringbuf;
pub mod shm;

pub use control::{ChannelId, ControlBlock, RouteMask, RoutingPreset};
pub use dsp::{db_to_linear, linear_to_db, mix_stereo_buffers, soft_limit};
pub use ringbuf::{SharedAudioRing, RING_CAPACITY_FRAMES};
pub use shm::{SharedMemoryBlock, SharedMemoryHandle, SHARED_MEMORY_NAME};
