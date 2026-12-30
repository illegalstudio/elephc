//! Purpose:
//! Preserves compiler integration tests and compatibility imports for Memoir emitters.
//!
//! Called from:
//! - The elephc compiler memory subsystem.
//!
//! Key details:
//! - This code runs in the compiler and emits assembly; it is never a target-program library.

pub use elephc_memoir::bridge_memory::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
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
