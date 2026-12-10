//! Purpose:
//! Connects FTP network boundaries to elephc's pay-for-use network monitoring slots.
//!
//! Called from:
//! - `crate::abi`, around every exported call that talks to the server.
//!
//! Key details:
//! - Slot reads are inert unless a monitor capture is active right now, so a
//!   dormant program pays no clock read and no allocation per FTP call.
//! - FTP has no header that could carry a trace context, so none is propagated.
//! - Transfers are driven chunk by chunk from PHP, so each timed span covers only
//!   bridge work: time spent in user stream wrappers is never attributed to the
//!   network.

use elephc_monitoring_contract::EventHooks;

extern "C" {
    static elephc_monitor_event_active_fn: usize;
    static elephc_instr_network_fn: usize;
    static elephc_instr_network_wait_fn: usize;
    static elephc_monitor_active: u64;
}

/// Reads the network-event slots published by the compiled runtime.
fn hooks() -> EventHooks {
    EventHooks::new(
        unsafe { std::ptr::addr_of!(elephc_monitor_active).read() != 0 },
        unsafe { std::ptr::addr_of!(elephc_monitor_event_active_fn).read() },
        unsafe { std::ptr::addr_of!(elephc_instr_network_fn).read() },
        unsafe { std::ptr::addr_of!(elephc_instr_network_wait_fn).read() },
    )
}

/// Counts one FTP operation and measures the time `body` spends on the network.
///
/// Used once per PHP-visible operation: a command round trip, a listing, or the
/// opening step of a transfer.
pub(crate) fn operation<T>(body: impl FnOnce() -> T) -> T {
    let hooks = hooks();
    hooks.note_operation();
    hooks.timed(body)
}

/// Measures the time `body` spends on the network without counting an operation.
///
/// Used for the later steps of a transfer that `operation` already counted.
pub(crate) fn wait<T>(body: impl FnOnce() -> T) -> T {
    hooks().timed(body)
}

// Standalone bridge tests do not link a compiled elephc runtime, so they provide
// inert slots in their own executable. Production staticlibs never define them.
#[cfg(test)]
mod slot_stub {
    #[no_mangle]
    static elephc_monitor_event_active_fn: usize = 0;
    #[no_mangle]
    static elephc_instr_network_fn: usize = 0;
    #[no_mangle]
    static elephc_instr_network_wait_fn: usize = 0;
    #[no_mangle]
    static mut elephc_monitor_active: u64 = 0;
}
