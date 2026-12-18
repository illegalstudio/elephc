//! Purpose:
//! Exposes the allocator's existing live, peak, allocation, and release counters.
//!
//! Called from:
//! - `runtime::emitters::managed` while emitting the common managed heap runtime.
//!
//! Key details:
//! - Live bytes include finalized block sizes and 16-byte headers.
//! - The fixed BSS arena remains reserved even when its blocks are released.
//! - `_gc_peak` is the heap peak of the current bridge epoch: the bridge charge and release
//!   routines close the epoch (see `bridge_memory`), so the peak is the larger of `_bridge_peak`
//!   (closed epochs) and `_gc_peak + _bridge_live` (the open one). `_bridge_live_max` is the real
//!   usage watermark of the bridge bytes.
//! - Metric reads and resets never allocate, scan the heap, or change allocation counters.

use crate::abi;
use crate::Emitter;
use crate::Arch;

/// Smallest arena accepted by compiler/runtime configuration.
pub const MIN_HEAP_BYTES: usize = 65_536;

/// Default managed arena capacity, matching PHP's traditional 128 MiB limit.
pub const DEFAULT_HEAP_BYTES: usize = 128 * 1024 * 1024;

/// Largest arena addressable by every supported target's emitted data layout.
pub const MAX_HEAP_BYTES: usize = 1 << 30;

/// One allocator metric or capacity word exposed to compiler integrations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeapMetric {
    /// Currently live managed bytes.
    LiveBytes,
    /// Peak live managed bytes.
    PeakBytes,
    /// Highest heap-only watermark in completed bridge accounting epochs.
    ClosedEpochPeakBytes,
    /// Original configured ceiling recorded for the allocation failure report.
    FailedAllocationLimit,
    /// Attempted size recorded for the allocation failure report.
    FailedAllocationRequest,
    /// Cumulative managed allocation count.
    Allocations,
    /// Cumulative managed release count.
    Frees,
    /// Reserved managed arena capacity.
    Capacity,
}

/// One process-level switch controlling managed-heap validation behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeapControlFlag {
    /// Enables the full allocator validation and poisoning path.
    DebugValidation,
    /// Enables the low-cost double-free guard used by web workers.
    WebDoubleFreeGuard,
}

impl HeapControlFlag {
    /// Returns the private runtime symbol selected by this typed control.
    const fn symbol(self) -> &'static str {
        match self {
            Self::DebugValidation => "_heap_debug_enabled",
            Self::WebDoubleFreeGuard => "_web_heap_guard_enabled",
        }
    }
}

impl HeapMetric {
    /// Returns the private runtime symbol selected by this typed metric.
    const fn symbol(self) -> &'static str {
        match self {
            Self::LiveBytes => "_gc_live",
            Self::PeakBytes => "_gc_peak",
            Self::ClosedEpochPeakBytes => "_gc_peak_all",
            Self::FailedAllocationLimit => "_heap_fail_limit",
            Self::FailedAllocationRequest => "_heap_fail_request",
            Self::Allocations => "_gc_allocs",
            Self::Frees => "_gc_frees",
            Self::Capacity => "_heap_max",
        }
    }
}

/// Loads one allocator metric without exposing its runtime symbol to the caller.
pub fn emit_load_metric(
    emitter: &mut impl Emitter,
    destination: &str,
    metric: HeapMetric,
) {
    abi::emit_load_symbol_to_reg(emitter, destination, metric.symbol(), 0);
}

/// Forms the address of one allocator metric for a read-only instrumentation consumer.
pub fn emit_metric_address(
    emitter: &mut impl Emitter,
    destination: &str,
    metric: HeapMetric,
) {
    abi::emit_symbol_address(emitter, destination, metric.symbol());
}

/// Enables one managed-heap control without exposing its storage symbol to the host compiler.
pub fn emit_enable_control(
    emitter: &mut impl Emitter,
    control: HeapControlFlag,
    scratch: &str,
) {
    abi::emit_load_int_immediate(emitter, scratch, 1);
    abi::emit_store_reg_to_symbol(emitter, scratch, control.symbol(), 0);
}

/// Branches when an unsigned allocation size exceeds the configured arena capacity.
pub fn emit_branch_if_size_exceeds_heap(
    emitter: &mut impl Emitter,
    size: &str,
    scratch: &str,
    overflow: &str,
) {
    emit_load_metric(emitter, scratch, HeapMetric::Capacity);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {size}, {scratch}"));             // compare the requested byte count with the managed arena
            emitter.instruction(&format!("b.hi {overflow}"));                   // reject requests that cannot fit in the arena
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {size}, {scratch}"));             // compare the requested byte count with the managed arena
            emitter.instruction(&format!("ja {overflow}"));                     // reject requests that cannot fit in the arena
        }
    }
}

/// Emits leaf helpers shared by direct PHP calls and boxed eval dispatch.
pub fn emit_memory(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    let result = if arm { "x0" } else { "rax" };
    for (name, counter) in [
        ("memory_get_usage", "_gc_live"),
        ("memory_get_peak_usage", "_gc_peak"),
    ] {
        let peak = counter == "_gc_peak";
        emitter.label_global(&format!("__rt_{name}"));
        // -- choose the fixed reserved arena or the live-byte counter --
        // Bytes the Rust bridges hold outside the PHP heap count too, as php counts FFI memory.
        if arm {
            emitter.instruction("mov x11, x0");                                 // preserve the caller's real_usage flag before reading counters
            abi::emit_load_symbol_to_reg(emitter, "x0", counter, 0);
            abi::emit_load_symbol_to_reg(emitter, "x12", "_bridge_live", 0);
            emitter.instruction("add x0, x0, x12");                             // heap counter plus the bytes bridges hold right now
            if peak {
                abi::emit_load_symbol_to_reg(emitter, "x13", "_bridge_peak", 0);
                emitter.instruction("cmp x0, x13");                             // closed bridge epochs hold the combined peaks reached before the current one
                emitter.instruction("csel x0, x0, x13, hi");                    // the peak is the larger of the open epoch and every closed one
                abi::emit_load_symbol_to_reg(emitter, "x12", "_bridge_live_max", 0);
            }
            abi::emit_load_symbol_to_reg(emitter, "x10", "_heap_max", 0);
            emitter.instruction("add x10, x10, x12");                           // real usage adds the bridge bytes to the arena, as php counts FFI chunks
            emitter.instruction("cmp x11, #0");                                 // select reserved bytes only for a true real_usage flag
            emitter.instruction("csel x0, x10, x0, ne");                        // return arena capacity or current live accounting
        } else {
            abi::emit_load_symbol_to_reg(emitter, "rax", counter, 0);
            abi::emit_load_symbol_to_reg(emitter, "r11", "_bridge_live", 0);
            emitter.instruction("add rax, r11");                                // heap counter plus the bytes bridges hold right now
            if peak {
                abi::emit_load_symbol_to_reg(emitter, "rcx", "_bridge_peak", 0);
                emitter.instruction("cmp rax, rcx");                            // closed bridge epochs hold the combined peaks reached before the current one
                emitter.instruction("cmovb rax, rcx");                          // the peak is the larger of the open epoch and every closed one
                abi::emit_load_symbol_to_reg(emitter, "r11", "_bridge_live_max", 0);
            }
            abi::emit_load_symbol_to_reg(emitter, "r10", "_heap_max", 0);
            emitter.instruction("add r10, r11");                                // real usage adds the bridge bytes to the arena, as php counts FFI chunks
            emitter.instruction("test rdi, rdi");                               // inspect the SysV real_usage argument
            emitter.instruction("cmovne rax, r10");                             // include unused arena space when real_usage is true
        }
        emitter.instruction("ret");                                             // return the metric without allocating result storage
    }
    emitter.label_global("__rt_memory_reset_peak_usage");
    // -- reset the peak to current usage without touching cumulative counters --
    abi::emit_load_symbol_to_reg(emitter, result, "_gc_live", 0);
    abi::emit_store_reg_to_symbol(emitter, result, "_gc_peak", 0);
    abi::emit_store_zero_to_symbol(emitter, "_bridge_peak", 0);
    abi::emit_store_zero_to_symbol(emitter, "_gc_peak_all", 0);
    // php restarts the real peak at the current real usage, which includes the live bridge blocks.
    abi::emit_load_symbol_to_reg(emitter, result, "_bridge_live", 0);
    abi::emit_store_reg_to_symbol(emitter, result, "_bridge_live_max", 0);
    emitter.instruction("ret");                                                 // return void to the PHP caller
    for (name, counter) in [
        ("memory_get_allocations", "_gc_allocs"),
        ("memory_get_frees", "_gc_frees"),
    ] {
        emitter.label_global(&format!("__rt_{name}"));
        // -- expose a monotonic event counter without constructing a snapshot array --
        abi::emit_load_symbol_to_reg(emitter, result, counter, 0);
        emitter.instruction("ret");                                             // preserve the measured allocation count while returning
    }
}

/// Installs a ceiling from the integer result register and returns a refusal flag there.
///
/// The unlimited sentinel selects the arena capacity. A finite request outside that capacity
/// leaves the current ceiling intact. The caller provides fresh labels for inline emission.
pub fn emit_set_limit(
    emitter: &mut impl Emitter, unlimited: &str, publish: &str, rejected: &str, done: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmn x0, #1");                                  // is the request exactly -1 (PHP's unlimited spelling)?
            emitter.instruction(&format!("b.eq {unlimited}"));                  // -1 selects the reserved arena capacity
            abi::emit_load_symbol_to_reg(emitter, "x9", "_heap_max", 0);
            emitter.instruction("cmp x0, x9");                                  // compare the request against the reserved capacity
            emitter.instruction(&format!("b.hi {rejected}"));                   // a finite request above the arena cannot be honored
            abi::emit_load_symbol_to_reg(emitter, "x9", "_bridge_live", 0);
            emitter.instruction("subs x0, x0, x9");                             // exclude the bytes held by Rust bridges
            emitter.instruction(&format!("b.lo {rejected}"));                   // refuse a ceiling below the live charge
            emitter.instruction(&format!("b {publish}"));                       // publish an in-arena ceiling
            emitter.label(unlimited);
            abi::emit_load_symbol_to_reg(emitter, "x0", "_heap_max", 0);   // unlimited is the whole reserved arena
            abi::emit_load_symbol_to_reg(emitter, "x9", "_bridge_live", 0);
            emitter.instruction("subs x0, x0, x9");                             // clamp unlimited capacity net of bridge charges at zero
            emitter.instruction("csel x0, xzr, x0, lo");                        // clamp unlimited capacity net of bridge charges at zero
            emitter.label(publish);
            abi::emit_store_reg_to_symbol(emitter, "x0", "_heap_limit", 0);
            emitter.instruction("mov x0, #0");                                  // report a successful installation
            emitter.instruction(&format!("b {done}"));                          // skip the rejection status
            emitter.label(rejected);
            emitter.instruction("mov x0, #1");                                  // report a request the arena cannot grow to
            emitter.label(done);
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, -1");                                 // is the request exactly -1 (PHP's unlimited spelling)?
            emitter.instruction(&format!("je {unlimited}"));                    // -1 selects the reserved arena capacity
            abi::emit_load_symbol_to_reg(emitter, "r10", "_heap_max", 0);
            emitter.instruction("cmp rax, r10");                                // compare the request against the reserved capacity
            emitter.instruction(&format!("ja {rejected}"));                     // a finite request above the arena cannot be honored
            abi::emit_load_symbol_to_reg(emitter, "r10", "_bridge_live", 0);
            emitter.instruction("sub rax, r10");                                // exclude the bytes held by Rust bridges
            emitter.instruction(&format!("jb {rejected}"));                     // refuse a ceiling below the live charge
            emitter.instruction(&format!("jmp {publish}"));                     // publish an in-arena ceiling
            emitter.label(unlimited);
            abi::emit_load_symbol_to_reg(emitter, "rax", "_heap_max", 0);  // unlimited is the whole reserved arena
            abi::emit_load_symbol_to_reg(emitter, "r10", "_bridge_live", 0);
            emitter.instruction("xor r11d, r11d");                              // clamp unlimited capacity net of bridge charges at zero
            emitter.instruction("sub rax, r10");                                // clamp unlimited capacity net of bridge charges at zero
            emitter.instruction("cmovb rax, r11");                              // clamp unlimited capacity net of bridge charges at zero
            emitter.label(publish);
            abi::emit_store_reg_to_symbol(emitter, "rax", "_heap_limit", 0);
            emitter.instruction("xor eax, eax");                                // report a successful installation
            emitter.instruction(&format!("jmp {done}"));                        // skip the rejection status
            emitter.label(rejected);
            emitter.instruction("mov eax, 1");                                  // report a request the arena cannot grow to
            emitter.label(done);
        }
    }
}

/// Preserves the failed request and configured ceiling before lifting the cap for diagnostics.
pub fn emit_begin_allocation_failure_report(emitter: &mut impl Emitter) {
    let result = abi::int_result_reg(emitter);
    abi::emit_store_reg_to_symbol(emitter, result, "_heap_fail_request", 0);
    let (ceiling, charged) = match emitter.arch() {
        Arch::AArch64 => ("x10", "x11"),
        Arch::X86_64 => ("r10", "r11"),
    };
    abi::emit_load_symbol_to_reg(emitter, ceiling, "_heap_limit", 0);
    abi::emit_load_symbol_to_reg(emitter, charged, "_bridge_live", 0);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction("add x10, x10, x11"),              // recover the configured ceiling before bridge charges
        Arch::X86_64 => emitter.instruction("add r10, r11"),                    // recover the configured ceiling before bridge charges
    }
    abi::emit_store_reg_to_symbol(emitter, ceiling, "_heap_fail_limit", 0);
    abi::emit_load_symbol_to_reg(emitter, ceiling, "_heap_max", 0);
    abi::emit_store_reg_to_symbol(emitter, ceiling, "_heap_limit", 0);
}
