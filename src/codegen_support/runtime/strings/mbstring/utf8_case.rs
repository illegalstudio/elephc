//! Purpose:
//! Emits the native UTF-8 case mapping runtime: `__rt_mb_case_utf8` converts a string with any
//! of PHP's eight `MB_CASE_*` modes and `__rt_mb_stripos_utf8` answers `mb_stripos()` and
//! `mb_strripos()`, without the mbstring bridge.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` when the program lowers a
//!   native case call (`RuntimeFeatures::mb_case`).
//! - `crate::codegen_support::runtime::data` for the case tables the helpers read.
//!
//! Key details:
//! - A port of the bridge's `unicode::convert_case_buffers` and `text::search::strpos` for
//!   UTF-8 input, written once for both architectures on
//!   `crate::codegen_support::runtime::portable`. The bridge stays the reference: the tables
//!   are derived from its Unicode data by `scripts/mbstring/generate_runtime_case_tables.py`.
//! - Like PHP, conversion works on batches of 64 decoded codepoints. The final-sigma rule
//!   looks back through the current batch and then through what is left of the previous
//!   batch's output in the shared 192-entry buffer, and looks ahead through the whole rest
//!   of the input; both scans keep PHP's different stop conditions.
//! - An invalid UTF-8 sequence decodes to one marker with the maximal-subpart boundaries of
//!   PHP's decoder. Conversion writes the caller's replacement byte for it: `?`, PHP's
//!   default substitute character, or `0xFF` for the folded search operands, which can then
//!   never match a valid character.
//! - Conversion runs twice over the input, first to size the result and then to fill an
//!   exactly sized owned string.
//! - All entries take C arguments. `__rt_mb_case_utf8(ptr, len, mode, bad, &len_out)` returns
//!   the owned payload. `__rt_mb_stripos_utf8(haystack, len, needle, len, offset, reverse)`
//!   returns the character position, `MB_STRIPOS_MISSING` or `MB_STRIPOS_BAD_OFFSET`.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// `__rt_mb_stripos_utf8` result: the needle does not occur in the searched window.
pub const MB_STRIPOS_MISSING: i64 = -1;
/// `__rt_mb_stripos_utf8` result: `$offset` is not contained in the haystack.
pub const MB_STRIPOS_BAD_OFFSET: i64 = -2;

const UPPER: &str = "_mb_case_upper";
const LOWER: &str = "_mb_case_lower";
const TITLE: &str = "_mb_case_title";
const FOLD: &str = "_mb_case_fold";
const CASED: &str = "_mb_case_cased";
const IGNORABLE: &str = "_mb_case_ignorable";

/// Returns the data symbols and little-endian contents of the case tables.
///
/// A mapping table is its record count, a zero word, `source, value` records sorted by
/// source, then the side records. `value` is the simple mapping, or `SPECIAL | index` of the
/// side record `simple, out0, out1, out2` when the full mapping differs (a zero output is
/// absent). A property table is its range count, a zero word and inclusive `start, end`
/// ranges sorted by start.
pub fn mb_case_tables() -> [(&'static str, &'static [u8]); 6] {
    [
        (UPPER, include_bytes!("../../data/mb_case/upper.bin")),
        (LOWER, include_bytes!("../../data/mb_case/lower.bin")),
        (TITLE, include_bytes!("../../data/mb_case/title.bin")),
        (FOLD, include_bytes!("../../data/mb_case/fold.bin")),
        (CASED, include_bytes!("../../data/mb_case/cased.bin")),
        (IGNORABLE, include_bytes!("../../data/mb_case/case_ignorable.bin")),
    ]
}

/// What the decoder returns for an invalid sequence, as PHP's `MBFL_BAD_INPUT`.
const MARKER: i64 = 0xFFFF_FFFF;
/// Codepoints decoded per batch, as in php-src `php_unicode_convert_case`.
const BATCH: i64 = 64;
/// PHP's `MB_CASE_FOLD_SIMPLE`.
const MODE_FOLD_SIMPLE: i64 = 7;

const SRC: usize = 8;
const END: usize = 16;
const BASE_OP: usize = 24;
const SIMPLE: usize = 32;
const BAD: usize = 40;
const LEN_OUT: usize = 48;
const DEST: usize = 56;
const WRITING: usize = 64;
const OUT: usize = 72;
const CUR: usize = 80;
const TITLE_LOWER: usize = 88;
const PREV_LEN: usize = 96;
const COUNT: usize = 104;
const INDEX: usize = 112;
const OUT_COUNT: usize = 120;
const CODE: usize = 128;
const OP: usize = 136;
const SCAN: usize = 144;
const SCAN_CODE: usize = 152;
/// Start of the 64 decoded codepoints of the current batch.
const CHUNK: usize = 504;
/// Start of the 192 converted codepoints: the current batch's output so far, followed by
/// what it has not yet overwritten of the previous batch's.
const CONVERTED: usize = 1280;
const CASE_FRAME: usize = 1296;

const HAYSTACK: usize = 8;
const HAYSTACK_LEN: usize = 16;
const NEEDLE: usize = 24;
const NEEDLE_LEN: usize = 32;
const OFFSET: usize = 40;
const REVERSE: usize = 48;
const FOLDED: usize = 56;
const FOLDED_LEN: usize = 64;
const KEY: usize = 72;
const KEY_LEN: usize = 80;
const START: usize = 88;
const STOP: usize = 96;
const RESULT: usize = 104;
const AT: usize = 112;
const LIMIT: usize = 120;
const SEARCH_FRAME: usize = 144;

/// Emits the native UTF-8 case helpers for the active target.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_next(emitter);
    emit_prop(emitter);
    emit_map(emitter);
    emit_case(emitter);
    emit_stripos(emitter);
}

/// Emits `__rt_mb_utf8_next(ptr, end)`: decodes the sequence at `ptr`, which must be below
/// `end`, and returns `consumed << 32 | codepoint`. An invalid sequence returns `MARKER` as
/// its codepoint and consumes its maximal invalid prefix: one byte for a bad lead or a bad
/// second byte, the bytes read so far for a later bad continuation, and the whole remainder
/// for a sequence the input ends inside.
fn emit_next(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mb_utf8_next ---");
    emitter.label_global("__rt_mb_utf8_next");
    let mut a = Asm::new(emitter, "__rt_mb_utf8_next");
    let [ptr, left, lead, byte, code, used] = a.t;
    let (ret, first, second) = (a.ret, a.arg(0), a.arg(1));
    a.mov(ptr, first);
    a.mov(left, second);
    a.sub(left, ptr);
    a.li(used, 0);
    a.ldrb(lead, ptr, used);
    a.mov(code, lead);
    a.li(used, 1);
    a.bri(Cond::Lo, lead, 0x80, "done");
    a.bri(Cond::Lo, lead, 0xC2, "bad");
    a.bri(Cond::Hi, lead, 0xF4, "bad");
    a.br(Cond::Hs, used, left, "truncated");
    a.ldrb(byte, ptr, used);
    a.bri(Cond::Hi, lead, 0xDF, "long");

    a.note("-- two bytes --");
    a.keep_low(code, 5);
    a.jmp("last_checked");

    a.label("long");
    a.bri(Cond::Hi, lead, 0xEF, "four");
    a.note("-- three bytes: E0 excludes overlong forms, ED excludes surrogates --");
    a.keep_low(code, 4);
    a.bri(Cond::Eq, lead, 0xE0, "second_from_a0");
    a.bri(Cond::Eq, lead, 0xED, "second_to_9f");
    a.jmp("second_any");

    a.label("four");
    a.note("-- four bytes: F0 excludes overlong forms, F4 stops at U+10FFFF --");
    a.keep_low(code, 3);
    a.bri(Cond::Eq, lead, 0xF0, "four_from_90");
    a.bri(Cond::Eq, lead, 0xF4, "four_to_8f");
    a.bri(Cond::Lo, byte, 0x80, "bad");
    a.bri(Cond::Hi, byte, 0xBF, "bad");
    a.jmp("four_second");
    a.label("four_from_90");
    a.bri(Cond::Lo, byte, 0x90, "bad");
    a.bri(Cond::Hi, byte, 0xBF, "bad");
    a.jmp("four_second");
    a.label("four_to_8f");
    a.bri(Cond::Lo, byte, 0x80, "bad");
    a.bri(Cond::Hi, byte, 0x8F, "bad");
    a.label("four_second");
    a.shl(code, 6);
    a.keep_low(byte, 6);
    a.add(code, byte);
    a.li(used, 2);
    a.br(Cond::Hs, used, left, "truncated");
    a.ldrb(byte, ptr, used);
    a.jmp("second_any");

    a.label("second_from_a0");
    a.bri(Cond::Lo, byte, 0xA0, "bad");
    a.bri(Cond::Hi, byte, 0xBF, "bad");
    a.jmp("second_checked");
    a.label("second_to_9f");
    a.bri(Cond::Lo, byte, 0x80, "bad");
    a.bri(Cond::Hi, byte, 0x9F, "bad");
    a.jmp("second_checked");
    a.label("second_any");
    a.bri(Cond::Lo, byte, 0x80, "bad");
    a.bri(Cond::Hi, byte, 0xBF, "bad");
    a.label("second_checked");
    a.note("-- one more continuation byte follows --");
    a.shl(code, 6);
    a.keep_low(byte, 6);
    a.add(code, byte);
    a.addi(used, 1);
    a.br(Cond::Hs, used, left, "truncated");
    a.ldrb(byte, ptr, used);
    a.label("last_checked");
    a.bri(Cond::Lo, byte, 0x80, "bad");
    a.bri(Cond::Hi, byte, 0xBF, "bad");
    a.shl(code, 6);
    a.keep_low(byte, 6);
    a.add(code, byte);
    a.addi(used, 1);
    a.jmp("done");

    a.label("truncated");
    a.mov(used, left);
    a.label("bad");
    a.li(code, MARKER);
    a.label("done");
    a.mov(ret, used);
    a.shl(ret, 32);
    a.add(ret, code);
    abi::emit_return(a.e);
}

/// Emits `__rt_mb_case_prop(table, codepoint)`: returns one when a range of the property
/// table contains the codepoint, and zero otherwise.
fn emit_prop(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mb_case_prop ---");
    emitter.label_global("__rt_mb_case_prop");
    let mut a = Asm::new(emitter, "__rt_mb_case_prop");
    let [table, code, low, high, mid, word] = a.t;
    let (ret, first, second) = (a.ret, a.arg(0), a.arg(1));
    a.mov(table, first);
    a.mov(code, second);
    a.li(low, 0);
    a.load_le(high, table, low, 4);
    a.addi(table, 8);
    a.note("-- find the first range that starts after the codepoint --");
    a.label("search");
    a.br(Cond::Hs, low, high, "found");
    a.mov(mid, low);
    a.add(mid, high);
    a.shr(mid, 1);
    a.mov(word, mid);
    a.shl(word, 3);
    a.load_le(word, table, word, 4);
    a.br(Cond::Hi, word, code, "lower_half");
    a.mov(low, mid);
    a.addi(low, 1);
    a.jmp("search");
    a.label("lower_half");
    a.mov(high, mid);
    a.jmp("search");
    a.label("found");
    a.li(ret, 0);
    a.bri(Cond::Eq, low, 0, "done");
    a.note("-- the range before it contains the codepoint when it ends at or after it --");
    a.shl(low, 3);
    a.subi(low, 4);
    a.load_le(word, table, low, 4);
    a.br(Cond::Hi, code, word, "done");
    a.li(ret, 1);
    a.label("done");
    abi::emit_return(a.e);
}

/// Emits `__rt_mb_case_map(table, codepoint, simple, out)`: writes the mapping of the
/// codepoint as one to three 32-bit codepoints at `out` and returns how many. A codepoint
/// the table does not list maps to itself; a non-zero `simple` selects the simple mapping.
fn emit_map(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mb_case_map ---");
    emitter.label_global("__rt_mb_case_map");
    let mut a = Asm::new(emitter, "__rt_mb_case_map");
    let [table, code, low, high, mid, word] = a.t;
    let (ret, first, second, simple, out) = (a.ret, a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.mov(table, first);
    a.mov(code, second);
    a.li(low, 0);
    a.load_le(high, table, low, 4);
    a.addi(table, 8);
    a.label("search");
    a.br(Cond::Hs, low, high, "same");
    a.mov(mid, low);
    a.add(mid, high);
    a.shr(mid, 1);
    a.mov(word, mid);
    a.shl(word, 3);
    a.load_le(word, table, word, 4);
    a.br(Cond::Eq, word, code, "listed");
    a.br(Cond::Hi, word, code, "lower_half");
    a.mov(low, mid);
    a.addi(low, 1);
    a.jmp("search");
    a.label("lower_half");
    a.mov(high, mid);
    a.jmp("search");

    a.label("listed");
    a.shl(mid, 3);
    a.addi(mid, 4);
    a.load_le(code, table, mid, 4);
    a.mov(word, code);
    a.shr(word, 31);
    a.bri(Cond::Eq, word, 0, "same");
    a.note("-- the side record follows the mapping records --");
    a.keep_low(code, 31);
    a.shl(code, 4);
    a.subi(table, 8);
    a.li(low, 0);
    a.load_le(high, table, low, 4);
    a.shl(high, 3);
    a.add(table, high);
    a.addi(table, 8);
    a.add(table, code);
    a.bri(Cond::Ne, simple, 0, "side_simple");
    a.li(ret, 0);
    a.li(mid, 4);
    a.label("full");
    a.load_le(word, table, mid, 4);
    a.bri(Cond::Eq, word, 0, "done");
    a.mov(high, ret);
    a.shl(high, 2);
    a.store32(word, out, high);
    a.addi(ret, 1);
    a.addi(mid, 4);
    a.bri(Cond::Lo, mid, 16, "full");
    a.jmp("done");
    a.label("side_simple");
    a.li(low, 0);
    a.load_le(code, table, low, 4);

    a.label("same");
    a.li(low, 0);
    a.store32(code, out, low);
    a.li(ret, 1);
    a.label("done");
    abi::emit_return(a.e);
}

/// Loads the address of the 32-bit entry `index_slot` of the frame area at `area`.
/// Leaves the address base in `base` and the byte offset in `offset`.
fn entry(a: &mut Asm<'_>, area: usize, index_slot: usize, base: &str, offset: &str) {
    a.area(base, area);
    a.load(offset, index_slot);
    a.shl(offset, 2);
}

/// Appends the codepoint in `code` to the converted buffer. `base` and `offset` are scratch.
fn push(a: &mut Asm<'_>, code: &str, base: &str, offset: &str) {
    entry(a, CONVERTED, OUT_COUNT, base, offset);
    a.store32(code, base, offset);
    a.shr(offset, 2);
    a.addi(offset, 1);
    a.store(offset, OUT_COUNT);
}

/// Calls `__rt_mb_case_prop` for the codepoint in a frame slot; the answer is in `a.ret`.
fn prop(a: &mut Asm<'_>, table: &str, code_slot: usize) {
    let (first, second) = (a.arg(0), a.arg(1));
    a.symbol(first, table);
    a.load(second, code_slot);
    a.call("__rt_mb_case_prop");
}

/// Emits one UTF-8 byte of the codepoint in `code`: `code >> shift`, masked to six bits
/// unless it is the lead byte, plus `marker`. The byte is stored only when `dest` is set,
/// and `out` advances either way. `byte` is scratch.
fn put(a: &mut Asm<'_>, [code, dest, out, byte]: [&str; 4], shift: u32, marker: u32, lead: bool) {
    a.mov(byte, code);
    if shift != 0 {
        a.shr(byte, shift);
    }
    if !lead {
        a.keep_low(byte, 6);
    }
    if marker != 0 {
        a.addi(byte, marker);
    }
    let counted = a.fresh("counted");
    a.branch_const(Cond::Eq, dest, 0, &counted);
    a.strb(byte, dest, out);
    a.bind(&counted);
    a.addi(out, 1);
}

/// Emits `__rt_mb_case_utf8(ptr, len, mode, bad, &len_out)`.
fn emit_case(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mb_case_utf8 ---");
    emitter.label_global("__rt_mb_case_utf8");
    abi::emit_frame_prologue(emitter, CASE_FRAME);
    let mut a = Asm::new(emitter, "__rt_mb_case_utf8");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    for (index, slot) in [SRC, END, BASE_OP, BAD, LEN_OUT].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.load(t0, SRC);
    a.load(t1, END);
    a.add(t1, t0);
    a.store(t1, END);
    a.note("-- modes 4 to 7 are the simple forms of modes 0 to 3 --");
    a.load(t0, BASE_OP);
    a.mov(t1, t0);
    a.shr(t1, 2);
    a.store(t1, SIMPLE);
    a.keep_low(t0, 2);
    a.store(t0, BASE_OP);
    a.li(t0, 0);
    a.store(t0, WRITING);
    a.store(t0, DEST);

    a.note("-- one pass sizes the result, the next one fills it --");
    a.label("pass");
    a.load(t0, SRC);
    a.store(t0, CUR);
    a.li(t0, 0);
    a.store(t0, OUT);
    a.store(t0, TITLE_LOWER);
    a.store(t0, PREV_LEN);

    a.note("-- decode the next batch of codepoints --");
    a.label("batch");
    a.load(t0, CUR);
    a.load(t1, END);
    a.br(Cond::Hs, t0, t1, "pass_done");
    a.li(t0, 0);
    a.store(t0, COUNT);
    a.label("decode");
    a.load(t0, COUNT);
    a.bri(Cond::Hs, t0, BATCH, "decoded");
    a.load(t0, CUR);
    a.load(t1, END);
    a.br(Cond::Hs, t0, t1, "decoded");
    let (first, second) = (a.arg(0), a.arg(1));
    a.load(first, CUR);
    a.load(second, END);
    a.call("__rt_mb_utf8_next");
    a.mov(t0, ret);
    a.shr(t0, 32);
    a.load(t1, CUR);
    a.add(t1, t0);
    a.store(t1, CUR);
    entry(&mut a, CHUNK, COUNT, t1, t2);
    a.store32(ret, t1, t2);
    a.shr(t2, 2);
    a.addi(t2, 1);
    a.store(t2, COUNT);
    a.jmp("decode");

    a.label("decoded");
    a.li(t0, 0);
    a.store(t0, INDEX);
    a.store(t0, OUT_COUNT);

    a.note("-- convert the batch, one codepoint at a time --");
    a.label("convert");
    a.load(t0, INDEX);
    a.load(t1, COUNT);
    a.br(Cond::Hs, t0, t1, "encode");
    entry(&mut a, CHUNK, INDEX, t1, t0);
    a.load_le(t2, t1, t0, 4);
    a.store(t2, CODE);
    a.note("-- title case lowers every letter after the first of a word --");
    a.load(t3, BASE_OP);
    a.bri(Cond::Ne, t3, 2, "operation");
    a.load(t4, TITLE_LOWER);
    a.bri(Cond::Eq, t4, 0, "operation");
    a.li(t3, 1);
    a.label("operation");
    a.store(t3, OP);
    a.li(t4, MARKER);
    a.br(Cond::Ne, t2, t4, "valid");
    push(&mut a, t2, t0, t1);
    a.jmp("next");
    a.label("valid");
    a.bri(Cond::Ne, t3, 1, "map");
    a.load(t4, SIMPLE);
    a.bri(Cond::Ne, t4, 0, "map");
    a.bri(Cond::Ne, t2, 0x3A3, "map");

    a.note("-- capital sigma: is the last codepoint that is not case-ignorable cased? --");
    a.load(t0, INDEX);
    a.store(t0, SCAN);
    a.label("before");
    a.load(t0, SCAN);
    a.bri(Cond::Eq, t0, 0, "previous");
    a.subi(t0, 1);
    a.store(t0, SCAN);
    entry(&mut a, CHUNK, SCAN, t1, t0);
    a.load_le(t2, t1, t0, 4);
    a.store(t2, SCAN_CODE);
    prop(&mut a, IGNORABLE, SCAN_CODE);
    a.bri(Cond::Ne, ret, 0, "before");
    prop(&mut a, CASED, SCAN_CODE);
    a.bri(Cond::Eq, ret, 0, "map");
    a.jmp("after");
    a.note("-- the batch gave no answer: scan what is left of the previous batch's output --");
    a.label("previous");
    a.load(t0, PREV_LEN);
    a.store(t0, SCAN);
    a.label("previous_scan");
    a.load(t0, SCAN);
    a.load(t1, OUT_COUNT);
    a.br(Cond::Ls, t0, t1, "map");
    a.subi(t0, 1);
    a.store(t0, SCAN);
    entry(&mut a, CONVERTED, SCAN, t1, t0);
    a.load_le(t2, t1, t0, 4);
    a.store(t2, SCAN_CODE);
    prop(&mut a, CASED, SCAN_CODE);
    a.bri(Cond::Ne, ret, 0, "after");
    prop(&mut a, IGNORABLE, SCAN_CODE);
    a.bri(Cond::Ne, ret, 0, "previous_scan");
    a.jmp("map");

    a.note("-- and no cased codepoint follows the case-ignorable ones after it? --");
    a.label("after");
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, SCAN);
    a.label("after_scan");
    a.load(t0, SCAN);
    a.load(t1, COUNT);
    a.br(Cond::Hs, t0, t1, "rest");
    entry(&mut a, CHUNK, SCAN, t1, t0);
    a.load_le(t2, t1, t0, 4);
    a.store(t2, SCAN_CODE);
    a.shr(t0, 2);
    a.addi(t0, 1);
    a.store(t0, SCAN);
    prop(&mut a, IGNORABLE, SCAN_CODE);
    a.bri(Cond::Ne, ret, 0, "after_scan");
    prop(&mut a, CASED, SCAN_CODE);
    a.bri(Cond::Ne, ret, 0, "map");
    a.jmp("final_sigma");
    a.note("-- past the batch a cased codepoint ends the scan even when it is ignorable --");
    a.label("rest");
    a.load(t0, CUR);
    a.store(t0, SCAN);
    a.label("rest_scan");
    a.load(t0, SCAN);
    a.load(t1, END);
    a.br(Cond::Hs, t0, t1, "final_sigma");
    a.load(first, SCAN);
    a.load(second, END);
    a.call("__rt_mb_utf8_next");
    a.mov(t0, ret);
    a.shr(t0, 32);
    a.load(t1, SCAN);
    a.add(t1, t0);
    a.store(t1, SCAN);
    a.mov(t0, ret);
    a.shl(t0, 32);
    a.shr(t0, 32);
    a.store(t0, SCAN_CODE);
    prop(&mut a, CASED, SCAN_CODE);
    a.bri(Cond::Ne, ret, 0, "map");
    prop(&mut a, IGNORABLE, SCAN_CODE);
    a.bri(Cond::Ne, ret, 0, "rest_scan");
    a.label("final_sigma");
    a.li(t2, 0x3C2);
    push(&mut a, t2, t0, t1);
    a.jmp("mapped");

    a.note("-- map through the table of the operation --");
    a.label("map");
    let (simple, out) = (a.arg(2), a.arg(3));
    entry(&mut a, CONVERTED, OUT_COUNT, t0, t1);
    a.add(t0, t1);
    a.mov(out, t0);
    a.load(t1, OP);
    for (operation, table) in [(0, UPPER), (1, LOWER), (2, TITLE)] {
        let other = a.fresh("table");
        a.branch_const(Cond::Ne, t1, operation, &other);
        a.symbol(first, table);
        a.jmp("table_ready");
        a.bind(&other);
    }
    a.symbol(first, FOLD);
    a.label("table_ready");
    a.load(second, CODE);
    a.load(simple, SIMPLE);
    a.call("__rt_mb_case_map");
    a.load(t0, OUT_COUNT);
    a.add(t0, ret);
    a.store(t0, OUT_COUNT);

    a.label("mapped");
    a.note("-- title case: a codepoint that is not case-ignorable opens or continues a word --");
    a.load(t0, BASE_OP);
    a.bri(Cond::Ne, t0, 2, "next");
    prop(&mut a, IGNORABLE, CODE);
    a.bri(Cond::Ne, ret, 0, "next");
    prop(&mut a, CASED, CODE);
    a.store(ret, TITLE_LOWER);
    a.label("next");
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, INDEX);
    a.jmp("convert");

    a.note("-- encode the converted batch as UTF-8 --");
    a.label("encode");
    a.load(t0, OUT_COUNT);
    a.store(t0, PREV_LEN);
    a.area(t0, CONVERTED);
    a.li(t1, 0);
    a.load(t3, DEST);
    a.load(t4, OUT);
    let bytes = [t2, t3, t4, t5];
    a.label("encode_next");
    a.load(t5, OUT_COUNT);
    a.br(Cond::Hs, t1, t5, "encoded");
    a.mov(t5, t1);
    a.shl(t5, 2);
    a.load_le(t2, t0, t5, 4);
    a.addi(t1, 1);
    a.li(t5, 0x10FFFF);
    a.br(Cond::Hi, t2, t5, "encode_bad");
    a.bri(Cond::Lo, t2, 0x80, "encode_one");
    a.bri(Cond::Lo, t2, 0x800, "encode_two");
    a.li(t5, 0x10000);
    a.br(Cond::Lo, t2, t5, "encode_three");
    put(&mut a, bytes, 18, 0xF0, true);
    put(&mut a, bytes, 12, 0x80, false);
    put(&mut a, bytes, 6, 0x80, false);
    put(&mut a, bytes, 0, 0x80, false);
    a.jmp("encode_next");
    a.label("encode_three");
    put(&mut a, bytes, 12, 0xE0, true);
    put(&mut a, bytes, 6, 0x80, false);
    put(&mut a, bytes, 0, 0x80, false);
    a.jmp("encode_next");
    a.label("encode_two");
    put(&mut a, bytes, 6, 0xC0, true);
    put(&mut a, bytes, 0, 0x80, false);
    a.jmp("encode_next");
    a.label("encode_bad");
    a.load(t2, BAD);
    a.label("encode_one");
    put(&mut a, bytes, 0, 0, true);
    a.jmp("encode_next");
    a.label("encoded");
    a.store(t4, OUT);
    a.jmp("batch");

    a.label("pass_done");
    a.load(t0, WRITING);
    a.bri(Cond::Ne, t0, 0, "finish");
    a.li(t0, 1);
    a.store(t0, WRITING);
    a.load(ret, OUT);
    a.call("__rt_str_new_owned");
    a.store(ret, DEST);
    a.jmp("pass");
    a.label("finish");
    a.load(t0, LEN_OUT);
    a.load(t1, OUT);
    a.store_word(t1, t0, 0);
    a.load(ret, DEST);
    abi::emit_frame_restore(a.e, CASE_FRAME);
    abi::emit_return(a.e);
}

/// Advances `pos` over `count` characters of the `len` bytes at `base` by the width of each
/// lead byte, as PHP does: the last step may pass the end. Jumps to `fail` when a step
/// starts at or past the end. `count` is consumed and `byte` is scratch.
fn advance(a: &mut Asm<'_>, [pos, count, base, len, byte]: [&str; 5], fail: &str) {
    let step = a.fresh("advance");
    let counted = a.fresh("advance_counted");
    let done = a.fresh("advanced");
    a.bind(&step);
    a.branch_const(Cond::Eq, count, 0, &done);
    a.branch(Cond::Hs, pos, len, fail);
    a.ldrb(byte, base, pos);
    a.addi(pos, 1);
    a.branch_const(Cond::Lo, byte, 0xC2, &counted);
    a.branch_const(Cond::Hi, byte, 0xF4, &counted);
    a.addi(pos, 1);
    a.branch_const(Cond::Lo, byte, 0xE0, &counted);
    a.addi(pos, 1);
    a.branch_const(Cond::Lo, byte, 0xF0, &counted);
    a.addi(pos, 1);
    a.bind(&counted);
    a.subi(count, 1);
    abi::emit_jump(a.e, &step);
    a.bind(&done);
}

/// Counts in `count` the bytes of the `len` bytes at `base` that are not UTF-8 continuation
/// bytes, which is how PHP counts characters here. `index` and `byte` are scratch.
fn count_starts(a: &mut Asm<'_>, [count, base, len, index, byte]: [&str; 5]) {
    let scan = a.fresh("starts");
    let start = a.fresh("start");
    let done = a.fresh("starts_done");
    a.li(count, 0);
    a.li(index, 0);
    a.bind(&scan);
    a.branch(Cond::Hs, index, len, &done);
    a.ldrb(byte, base, index);
    a.addi(index, 1);
    a.branch_const(Cond::Lo, byte, 0x80, &start);
    a.branch_const(Cond::Ls, byte, 0xBF, &scan);
    a.bind(&start);
    a.addi(count, 1);
    abi::emit_jump(a.e, &scan);
    a.bind(&done);
}

/// Folds the string in two frame slots with simple case folding, marking invalid input
/// with `0xFF`, and stores the owned result and its length in two other slots.
fn fold(a: &mut Asm<'_>, [source, source_len, folded, folded_len]: [usize; 4]) {
    let arguments = [a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4)];
    let ret = a.ret;
    a.load(arguments[0], source);
    a.load(arguments[1], source_len);
    a.li(arguments[2], MODE_FOLD_SIMPLE);
    a.li(arguments[3], 0xFF);
    a.area(arguments[4], folded_len);
    a.call("__rt_mb_case_utf8");
    a.store(ret, folded);
}

/// Jumps to the helper-local label `hit` when the folded needle occurs at byte `AT` of the
/// folded haystack; falls through otherwise.
fn compare(a: &mut Asm<'_>, hit: &str) {
    let [window, key, key_len, index, left, right] = a.t;
    let scan = a.fresh("compare");
    let differ = a.fresh("differ");
    let hit = a.local(hit);
    a.load(window, FOLDED);
    a.load(index, AT);
    a.add(window, index);
    a.load(key, KEY);
    a.load(key_len, KEY_LEN);
    a.li(index, 0);
    a.bind(&scan);
    a.branch(Cond::Hs, index, key_len, &hit);
    a.ldrb(left, window, index);
    a.ldrb(right, key, index);
    a.branch(Cond::Ne, left, right, &differ);
    a.addi(index, 1);
    abi::emit_jump(a.e, &scan);
    a.bind(&differ);
}

/// Emits `__rt_mb_stripos_utf8(haystack, len, needle, len, offset, reverse)`.
fn emit_stripos(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mb_stripos_utf8 ---");
    emitter.label_global("__rt_mb_stripos_utf8");
    abi::emit_frame_prologue(emitter, SEARCH_FRAME);
    let mut a = Asm::new(emitter, "__rt_mb_stripos_utf8");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    for (index, slot) in [HAYSTACK, HAYSTACK_LEN, NEEDLE, NEEDLE_LEN, OFFSET, REVERSE]
        .into_iter()
        .enumerate()
    {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.note("-- simple folding keeps one codepoint per codepoint, so offsets carry over --");
    fold(&mut a, [HAYSTACK, HAYSTACK_LEN, FOLDED, FOLDED_LEN]);
    fold(&mut a, [NEEDLE, NEEDLE_LEN, KEY, KEY_LEN]);
    a.li(t0, MB_STRIPOS_BAD_OFFSET);
    a.store(t0, RESULT);
    let fail = a.local("done");

    a.note("-- resolve the character offset to a byte position --");
    a.load(t0, OFFSET);
    a.load(t1, FOLDED);
    a.load(t2, FOLDED_LEN);
    a.bri(Cond::Lt, t0, 0, "from_end");
    a.li(t3, 0);
    advance(&mut a, [t3, t0, t1, t2, t4], &fail);
    a.jmp("positioned");
    a.label("from_end");
    a.li(t4, 0);
    a.sub(t4, t0);
    a.mov(t0, t4);
    a.mov(t3, t2);
    a.label("back");
    a.bri(Cond::Eq, t0, 0, "positioned");
    a.bri(Cond::Eq, t3, 0, "done");
    a.subi(t3, 1);
    a.ldrb(t4, t1, t3);
    a.bri(Cond::Lo, t4, 0x80, "back_start");
    a.bri(Cond::Ls, t4, 0xBF, "back");
    a.label("back_start");
    a.subi(t0, 1);
    a.jmp("back");
    a.label("positioned");
    a.store(t3, START);
    a.store(t2, STOP);

    a.note("-- a reverse search with a negative offset ends one needle past that position --");
    a.load(t0, REVERSE);
    a.bri(Cond::Eq, t0, 0, "window");
    a.load(t0, OFFSET);
    a.bri(Cond::Ge, t0, 0, "window");
    a.load(t1, KEY);
    a.load(t2, KEY_LEN);
    count_starts(&mut a, [t0, t1, t2, t4, t5]);
    a.load(t1, FOLDED);
    a.load(t2, FOLDED_LEN);
    a.load(t3, START);
    let whole = a.local("window_whole");
    advance(&mut a, [t3, t0, t1, t2, t4], &whole);
    a.br(Cond::Ls, t3, t2, "window_end");
    a.label("window_whole");
    a.mov(t3, t2);
    a.label("window_end");
    a.store(t3, STOP);
    a.li(t0, 0);
    a.store(t0, START);

    a.label("window");
    a.load(t0, KEY_LEN);
    a.bri(Cond::Ne, t0, 0, "search");
    a.note("-- an empty needle is found where the search starts --");
    a.load(t1, START);
    a.load(t2, REVERSE);
    a.bri(Cond::Eq, t2, 0, "found");
    a.load(t1, STOP);
    a.jmp("found");

    a.label("search");
    a.load(t1, START);
    a.load(t2, STOP);
    a.br(Cond::Hi, t1, t2, "missing");
    a.mov(t3, t2);
    a.sub(t3, t1);
    a.br(Cond::Hi, t0, t3, "missing");
    a.sub(t2, t0);
    a.store(t2, LIMIT);
    a.load(t3, REVERSE);
    a.bri(Cond::Ne, t3, 0, "last");
    a.store(t1, AT);
    a.label("forward");
    a.load(t0, AT);
    a.load(t1, LIMIT);
    a.br(Cond::Hi, t0, t1, "missing");
    compare(&mut a, "hit");
    a.load(t0, AT);
    a.addi(t0, 1);
    a.store(t0, AT);
    a.jmp("forward");
    a.label("last");
    a.store(t2, AT);
    a.label("backward");
    compare(&mut a, "hit");
    a.load(t0, AT);
    a.load(t1, START);
    a.br(Cond::Ls, t0, t1, "missing");
    a.subi(t0, 1);
    a.store(t0, AT);
    a.jmp("backward");

    a.label("hit");
    a.load(t1, AT);
    a.note("-- the answer counts characters; a position past the end counts its excess --");
    a.label("found");
    a.load(t2, FOLDED_LEN);
    a.li(t3, 0);
    a.br(Cond::Ls, t1, t2, "count");
    a.mov(t3, t1);
    a.sub(t3, t2);
    a.mov(t1, t2);
    a.label("count");
    a.load(t2, FOLDED);
    count_starts(&mut a, [t0, t2, t1, t4, t5]);
    a.add(t0, t3);
    a.store(t0, RESULT);
    a.jmp("done");
    a.label("missing");
    a.li(t0, MB_STRIPOS_MISSING);
    a.store(t0, RESULT);
    a.label("done");
    a.load(ret, FOLDED);
    elephc_memoir::buffers::owned_bytes::emit_release_safe_result(a.e);
    a.load(ret, KEY);
    elephc_memoir::buffers::owned_bytes::emit_release_safe_result(a.e);
    a.load(ret, RESULT);
    abi::emit_frame_restore(a.e, SEARCH_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::mb_case_tables;

    /// Marks a compact record whose value is a side-table index, as the generator packs it.
    const SPECIAL: u32 = 0x8000_0000;

    /// Reads one of the mbstring crate's Unicode tables as little-endian words.
    fn bridge_table(name: &str) -> Vec<u32> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("crates/elephc-mbstring/src/unicode/data")
            .join(format!("{name}.bin"));
        let raw = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert_eq!(raw.len() % 4, 0, "{name}: whole words");
        raw.chunks(4).map(|word| u32::from_le_bytes(word.try_into().unwrap())).collect()
    }

    /// Repacks a bridge case table the way `generate_runtime_case_tables.py` does.
    fn packed_case_table(bridge: &[u32]) -> Vec<u32> {
        let (mut records, mut side) = (Vec::new(), Vec::new());
        for record in bridge.chunks(6) {
            let (code, simple, count) = (record[0], record[1], record[2] as usize);
            let full = &record[3..3 + count];
            if full == [simple] {
                records.extend([code, simple]);
            } else {
                records.extend([code, SPECIAL | (side.len() / 4) as u32]);
                side.push(simple);
                side.extend((0..3).map(|index| full.get(index).copied().unwrap_or(0)));
            }
        }
        let mut packed = vec![(records.len() / 2) as u32, 0];
        packed.extend(records);
        packed.extend(side);
        packed
    }

    /// The runtime's compact tables are derived data: they must be exactly what the
    /// generator makes of the mbstring crate's tables, so a Unicode update that reruns only
    /// `generate_unicode.py` cannot leave the native helpers on the previous version.
    #[test]
    fn runtime_case_tables_match_the_mbstring_tables() {
        for (symbol, table) in mb_case_tables() {
            let name = symbol.trim_start_matches("_mb_case_");
            let actual: Vec<u32> = table.chunks(4)
                .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
                .collect();
            let expected = match name {
                "cased" | "ignorable" => {
                    let file = if name == "cased" { "cased" } else { "case_ignorable" };
                    let bridge = bridge_table(file);
                    let mut packed = vec![(bridge.len() / 2) as u32, 0];
                    packed.extend(bridge);
                    packed
                }
                _ => packed_case_table(&bridge_table(name)),
            };
            assert!(actual == expected,
                "{symbol} is stale: run scripts/mbstring/generate_runtime_case_tables.py");
        }
    }

    /// The helpers binary-search these tables, so sources and range starts must ascend.
    #[test]
    fn runtime_case_tables_are_sorted_for_binary_search() {
        for (symbol, table) in mb_case_tables() {
            let words: Vec<u32> = table.chunks(4)
                .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
                .collect();
            let keys: Vec<u32> = words[2..2 + 2 * words[0] as usize].chunks(2).map(|pair| pair[0]).collect();
            assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{symbol}: unsorted keys");
        }
    }
}
