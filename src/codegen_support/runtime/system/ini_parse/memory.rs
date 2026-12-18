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
use super::ops;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};
use elephc_memoir::buffers::ini_arena::{self, IniArenaAsm, IniArenaCond, IniArenaLayout};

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

/// Maps Memoir's arena predicates to the portable assembler's predicates.
fn condition(condition: IniArenaCond) -> Cond {
    match condition {
        IniArenaCond::Eq => Cond::Eq,
        IniArenaCond::Hi => Cond::Hi,
        IniArenaCond::Hs => Cond::Hs,
        IniArenaCond::Lo => Cond::Lo,
        IniArenaCond::Ls => Cond::Ls,
    }
}

impl IniArenaAsm for Asm<'_> {
    type Host = Emitter;

    /// Returns the active assembly emitter.
    fn host(&mut self) -> &mut Self::Host { self.e }
    /// Returns the six target temporary registers.
    fn temps(&self) -> [&'static str; 6] { self.t }
    /// Returns the allocator's result register.
    fn result(&self) -> &'static str { self.ret }
    /// Returns a native argument register.
    fn arg(&self, index: usize) -> &'static str { Asm::arg(self, index) }
    /// Loads a frame slot.
    fn load(&mut self, dst: &str, slot: usize) { Asm::load(self, dst, slot); }
    /// Stores a frame slot.
    fn store(&mut self, src: &str, slot: usize) { Asm::store(self, src, slot); }
    /// Loads a record word.
    fn load_word(&mut self, dst: &str, base: &str, offset: usize) { Asm::load_word(self, dst, base, offset); }
    /// Stores a record word.
    fn store_word(&mut self, src: &str, base: &str, offset: usize) { Asm::store_word(self, src, base, offset); }
    /// Copies a register.
    fn mov(&mut self, dst: &str, src: &str) { Asm::mov(self, dst, src); }
    /// Loads an integer literal.
    fn li(&mut self, dst: &str, value: i64) { Asm::li(self, dst, value); }
    /// Adds one register to another.
    fn add(&mut self, dst: &str, src: &str) { Asm::add(self, dst, src); }
    /// Adds an immediate.
    fn addi(&mut self, dst: &str, amount: u32) { Asm::addi(self, dst, amount); }
    /// Shifts a register left by a constant width.
    fn shl(&mut self, dst: &str, bits: u32) { Asm::shl(self, dst, bits); }
    /// Applies a bit mask.
    fn and(&mut self, dst: &str, src: &str) { ops::and(self, dst, src); }
    /// Copies source bytes into an owned buffer.
    fn append_bytes(&mut self, dst: &str, index: &str, src: &str, count: &str, scratch: [&str; 2]) {
        Asm::append_bytes(self, dst, index, src, count, scratch);
    }
    /// Writes a padding byte.
    fn strb(&mut self, src: &str, base: &str, index: &str) { Asm::strb(self, src, base, index); }
    /// Branches after comparing registers.
    fn br(&mut self, pred: IniArenaCond, left: &str, right: &str, label: &str) {
        Asm::br(self, condition(pred), left, right, label);
    }
    /// Branches after comparing an immediate.
    fn bri(&mut self, pred: IniArenaCond, left: &str, right: i64, label: &str) {
        Asm::bri(self, condition(pred), left, right, label);
    }
    /// Branches to a generated label after comparing an immediate.
    fn branch_const(&mut self, pred: IniArenaCond, left: &str, right: i64, label: &str) {
        Asm::branch_const(self, condition(pred), left, right, label);
    }
    /// Emits a named local label.
    fn label(&mut self, name: &str) { Asm::label(self, name); }
    /// Returns a unique local label name.
    fn fresh(&mut self, name: &str) -> String { Asm::fresh(self, name) }
    /// Binds a unique local label.
    fn bind(&mut self, label: &str) { Asm::bind(self, label); }
    /// Jumps to a named local label.
    fn jmp(&mut self, label: &str) { Asm::jmp(self, label); }
    /// Emits an assembly comment.
    fn note(&mut self, text: &str) { Asm::note(self, text); }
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
