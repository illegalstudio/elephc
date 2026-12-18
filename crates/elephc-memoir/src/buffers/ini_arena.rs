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
    /// Unsigned less than.
    Lo,
    /// Unsigned less than or equal.
    Ls,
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
    /// Shifts one register left by a constant number of bits.
    fn shl(&mut self, dst: &str, bits: u32);
    /// Applies a bit mask.
    fn and(&mut self, dst: &str, src: &str);
    /// Copies a byte span between already valid buffers.
    fn append_bytes(&mut self, dst: &str, index: &str, src: &str, count: &str, scratch: [&str; 2]);
    /// Writes one zero-padding byte to a buffer.
    fn strb(&mut self, src: &str, base: &str, index: &str);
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

/// Allocates and zeros one complete parse context before it is exposed to parser actions.
pub fn emit_allocate_context(a: &mut impl IniArenaAsm, bytes: usize) {
    let [zero, ..] = a.temps();
    let ret = a.result();
    a.li(ret, bytes as i64);
    a.host().emit_call_label("__rt_heap_alloc");
    a.store(ret, CONTEXT_SLOT);
    a.li(zero, 0);
    for word in (0..bytes).step_by(8) {
        a.store_word(zero, ret, word);
    }
}

/// Allocates the requested byte count and publishes its owner in a context word.
pub fn emit_allocate_into(a: &mut impl IniArenaAsm, word: usize) {
    let [context, ..] = a.temps();
    let ret = a.result();
    a.host().emit_call_label("__rt_heap_alloc");
    a.load(context, CONTEXT_SLOT);
    a.store_word(ret, context, word);
}

/// Retires a transferred input byte owner once parsing no longer reads its original storage.
pub fn emit_release_transferred_input(
    a: &mut impl IniArenaAsm, input_slot: usize, owned_slot: usize, kept: &str,
) {
    let [scratch, ..] = a.temps();
    let ret = a.result();
    a.load(scratch, owned_slot);
    a.bri(IniArenaCond::Eq, scratch, 0, kept);
    a.load(ret, input_slot);
    a.host().emit_call_label("__rt_heap_free_safe");
    a.li(scratch, 0);
    a.store(scratch, owned_slot);
    a.label(kept);
}

/// Copies the source into an owned input buffer and clears the scanner's lookahead padding.
pub fn emit_copy_padded_input(
    a: &mut impl IniArenaAsm,
    layout: IniArenaLayout,
    input_slot: usize,
    len_slot: usize,
    owned_slot: usize,
    padding: usize,
) {
    let [t0, t1, t2, t3, t4, t5] = a.temps();
    let ret = a.result();
    a.note("-- the input, then zero bytes the scanner may look at past its end --");
    a.load(ret, len_slot);
    a.addi(ret, padding as u32);
    emit_allocate_into(a, layout.input);
    a.load(t0, CONTEXT_SLOT);
    a.load_word(t0, t0, layout.input);
    a.li(t1, 0);
    a.load(t3, input_slot);
    a.load(t2, len_slot);
    a.append_bytes(t0, t1, t3, t2, [t4, t5]);
    a.li(t2, 0);
    a.li(t3, 0);
    a.label("pad");
    a.strb(t2, t0, t1);
    a.addi(t1, 1);
    a.addi(t3, 1);
    a.bri(IniArenaCond::Lo, t3, padding as i64, "pad");
    a.note("-- the copy is made: an input handed over is not needed any more --");
    emit_release_transferred_input(a, input_slot, owned_slot, "copied_input_kept");
}

/// Reserves the scanner's nested-state stack with its existing headroom.
pub fn emit_allocate_scanner_stack(a: &mut impl IniArenaAsm, len_slot: usize, layout: IniArenaLayout) {
    let ret = a.result();
    a.note("-- the scanner's state stack: one byte per nested state --");
    a.load(ret, len_slot);
    a.addi(ret, 16);
    emit_allocate_into(a, layout.scanner_stack);
}

/// Reserves both parser stacks from the grammar's maximum depth and its semantic-value width.
pub fn emit_allocate_parser_stacks(
    a: &mut impl IniArenaAsm,
    layout: IniArenaLayout,
    len_slot: usize,
    capacity_slot: usize,
    maximum_depth: i64,
    value_shift: u32,
) {
    let [t0, t1, ..] = a.temps();
    let ret = a.result();
    a.note("-- the parser's stacks: min(YYMAXDEPTH, 4 * len + 16) entries --");
    a.load(t0, len_slot);
    a.shl(t0, 2);
    a.addi(t0, 16);
    a.li(t1, maximum_depth);
    a.br(IniArenaCond::Ls, t0, t1, "capacity");
    a.mov(t0, t1);
    a.label("capacity");
    a.store(t0, capacity_slot);
    a.mov(ret, t0);
    a.shl(ret, 3);
    emit_allocate_into(a, layout.state_stack);
    a.note("-- one more value entry: a reduction of an empty rule reads $1 past the top --");
    a.load(ret, capacity_slot);
    a.addi(ret, 1);
    a.shl(ret, value_shift);
    emit_allocate_into(a, layout.value_stack);
}

/// Publishes the newly allocated result hash as an owner of the parse context.
pub fn emit_publish_result(a: &mut impl IniArenaAsm, layout: IniArenaLayout) {
    let [context, ..] = a.temps();
    let ret = a.result();
    a.load(context, CONTEXT_SLOT);
    a.store_word(ret, context, layout.result);
}

/// Transfers the completed result hash out of the parse context before releasing the context.
pub fn emit_take_result(a: &mut impl IniArenaAsm, layout: IniArenaLayout, destination_slot: usize) {
    let [context, value, zero, ..] = a.temps();
    a.load(context, CONTEXT_SLOT);
    a.load_word(value, context, layout.result);
    a.store(value, destination_slot);
    a.li(zero, 0);
    a.store_word(zero, context, layout.result);
}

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
