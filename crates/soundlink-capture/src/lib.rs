//! Windows PC Audio Capture engine (All PC Audio via VB-Cable / WASAPI System Loopback
//! + optional Windows 11 Per-Application Process Loopback).
//! Full implementation scheduled in Phase 3.

pub use soundlink_core::SharedMemoryHandle;

/// Capture mode for PC Audio channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureSource {
    /// Automatically prefer VB-Cable if installed, otherwise WASAPI System Loopback.
    AllPcAuto,
    /// Capture from VB-Cable Output (cleanest, zero speaker bleed).
    VbCable,
    /// Capture all system audio via WASAPI System Loopback.
    SystemLoopback,
    /// Capture a single application process by PID (Windows 11 Process Loopback).
    ProcessLoopback { pid: u32, name: String },
}
