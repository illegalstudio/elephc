//! Purpose:
//! Adapts the INI parser's portable assembler to Memoir's arena and context-owner emitter.
//!
//! Called from:
//! - The scanner and semantic actions for parse-local strings.
//! - The parser entry and unwind callback for complete context release.
//!
//! Key details:
//! - Memoir owns allocation and release; this adapter supplies the target-specific primitives.

use super::layout::*;
use crate::codegen_support::runtime::portable::Asm;
use crate::codegen_support::{abi, emit::Emitter};
use elephc_memoir::buffers::ini_arena::{self, IniArenaLayout};

/// The arena allocator's symbol.
pub(super) const ALLOC: &str = "__rt_ini_alloc";
/// The context release's symbol.
pub(super) const RELEASE: &str = "__rt_ini_release";

/// Selects the parser context words that Memoir owns.
pub(super) fn layout() -> IniArenaLayout {
    IniArenaLayout {
        arena: C_ARENA,
        atop: C_ATOP,
        aend: C_AEND,
        input: C_BUF,
        scanner_stack: C_SSTACK,
        state_stack: C_SS,
        value_stack: C_VS,
        result: C_RESULT,
    }
}

/// Emits both memory routines through Memoir's ownership policy.
pub(crate) fn emit_ini_memory(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ini parser arena ---");
    emitter.label_global(ALLOC);
    abi::emit_frame_prologue(emitter, ini_arena::ALLOC_FRAME);
    let mut a = Asm::new(emitter, ALLOC);
    ini_arena::emit_alloc(&mut a, layout());
    abi::emit_frame_restore(a.e, ini_arena::ALLOC_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: ini parser release ---");
    emitter.label_global(RELEASE);
    abi::emit_frame_prologue(emitter, ini_arena::RELEASE_FRAME);
    let mut a = Asm::new(emitter, RELEASE);
    ini_arena::emit_release(&mut a, layout());
    abi::emit_frame_restore(a.e, ini_arena::RELEASE_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target emits arena allocation and release through Memoir.
    #[test]
    fn memory_routines_are_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_ini_memory(&mut emitter);
            let assembly = emitter.output();
            for symbol in [ALLOC, RELEASE, "__rt_heap_alloc", "__rt_heap_free", "__rt_decref_hash"] {
                assert!(assembly.contains(symbol), "{name}: {symbol}");
            }
        }
    }
}
