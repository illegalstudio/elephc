//! Purpose:
//! Emits the routines that build `get_browser()`'s table while the ini parser reads the
//! `browscap` file: php-src's `php_browscap_parser_cb()`, with the `malloc` helpers, the
//! section hash and the byte comparison the loader and the lookup share.
//!
//! Called from:
//! - The ini parser's actions in browscap mode (`SECTION`, `ENTRY`).
//! - `super::startup` and `super::lookup`, for the helpers.
//!
//! Key details:
//! - A section longer than 65535 bytes is skipped with php's startup warning; the pairs that
//!   follow stay with the section before it, as php-src leaves its current entry alone.
//! - A section seen before restarts its record in place, keeping its position, as
//!   `zend_hash_update()` does: no parent and no pairs yet.
//! - A value `on`, `yes` or `true` becomes `1`, `no`, `off`, `none` or `false` the empty
//!   string, case-insensitively. A `Parent` key (any case) sets the section's parent, the last
//!   one winning; it may not name the section itself, compared with the value as written. Any
//!   other key is lowercased and kept with its value, in file order.
//! - `malloc` failing ends the process as php-src's `zend_out_of_memory()` does.

use super::*;
use crate::codegen_support::abi;
use crate::codegen_support::runtime::portable::{Asm, Cond};

/// The section callback: `(name, length)`.
pub(crate) const SECTION: &str = "__rt_browscap_section";
/// The entry callback: `(key, key_length, value, value_length)`.
pub(crate) const ENTRY: &str = "__rt_browscap_entry";
/// `malloc(size)`, ending the process when it fails.
pub(crate) const ALLOC: &str = "__rt_browscap_alloc";
/// `realloc(pointer, size)`, ending the process when it fails.
pub(super) const RESIZE: &str = "__rt_browscap_resize";
/// `(pointer, length, fold)`: a `malloc` copy with a NUL after it, ASCII-lowercased when
/// `fold` is set.
pub(super) const COPY: &str = "__rt_browscap_copy";
/// `(a, b, length, fold)`: 1 when the bytes are equal, ASCII case aside when `fold` is set.
pub(super) const SAME: &str = "__rt_browscap_same";
/// `(pointer, length)`: the record index of the section with exactly that name, or `-1 - slot`
/// for the empty hash slot where it would go.
pub(super) const FIND: &str = "__rt_browscap_find";
const HASH: &str = "__rt_browscap_hash";
const REHASH: &str = "__rt_browscap_rehash";
const OUT_OF_MEMORY: &str = "__rt_browscap_out_of_memory";

/// The longest section name php-src keeps (`UINT16_MAX`).
const LONGEST_PATTERN: i64 = 65535;

/// The values php-src's browscap callback turns into `1` or the empty string.
const BOOLEAN_WORDS: [(&str, bool); 7] = [
    ("_browscap_on", true),
    ("_browscap_yes", true),
    ("_browscap_true", true),
    ("_browscap_no", false),
    ("_browscap_off", false),
    ("_browscap_none", false),
    ("_browscap_false", false),
];

/// Emits every routine of the table.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_alloc(emitter, ALLOC, "malloc");
    emit_alloc(emitter, RESIZE, "realloc");
    emit_out_of_memory(emitter);
    emit_copy(emitter);
    emit_same(emitter);
    emit_hash(emitter);
    emit_find(emitter);
    emit_rehash(emitter);
    emit_section(emitter);
    emit_entry(emitter);
}

/// Emits `symbol`, a call of the C allocator `function` whose null answer ends the process.
fn emit_alloc(emitter: &mut Emitter, symbol: &str, function: &str) {
    emitter.blank();
    emitter.comment(&format!("--- runtime: browscap {function} ---"));
    emitter.label_global(symbol);
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, symbol);
    let ret = a.ret;
    a.e.bl_c(function);
    a.bri(Cond::Eq, ret, 0, "failed");
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
    a.label("failed");
    a.call(OUT_OF_MEMORY);
}

/// Emits `__rt_browscap_out_of_memory`: php-src's `zend_out_of_memory()`, which writes
/// `Out of memory` to stderr and exits with status 1.
fn emit_out_of_memory(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: browscap out of memory ---");
    emitter.label_global(OUT_OF_MEMORY);
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, OUT_OF_MEMORY);
    let (fd, buffer, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.li(fd, 2);
    a.symbol(buffer, "_browscap_out_of_memory");
    a.li(count, text_len("_browscap_out_of_memory") as i64);
    a.e.bl_c("write");
    let status = a.arg(0);
    a.li(status, 1);
    a.e.bl_c("_exit");
}

/// Emits `__rt_browscap_copy(pointer, length, fold)`.
fn emit_copy(emitter: &mut Emitter) {
    const SOURCE: usize = 8;
    const LEN: usize = 16;
    const FOLD: usize = 24;
    const COPY_AT: usize = 32;
    const FRAME: usize = 48;
    emitter.blank();
    emitter.comment("--- runtime: browscap copy ---");
    emitter.label_global(COPY);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, COPY);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.store(a.arg(0), SOURCE);
    a.store(a.arg(1), LEN);
    a.store(a.arg(2), FOLD);
    let size = a.arg(0);
    a.load(size, LEN);
    a.addi(size, 1);
    a.call(ALLOC);
    a.store(ret, COPY_AT);
    a.load(t0, SOURCE);
    a.load(t1, COPY_AT);
    a.load(t3, LEN);
    a.li(t2, 0);
    a.label("loop");
    a.br(Cond::Hs, t2, t3, "end");
    a.ldrb(t4, t0, t2);
    a.load(t5, FOLD);
    a.bri(Cond::Eq, t5, 0, "store");
    fold_ascii(&mut a, t4, t5);
    a.label("store");
    a.strb(t4, t1, t2);
    a.addi(t2, 1);
    a.jmp("loop");
    a.label("end");
    a.note("-- a NUL after the bytes, for the C library --");
    a.li(t4, 0);
    a.strb(t4, t1, t2);
    a.mov(ret, t1);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_same(a, b, length, fold)`.
fn emit_same(emitter: &mut Emitter) {
    const FOLD: usize = 8;
    const FRAME: usize = 32;
    emitter.blank();
    emitter.comment("--- runtime: browscap byte comparison ---");
    emitter.label_global(SAME);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, SAME);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.store(a.arg(3), FOLD);
    let (left, right, length) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(t0, left);
    a.mov(t1, right);
    a.mov(t2, length);
    a.li(t3, 0);
    a.label("loop");
    a.br(Cond::Hs, t3, t2, "equal");
    a.ldrb(t4, t0, t3);
    a.ldrb(t5, t1, t3);
    a.load(ret, FOLD);
    a.bri(Cond::Eq, ret, 0, "compare");
    fold_ascii(&mut a, t4, ret);
    fold_ascii(&mut a, t5, ret);
    a.label("compare");
    a.br(Cond::Ne, t4, t5, "differ");
    a.addi(t3, 1);
    a.jmp("loop");
    a.label("equal");
    a.li(ret, 1);
    a.jmp("done");
    a.label("differ");
    a.li(ret, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_hash(pointer, length)`: djb2 over the bytes.
fn emit_hash(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: browscap section hash ---");
    emitter.label_global(HASH);
    let mut a = Asm::new(emitter, HASH);
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.mov(t0, pointer);
    a.mov(t1, length);
    a.li(t2, 0);
    a.li(ret, 5381);
    a.label("loop");
    a.br(Cond::Hs, t2, t1, "done");
    a.ldrb(t3, t0, t2);
    a.mov(t4, ret);
    a.shl(t4, 5);
    a.add(t4, ret);
    a.add(t4, t3);
    a.mov(ret, t4);
    a.addi(t2, 1);
    a.jmp("loop");
    a.label("done");
    abi::emit_return(a.e);
}

/// Points `dst` at the record of the index in `index`, which it consumes; `scratch` is
/// clobbered and `table` holds the header.
fn record(a: &mut Asm<'_>, dst: &str, index: &str, table: &str, scratch: &str) {
    a.load_word(scratch, table, T_ENTRIES);
    a.mov(dst, index);
    a.shl(dst, E_SHIFT);
    a.add(dst, scratch);
}

/// Emits `__rt_browscap_find(pointer, length)`.
fn emit_find(emitter: &mut Emitter) {
    const NAME: usize = 8;
    const LEN: usize = 16;
    const SLOT: usize = 24;
    const INDEX: usize = 32;
    const FRAME: usize = 48;
    emitter.blank();
    emitter.comment("--- runtime: browscap section lookup ---");
    emitter.label_global(FIND);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, FIND);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.store(a.arg(0), NAME);
    a.store(a.arg(1), LEN);
    a.call(HASH);
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_MASK);
    and(&mut a, ret, t1);
    a.store(ret, SLOT);
    a.label("probe");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_SLOTS);
    a.load(t2, SLOT);
    a.shl(t2, 3);
    a.add(t2, t1);
    a.load_word(t3, t2, 0);
    a.bri(Cond::Eq, t3, 0, "empty");
    a.subi(t3, 1);
    a.store(t3, INDEX);
    record(&mut a, t2, t3, t0, t4);
    a.load_word(t4, t2, E_LEN);
    a.load(t5, LEN);
    a.br(Cond::Ne, t4, t5, "next");
    let (left, right, length, fold) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.load_word(left, t2, E_PATTERN);
    a.load(right, NAME);
    a.load(length, LEN);
    a.li(fold, 0);
    a.call(SAME);
    a.bri(Cond::Ne, ret, 0, "found");
    a.label("next");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_MASK);
    a.load(t2, SLOT);
    a.addi(t2, 1);
    and(&mut a, t2, t1);
    a.store(t2, SLOT);
    a.jmp("probe");
    a.label("found");
    a.load(ret, INDEX);
    a.jmp("done");
    a.label("empty");
    a.note("-- the empty slot, as -1 - slot --");
    a.load(t2, SLOT);
    a.li(ret, -1);
    a.sub(ret, t2);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_rehash()`: doubles the section hash and puts every record back.
fn emit_rehash(emitter: &mut Emitter) {
    const INDEX: usize = 8;
    const OLD: usize = 16;
    const NEW: usize = 24;
    const FRAME: usize = 48;
    emitter.blank();
    emitter.comment("--- runtime: browscap section hash growth ---");
    emitter.label_global(REHASH);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, REHASH);
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_SLOTS);
    a.store(t1, OLD);
    a.load_word(t1, t0, T_MASK);
    a.addi(t1, 1);
    a.shl(t1, 1);
    a.mov(t2, t1);
    a.subi(t2, 1);
    a.store_word(t2, t0, T_MASK);
    a.shl(t1, 3);
    let size = a.arg(0);
    a.mov(size, t1);
    a.call(ALLOC);
    a.store(ret, NEW);
    a.note("-- every slot starts empty --");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_MASK);
    a.addi(t1, 1);
    a.shl(t1, 3);
    a.li(t2, 0);
    a.li(t3, 0);
    a.label("zero");
    a.br(Cond::Hs, t2, t1, "zeroed");
    a.load(t4, NEW);
    a.add(t4, t2);
    a.store_word(t3, t4, 0);
    a.addi(t2, 8);
    a.jmp("zero");
    a.label("zeroed");
    a.load(t4, NEW);
    a.store_word(t4, t0, T_SLOTS);
    a.li(t1, 0);
    a.store(t1, INDEX);
    a.label("insert");
    load_table(&mut a, t0);
    a.load(t1, INDEX);
    a.load_word(t2, t0, T_COUNT);
    a.br(Cond::Hs, t1, t2, "inserted");
    record(&mut a, t3, t1, t0, t2);
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.load_word(length, t3, E_LEN);
    a.load_word(pointer, t3, E_PATTERN);
    a.call(HASH);
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_MASK);
    and(&mut a, ret, t1);
    a.load_word(t2, t0, T_SLOTS);
    a.label("probe");
    a.mov(t3, ret);
    a.shl(t3, 3);
    a.add(t3, t2);
    a.load_word(t4, t3, 0);
    a.bri(Cond::Eq, t4, 0, "slot");
    a.addi(ret, 1);
    and(&mut a, ret, t1);
    a.jmp("probe");
    a.label("slot");
    a.load(t4, INDEX);
    a.addi(t4, 1);
    a.store_word(t4, t3, 0);
    a.store(t4, INDEX);
    a.jmp("insert");
    a.label("inserted");
    let old = a.arg(0);
    a.load(old, OLD);
    a.e.bl_c("free");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_section(name, length)`.
fn emit_section(emitter: &mut Emitter) {
    const NAME: usize = 8;
    const LEN: usize = 16;
    const FOUND: usize = 24;
    const INDEX: usize = 32;
    const PATTERN: usize = 40;
    const FRAME: usize = 64;
    emitter.blank();
    emitter.comment("--- runtime: browscap section callback ---");
    emitter.label_global(SECTION);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, SECTION);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    skip_after_failure(&mut a, t0);
    a.store(a.arg(0), NAME);
    a.store(a.arg(1), LEN);
    a.load(t0, LEN);
    a.li(t1, LONGEST_PATTERN);
    a.br(Cond::Hi, t0, t1, "long");
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.load(pointer, NAME);
    a.load(length, LEN);
    a.call(FIND);
    a.store(ret, FOUND);
    a.bri(Cond::Lt, ret, 0, "new");

    a.note("-- a section seen before starts over in its place --");
    load_table(&mut a, t0);
    a.load(t1, FOUND);
    record(&mut a, t2, t1, t0, t3);
    reset_record(&mut a, t2, t0, t3);
    a.load(t1, FOUND);
    a.addi(t1, 1);
    a.store_word(t1, t0, T_CURRENT);
    a.jmp("done");

    a.label("new");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_COUNT);
    a.load_word(t2, t0, T_CAP);
    a.br(Cond::Lo, t1, t2, "room");
    a.note("-- the records double when they are full --");
    a.shl(t2, 1);
    a.store_word(t2, t0, T_CAP);
    a.shl(t2, E_SHIFT);
    let (records, size) = (a.arg(0), a.arg(1));
    a.mov(size, t2);
    a.load_word(records, t0, T_ENTRIES);
    a.call(RESIZE);
    load_table(&mut a, t0);
    a.store_word(ret, t0, T_ENTRIES);
    a.label("room");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_COUNT);
    a.store(t1, INDEX);
    a.addi(t1, 1);
    a.store_word(t1, t0, T_COUNT);
    let (pointer, length, fold) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(pointer, NAME);
    a.load(length, LEN);
    a.li(fold, 0);
    a.call(COPY);
    a.store(ret, PATTERN);
    let (pointer, length, fold) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(pointer, NAME);
    a.load(length, LEN);
    a.li(fold, 1);
    a.call(COPY);
    load_table(&mut a, t0);
    a.load(t1, INDEX);
    record(&mut a, t2, t1, t0, t3);
    a.store_word(ret, t2, E_LOWER);
    a.load(t3, PATTERN);
    a.store_word(t3, t2, E_PATTERN);
    a.load(t3, LEN);
    a.store_word(t3, t2, E_LEN);
    reset_record(&mut a, t2, t0, t3);
    a.note("-- the hash slot FIND left empty takes the record --");
    a.load(t3, FOUND);
    a.li(t4, -1);
    a.sub(t4, t3);
    a.shl(t4, 3);
    a.load_word(t5, t0, T_SLOTS);
    a.add(t4, t5);
    a.load(t3, INDEX);
    a.addi(t3, 1);
    a.store_word(t3, t4, 0);
    a.store_word(t3, t0, T_CURRENT);
    a.note("-- the hash doubles when it is half full --");
    a.shl(t3, 1);
    a.load_word(t4, t0, T_MASK);
    a.addi(t4, 1);
    a.br(Cond::Ls, t3, t4, "done");
    a.call(REHASH);
    a.jmp("done");

    a.label("long");
    let length = a.arg(0);
    a.load(length, LEN);
    a.call(super::startup::LONG_PATTERN);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Jumps to the callback's `done` when a library's startup has already failed: php-src stops
/// at the fatal error, so nothing after it is loaded.
fn skip_after_failure(a: &mut Asm<'_>, scratch: &'static str) {
    a.symbol(scratch, STATE);
    a.load_word(scratch, scratch, S_FAILED);
    a.bri(Cond::Ne, scratch, 0, "done");
}

/// Clears the parent of the record at `entry` and starts its pairs at the next one; `table`
/// holds the header and `scratch` is clobbered.
fn reset_record(a: &mut Asm<'_>, entry: &str, table: &str, scratch: &str) {
    a.li(scratch, 0);
    a.store_word(scratch, entry, E_PARENT);
    a.store_word(scratch, entry, E_PARENT_LEN);
    a.store_word(scratch, entry, E_HAS_PARENT);
    a.load_word(scratch, table, T_KV_COUNT);
    a.store_word(scratch, entry, E_KV_START);
    a.store_word(scratch, entry, E_KV_END);
}

/// Points `dst` at the current section's record; `table` receives the header and `scratch`
/// is clobbered.
fn current_record(a: &mut Asm<'_>, dst: &str, table: &str, scratch: &str) {
    load_table(a, table);
    a.load_word(dst, table, T_CURRENT);
    a.subi(dst, 1);
    a.shl(dst, E_SHIFT);
    a.load_word(scratch, table, T_ENTRIES);
    a.add(dst, scratch);
}

/// Emits `__rt_browscap_entry(key, key_length, value, value_length)`.
fn emit_entry(emitter: &mut Emitter) {
    const KEY: usize = 8;
    const KEY_LEN: usize = 16;
    const VALUE: usize = 24;
    const VALUE_LEN: usize = 32;
    const STORED: usize = 40;
    const STORED_LEN: usize = 48;
    const KEY_COPY: usize = 56;
    const VALUE_COPY: usize = 64;
    const FRAME: usize = 80;
    emitter.blank();
    emitter.comment("--- runtime: browscap entry callback ---");
    emitter.label_global(ENTRY);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, ENTRY);
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    skip_after_failure(&mut a, t0);
    a.store(a.arg(0), KEY);
    a.store(a.arg(1), KEY_LEN);
    a.store(a.arg(2), VALUE);
    a.store(a.arg(3), VALUE_LEN);
    a.store(a.arg(2), STORED);
    a.store(a.arg(3), STORED_LEN);
    a.note("-- pairs before the first section belong to none --");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_CURRENT);
    a.bri(Cond::Eq, t1, 0, "done");

    a.note("-- on, yes and true become 1; no, off, none and false the empty string --");
    for (symbol, truthy) in BOOLEAN_WORDS {
        let next = a.fresh("word");
        let length = text_len(symbol) as i64;
        a.load(t0, VALUE_LEN);
        a.branch_const(Cond::Ne, t0, length, &next);
        let (left, right, count, fold) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
        a.load(left, VALUE);
        a.symbol(right, symbol);
        a.li(count, length);
        a.li(fold, 1);
        a.call(SAME);
        a.branch_const(Cond::Eq, ret, 0, &next);
        if truthy {
            a.symbol(t0, "_browscap_one");
            a.store(t0, STORED);
            a.li(t0, 1);
        } else {
            a.li(t0, 0);
        }
        a.store(t0, STORED_LEN);
        a.jmp("converted");
        a.bind(&next);
    }
    a.label("converted");

    a.note("-- a Parent key names the section to inherit from --");
    a.load(t0, KEY_LEN);
    a.bri(Cond::Ne, t0, 6, "pair");
    let (left, right, count, fold) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.load(left, KEY);
    a.symbol(right, "_browscap_parent");
    a.li(count, 6);
    a.li(fold, 1);
    a.call(SAME);
    a.bri(Cond::Eq, ret, 0, "pair");
    a.note("-- it may not name the section itself: compared as written, case aside --");
    current_record(&mut a, t2, t0, t1);
    a.load_word(t3, t2, E_LEN);
    a.load(t4, VALUE_LEN);
    a.br(Cond::Ne, t3, t4, "parent_value");
    let (left, right, count, fold) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.load_word(left, t2, E_PATTERN);
    a.load(right, VALUE);
    a.load(count, VALUE_LEN);
    a.li(fold, 1);
    a.call(SAME);
    a.bri(Cond::Eq, ret, 0, "parent_value");
    a.call(super::startup::SAME_PARENT);
    a.label("parent_value");
    a.note("-- the last Parent wins: the one before is freed --");
    current_record(&mut a, t2, t0, t1);
    a.load_word(t3, t2, E_HAS_PARENT);
    a.bri(Cond::Eq, t3, 0, "parent_copy");
    let previous = a.arg(0);
    a.load_word(previous, t2, E_PARENT);
    a.e.bl_c("free");
    a.label("parent_copy");
    let (pointer, length, fold) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(pointer, STORED);
    a.load(length, STORED_LEN);
    a.li(fold, 0);
    a.call(COPY);
    current_record(&mut a, t2, t0, t1);
    a.store_word(ret, t2, E_PARENT);
    a.load(t3, STORED_LEN);
    a.store_word(t3, t2, E_PARENT_LEN);
    a.li(t3, 1);
    a.store_word(t3, t2, E_HAS_PARENT);
    a.jmp("done");

    a.label("pair");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_KV_COUNT);
    a.load_word(t2, t0, T_KV_CAP);
    a.br(Cond::Lo, t1, t2, "pair_room");
    a.note("-- the pairs double when they are full --");
    a.shl(t2, 1);
    a.store_word(t2, t0, T_KV_CAP);
    a.shl(t2, KV_SHIFT);
    let (pairs, size) = (a.arg(0), a.arg(1));
    a.mov(size, t2);
    a.load_word(pairs, t0, T_KVS);
    a.call(RESIZE);
    load_table(&mut a, t0);
    a.store_word(ret, t0, T_KVS);
    a.label("pair_room");
    let (pointer, length, fold) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(pointer, KEY);
    a.load(length, KEY_LEN);
    a.li(fold, 1);
    a.call(COPY);
    a.store(ret, KEY_COPY);
    let (pointer, length, fold) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(pointer, STORED);
    a.load(length, STORED_LEN);
    a.li(fold, 0);
    a.call(COPY);
    a.store(ret, VALUE_COPY);
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_KV_COUNT);
    a.mov(t2, t1);
    a.shl(t2, KV_SHIFT);
    a.load_word(t3, t0, T_KVS);
    a.add(t2, t3);
    a.load(t3, KEY_COPY);
    a.store_word(t3, t2, KV_KEY);
    a.load(t3, KEY_LEN);
    a.store_word(t3, t2, KV_KEY_LEN);
    a.load(t3, VALUE_COPY);
    a.store_word(t3, t2, KV_VALUE);
    a.load(t3, STORED_LEN);
    a.store_word(t3, t2, KV_VALUE_LEN);
    a.addi(t1, 1);
    a.store_word(t1, t0, T_KV_COUNT);
    current_record(&mut a, t2, t0, t3);
    a.load_word(t1, t0, T_KV_COUNT);
    a.store_word(t1, t2, E_KV_END);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}
