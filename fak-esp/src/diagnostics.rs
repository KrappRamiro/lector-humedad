//! Measurements for the developer, printed on the serial port. Off by default.
//!
//! The `diagnostics` feature turns them on: `cargo run --release --features diagnostics`.
//! Without it, [`log_memory`] does nothing and the compiler removes its body, so the calls stay in the code at no cost.

use esp_idf_svc::sys::{esp_get_minimum_free_heap_size, uxTaskGetStackHighWaterMark};

/// Logs the least memory that was ever free since boot: in the stack of the current thread, and in the heap.
/// Does nothing unless the `diagnostics` feature is on.
///
/// `thread` names the thread that calls it, because each one has its own stack.
/// All the tasks of [`tasks::run_until_exit`](crate::tasks::run_until_exit) share the main one.
/// A thread that runs out of stack restarts the device, so call it after code that uses a lot, such as a parser.
pub fn log_memory(thread: &str) {
    // `cfg!` and not `#[cfg]`, so the compiler checks this code in every build.
    if !cfg!(feature = "diagnostics") {
        return;
    }
    // SAFETY: a null handle means the calling thread, which exists. The function only reads its stack.
    // ESP-IDF gives the result in bytes.
    let stack = unsafe { uxTaskGetStackHighWaterMark(core::ptr::null_mut()) };
    // SAFETY: it takes no arguments and only reads a counter.
    let heap = unsafe { esp_get_minimum_free_heap_size() };
    // `warn` shows it whatever the log level of this module is.
    log::warn!("{thread} thread: least free so far, stack {stack} bytes, heap {heap} bytes");
}
