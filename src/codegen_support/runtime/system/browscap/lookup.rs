//! Purpose:
//! Emits `__rt_get_browser(agent, length, given, return_array)`, php-src's
//! `PHP_FUNCTION(get_browser)`: finds the section that describes a user agent and returns its
//! capabilities with its parents', as a `stdClass` or an array.
//!
//! Called from:
//! - The lowering of `get_browser()` (`crate::codegen::lower_inst::builtins::get_browser`).
//!
//! Key details:
//! - The answer is a boxed `Mixed` the caller owns: the object, the array or `false`.
//! - An empty `browscap` directive warns first; a missing agent then reads the
//!   `HTTP_USER_AGENT` captured at startup, warning when there was none. Under `--web` it is
//!   the current request's last `User-Agent` header (any spelling that `$_SERVER` files as
//!   `HTTP_USER_AGENT`), read through the bridge accessors published in `HEADERS`.
//! - The agent is lowercased. A section named exactly like it wins; otherwise the first
//!   section equal to it case aside, else the wildcard match (`*` any run, `?` one byte) with
//!   the most literal bytes, the first one on a tie, else the section
//!   `Default Browser Capability Settings`, else `false`. php-src's prefix, length and
//!   substring filters only skip sections that cannot match, so they are left out.
//! - The keys are `browser_name_regex`, `browser_name_pattern`, `parent` when there is one,
//!   then the section's pairs and each parent's in turn, a key already present keeping its
//!   value. Keys are kept as strings, never turned into integers, as `zend_hash_add()` does.
//! - A parent is found by its exact name; a chain that loops never ends, as in php-src.
//! - Every value is a boxed string cell (tag 7) in a hash of boxed values, the shape
//!   `json_decode()` gives a `stdClass`, so property reads, copies and releases treat the answer
//!   as any other object or array of mixed values.

use super::*;
use crate::codegen_support::abi;
use crate::codegen_support::runtime::portable::{Asm, Cond};

/// The entry point.
pub(crate) const GET_BROWSER: &str = "__rt_get_browser";
/// `[count, name, value]`: the `--web` bridge's request header accessors, published by the
/// process entry; zero in every other program.
pub(crate) const HEADERS: &str = "_browscap_headers";
/// Answers the value of the current request's last `User-Agent` header as a C string, or null.
pub(super) const REQUEST_AGENT: &str = "__rt_browscap_request_agent";
/// `(pattern, pattern_length, agent, agent_length)`: php-src's
/// `browscap_match_string_wildcard()` over a lowercased pattern.
const GLOB: &str = "__rt_browscap_glob";
/// `(hash, record)`: adds the record's pairs whose keys the hash lacks; answers the hash.
const ADD_PAIRS: &str = "__rt_browscap_add_pairs";

/// The value type of a hash of boxed values.
const HASH_VALUE_MIXED: i64 = 7;
/// Runtime value tags.
const TAG_STRING: i64 = 1;
const TAG_BOOL: i64 = 3;
const TAG_HASH: i64 = 5;
const TAG_OBJECT: i64 = 6;
const TAG_MIXED: i64 = 7;

/// The bytes of `browscap_convert_pattern()` that gain a backslash before them.
const ESCAPED: [u8; 6] = [b'.', b'\\', b'(', b')', b'~', b'+'];

/// Emits the lookup and its helpers.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_glob(emitter);
    emit_add_pairs(emitter);
    emit_request_agent(emitter);
    emit_get_browser(emitter);
}

/// Emits `__rt_browscap_glob(pattern, pattern_length, agent, agent_length)`.
fn emit_glob(emitter: &mut Emitter) {
    const PATTERN_LEN: usize = 8;
    const AGENT_LEN: usize = 16;
    const RESTART: usize = 24;
    const RESUME: usize = 32;
    const FRAME: usize = 48;
    emitter.blank();
    emitter.comment("--- runtime: browscap wildcard match ---");
    emitter.label_global(GLOB);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, GLOB);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.store(a.arg(1), PATTERN_LEN);
    a.store(a.arg(3), AGENT_LEN);
    let (pattern, agent) = (a.arg(0), a.arg(2));
    a.mov(t0, pattern);
    a.mov(t1, agent);
    a.note("-- t2: pattern position, t3: agent position; no wildcard to go back to yet --");
    a.li(t2, 0);
    a.li(t3, 0);
    a.li(ret, -1);
    a.store(ret, RESTART);
    a.label("loop");
    a.load(ret, AGENT_LEN);
    a.br(Cond::Hs, t3, ret, "tail");
    a.note("-- the end of the pattern matches no byte --");
    a.load(ret, PATTERN_LEN);
    a.br(Cond::Hs, t2, ret, "mismatch");
    a.ldrb(t4, t0, t2);
    a.bri(Cond::Ne, t4, b'*' as i64, "byte");
    a.note("-- a run of * collapses; at the end of the pattern it matches the rest --");
    a.addi(t2, 1);
    a.label("collapse");
    a.load(ret, PATTERN_LEN);
    a.br(Cond::Hs, t2, ret, "matched");
    a.ldrb(t4, t0, t2);
    a.bri(Cond::Ne, t4, b'*' as i64, "collapsed");
    a.addi(t2, 1);
    a.jmp("collapse");
    a.label("collapsed");
    a.note("-- before a literal byte, jump to its next occurrence in the agent --");
    a.bri(Cond::Eq, t4, b'?' as i64, "remember");
    a.label("skip");
    a.load(ret, AGENT_LEN);
    a.br(Cond::Hs, t3, ret, "remember");
    a.ldrb(t5, t1, t3);
    a.br(Cond::Eq, t5, t4, "remember");
    a.addi(t3, 1);
    a.jmp("skip");
    a.label("remember");
    a.store(t2, RESTART);
    a.store(t3, RESUME);
    a.jmp("loop");
    a.label("byte");
    a.ldrb(t5, t1, t3);
    a.br(Cond::Eq, t4, t5, "advance");
    a.bri(Cond::Ne, t4, b'?' as i64, "mismatch");
    a.label("advance");
    a.addi(t2, 1);
    a.addi(t3, 1);
    a.load(ret, PATTERN_LEN);
    a.br(Cond::Lo, t2, ret, "loop");
    a.note("-- the pattern is used up: a match only at the end of the agent --");
    a.load(ret, AGENT_LEN);
    a.br(Cond::Hs, t3, ret, "matched");
    a.label("mismatch");
    a.note("-- go back to the last *, which now swallows one more byte --");
    a.load(ret, RESTART);
    a.bri(Cond::Lt, ret, 0, "failed");
    a.mov(t2, ret);
    a.load(t3, RESUME);
    a.addi(t3, 1);
    a.store(t3, RESUME);
    a.jmp("loop");
    a.label("tail");
    a.note("-- the agent is used up: only * may remain --");
    a.load(ret, PATTERN_LEN);
    a.label("tail_loop");
    a.br(Cond::Hs, t2, ret, "matched");
    a.ldrb(t4, t0, t2);
    a.bri(Cond::Ne, t4, b'*' as i64, "failed");
    a.addi(t2, 1);
    a.jmp("tail_loop");
    a.label("matched");
    a.li(ret, 1);
    a.jmp("done");
    a.label("failed");
    a.li(ret, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_request_agent()`: walks the request headers through the `--web`
/// bridge's accessors and answers the value of the last one whose name the web prelude files as
/// `HTTP_USER_AGENT` (`-` read as `_`, case aside), or null when the request has none.
fn emit_request_agent(emitter: &mut Emitter) {
    const COUNT: usize = 8;
    const INDEX: usize = 16;
    const FOUND: usize = 24;
    const FRAME: usize = 48;
    emitter.blank();
    emitter.comment("--- runtime: browscap request user agent ---");
    emitter.label_global(REQUEST_AGENT);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, REQUEST_AGENT);
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    a.li(t0, 0);
    a.store(t0, FOUND);
    a.store(t0, INDEX);
    a.symbol(t0, HEADERS);
    a.load_word(t0, t0, 0);
    abi::emit_call_reg(a.e, t0);
    a.store(ret, COUNT);
    a.label("loop");
    a.load(t0, INDEX);
    a.load(t1, COUNT);
    a.br(Cond::Ge, t0, t1, "done");
    let index = a.arg(0);
    a.mov(index, t0);
    a.symbol(t0, HEADERS);
    a.load_word(t0, t0, 8);
    abi::emit_call_reg(a.e, t0);
    a.note("-- the name, `-` as `_` and folded, against user_agent and its NUL --");
    a.symbol(t3, "_browscap_header_name");
    a.li(t1, 0);
    a.label("compare");
    a.ldrb(t2, ret, t1);
    a.bri(Cond::Ne, t2, b'-' as i64, "fold");
    a.li(t2, b'_' as i64);
    a.label("fold");
    fold_ascii(&mut a, t2, t4);
    a.ldrb(t4, t3, t1);
    a.br(Cond::Ne, t2, t4, "next");
    a.bri(Cond::Eq, t4, 0, "matched");
    a.addi(t1, 1);
    a.jmp("compare");
    a.label("matched");
    let index = a.arg(0);
    a.load(index, INDEX);
    a.symbol(t0, HEADERS);
    a.load_word(t0, t0, 16);
    abi::emit_call_reg(a.e, t0);
    a.store(ret, FOUND);
    a.label("next");
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, INDEX);
    a.jmp("loop");
    a.label("done");
    a.load(ret, FOUND);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_add_pairs(hash, record)`.
fn emit_add_pairs(emitter: &mut Emitter) {
    const HASH: usize = 8;
    const RECORD: usize = 16;
    const INDEX: usize = 24;
    const END: usize = 32;
    const PAIR: usize = 40;
    const VALUE: usize = 48;
    const FRAME: usize = 64;
    emitter.blank();
    emitter.comment("--- runtime: browscap pairs into the result ---");
    emitter.label_global(ADD_PAIRS);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, ADD_PAIRS);
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.store(a.arg(0), HASH);
    a.store(a.arg(1), RECORD);
    a.load(t0, RECORD);
    a.load_word(t1, t0, E_KV_START);
    a.store(t1, INDEX);
    a.load_word(t1, t0, E_KV_END);
    a.store(t1, END);
    a.label("loop");
    a.load(t0, INDEX);
    a.load(t1, END);
    a.br(Cond::Hs, t0, t1, "done");
    load_table(&mut a, t2);
    a.load_word(t2, t2, T_KVS);
    a.shl(t0, KV_SHIFT);
    a.add(t0, t2);
    a.store(t0, PAIR);
    a.note("-- zend_hash_add(): a key already there keeps its value --");
    let (table, key, key_len) = (a.arg(0), a.arg(1), a.arg(2));
    a.load_word(key_len, t0, KV_KEY_LEN);
    a.load_word(key, t0, KV_KEY);
    a.load(table, HASH);
    a.call("__rt_hash_get");
    a.bri(Cond::Ne, ret, 0, "next");
    a.load(t0, PAIR);
    let [tag, low, high] = a.boxed;
    a.load_word(high, t0, KV_VALUE_LEN);
    a.load_word(low, t0, KV_VALUE);
    a.li(tag, TAG_STRING);
    a.call("__rt_mixed_from_value");
    a.store(ret, VALUE);
    a.load(t2, PAIR);
    let (table, key, key_len, low, high, tag) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    a.load_word(key, t2, KV_KEY);
    a.load_word(key_len, t2, KV_KEY_LEN);
    a.load(table, HASH);
    a.load(low, VALUE);
    a.li(high, 0);
    a.li(tag, TAG_MIXED);
    a.call("__rt_hash_set");
    a.store(ret, HASH);
    a.label("next");
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, INDEX);
    a.jmp("loop");
    a.label("done");
    a.load(ret, HASH);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

// The frame of `__rt_get_browser`.
const AGENT: usize = 8;
const AGENT_LEN: usize = 16;
const GIVEN: usize = 24;
const RETURN_ARRAY: usize = 32;
const LOWER: usize = 40;
const BEST: usize = 48;
const BEST_LITERALS: usize = 56;
const INDEX: usize = 64;
const HASH: usize = 72;
const RECORD: usize = 80;
const CONTAINER: usize = 88;
const BOX: usize = 96;
const BUFFER: usize = 104;
const VALUE: usize = 112;
const VALUE_LEN: usize = 120;
const FRAME: usize = 144;

/// Boxes a copy of the string at `VALUE` / `VALUE_LEN` and sets it in the result under the fixed
/// key `key`.
fn set_boxed(a: &mut Asm<'_>, key: &str, key_length: usize) {
    let ret = a.ret;
    let [tag, low, high] = a.boxed;
    a.load(high, VALUE_LEN);
    a.load(low, VALUE);
    a.li(tag, TAG_STRING);
    a.call("__rt_mixed_from_value");
    a.store(ret, VALUE);
    let (table, key_pointer, key_len, low, high, tag) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    a.load(low, VALUE);
    a.li(high, 0);
    a.li(tag, TAG_MIXED);
    a.symbol(key_pointer, key);
    a.li(key_len, key_length as i64);
    a.load(table, HASH);
    a.call("__rt_hash_set");
    a.store(ret, HASH);
}

/// Sends a complete `Warning: get_browser(): ...` line and answers false.
fn warn(a: &mut Asm<'_>, symbol: &str) {
    let [pointer, length] = a.message;
    a.symbol(pointer, symbol);
    a.li(length, text_len(symbol) as i64);
    a.call("__rt_diag_warning");
    a.jmp("false");
}

/// Emits `__rt_get_browser(agent, length, given, return_array)`.
fn emit_get_browser(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: get_browser ---");
    emitter.label_global(GET_BROWSER);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, GET_BROWSER);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.store(a.arg(0), AGENT);
    a.store(a.arg(1), AGENT_LEN);
    a.store(a.arg(2), GIVEN);
    a.store(a.arg(3), RETURN_ARRAY);
    load_table(&mut a, t0);
    a.bri(Cond::Ne, t0, 0, "loaded");
    warn(&mut a, "_browscap_not_set");
    a.label("loaded");
    a.load(t0, GIVEN);
    a.bri(Cond::Ne, t0, 0, "agent");
    a.note("-- no agent under --web: the request's User-Agent header --");
    a.symbol(t0, HEADERS);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Eq, t0, 0, "startup_agent");
    a.call(REQUEST_AGENT);
    a.bri(Cond::Eq, ret, 0, "no_agent");
    a.store(ret, AGENT);
    a.li(t1, 0);
    a.label("measure");
    a.ldrb(t2, ret, t1);
    a.bri(Cond::Eq, t2, 0, "measured");
    a.addi(t1, 1);
    a.jmp("measure");
    a.label("measured");
    a.store(t1, AGENT_LEN);
    a.jmp("agent");
    a.label("startup_agent");
    a.note("-- no agent: $_SERVER['HTTP_USER_AGENT'] as the process started --");
    a.symbol(t0, STATE);
    a.load_word(t1, t0, S_AGENT_SET);
    a.bri(Cond::Ne, t1, 0, "server_agent");
    a.label("no_agent");
    warn(&mut a, "_browscap_no_agent");
    a.label("server_agent");
    a.symbol(t0, STATE);
    a.load_word(t1, t0, S_AGENT);
    a.store(t1, AGENT);
    a.load_word(t1, t0, S_AGENT_LEN);
    a.store(t1, AGENT_LEN);

    a.label("agent");
    let (pointer, length, fold) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(pointer, AGENT);
    a.load(length, AGENT_LEN);
    a.li(fold, 1);
    a.call(table::COPY);
    a.store(ret, LOWER);
    a.note("-- a section named exactly like the lowercased agent --");
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.load(pointer, LOWER);
    a.load(length, AGENT_LEN);
    a.call(table::FIND);
    a.bri(Cond::Ge, ret, 0, "found");

    a.note("-- every section in order: equal case aside wins, else the best wildcard match --");
    a.li(t0, -1);
    a.store(t0, BEST);
    a.li(t0, 0);
    a.store(t0, BEST_LITERALS);
    a.store(t0, INDEX);
    a.label("scan");
    load_table(&mut a, t0);
    a.load(t1, INDEX);
    a.load_word(t2, t0, T_COUNT);
    a.br(Cond::Hs, t1, t2, "scanned");
    a.load_word(t2, t0, T_ENTRIES);
    a.shl(t1, E_SHIFT);
    a.add(t1, t2);
    a.store(t1, RECORD);
    a.load_word(t2, t1, E_LEN);
    a.load(t3, AGENT_LEN);
    a.br(Cond::Ne, t2, t3, "glob");
    let (left, right, count, fold) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.load_word(left, t1, E_LOWER);
    a.load(right, LOWER);
    a.load(count, AGENT_LEN);
    a.li(fold, 0);
    a.call(table::SAME);
    a.bri(Cond::Eq, ret, 0, "glob");
    a.load(ret, INDEX);
    a.jmp("found");
    a.label("glob");
    a.load(t1, RECORD);
    let (pattern, pattern_len, agent, agent_len) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.load_word(pattern_len, t1, E_LEN);
    a.load_word(pattern, t1, E_LOWER);
    a.load(agent, LOWER);
    a.load(agent_len, AGENT_LEN);
    a.call(GLOB);
    a.bri(Cond::Eq, ret, 0, "scan_next");
    a.note("-- the match replacing the fewest bytes: the most non-wildcard bytes --");
    a.load(t1, RECORD);
    a.load_word(t2, t1, E_PATTERN);
    a.load_word(t3, t1, E_LEN);
    a.li(t4, 0);
    a.li(t5, 0);
    a.label("count");
    a.br(Cond::Hs, t4, t3, "counted");
    a.ldrb(t1, t2, t4);
    a.addi(t4, 1);
    a.bri(Cond::Eq, t1, b'*' as i64, "count");
    a.bri(Cond::Eq, t1, b'?' as i64, "count");
    a.addi(t5, 1);
    a.jmp("count");
    a.label("counted");
    a.load(t0, BEST);
    a.bri(Cond::Lt, t0, 0, "take");
    a.load(t1, BEST_LITERALS);
    a.br(Cond::Hs, t1, t5, "scan_next");
    a.label("take");
    a.load(t0, INDEX);
    a.store(t0, BEST);
    a.store(t5, BEST_LITERALS);
    a.label("scan_next");
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, INDEX);
    a.jmp("scan");
    a.label("scanned");
    a.load(ret, BEST);
    a.bri(Cond::Ge, ret, 0, "found");
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.symbol(pointer, "_browscap_default");
    a.li(length, text_len("_browscap_default") as i64);
    a.call(table::FIND);
    a.bri(Cond::Ge, ret, 0, "found");
    let lower = a.arg(0);
    a.load(lower, LOWER);
    a.e.bl_c("free");
    a.jmp("false");

    a.label("found");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_ENTRIES);
    a.shl(ret, E_SHIFT);
    a.add(ret, t1);
    a.store(ret, RECORD);
    let lower = a.arg(0);
    a.load(lower, LOWER);
    a.e.bl_c("free");
    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 8);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, HASH);

    a.note("-- browser_name_regex: ~^pattern$~, wildcards as regex, metacharacters escaped --");
    a.load(t0, RECORD);
    let size = a.arg(0);
    a.load_word(size, t0, E_LEN);
    a.shl(size, 1);
    a.addi(size, 4);
    a.call(table::ALLOC);
    a.store(ret, BUFFER);
    a.load(t0, BUFFER);
    a.load(t3, RECORD);
    a.load_word(t2, t3, E_PATTERN);
    a.load_word(t3, t3, E_LEN);
    a.li(t1, 0);
    a.li(t4, 0);
    for byte in [b'~', b'^'] {
        a.li(t5, byte as i64);
        a.strb(t5, t0, t1);
        a.addi(t1, 1);
    }
    a.label("regex");
    a.br(Cond::Hs, t4, t3, "regex_end");
    a.ldrb(t5, t2, t4);
    a.addi(t4, 1);
    a.bri(Cond::Ne, t5, b'?' as i64, "regex_star");
    a.li(t5, b'.' as i64);
    a.jmp("regex_byte");
    a.label("regex_star");
    a.bri(Cond::Ne, t5, b'*' as i64, "regex_escape");
    a.li(ret, b'.' as i64);
    a.strb(ret, t0, t1);
    a.addi(t1, 1);
    a.jmp("regex_byte");
    a.label("regex_escape");
    for byte in ESCAPED {
        a.bri(Cond::Eq, t5, byte as i64, "regex_backslash");
    }
    fold_ascii(&mut a, t5, ret);
    a.jmp("regex_byte");
    a.label("regex_backslash");
    a.li(ret, b'\\' as i64);
    a.strb(ret, t0, t1);
    a.addi(t1, 1);
    a.label("regex_byte");
    a.strb(t5, t0, t1);
    a.addi(t1, 1);
    a.jmp("regex");
    a.label("regex_end");
    for byte in [b'$', b'~'] {
        a.li(t5, byte as i64);
        a.strb(t5, t0, t1);
        a.addi(t1, 1);
    }
    a.store(t1, VALUE_LEN);
    a.store(t0, VALUE);
    set_boxed(&mut a, "_browscap_regex_key", text_len("_browscap_regex_key"));
    let buffer = a.arg(0);
    a.load(buffer, BUFFER);
    a.e.bl_c("free");

    a.note("-- browser_name_pattern: the section name as written --");
    a.load(t0, RECORD);
    a.load_word(t1, t0, E_LEN);
    a.store(t1, VALUE_LEN);
    a.load_word(t1, t0, E_PATTERN);
    a.store(t1, VALUE);
    set_boxed(&mut a, "_browscap_pattern_key", text_len("_browscap_pattern_key"));
    a.load(t0, RECORD);
    a.load_word(t1, t0, E_HAS_PARENT);
    a.bri(Cond::Eq, t1, 0, "pairs");
    a.load_word(t1, t0, E_PARENT_LEN);
    a.store(t1, VALUE_LEN);
    a.load_word(t1, t0, E_PARENT);
    a.store(t1, VALUE);
    set_boxed(&mut a, "_browscap_parent", text_len("_browscap_parent"));
    a.label("pairs");
    let (table, record) = (a.arg(0), a.arg(1));
    a.load(record, RECORD);
    a.load(table, HASH);
    a.call(ADD_PAIRS);
    a.store(ret, HASH);

    a.note("-- then each parent's pairs, found by exact name --");
    a.label("parents");
    a.load(t0, RECORD);
    a.load_word(t1, t0, E_HAS_PARENT);
    a.bri(Cond::Eq, t1, 0, "built");
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.load_word(length, t0, E_PARENT_LEN);
    a.load_word(pointer, t0, E_PARENT);
    a.call(table::FIND);
    a.bri(Cond::Lt, ret, 0, "built");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_ENTRIES);
    a.shl(ret, E_SHIFT);
    a.add(ret, t1);
    a.store(ret, RECORD);
    let (table, record) = (a.arg(0), a.arg(1));
    a.load(record, RECORD);
    a.load(table, HASH);
    a.call(ADD_PAIRS);
    a.store(ret, HASH);
    a.jmp("parents");

    a.label("built");
    let [tag, low, high] = a.boxed;
    a.load(t0, RETURN_ARRAY);
    a.bri(Cond::Ne, t0, 0, "array");
    a.note("-- a stdClass adopting the properties --");
    let hash = a.arg(0);
    a.load(hash, HASH);
    a.call("__rt_stdclass_from_hash");
    a.store(ret, CONTAINER);
    a.li(high, 0);
    a.load(low, CONTAINER);
    a.li(tag, TAG_OBJECT);
    a.jmp("box");
    a.label("array");
    a.load(t0, HASH);
    a.store(t0, CONTAINER);
    a.li(high, 0);
    a.load(low, CONTAINER);
    a.li(tag, TAG_HASH);
    a.label("box");
    a.note("-- the box holds its own reference; this one is released --");
    a.call("__rt_mixed_from_value");
    a.store(ret, BOX);
    a.load(ret, CONTAINER);
    a.call("__rt_decref_any");
    a.load(ret, BOX);
    a.jmp("done");

    a.label("false");
    let [tag, low, high] = a.boxed;
    a.li(low, 0);
    a.li(high, 0);
    a.li(tag, TAG_BOOL);
    a.call("__rt_mixed_from_value");
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}
