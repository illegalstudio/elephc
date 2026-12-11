//! Purpose:
//! Emits the C-ABI routines through which Rust bridge crates charge allocations that live
//! outside the PHP heap against the program's `memory_limit`.
//!
//! Called from:
//! - `runtime::emitters::managed` while emitting the common managed heap runtime.
//!
//! Key details:
//! - `_heap_limit` is the live ceiling every PHP heap allocation compares `_gc_live` with, and
//!   it is kept NET of bridge charges: `_heap_limit = configured limit - _bridge_live`. A charge
//!   lowers it, a release raises it back, so the heap fast path needs no extra load and
//!   `memory_limit` binds whichever side allocates first. `ini_set('memory_limit')`
//!   (`lower_set_memory_limit`) installs `request - _bridge_live`, the web request reset
//!   restores the startup ceiling together with `_bridge_live = 0`, and the memory-fatal report
//!   adds `_bridge_live` back to print the configured limit.
//! - `elephc_memory_charge(bytes)` compares `_gc_live + bytes` with that ceiling. Over the limit
//!   it leaves through `__rt_heap_allocation_failed`, the exit of a heap allocation, so the
//!   process dies with PHP's "Allowed memory size" fatal.
//! - Inside an active cdylib boundary the routine returns 0 instead: unwinding would skip the
//!   Rust frames of the calling bridge, so the bridge reports its own refusal.
//! - `memory_get_usage()` / `memory_get_peak_usage()` add `_bridge_live` because php counts FFI
//!   memory. The peak is exact through bridge epochs: `_gc_peak` is the heap peak since the last
//!   charge or release, and each of those closes the epoch BEFORE changing `_bridge_live`:
//!   `_bridge_peak = max(_bridge_peak, _gc_peak + live_old)`, `_gc_peak_all` keeps the heap-only
//!   peak, and `_gc_peak` restarts at `_gc_live`. The heap allocation path is unchanged;
//!   `_bridge_live_max` is the real-usage watermark of the bridge bytes.
//! - `_bridge_live` is separate from `_gc_live`, so allocator hot paths, heap-debug output and
//!   GC statistics never see foreign bytes. The routines use only caller-saved registers.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// C symbol of the charge routine, shared with `crates/elephc-memory-contract`.
pub const CHARGE_SYMBOL: &str = "elephc_memory_charge";
/// C symbol of the release routine, shared with `crates/elephc-memory-contract`.
pub const RELEASE_SYMBOL: &str = "elephc_memory_release";

/// Emits `elephc_memory_charge` and `elephc_memory_release` for the emitter's target.
pub fn emit_bridge_memory(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Closes the current bridge epoch on AArch64, with `live` holding the bridge bytes live
/// BEFORE the event and `[heap_peak, candidate, scratch]` free registers. The combined peak of
/// the epoch (`_gc_peak + live`) is folded into `_bridge_peak`, the epoch's heap peak into the
/// all-time `_gc_peak_all`, and a new epoch starts with `_gc_peak = _gc_live`. Runs only at a
/// charge or a release, never on the heap allocation path.
fn emit_epoch_close_aarch64(emitter: &mut Emitter, live: &str, regs: [&str; 3]) {
    let [peak, cand, scratch] = regs;
    emitter.comment("close the bridge epoch: fold its combined and heap-only peaks, then restart it");
    abi::emit_load_symbol_to_reg(emitter, peak, "_gc_peak", 0);
    emitter.instruction(&format!("add {cand}, {peak}, {live}"));                // combined peak of the epoch that ends now (heap peak plus bridge bytes live during it)
    abi::emit_load_symbol_to_reg(emitter, scratch, "_bridge_peak", 0);
    emitter.instruction(&format!("cmp {cand}, {scratch}"));                     // does the closing epoch set a new combined watermark?
    emitter.instruction(&format!("csel {scratch}, {cand}, {scratch}, hi"));     // keep the larger of the old watermark and the epoch's peak
    abi::emit_store_reg_to_symbol(emitter, scratch, "_bridge_peak", 0);         // memory_get_peak_usage() reads this watermark
    abi::emit_load_symbol_to_reg(emitter, scratch, "_gc_peak_all", 0);
    emitter.instruction(&format!("cmp {peak}, {scratch}"));                     // does the closing epoch hold the highest heap-only peak so far?
    emitter.instruction(&format!("csel {scratch}, {peak}, {scratch}, hi"));     // keep the larger heap-only peak for heap debug and apm
    abi::emit_store_reg_to_symbol(emitter, scratch, "_gc_peak_all", 0);
    abi::emit_load_symbol_to_reg(emitter, cand, "_gc_live", 0);
    abi::emit_store_reg_to_symbol(emitter, cand, "_gc_peak", 0);                // the new epoch's heap peak starts at the live heap
}

/// Closes the current bridge epoch on x86_64; see [`emit_epoch_close_aarch64`] for the
/// contract. `live` holds the bridge bytes live before the event.
fn emit_epoch_close_x86_64(emitter: &mut Emitter, live: &str, regs: [&str; 3]) {
    let [peak, cand, scratch] = regs;
    emitter.comment("close the bridge epoch: fold its combined and heap-only peaks, then restart it");
    abi::emit_load_symbol_to_reg(emitter, peak, "_gc_peak", 0);
    emitter.instruction(&format!("mov {cand}, {peak}"));                        // copy the epoch's heap peak to build the combined candidate
    emitter.instruction(&format!("add {cand}, {live}"));                        // combined peak of the epoch that ends now (heap peak plus bridge bytes live during it)
    abi::emit_load_symbol_to_reg(emitter, scratch, "_bridge_peak", 0);
    emitter.instruction(&format!("cmp {cand}, {scratch}"));                     // does the closing epoch set a new combined watermark?
    emitter.instruction(&format!("cmova {scratch}, {cand}"));                   // keep the larger of the old watermark and the epoch's peak
    abi::emit_store_reg_to_symbol(emitter, scratch, "_bridge_peak", 0);         // memory_get_peak_usage() reads this watermark
    abi::emit_load_symbol_to_reg(emitter, scratch, "_gc_peak_all", 0);
    emitter.instruction(&format!("cmp {peak}, {scratch}"));                     // does the closing epoch hold the highest heap-only peak so far?
    emitter.instruction(&format!("cmova {scratch}, {peak}"));                   // keep the larger heap-only peak for heap debug and apm
    abi::emit_store_reg_to_symbol(emitter, scratch, "_gc_peak_all", 0);
    abi::emit_load_symbol_to_reg(emitter, cand, "_gc_live", 0);
    abi::emit_store_reg_to_symbol(emitter, cand, "_gc_peak", 0);                // the new epoch's heap peak starts at the live heap
}

/// Emits the AArch64 charge and release routines (argument and result in `x0`).
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: bridge memory charge / release ---");
    let charge = emitter.target.extern_symbol(CHARGE_SYMBOL);
    emitter.label_global(&charge);
    // -- would the program stay within memory_limit after this foreign allocation? --
    emitter.instruction("mov x10, x0");                                         // keep the requested byte count across the loads
    abi::emit_load_symbol_to_reg(emitter, "x11", "_gc_live", 0);
    abi::emit_load_symbol_to_reg(emitter, "x13", "_heap_limit", 0);
    emitter.instruction("adds x11, x11, x10");                                  // heap bytes plus the requested bytes (the ceiling is already net of earlier charges)
    emitter.instruction("b.cs __rt_bridge_charge_refuse");                      // an overflowing request is over any limit
    emitter.instruction("cmp x11, x13");                                        // compare the projected total with the live ceiling
    emitter.instruction("b.hi __rt_bridge_charge_refuse");                      // above the ceiling takes the heap-exhausted exit
    emitter.instruction("sub x13, x13, x10");                                   // the projected total fit, so the ceiling cannot go below zero
    abi::emit_store_reg_to_symbol(emitter, "x13", "_heap_limit", 0);            // PHP heap allocations now see the ceiling minus this charge
    abi::emit_load_symbol_to_reg(emitter, "x12", "_bridge_live", 0);
    emit_epoch_close_aarch64(emitter, "x12", ["x14", "x15", "x13"]);
    emitter.instruction("add x12, x12, x10");                                   // the charge is bounded by the ceiling, so this sum cannot wrap
    abi::emit_store_reg_to_symbol(emitter, "x12", "_bridge_live", 0);
    abi::emit_load_symbol_to_reg(emitter, "x13", "_bridge_live_max", 0);
    emitter.instruction("cmp x12, x13");                                        // does this charge set a new real-usage watermark for the bridge bytes?
    emitter.instruction("csel x13, x12, x13, hi");                              // keep the larger of the old watermark and the new live bytes
    abi::emit_store_reg_to_symbol(emitter, "x13", "_bridge_live_max", 0);       // memory_get_peak_usage(true) adds this watermark to the arena
    emitter.instruction("mov x0, #1");                                          // report the charge as accepted
    emitter.instruction("ret");                                                 // return to the bridge
    emitter.label("__rt_bridge_charge_refuse");
    if emitter.cdylib_boundary {
        abi::emit_load_symbol_to_reg(emitter, "x9", crate::codegen_support::cdylib::BOUNDARY_ACTIVE, 0);
        emitter.instruction("cbnz x9, __rt_bridge_charge_refused");             // inside a native boundary the bridge reports the refusal itself
    }
    emitter.instruction("mov x0, x10");                                         // the heap-exhausted exit reports the request as its tried size
    emitter.instruction("b __rt_heap_allocation_failed");                       // die exactly like a failed heap allocation
    if emitter.cdylib_boundary {
        emitter.label("__rt_bridge_charge_refused");
        emitter.instruction("mov x0, #0");                                      // report the charge as refused
        emitter.instruction("ret");                                             // return to the bridge
    }

    let release = emitter.target.extern_symbol(RELEASE_SYMBOL);
    emitter.label_global(&release);
    // -- give back previously charged bytes, never going below zero --
    abi::emit_load_symbol_to_reg(emitter, "x11", "_bridge_live", 0);
    emit_epoch_close_aarch64(emitter, "x11", ["x14", "x15", "x13"]);
    emitter.instruction("subs x12, x11, x0");                                   // subtract the released bytes and keep the borrow flag
    emitter.instruction("csel x12, xzr, x12, lo");                              // a borrow means more was released than charged, so clamp to zero
    abi::emit_store_reg_to_symbol(emitter, "x12", "_bridge_live", 0);
    emitter.instruction("sub x11, x11, x12");                                   // the bytes actually given back (the clamped amount)
    abi::emit_load_symbol_to_reg(emitter, "x13", "_heap_limit", 0);
    emitter.instruction("add x13, x13, x11");                                   // the PHP heap budget regains exactly what was charged
    abi::emit_store_reg_to_symbol(emitter, "x13", "_heap_limit", 0);
    emitter.instruction("ret");                                                 // return void to the bridge
}

/// Emits the x86_64 charge and release routines (argument in `rdi`, result in `rax`).
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: bridge memory charge / release ---");
    let charge = emitter.target.extern_symbol(CHARGE_SYMBOL);
    emitter.label_global(&charge);
    // -- would the program stay within memory_limit after this foreign allocation? --
    emitter.instruction("mov rsi, rdi");                                        // keep the requested byte count across the loads
    abi::emit_load_symbol_to_reg(emitter, "rax", "_gc_live", 0);
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_heap_limit", 0);
    emitter.instruction("add rax, rsi");                                        // heap bytes plus the requested bytes (the ceiling is already net of earlier charges)
    emitter.instruction("jc __rt_bridge_charge_refuse");                        // an overflowing request is over any limit
    emitter.instruction("cmp rax, rcx");                                        // compare the projected total with the live ceiling
    emitter.instruction("ja __rt_bridge_charge_refuse");                        // above the ceiling takes the heap-exhausted exit
    emitter.instruction("sub rcx, rsi");                                        // the projected total fit, so the ceiling cannot go below zero
    abi::emit_store_reg_to_symbol(emitter, "rcx", "_heap_limit", 0);            // PHP heap allocations now see the ceiling minus this charge
    abi::emit_load_symbol_to_reg(emitter, "rdx", "_bridge_live", 0);
    emit_epoch_close_x86_64(emitter, "rdx", ["r8", "rax", "rcx"]);
    emitter.instruction("add rdx, rsi");                                        // the charge is bounded by the ceiling, so this sum cannot wrap
    abi::emit_store_reg_to_symbol(emitter, "rdx", "_bridge_live", 0);
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_bridge_live_max", 0);
    emitter.instruction("cmp rdx, rcx");                                        // does this charge set a new real-usage watermark for the bridge bytes?
    emitter.instruction("cmova rcx, rdx");                                      // keep the larger of the old watermark and the new live bytes
    abi::emit_store_reg_to_symbol(emitter, "rcx", "_bridge_live_max", 0);       // memory_get_peak_usage(true) adds this watermark to the arena
    emitter.instruction("mov eax, 1");                                          // report the charge as accepted
    emitter.instruction("ret");                                                 // return to the bridge
    emitter.label("__rt_bridge_charge_refuse");
    if emitter.cdylib_boundary {
        abi::emit_load_symbol_to_reg(emitter, "rax", crate::codegen_support::cdylib::BOUNDARY_ACTIVE, 0);
        emitter.instruction("test rax, rax");                                   // is a native recovery boundary active?
        emitter.instruction("jnz __rt_bridge_charge_refused");                  // inside a native boundary the bridge reports the refusal itself
    }
    emitter.instruction("mov rax, rsi");                                        // the heap-exhausted exit reports the request as its tried size
    emitter.instruction("jmp __rt_heap_allocation_failed");                     // die exactly like a failed heap allocation
    if emitter.cdylib_boundary {
        emitter.label("__rt_bridge_charge_refused");
        emitter.instruction("xor eax, eax");                                    // report the charge as refused
        emitter.instruction("ret");                                             // return to the bridge
    }

    let release = emitter.target.extern_symbol(RELEASE_SYMBOL);
    emitter.label_global(&release);
    // -- give back previously charged bytes, never going below zero --
    abi::emit_load_symbol_to_reg(emitter, "rax", "_bridge_live", 0);
    emit_epoch_close_x86_64(emitter, "rax", ["r8", "r9", "r10"]);
    emitter.instruction("mov rdx, rax");                                        // keep the charged total to derive the bytes actually given back
    emitter.instruction("xor ecx, ecx");                                        // zero is the clamp value
    emitter.instruction("sub rax, rdi");                                        // subtract the released bytes and keep the borrow flag
    emitter.instruction("cmovb rax, rcx");                                      // a borrow means more was released than charged, so clamp to zero
    abi::emit_store_reg_to_symbol(emitter, "rax", "_bridge_live", 0);
    emitter.instruction("sub rdx, rax");                                        // the bytes actually given back (the clamped amount)
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_heap_limit", 0);
    emitter.instruction("add rcx, rdx");                                        // the PHP heap budget regains exactly what was charged
    abi::emit_store_reg_to_symbol(emitter, "rcx", "_heap_limit", 0);
    emitter.instruction("ret");                                                 // return void to the bridge
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    const TARGETS: [&str; 5] = ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

    /// Every supported target exports both routines under its C symbol mangling and checks
    /// the sum of heap and bridge bytes against `_heap_limit`.
    #[test]
    fn bridge_memory_routines_cover_all_targets() {
        for name in TARGETS {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_bridge_memory(&mut emitter);
            let asm = emitter.output();
            for symbol in [CHARGE_SYMBOL, RELEASE_SYMBOL] {
                assert!(asm.contains(&format!("{}:\n", target.extern_symbol(symbol))), "{name}: {symbol}");
            }
            for symbol in ["_gc_live", "_bridge_live", "_heap_limit", "__rt_heap_allocation_failed"] {
                assert!(asm.contains(symbol), "{name}: missing {symbol}");
            }
        }
    }

    /// Both routines close the bridge epoch before they change `_bridge_live` (folding the
    /// epoch's combined and heap-only peaks, then restarting `_gc_peak` at `_gc_live`), and a
    /// charge also raises the real-usage watermark, on every target.
    #[test]
    fn bridge_events_close_the_peak_epoch_before_changing_live_bytes() {
        for name in TARGETS {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_bridge_memory(&mut emitter);
            let asm = emitter.output();
            let charge = asm.find(&format!("{}:\n", target.extern_symbol(CHARGE_SYMBOL))).unwrap();
            let release = asm.find(&format!("{}:\n", target.extern_symbol(RELEASE_SYMBOL))).unwrap();
            assert!(charge < release, "{name}: charge is emitted before release");
            for (label, body) in [("charge", &asm[charge..release]), ("release", &asm[release..])] {
                let close = body.find("close the bridge epoch").unwrap_or_else(|| panic!("{name}: {label} closes the epoch"));
                for symbol in ["_bridge_peak", "_gc_peak_all", "_gc_peak"] {
                    assert!(body[close..].contains(symbol), "{name}: {label} updates {symbol}");
                }
            }
            assert!(asm[charge..release].contains("_bridge_live_max"), "{name}: charge keeps the real watermark");
        }
    }

    /// A charge lowers the live ceiling the PHP heap compares against and a release raises it
    /// back, on every target, so `memory_limit` binds in either allocation order.
    #[test]
    fn bridge_charge_and_release_move_the_heap_ceiling() {
        for (name, charge_store, release_add) in [
            ("linux-aarch64", "sub x13, x13, x10", "add x13, x13, x11"),
            ("macos-aarch64", "sub x13, x13, x10", "add x13, x13, x11"),
            ("linux-x86_64", "sub rcx, rsi", "add rcx, rdx"),
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_bridge_memory(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains(charge_store), "{name}: charge lowers the ceiling");
            assert!(asm.contains(release_add), "{name}: release restores the ceiling");
        }
    }

    /// The refusal path jumps to the allocator's shared exhausted exit with the request as
    /// the tried size, and the release path clamps at zero.
    #[test]
    fn bridge_charge_refusal_uses_heap_exhausted_exit() {
        for (name, tried, clamp) in [
            ("linux-aarch64", "mov x0, x10\n", "csel x12, xzr, x12, lo"),
            ("macos-aarch64", "mov x0, x10\n", "csel x12, xzr, x12, lo"),
            ("linux-x86_64", "mov rax, rsi\n", "cmovb rax, rcx"),
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_bridge_memory(&mut emitter);
            let asm = emitter.output();
            let refuse = asm.find("__rt_bridge_charge_refuse:").unwrap();
            let exit = asm[refuse..].find("__rt_heap_allocation_failed").unwrap();
            assert!(asm[refuse..refuse + exit].contains(tried), "{name}: tried size");
            assert!(asm.contains(clamp), "{name}: saturating release");
        }
    }

    /// A cdylib build returns 0 inside an active native boundary instead of unwinding.
    #[test]
    fn bridge_charge_returns_zero_inside_a_cdylib_boundary() {
        for name in TARGETS {
            let mut emitter = Emitter::new_cdylib(Target::parse(name).unwrap());
            emit_bridge_memory(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains(crate::codegen_support::cdylib::BOUNDARY_ACTIVE), "{name}");
            assert!(asm.contains("__rt_bridge_charge_refused:"), "{name}");
            assert!(!asm.contains("__rt_throw_current"), "{name}: never unwinds through the bridge");
        }
    }
}
