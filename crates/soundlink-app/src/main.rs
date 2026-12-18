//! SoundLink ASIO desktop mixer & routing application (`soundlink-app`).
//! Native egui Studio UI scheduled in Phase 4.

use soundlink_core::SharedMemoryHandle;

fn main() {
    match SharedMemoryHandle::open_or_create() {
        Ok(shm) => {
            let ctrl = &shm.block().control;
            println!(
                "SoundLink ASIO IPC ready | {} Hz | {} smp ({:.1} ms)",
                ctrl.sample_rate.load(std::sync::atomic::Ordering::Relaxed),
                ctrl.buffer_size.load(std::sync::atomic::Ordering::Relaxed),
                ctrl.latency_ms()
            );
        }
        Err(e) => {
            eprintln!("Failed to initialize SoundLink ASIO IPC: {e}");
        }
    }
}
