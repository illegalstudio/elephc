//! Purpose:
//! Owns the INI parser's heap chunk arena and parse-context release sequence.
//!
//! Called from:
//! - The compiler's portable INI parser assembler through `IniArenaAsm`.
//!
//! Key details:
//! - Each chunk links to its predecessor and allocations round up to eight bytes.
//! - Releasing a parse context frees its arena, input, parser stacks, partial result, and context.

use crate::{Emitter, TargetAbi};

/// The heap owned by an INI parse context, expressed as byte offsets in that context.
#[derive(Clone, Copy)]
pub struct IniArenaLayout {
    /// Head of the linked chunk arena.
    pub arena: usize,
    /// Next free byte in the current chunk.
    pub atop: usize,
    /// End of the current chunk.
    pub aend: usize,
    /// Owned input copy.
    pub input: usize,
    /// Scanner state stack.
    pub scanner_stack: usize,
    /// Parser state stack.
    pub state_stack: usize,
    /// Parser value stack.
    pub value_stack: usize,
    /// Partial result hash.
    pub result: usize,
}

/// Branch predicates used by the INI arena's portable assembler.
#[derive(Clone, Copy)]
pub enum IniArenaCond {
    /// Equal values.
    Eq,
    /// Unsigned greater than.
    Hi,
    /// Unsigned greater than or equal.
    Hs,
}

/// The compiler's target-aware primitive assembler for an INI arena routine.
pub trait IniArenaAsm {
    /// The physical emitter for heap and result-owner calls.
    type Host: Emitter;
    /// Returns the physical emitter.
    fn host(&mut self) -> &mut Self::Host;
    /// Caller-saved temporary registers.
    fn temps(&self) -> [&'static str; 6];
    /// Heap allocation argument and result register.
    fn result(&self) -> &'static str;
    /// Argument register by index.
    fn arg(&self, index: usize) -> &'static str;
    /// Loads a frame slot.
    fn load(&mut self, dst: &str, slot: usize);
    /// Stores a frame slot.
    fn store(&mut self, src: &str, slot: usize);
    /// Loads a context word.
    fn load_word(&mut self, dst: &str, base: &str, offset: usize);
    /// Stores a context or chunk word.
    fn store_word(&mut self, src: &str, base: &str, offset: usize);
    /// Copies a register.
    fn mov(&mut self, dst: &str, src: &str);
    /// Loads an integer literal.
    fn li(&mut self, dst: &str, value: i64);
    /// Adds one register to another.
    fn add(&mut self, dst: &str, src: &str);
    /// Adds an immediate.
    fn addi(&mut self, dst: &str, amount: u32);
    /// Applies a bit mask.
    fn and(&mut self, dst: &str, src: &str);
    /// Branches after comparing registers.
    fn br(&mut self, condition: IniArenaCond, left: &str, right: &str, label: &str);
    /// Branches after comparing an immediate.
    fn bri(&mut self, condition: IniArenaCond, left: &str, right: i64, label: &str);
    /// Branches to a generated label.
    fn branch_const(&mut self, condition: IniArenaCond, left: &str, right: i64, label: &str);
    /// Emits a named local label.
    fn label(&mut self, name: &str);
    /// Emits a unique local label name.
    fn fresh(&mut self, name: &str) -> String;
    /// Binds a unique label.
    fn bind(&mut self, label: &str);
    /// Jumps to a named local label.
    fn jmp(&mut self, label: &str);
    /// Emits an assembly comment.
    fn note(&mut self, text: &str);
}

/// The allocator's frame size in bytes.
pub const ALLOC_FRAME: usize = 48;
/// The release routine's frame size in bytes.
pub const RELEASE_FRAME: usize = 32;

/// Releases the parser's transferred result reference after boxing it.
pub fn emit_release_result_hash(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_decref_hash");
}
const CONTEXT_SLOT: usize = 8;
const SIZE_SLOT: usize = 16;
const CHUNK_SLOT: usize = 24;
const NEXT_SLOT: usize = 16;
const CHUNK_HEADER: u32 = 16;
const CHUNK_MIN: i64 = 4096;

/// Emits the body of the arena's bump allocator.
pub fn emit_alloc(a: &mut impl IniArenaAsm, layout: IniArenaLayout) {
    let [t0, t1, t2, t3, ..] = a.temps();
    let ret = a.result();
    let (context, size) = (a.arg(0), a.arg(1));
    a.store(context, CONTEXT_SLOT);
    a.note("-- round up to a word, keeping at least one, so no answer is a null pointer --");
    a.mov(t0, size);
    a.addi(t0, 8);
    a.li(t1, -8);
    a.and(t0, t1);
    a.store(t0, SIZE_SLOT);
    ctx_load(a, t1, layout.atop);
    ctx_load(a, t2, layout.aend);
    a.mov(t3, t1);
    a.add(t3, t0);
    a.br(IniArenaCond::Hi, t3, t2, "chunk");
    a.bri(IniArenaCond::Eq, t1, 0, "chunk");
    ctx_store(a, t3, layout.atop, t2);
    a.mov(ret, t1);
    a.jmp("done");

    a.label("chunk");
    a.note("-- a new chunk, large enough for the request, becomes the head of the list --");
    a.mov(ret, t0);
    a.addi(ret, CHUNK_HEADER);
    a.li(t1, CHUNK_MIN);
    a.br(IniArenaCond::Hs, ret, t1, "sized");
    a.mov(ret, t1);
    a.label("sized");
    a.store(ret, CHUNK_SLOT);
    a.host().emit_call_label("__rt_heap_alloc");
    a.load(t2, CONTEXT_SLOT);
    a.load_word(t1, t2, layout.arena);
    a.store_word(t1, ret, 0);
    a.store_word(ret, t2, layout.arena);
    a.load(t1, CHUNK_SLOT);
    a.mov(t3, ret);
    a.add(t3, t1);
    a.store_word(t3, t2, layout.aend);
    a.mov(t3, ret);
    a.addi(t3, CHUNK_HEADER);
    a.load(t1, SIZE_SLOT);
    a.mov(t0, t3);
    a.add(t0, t1);
    a.store_word(t0, t2, layout.atop);
    a.mov(ret, t3);
    a.label("done");
}

/// Emits the body that releases every owner held by an INI parse context.
pub fn emit_release(a: &mut impl IniArenaAsm, layout: IniArenaLayout) {
    let [t0, ..] = a.temps();
    let ret = a.result();
    a.store(a.arg(0), CONTEXT_SLOT);
    a.note("-- the arena's chunks --");
    ctx_load(a, t0, layout.arena);
    a.store(t0, NEXT_SLOT);
    a.label("chunk");
    a.load(ret, NEXT_SLOT);
    a.bri(IniArenaCond::Eq, ret, 0, "chunks_freed");
    a.load_word(t0, ret, 0);
    a.store(t0, NEXT_SLOT);
    a.host().emit_call_label("__rt_heap_free");
    a.jmp("chunk");
    a.label("chunks_freed");
    for word in [layout.input, layout.scanner_stack, layout.state_stack, layout.value_stack] {
        let skip = a.fresh("freed");
        ctx_load(a, ret, word);
        a.branch_const(IniArenaCond::Eq, ret, 0, &skip);
        a.host().emit_call_label("__rt_heap_free");
        a.bind(&skip);
    }
    a.note("-- the result, unless the caller took it --");
    ctx_load(a, ret, layout.result);
    a.bri(IniArenaCond::Eq, ret, 0, "result_released");
    a.host().emit_call_label("__rt_decref_hash");
    a.label("result_released");
    a.load(ret, CONTEXT_SLOT);
    a.host().emit_call_label("__rt_heap_free");
}

/// Loads one word from the saved parse context.
fn ctx_load(a: &mut impl IniArenaAsm, destination: &str, offset: usize) {
    a.load(destination, CONTEXT_SLOT);
    a.load_word(destination, destination, offset);
}

/// Stores one word into the saved parse context.
fn ctx_store(a: &mut impl IniArenaAsm, source: &str, offset: usize, scratch: &str) {
    a.load(scratch, CONTEXT_SLOT);
    a.store_word(source, scratch, offset);
}
