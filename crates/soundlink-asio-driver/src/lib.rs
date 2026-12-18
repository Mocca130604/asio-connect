//! User-mode Windows COM ASIO Driver DLL (`soundlink_asio.dll`).
//! Full COM `IASIO` proxy + real-time backend implementation scheduled in Phase 2.

pub use soundlink_core::SharedMemoryHandle;

/// Driver display name registered under `HKLM\SOFTWARE\ASIO\SoundLink ASIO`.
pub const DRIVER_NAME: &str = "SoundLink ASIO";
