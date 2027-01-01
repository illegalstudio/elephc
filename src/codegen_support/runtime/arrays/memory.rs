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

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits leaf helpers shared by direct PHP calls and boxed eval dispatch.
pub fn emit_memory(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits allocation-free helpers for live bytes and event counts.
    #[test]
    fn memory_metrics_helpers_cover_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_memory(&mut emitter);
            let asm = emitter.output();
            for symbol in ["__rt_memory_get_usage", "__rt_memory_get_peak_usage",
                "__rt_memory_reset_peak_usage", "__rt_memory_get_allocations", "__rt_memory_get_frees",
                "_gc_live", "_gc_peak", "_gc_allocs", "_gc_frees", "_heap_max",
                "_bridge_live", "_bridge_peak", "_bridge_live_max", "_gc_peak_all"] {
                assert!(asm.contains(symbol), "{name}: missing {symbol}");
            }
            assert!(!asm.contains("__rt_heap_alloc"), "{name}");
        }
    }
}
