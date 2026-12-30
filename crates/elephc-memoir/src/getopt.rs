//! Purpose: own getopt's table, frame layout and unwind guard.
//! Called from: the compiler's option parser.
//! Key details: publish each name before casting another option can throw.

use crate::activation_records as activation;
use crate::{abi, Arch, Emitter, portable::{Asm, Cond}};

// One entry of the option table.
pub const ENTRY_SHIFT: u32 = 5;
pub const E_CHAR: usize = 0;
pub const E_NEED: usize = 8;
pub const E_NAME: usize = 16;
pub const E_NAME_LEN: usize = 24;

// Frame slots.
pub const SHORT: usize = 8;
pub const SHORT_LEN: usize = 16;
pub const LONG_CELL: usize = 24;
pub const LONG_HASH: usize = 32;
pub const LONG_OWNED: usize = 40;
pub const OPTS: usize = 48;
pub const COUNT: usize = 56;
pub const ARGC: usize = 64;
pub const ARGV: usize = 72;
pub const OPTIND: usize = 80;
pub const OPTCHR: usize = 88;
pub const DASH_SEEN: usize = 96;
pub const ARG: usize = 104;
pub const ARG_START: usize = 112;
pub const ARG_END: usize = 120;
pub const ENTRY: usize = 128;
pub const OPTARG: usize = 136;
pub const RESULT: usize = 144;
pub const KEY: usize = 152;
pub const KEY_LEN: usize = 160;
pub const VALUE: usize = 168;
pub const VALUE_HIGH: usize = 176;
pub const TAG: usize = 184;
pub const CURSOR: usize = 192;
pub const INDEX: usize = 200;
pub const TEXT: usize = 208;
pub const TEXT_LEN: usize = 216;
pub const OWNED_TEXT: usize = 224;
pub const BOX: usize = 232;
/// One byte: the name of a short option, borrowed as its key.
pub const CHAR: usize = 240;
pub const FRAME: usize = 256;

// Slots of the argument parser that the long option pass borrows before it runs, and slots
// of the long option pass that recording a repeated option borrows after it.
pub const NEED: usize = ARG_END;
pub const NAME: usize = ENTRY;
pub const INNER: usize = CURSOR;
pub const OLD: usize = TEXT;
pub const OLD_HIGH: usize = TEXT_LEN;
pub const OLD_TAG: usize = OWNED_TEXT;

/// The cleanup record of the long option pass: 48 bytes starting `GUARD` bytes below the frame
/// pointer, so it covers the argument parser's slots from `ARG_START` down to `ARGV`, which
/// `parse_arguments` only initializes once the record has left the chain. The words are the
/// previous activation, the cleanup callback, its data (this frame's pointer), two unused
/// words and the GC owner visitor, null because the record publishes no owner slot.
pub const GUARD: usize = ARG_START;
pub const GUARD_BYTES: usize = activation::EXTENDED_BYTES;
/// The cleanup callback of the record.
pub const UNWIND: &str = "__rt_getopt_unwind";
// Frame slots of the cleanup callback.
pub const UNWIND_FRAME: usize = 32;
pub const UNWOUND: usize = 8;
pub const UNWIND_INDEX: usize = 16;


/// Links this frame's cleanup record at the head of the exception activation chain.
pub fn guard_long_options(a: &mut Asm<'_, impl Emitter>) {
    let [record, word, top, ..] = a.t;
    let frame = if a.e.arch() == Arch::X86_64 { "rbp" } else { "x29" };
    a.note("-- converting a long option runs PHP code: a throw releases what this frame owns --");
    a.area(record, GUARD);
    crate::exception_state::CALL_FRAME_CHAIN.emit_address(a.e, top);
    a.load_word(word, top, 0);
    a.store_word(word, record, activation::PREVIOUS);
    a.symbol(word, UNWIND);
    a.store_word(word, record, activation::CLEANUP);
    a.store_word(frame, record, activation::DATA);
    a.li(word, 0);
    for offset in [activation::FRAME_READER, activation::FRAME_CALLER_LINE, activation::OWNER_VISITOR] {
        a.store_word(word, record, offset);
    }
    a.store_word(record, top, 0);
}

/// Emits `__rt_getopt_unwind`, the cleanup callback the exception unwinder calls with the
/// frame pointer of a `__rt_getopt` whose long option conversion threw.
pub fn emit_unwind(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: getopt unwind cleanup ---");
    emitter.label_global(UNWIND);
    abi::emit_frame_prologue(emitter, UNWIND_FRAME);
    let mut a = Asm::new(emitter, UNWIND);
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let frame = a.arg(0);
    a.store(frame, UNWOUND);
    a.note("-- the string form and the box of the long option being converted --");
    load_unwound(&mut a, ret, OWNED_TEXT);
    a.bri(Cond::Eq, ret, 0, "text_released");
    crate::buffers::owned_bytes::emit_release_safe_result(a.e);
    a.label("text_released");
    load_unwound(&mut a, ret, BOX);
    a.bri(Cond::Eq, ret, 0, "box_released");
    a.call("__rt_decref_mixed");
    a.label("box_released");
    a.note("-- the names the table holds, then the table --");
    load_unwound(&mut a, t2, OPTS);
    a.bri(Cond::Eq, t2, 0, "table_released");
    a.li(t0, 0);
    a.store(t0, UNWIND_INDEX);
    a.label("name_next");
    a.load(t0, UNWIND_INDEX);
    load_unwound(&mut a, t1, COUNT);
    a.br(Cond::Ge, t0, t1, "names_released");
    load_unwound(&mut a, t2, OPTS);
    a.mov(t1, t0);
    a.shl(t1, ENTRY_SHIFT);
    a.add(t2, t1);
    a.load_word(ret, t2, E_NAME);
    a.addi(t0, 1);
    a.store(t0, UNWIND_INDEX);
    a.bri(Cond::Eq, ret, 0, "name_next");
    crate::buffers::owned_bytes::emit_release(a.e, a.ret);
    a.jmp("name_next");
    a.label("names_released");
    load_unwound(&mut a, ret, OPTS);
    crate::buffers::owned_bytes::emit_release(a.e, a.ret);
    a.label("table_released");
    a.note("-- the long options hash: an indexed array's projection or a retained hash --");
    load_unwound(&mut a, ret, LONG_OWNED);
    a.bri(Cond::Eq, ret, 0, "done");
    a.call("__rt_decref_hash");
    a.label("done");
    abi::emit_frame_restore(a.e, UNWIND_FRAME);
    abi::emit_return(a.e);
}

/// Loads the `__rt_getopt` frame slot `slot` of the frame being unwound into `dst`.
pub fn load_unwound(a: &mut Asm<'_, impl Emitter>, dst: &str, slot: usize) {
    a.load(dst, UNWOUND);
    a.subi(dst, slot as u32);
    a.load_word(dst, dst, 0);
}

/// Allocates the option table: one entry per byte of the short specification and per long
/// option, which bounds both.
pub fn allocate_table(a: &mut Asm<'_, impl Emitter>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.load(ret, SHORT_LEN);
    a.load(t0, CURSOR);
    a.add(ret, t0);
    a.addi(ret, 1);
    a.shl(ret, ENTRY_SHIFT);
    crate::buffers::owned_bytes::emit_allocate(a.e);
    a.store(ret, OPTS);
}

/// Loads the address of the table entry whose index is in `index` into `entry`.
pub fn entry_address(a: &mut Asm<'_, impl Emitter>, entry: &str, index: &str) {
    a.load(entry, OPTS);
    a.shl(index, ENTRY_SHIFT);
    a.add(entry, index);
}

/// Moves the owner in frame slot `slot` into `dst` and clears the slot, so the cleanup
/// callback cannot release it a second time.
pub fn take_owner(a: &mut Asm<'_, impl Emitter>, dst: &str, slot: usize) {
    let [t0, ..] = a.t;
    a.load(dst, slot);
    a.li(t0, 0);
    a.store(t0, slot);
}

/// Copies a long name into the next owned entry.
pub fn copy_name(a: &mut Asm<'_, impl Emitter>) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.note("-- keep a copy of the name in a new entry: the string form may be scratch --");
    a.mov(ret, t0);
    a.addi(ret, 1);
    crate::buffers::owned_bytes::emit_allocate(a.e);
    a.store(ret, NAME);
    a.load(t0, COUNT);
    entry_address(a, t1, t0);
    a.li(t2, 0);
    a.store_word(t2, t1, E_CHAR);
    a.load(t2, NEED);
    a.store_word(t2, t1, E_NEED);
    a.store_word(ret, t1, E_NAME);
    a.load(t2, TEXT_LEN);
    a.store_word(t2, t1, E_NAME_LEN);
    a.load(t0, COUNT);
    a.addi(t0, 1);
    a.store(t0, COUNT);
    let memcpy = a.e.extern_symbol("memcpy");
    let (destination, from, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(destination, NAME);
    a.load(from, TEXT);
    a.load(count, TEXT_LEN);
    a.call(&memcpy);
}

/// Releases the cast result and source before the next iteration.
pub fn release_conversion(a: &mut Asm<'_, impl Emitter>) {
    let ret = a.ret;
    a.note("-- release the string form and the box it was cast from --");
    a.note("-- a cast result is a heap block or scratch; the safe free skips scratch --");
    take_owner(a, ret, OWNED_TEXT);
    crate::buffers::owned_bytes::emit_release_safe_result(a.e);
    take_owner(a, ret, BOX);
    a.bri(Cond::Eq, ret, 0, "long_next");
    a.call("__rt_decref_mixed");
    a.jmp("long_next");
}

/// Retires the long option hash before unlinking the guard.
pub fn unguard(a: &mut Asm<'_, impl Emitter>) {
    let ret = a.ret;
    take_owner(a, ret, LONG_OWNED);
    a.bri(Cond::Eq, ret, 0, "long_released");
    a.call("__rt_decref_hash");
    a.label("long_released");
    a.note("-- the pass is over: the cleanup record leaves the chain --");
    let record = a.arg(0);
    a.area(record, GUARD);
    a.call("__rt_exception_unguard_owned");
}

/// Drops owned names before freeing the option table.
pub fn release_table(a: &mut Asm<'_, impl Emitter>) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.note("-- free the copies of the long names, then the table --");
    a.li(t0, 0);
    a.store(t0, INDEX);
    a.label("free_next");
    a.load(t0, INDEX);
    a.load(t1, COUNT);
    a.br(Cond::Ge, t0, t1, "free_table");
    entry_address(a, t2, t0);
    a.load_word(t1, t2, E_CHAR);
    a.bri(Cond::Ne, t1, 0, "free_skip");
    a.load_word(ret, t2, E_NAME);
    crate::buffers::owned_bytes::emit_release(a.e, a.ret);
    a.label("free_skip");
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, INDEX);
    a.jmp("free_next");
    a.label("free_table");
    a.load(ret, OPTS);
    crate::buffers::owned_bytes::emit_release(a.e, a.ret);
}
