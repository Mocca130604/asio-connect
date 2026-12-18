//! Cross-process Windows Named Shared Memory IPC for SoundLink ASIO.

use std::ptr::NonNull;
use std::sync::atomic::Ordering;

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};

use crate::control::{ControlBlock, MAGIC_HEADER};
use crate::ringbuf::SharedAudioRing;

/// Windows Named File Mapping identifier shared by the ASIO DLL and GUI app.
pub const SHARED_MEMORY_NAME: &str = "Local\\SoundLinkASIO_IPC_v1";

/// Complete shared-memory layout mapped into both the DAW process (ASIO DLL)
/// and the `soundlink-app` GUI/capture process.
#[repr(C)]
pub struct SharedMemoryBlock {
    pub control: ControlBlock,
    /// PC Audio (YouTube / Browser / VB-Cable) -> ASIO Driver ring buffer.
    pub pc_to_asio: SharedAudioRing,
    /// ASIO Driver -> Stream / OBS virtual mix ring buffer.
    pub asio_to_stream: SharedAudioRing,
}

enum Backing {
    WindowsMapped {
        handle: HANDLE,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
    },
    #[allow(dead_code)]
    LocalHeap(Box<SharedMemoryBlock>),
}

/// RAII handle owning a mapped `SharedMemoryBlock`.
pub struct SharedMemoryHandle {
    ptr: NonNull<SharedMemoryBlock>,
    backing: Backing,
}

unsafe impl Send for SharedMemoryHandle {}
unsafe impl Sync for SharedMemoryHandle {}

impl SharedMemoryHandle {
    /// Creates or opens the Windows named shared memory region.
    /// If freshly created (magic header not yet set), initializes defaults in-place.
    pub fn open_or_create() -> windows::core::Result<Self> {
        let size = std::mem::size_of::<SharedMemoryBlock>();
        let size_high = ((size as u64) >> 32) as u32;
        let size_low = (size as u64 & 0xFFFF_FFFF) as u32;

        unsafe {
            let handle = CreateFileMappingW(
                HANDLE(-1isize as *mut _),
                None,
                PAGE_READWRITE,
                size_high,
                size_low,
                w!("Local\\SoundLinkASIO_IPC_v1"),
            )?;

            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size);
            if view.Value.is_null() {
                let _ = CloseHandle(handle);
                return Err(windows::core::Error::from_win32());
            }

            let ptr = NonNull::new_unchecked(view.Value as *mut SharedMemoryBlock);
            let block = ptr.as_ref();
            if block.control.magic.load(Ordering::Acquire) != MAGIC_HEADER {
                block.control.init_defaults();
                block.pc_to_asio.init_in_place();
                block.asio_to_stream.init_in_place();
            }

            Ok(Self {
                ptr,
                backing: Backing::WindowsMapped { handle, view },
            })
        }
    }

    /// Creates a process-local heap-allocated `SharedMemoryBlock` (for unit tests).
    pub fn new_local() -> Self {
        // SAFETY: `SharedMemoryBlock` consists solely of atomics and `UnsafeCell<[f32; N]>`,
        // where all-zero bits is a valid representation.
        let mut boxed: Box<SharedMemoryBlock> =
            unsafe { Box::new(std::mem::zeroed::<SharedMemoryBlock>()) };
        boxed.control.init_defaults();
        boxed.pc_to_asio.init_in_place();
        boxed.asio_to_stream.init_in_place();

        let ptr = NonNull::from(boxed.as_mut());
        Self {
            ptr,
            backing: Backing::LocalHeap(boxed),
        }
    }

    #[inline]
    pub fn block(&self) -> &SharedMemoryBlock {
        // SAFETY: `ptr` remains valid for the lifetime of `self`.
        unsafe { self.ptr.as_ref() }
    }
}

impl Drop for SharedMemoryHandle {
    fn drop(&mut self) {
        if let Backing::WindowsMapped { handle, view } = self.backing {
            unsafe {
                let _ = UnmapViewOfFile(view);
                let _ = CloseHandle(handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_named_shared_memory_opens_and_shares_state() {
        let h1 = SharedMemoryHandle::open_or_create().expect("create shm");
        let h2 = SharedMemoryHandle::open_or_create().expect("open existing shm");

        h1.block().control.sample_rate.store(48_000, Ordering::Release);
        assert_eq!(h2.block().control.sample_rate.load(Ordering::Acquire), 48_000);

        assert_eq!(h1.block().pc_to_asio.push_interleaved(&[0.25, -0.25]), 1);
        let mut l = [0.0_f32; 1];
        let mut r = [0.0_f32; 1];
        assert_eq!(h2.block().pc_to_asio.pop_planar(&mut l, &mut r), 1);
        assert_eq!(l[0], 0.25);
        assert_eq!(r[0], -0.25);
    }
}
