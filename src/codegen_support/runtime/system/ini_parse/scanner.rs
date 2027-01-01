//! Purpose:
//! Emits `__rt_ini_lex`, the scanner of the ini parser: php-src's `Zend/zend_ini_scanner.l`
//! written as hand matchers, one block per scanner state.
//!
//! Called from:
//! - `__rt_ini_parse` (`super::parser`), once per lookahead token.
//!
//! Key details:
//! - re2c takes the longest match among the rules of the current state, and on equal length
//!   the rule written first. Each state block measures its rules in file order and keeps a
//!   rule only when it is strictly longer than the best so far, then runs the winner's action.
//! - php-src defines `YYFILL` as `if (YYCURSOR > YYLIMIT) return 0;` with the check
//!   disabled, so a rule whose loop consumes the terminating byte at `YYLIMIT` (an unclosed
//!   `'...`, a comment with no newline, a run of section, fallback or `$\` value bytes that
//!   reaches the end) ends the input there: the matcher answers "end of file" at once.
//! - The input copy is followed by `PAD` zero bytes, so a matcher may read a few bytes past
//!   `YYLIMIT` without a bound check, as re2c does in php-src's padded buffer.
//! - The token's value goes to the context's `yylval` only for the tokens php-src's
//!   `RETURN_TOKEN` gives one; strings point into the input copy or into the arena.

use super::layout::*;
use super::ops::{self, CTX};
use super::tables::*;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The scanner's symbol.
pub(super) const LEX: &str = "__rt_ini_lex";

// The rules of `zend_ini_scanner.l`, numbered in file order.
const R_SECTION: i64 = 1;
const R_SINGLE_QUOTED: i64 = 2;
const R_SECTION_END: i64 = 3;
const R_LABEL_OFFSET: i64 = 4;
const R_OFFSET_END: i64 = 5;
const R_DOLLAR_CURLY: i64 = 6;
const R_FALLBACK: i64 = 7;
const R_VARNAME: i64 = 8;
const R_VAR_END: i64 = 9;
const R_TRUE: i64 = 10;
const R_FALSE: i64 = 11;
const R_NULL: i64 = 12;
const R_LABEL: i64 = 13;
const R_EQUALS: i64 = 14;
const R_RAW_VALUE: i64 = 15;
const R_SECTION_RAW: i64 = 16;
const R_VALUE_NEWLINE: i64 = 17;
const R_CONSTANT: i64 = 18;
const R_NUMBER: i64 = 19;
const R_TOKEN: i64 = 20;
const R_OPERATOR: i64 = 21;
const R_VALUE_EQUALS: i64 = 22;
const R_VALUE_CHARS: i64 = 23;
const R_FALLBACK_CHARS: i64 = 24;
const R_SECTION_CHARS: i64 = 25;
const R_QUOTE_OPEN: i64 = 26;
const R_QUOTE_CLOSE: i64 = 27;
const R_QUOTED: i64 = 28;
const R_WHITESPACE: i64 = 29;
const R_BLANK: i64 = 30;
const R_NEWLINE: i64 = 31;
const R_COMMENT: i64 = 32;
const R_VALUE_ANY: i64 = 33;
const R_ANY: i64 = 34;

// Frame slots.
/// `yytext`, as an index into the input.
const TEXT: usize = 16;
/// `YYLIMIT`.
const LIMIT: usize = 24;
/// The longest match so far and its rule.
const BEST: usize = 32;
const RULE: usize = 40;
/// The `[ \t]*` run at `TEXT`, which several rules start with.
const WS: usize = 48;
/// The `LABEL_CHAR*` run at `TEXT`.
const LAB: usize = 56;
/// The matched keyword's length and rule.
const KW: usize = 64;
const KW_RULE: usize = 72;
/// Scratch words of the actions.
const S0: usize = 80;
const S1: usize = 88;
const S2: usize = 96;
/// The furthest end a run of value units reached.
const LAST: usize = 104;
const FRAME: usize = 128;

/// The case-insensitive keywords of the boolean and null rules, longest alternative first.
const KEYWORDS: [(&str, i64); 8] = [
    ("true", R_TRUE),
    ("on", R_TRUE),
    ("yes", R_TRUE),
    ("false", R_FALSE),
    ("off", R_FALSE),
    ("none", R_FALSE),
    ("no", R_FALSE),
    ("null", R_NULL),
];

/// Emits `__rt_ini_lex(ctx)`: scans the next token, returns its bison symbol and, for a token
/// with a value, stores the value in the context's `yylval`.
pub(crate) fn emit_ini_lex(emitter: &mut Emitter) {
    assert!(FRAME - 16 >= LAST && FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: ini scanner ---");
    emitter.label_global(LEX);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, LEX);
    let context = a.arg(0);
    a.store(context, CTX);
    emit_restart(&mut a);
    emit_initial(&mut a);
    emit_value(&mut a);
    emit_raw(&mut a);
    emit_section_value(&mut a);
    emit_offset(&mut a);
    emit_section_raw(&mut a);
    emit_var_fallback(&mut a);
    emit_double_quotes(&mut a);
    emit_varname(&mut a);
    emit_dispatch(&mut a);
    emit_simple_actions(&mut a);
    emit_varname_action(&mut a);
    emit_raw_value_action(&mut a);
    emit_quoted_action(&mut a);
    a.label("end");
    let ret = a.ret;
    a.li(ret, SYM_END);
    a.label("out");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Returns `symbol` from the scanner.
fn token(a: &mut Asm<'_>, symbol: i64) {
    let ret = a.ret;
    a.li(ret, symbol);
    a.jmp("out");
}

/// Loads the input pointer into `b` and the token start into `p`.
fn load_input(a: &mut Asm<'_>, b: &str, p: &str) {
    ops::ctx_load(a, b, C_BUF);
    a.load(p, TEXT);
}

/// Loads the class mask of the byte in `byte` into `dst`; `byte` is clobbered.
fn class_of(a: &mut Asm<'_>, dst: &str, byte: &str) {
    a.symbol(dst, CLASS_TABLE);
    a.shl(byte, 1);
    a.load_le(dst, dst, byte, 2);
}

/// Counts the `[ \t]` bytes from the index in `pos` into `out`; `idx` is scratch.
fn ws_run(a: &mut Asm<'_>, b: &str, pos: &str, out: &str, idx: &str) {
    let looped = a.fresh("ws");
    let more = a.fresh("ws_more");
    let done = a.fresh("ws_done");
    a.li(out, 0);
    a.bind(&looped);
    a.mov(idx, pos);
    a.add(idx, out);
    a.ldrb(idx, b, idx);
    a.branch_const(Cond::Eq, idx, b' ' as i64, &more);
    a.branch_const(Cond::Ne, idx, b'\t' as i64, &done);
    a.bind(&more);
    a.addi(out, 1);
    abi::emit_jump(a.e, &looped);
    a.bind(&done);
}

/// Counts the bytes of class `mask` from the index in `pos` into `out`.
fn class_run(a: &mut Asm<'_>, b: &str, pos: &str, out: &str, mask: u16, [idx, cls]: [&str; 2]) {
    let looped = a.fresh("run");
    let done = a.fresh("run_done");
    a.li(out, 0);
    a.bind(&looped);
    a.mov(idx, pos);
    a.add(idx, out);
    a.ldrb(idx, b, idx);
    class_of(a, cls, idx);
    ops::branch_bits_clear(a, cls, mask, &done);
    a.addi(out, 1);
    abi::emit_jump(a.e, &looped);
    a.bind(&done);
}

/// Stores the length of the `NEWLINE` (`\r`, `\n` or `\r\n`) at the index in `pos` into
/// `out`, 0 when there is none.
fn newline_at(a: &mut Asm<'_>, b: &str, pos: &str, out: &str, idx: &str) {
    let one = a.fresh("nl_one");
    let done = a.fresh("nl_done");
    a.li(out, 0);
    a.ldrb(idx, b, pos);
    a.branch_const(Cond::Eq, idx, b'\n' as i64, &one);
    a.branch_const(Cond::Ne, idx, b'\r' as i64, &done);
    a.mov(idx, pos);
    a.addi(idx, 1);
    a.ldrb(idx, b, idx);
    a.li(out, 1);
    a.branch_const(Cond::Ne, idx, b'\n' as i64, &done);
    a.li(out, 2);
    abi::emit_jump(a.e, &done);
    a.bind(&one);
    a.li(out, 1);
    a.bind(&done);
}

/// Loads the byte at `pos + offset` into `dst`.
fn byte_after(a: &mut Asm<'_>, dst: &str, b: &str, pos: &str, offset: u32) {
    a.mov(dst, pos);
    a.addi(dst, offset);
    a.ldrb(dst, b, dst);
}

/// Keeps the match of `len` bytes for `rule` when it is longer than the best so far.
fn offer(a: &mut Asm<'_>, len: &str, rule: i64, scratch: &str) {
    let skip = a.fresh("offer");
    a.load(scratch, BEST);
    a.branch(Cond::Ls, len, scratch, &skip);
    a.store(len, BEST);
    a.li(scratch, rule);
    a.store(scratch, RULE);
    a.bind(&skip);
}

/// Keeps a one-byte match for the catch-all `rule` when nothing matched.
fn offer_any(a: &mut Asm<'_>, rule: i64, scratch: &str) {
    let skip = a.fresh("any");
    a.load(scratch, BEST);
    a.branch_const(Cond::Ne, scratch, 0, &skip);
    a.li(scratch, 1);
    a.store(scratch, BEST);
    a.li(scratch, rule);
    a.store(scratch, RULE);
    a.bind(&skip);
}

/// Starts a token: `yytext = YYCURSOR`, the end of input, and php-src's UTF-8 BOM skip.
fn emit_restart(a: &mut Asm<'_>) {
    let [b, p, c, x, y, _] = a.t;
    a.label("restart");
    ops::ctx_load(a, p, C_CURSOR);
    a.store(p, TEXT);
    ops::ctx_load(a, x, C_LIMIT);
    a.store(x, LIMIT);
    a.br(Cond::Lo, p, x, "input");
    a.note("-- the end of input closes an option value with END_OF_LINE, then answers 0 --");
    ops::ctx_load(a, c, C_STATE);
    a.bri(Cond::Eq, c, ST_VALUE, "eof_line");
    a.bri(Cond::Ne, c, ST_RAW, "end");
    a.label("eof_line");
    ops::ctx_store_const(a, ST_INITIAL, C_STATE, [c, x]);
    token(a, SYM_END_OF_LINE);

    a.label("input");
    a.note("-- a UTF-8 BOM is skipped at the start of an input longer than three bytes --");
    a.bri(Cond::Ne, p, 0, "scan");
    a.bri(Cond::Ls, x, 3, "scan");
    ops::ctx_load(a, b, C_BUF);
    for (index, byte) in [0xefu8, 0xbb, 0xbf].into_iter().enumerate() {
        a.li(y, index as i64);
        a.ldrb(c, b, y);
        a.bri(Cond::Ne, c, i64::from(byte), "scan");
    }
    ops::ctx_store_const(a, 3, C_CURSOR, [c, x]);
    a.jmp("restart");

    a.label("scan");
    a.li(c, 0);
    a.store(c, BEST);
    ops::ctx_load(a, c, C_STATE);
    for (state, block) in [
        (ST_INITIAL, "st_initial"),
        (ST_VALUE, "st_value"),
        (ST_RAW, "st_raw"),
        (ST_SECTION_VALUE, "st_section_value"),
        (ST_OFFSET, "st_offset"),
        (ST_SECTION_RAW, "st_section_raw"),
        (ST_VAR_FALLBACK, "st_var_fallback"),
        (ST_DOUBLE_QUOTES, "st_double_quotes"),
    ] {
        a.bri(Cond::Eq, c, state, block);
    }
    a.jmp("st_varname");
}

/// `"[" ` of `<INITIAL>`: a section starts.
fn cand_char(a: &mut Asm<'_>, byte: u8, rule: i64) {
    let [b, p, c, x, y, _] = a.t;
    let skip = a.fresh("char");
    a.ldrb(c, b, p);
    a.branch_const(Cond::Ne, c, i64::from(byte), &skip);
    a.li(x, 1);
    offer(a, x, rule, y);
    a.bind(&skip);
}

/// Stores the `[ \t]*` run at the token start into `WS`.
fn measure_ws(a: &mut Asm<'_>) {
    let [b, p, c, x, ..] = a.t;
    ws_run(a, b, p, x, c);
    a.store(x, WS);
}

/// `"'"{SINGLE_QUOTED_CHARS}+"'"`: an unclosed quote consumes the terminator.
fn cand_single_quoted(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("sq");
    let looped = a.fresh("sq_scan");
    let found = a.fresh("sq_found");
    a.ldrb(c, b, p);
    a.branch_const(Cond::Ne, c, b'\'' as i64, &skip);
    a.mov(x, p);
    a.addi(x, 1);
    a.load(y, LIMIT);
    a.bind(&looped);
    a.br(Cond::Hs, x, y, "end");
    a.ldrb(z, b, x);
    a.branch_const(Cond::Eq, z, b'\'' as i64, &found);
    a.addi(x, 1);
    abi::emit_jump(a.e, &looped);
    a.bind(&found);
    a.mov(z, p);
    a.addi(z, 1);
    a.branch(Cond::Eq, x, z, &skip);
    a.sub(x, p);
    a.addi(x, 1);
    offer(a, x, R_SINGLE_QUOTED, y);
    a.bind(&skip);
}

/// `"]"{TABS_AND_SPACES}*{NEWLINE}?`: a section ends.
fn cand_section_end(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("section_end");
    a.ldrb(c, b, p);
    a.branch_const(Cond::Ne, c, b']' as i64, &skip);
    a.mov(y, p);
    a.addi(y, 1);
    ws_run(a, b, y, x, c);
    a.add(y, x);
    newline_at(a, b, y, z, c);
    a.add(z, x);
    a.addi(z, 1);
    offer(a, z, R_SECTION_END, x);
    a.bind(&skip);
}

/// `{LABEL}"["{TABS_AND_SPACES}*`, after measuring the label run into `LAB`.
fn cand_label_offset(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("label_offset");
    class_run(a, b, p, x, C_LABEL, [c, y]);
    a.store(x, LAB);
    a.branch_const(Cond::Eq, x, 0, &skip);
    a.mov(y, p);
    a.add(y, x);
    a.ldrb(c, b, y);
    a.branch_const(Cond::Ne, c, b'[' as i64, &skip);
    a.addi(y, 1);
    ws_run(a, b, y, z, c);
    a.add(z, x);
    a.addi(z, 1);
    offer(a, z, R_LABEL_OFFSET, y);
    a.bind(&skip);
}

/// `{TABS_AND_SPACES}*"]"` of `<ST_OFFSET>`.
fn cand_offset_end(a: &mut Asm<'_>) {
    cand_after_ws(a, b']', R_OFFSET_END);
}

/// `{TABS_AND_SPACES}*["]`: a double-quoted string starts.
fn cand_quote_open(a: &mut Asm<'_>) {
    cand_after_ws(a, b'"', R_QUOTE_OPEN);
}

/// `{TABS_AND_SPACES}*` then `byte`, after `measure_ws`.
fn cand_after_ws(a: &mut Asm<'_>, byte: u8, rule: i64) {
    let [b, p, c, x, y, _] = a.t;
    let skip = a.fresh("after_ws");
    a.load(x, WS);
    a.mov(y, p);
    a.add(y, x);
    a.ldrb(c, b, y);
    a.branch_const(Cond::Ne, c, i64::from(byte), &skip);
    a.addi(x, 1);
    offer(a, x, rule, y);
    a.bind(&skip);
}

/// `"${"`: a variable reference starts.
fn cand_dollar_curly(a: &mut Asm<'_>) {
    let [b, p, c, x, y, _] = a.t;
    let skip = a.fresh("dollar_curly");
    a.ldrb(c, b, p);
    a.branch_const(Cond::Ne, c, b'$' as i64, &skip);
    byte_after(a, x, b, p, 1);
    a.branch_const(Cond::Ne, x, b'{' as i64, &skip);
    a.li(x, 2);
    offer(a, x, R_DOLLAR_CURLY, y);
    a.bind(&skip);
}

/// The boolean and null keywords, case-insensitive, then `{TABS_AND_SPACES}*`.
fn cand_keywords(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("kw_none");
    a.li(x, 0);
    a.store(x, KW);
    for (word, rule) in KEYWORDS {
        let next = a.fresh("kw_next");
        a.load(x, KW);
        a.branch_const(Cond::Ne, x, 0, &next);
        for (index, letter) in word.bytes().enumerate() {
            byte_after(a, y, b, p, index as u32);
            a.li(z, 0x20);
            ops::or(a, y, z);
            a.branch_const(Cond::Ne, y, i64::from(letter), &next);
        }
        a.li(x, word.len() as i64);
        a.store(x, KW);
        a.li(x, rule);
        a.store(x, KW_RULE);
        a.bind(&next);
    }
    a.load(x, KW);
    a.branch_const(Cond::Eq, x, 0, &skip);
    a.mov(y, p);
    a.add(y, x);
    ws_run(a, b, y, z, c);
    a.add(z, x);
    for rule in [R_TRUE, R_FALSE, R_NULL] {
        let other = a.fresh("kw_rule");
        a.load(x, KW_RULE);
        a.branch_const(Cond::Ne, x, rule, &other);
        offer(a, z, rule, y);
        a.bind(&other);
    }
    a.bind(&skip);
}

/// `{LABEL}`, from the run `cand_label_offset` measured.
fn cand_label(a: &mut Asm<'_>) {
    let [_, _, _, x, y, _] = a.t;
    let skip = a.fresh("label");
    a.load(x, LAB);
    a.branch_const(Cond::Eq, x, 0, &skip);
    offer(a, x, R_LABEL, y);
    a.bind(&skip);
}

/// `{TABS_AND_SPACES}*[=]{TABS_AND_SPACES}*`: an option value starts.
fn cand_equals(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("equals");
    a.load(x, WS);
    a.mov(y, p);
    a.add(y, x);
    a.ldrb(c, b, y);
    a.branch_const(Cond::Ne, c, b'=' as i64, &skip);
    a.addi(y, 1);
    ws_run(a, b, y, z, c);
    a.add(z, x);
    a.addi(z, 1);
    offer(a, z, R_EQUALS, y);
    a.bind(&skip);
}

/// A single byte of the class `mask`.
fn cand_class_byte(a: &mut Asm<'_>, mask: u16, rule: i64) {
    let [b, p, c, x, y, _] = a.t;
    let skip = a.fresh("class_byte");
    a.ldrb(c, b, p);
    class_of(a, x, c);
    ops::branch_bits_clear(a, x, mask, &skip);
    a.li(x, 1);
    offer(a, x, rule, y);
    a.bind(&skip);
}

/// `{TABS_AND_SPACES}*{NEWLINE}`, after `measure_ws`.
fn cand_ws_newline(a: &mut Asm<'_>, rule: i64) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("ws_newline");
    a.load(x, WS);
    a.mov(y, p);
    a.add(y, x);
    newline_at(a, b, y, z, c);
    a.branch_const(Cond::Eq, z, 0, &skip);
    a.add(z, x);
    offer(a, z, rule, y);
    a.bind(&skip);
}

/// `{TABS_AND_SPACES}+`, after `measure_ws`.
fn cand_ws(a: &mut Asm<'_>, rule: i64) {
    let [_, _, _, x, y, _] = a.t;
    let skip = a.fresh("ws_only");
    a.load(x, WS);
    a.branch_const(Cond::Eq, x, 0, &skip);
    offer(a, x, rule, y);
    a.bind(&skip);
}

/// `{TABS_AND_SPACES}*[;][^\r\n]*{NEWLINE}`, after `measure_ws`: a comment with no newline
/// consumes the terminator.
fn cand_comment(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("comment");
    let looped = a.fresh("comment_scan");
    let found = a.fresh("comment_found");
    a.load(x, WS);
    a.mov(y, p);
    a.add(y, x);
    a.ldrb(c, b, y);
    a.branch_const(Cond::Ne, c, b';' as i64, &skip);
    a.addi(y, 1);
    a.load(z, LIMIT);
    a.bind(&looped);
    a.br(Cond::Hs, y, z, "end");
    a.ldrb(c, b, y);
    a.branch_const(Cond::Eq, c, b'\n' as i64, &found);
    a.branch_const(Cond::Eq, c, b'\r' as i64, &found);
    a.addi(y, 1);
    abi::emit_jump(a.e, &looped);
    a.bind(&found);
    newline_at(a, b, y, x, c);
    a.add(x, y);
    a.sub(x, p);
    offer(a, x, R_COMMENT, y);
    a.bind(&skip);
}

/// `{CONSTANT}`: `[a-zA-Z_][a-zA-Z0-9_]*`.
fn cand_constant(a: &mut Asm<'_>) {
    let [b, p, c, x, y, _] = a.t;
    let skip = a.fresh("constant");
    a.ldrb(c, b, p);
    class_of(a, x, c);
    ops::branch_bits_clear(a, x, C_CONSTANT_START, &skip);
    class_run(a, b, p, y, C_CONSTANT, [c, x]);
    offer(a, y, R_CONSTANT, x);
    a.bind(&skip);
}

/// `{NUMBER}`: `-?[0-9]+`, `[0-9]*[.][0-9]+` or `[0-9]+[.][0-9]*`.
fn cand_number(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("number");
    let unsigned = a.fresh("number_unsigned");
    let integer = a.fresh("number_integer");
    a.ldrb(c, b, p);
    a.branch_const(Cond::Ne, c, b'-' as i64, &unsigned);
    a.mov(x, p);
    a.addi(x, 1);
    class_run(a, b, x, y, C_DIGIT, [c, z]);
    a.branch_const(Cond::Eq, y, 0, &skip);
    a.addi(y, 1);
    offer(a, y, R_NUMBER, x);
    abi::emit_jump(a.e, &skip);
    a.bind(&unsigned);
    class_run(a, b, p, y, C_DIGIT, [c, x]);
    a.store(y, S0);
    a.mov(x, p);
    a.add(x, y);
    a.ldrb(c, b, x);
    a.branch_const(Cond::Ne, c, b'.' as i64, &integer);
    a.addi(x, 1);
    class_run(a, b, x, z, C_DIGIT, [c, y]);
    a.load(y, S0);
    a.add(z, y);
    a.branch_const(Cond::Eq, z, 0, &skip);
    a.addi(z, 1);
    offer(a, z, R_NUMBER, x);
    abi::emit_jump(a.e, &skip);
    a.bind(&integer);
    a.load(y, S0);
    a.branch_const(Cond::Eq, y, 0, &skip);
    offer(a, y, R_NUMBER, x);
    a.bind(&skip);
}

/// `{OPERATORS}{TABS_AND_SPACES}*` of `<ST_VALUE>`.
fn cand_operator(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let skip = a.fresh("operator");
    a.ldrb(c, b, p);
    class_of(a, x, c);
    ops::branch_bits_clear(a, x, C_OPERATOR, &skip);
    a.mov(y, p);
    a.addi(y, 1);
    ws_run(a, b, y, z, c);
    a.addi(z, 1);
    offer(a, z, R_OPERATOR, x);
    a.bind(&skip);
}

/// A `+` run of value units: a byte of the class `mask`, `"$"` followed by a byte that is
/// neither `{` nor NUL, `"$\"` followed by any byte, and, when `backslash`, `"\"` followed by
/// any byte. Units overlap (`$\` is a unit and starts a longer one), so the run follows every
/// reachable unit boundary, as re2c's automaton does, and keeps the furthest. A unit that
/// consumes the terminator ends the input.
fn cand_units(a: &mut Asm<'_>, mask: u16, backslash: bool, rule: i64) {
    let [b, i, reach, byte, cls, tmp] = a.t;
    let looped = a.fresh("units");
    let dollar = a.fresh("units_dollar");
    let after = a.fresh("units_after");
    let simple = a.fresh("units_simple");
    let shift = a.fresh("units_shift");
    let done = a.fresh("units_done");
    let skip = a.fresh("units_skip");
    a.load(i, TEXT);
    a.store(i, LAST);
    a.li(reach, 1);
    a.bind(&looped);
    ops::branch_bits_clear(a, reach, 1, &shift);
    a.ldrb(byte, b, i);
    if backslash {
        let plain = a.fresh("units_plain");
        a.branch_const(Cond::Ne, byte, b'\\' as i64, &plain);
        a.li(tmp, 4);
        ops::or(a, reach, tmp);
        abi::emit_jump(a.e, &shift);
        a.bind(&plain);
    }
    a.branch_const(Cond::Eq, byte, b'$' as i64, &dollar);
    abi::emit_jump(a.e, &simple);
    a.bind(&dollar);
    byte_after(a, byte, b, i, 1);
    a.branch_const(Cond::Eq, byte, b'{' as i64, &after);
    a.branch_const(Cond::Eq, byte, 0, &after);
    a.li(tmp, 4);
    ops::or(a, reach, tmp);
    a.bind(&after);
    a.branch_const(Cond::Ne, byte, b'\\' as i64, &shift);
    a.li(tmp, 8);
    ops::or(a, reach, tmp);
    abi::emit_jump(a.e, &shift);
    a.bind(&simple);
    class_of(a, cls, byte);
    ops::branch_bits_clear(a, cls, mask, &shift);
    a.li(tmp, 2);
    ops::or(a, reach, tmp);
    a.bind(&shift);
    a.shr(reach, 1);
    a.addi(i, 1);
    a.branch_const(Cond::Eq, reach, 0, &done);
    ops::branch_bits_clear(a, reach, 1, &looped);
    a.store(i, LAST);
    a.load(tmp, LIMIT);
    a.br(Cond::Hi, i, tmp, "end");
    abi::emit_jump(a.e, &looped);
    a.bind(&done);
    a.load(i, TEXT);
    a.load(tmp, LAST);
    a.sub(tmp, i);
    a.branch_const(Cond::Eq, tmp, 0, &skip);
    offer(a, tmp, rule, cls);
    a.bind(&skip);
}

/// `{SECTION_RAW_CHARS}+`: a raw section name that reaches the end consumes the terminator.
fn cand_section_raw(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    let looped = a.fresh("secraw");
    let stop = a.fresh("secraw_stop");
    let skip = a.fresh("secraw_skip");
    a.mov(y, p);
    a.load(z, LIMIT);
    a.bind(&looped);
    a.br(Cond::Hs, y, z, "end");
    a.ldrb(c, b, y);
    for byte in [b']', b'\n', b'\r'] {
        a.branch_const(Cond::Eq, c, i64::from(byte), &stop);
    }
    a.addi(y, 1);
    abi::emit_jump(a.e, &looped);
    a.bind(&stop);
    a.sub(y, p);
    a.branch_const(Cond::Eq, y, 0, &skip);
    offer(a, y, R_SECTION_RAW, x);
    a.bind(&skip);
}

/// Opens a state block: the input pointer and the token start.
fn open_state(a: &mut Asm<'_>, name: &str) {
    let [b, p, ..] = a.t;
    a.label(name);
    load_input(a, b, p);
}

/// `<INITIAL>`: outside any value.
fn emit_initial(a: &mut Asm<'_>) {
    open_state(a, "st_initial");
    cand_char(a, b'[', R_SECTION);
    measure_ws(a);
    cand_label_offset(a);
    cand_keywords(a);
    cand_label(a);
    cand_equals(a);
    cand_class_byte(a, C_TOKEN, R_TOKEN);
    cand_ws(a, R_BLANK);
    cand_ws_newline(a, R_NEWLINE);
    cand_comment(a);
    let scratch = a.t[3];
    offer_any(a, R_ANY, scratch);
    a.jmp("matched");
}

/// `<ST_VALUE>`: an option value outside raw mode.
fn emit_value(a: &mut Asm<'_>) {
    open_state(a, "st_value");
    cand_single_quoted(a);
    cand_dollar_curly(a);
    cand_keywords(a);
    measure_ws(a);
    cand_ws_newline(a, R_VALUE_NEWLINE);
    cand_constant(a);
    cand_number(a);
    cand_operator(a);
    cand_char(a, b'=', R_VALUE_EQUALS);
    cand_units(a, C_VALUE, false, R_VALUE_CHARS);
    cand_quote_open(a);
    cand_ws(a, R_WHITESPACE);
    cand_comment(a);
    let scratch = a.t[3];
    offer_any(a, R_VALUE_ANY, scratch);
    a.jmp("matched");
}

/// `<ST_RAW>`: an option value in raw mode.
fn emit_raw(a: &mut Asm<'_>) {
    open_state(a, "st_raw");
    cand_class_byte(a, C_RAW_VALUE, R_RAW_VALUE);
    measure_ws(a);
    cand_ws_newline(a, R_VALUE_NEWLINE);
    cand_ws(a, R_BLANK);
    cand_comment(a);
    let scratch = a.t[3];
    offer_any(a, R_VALUE_ANY, scratch);
    a.jmp("matched");
}

/// `<ST_SECTION_VALUE>`: a section name outside raw mode.
fn emit_section_value(a: &mut Asm<'_>) {
    open_state(a, "st_section_value");
    cand_single_quoted(a);
    cand_section_end(a);
    cand_dollar_curly(a);
    cand_constant(a);
    cand_number(a);
    cand_units(a, C_SECTION_VALUE, true, R_SECTION_CHARS);
    measure_ws(a);
    cand_quote_open(a);
    cand_ws(a, R_WHITESPACE);
    let scratch = a.t[3];
    offer_any(a, R_ANY, scratch);
    a.jmp("matched");
}

/// `<ST_OFFSET>`: the offset between `[` and `]` of an option.
fn emit_offset(a: &mut Asm<'_>) {
    open_state(a, "st_offset");
    cand_single_quoted(a);
    measure_ws(a);
    cand_offset_end(a);
    cand_dollar_curly(a);
    cand_constant(a);
    cand_number(a);
    cand_units(a, C_SECTION_VALUE, true, R_SECTION_CHARS);
    cand_quote_open(a);
    cand_ws(a, R_WHITESPACE);
    let scratch = a.t[3];
    offer_any(a, R_ANY, scratch);
    a.jmp("matched");
}

/// `<ST_SECTION_RAW>`: a section name in raw mode.
fn emit_section_raw(a: &mut Asm<'_>) {
    open_state(a, "st_section_raw");
    cand_section_end(a);
    cand_section_raw(a);
    let scratch = a.t[3];
    offer_any(a, R_ANY, scratch);
    a.jmp("matched");
}

/// `<ST_VAR_FALLBACK>`: the fallback of a `${name:-fallback}`.
fn emit_var_fallback(a: &mut Asm<'_>) {
    open_state(a, "st_var_fallback");
    cand_dollar_curly(a);
    cand_char(a, b'}', R_VAR_END);
    cand_constant(a);
    cand_number(a);
    cand_units(a, C_FALLBACK, true, R_FALLBACK_CHARS);
    measure_ws(a);
    cand_quote_open(a);
    cand_ws(a, R_WHITESPACE);
    let scratch = a.t[3];
    offer_any(a, R_ANY, scratch);
    a.jmp("matched");
}

/// `<ST_DOUBLE_QUOTES>`: inside a double-quoted string, where `[^]` matches any byte.
fn emit_double_quotes(a: &mut Asm<'_>) {
    let [b, p, c, x, y, _] = a.t;
    open_state(a, "st_double_quotes");
    a.ldrb(c, b, p);
    a.bri(Cond::Ne, c, b'"' as i64, "dq_content");
    a.mov(y, p);
    a.addi(y, 1);
    ws_run(a, b, y, x, c);
    a.addi(x, 1);
    offer(a, x, R_QUOTE_CLOSE, y);
    a.jmp("matched");
    a.label("dq_content");
    cand_dollar_curly(a);
    offer_any(a, R_QUOTED, x);
    a.jmp("matched");
}

/// `<ST_VARNAME>`: the name of a `${...}`.
fn emit_varname(a: &mut Asm<'_>) {
    let [b, p, c, x, y, _] = a.t;
    open_state(a, "st_varname");
    a.ldrb(c, b, p);
    a.bri(Cond::Ne, c, b':' as i64, "vn_label");
    byte_after(a, x, b, p, 1);
    a.bri(Cond::Ne, x, b'-' as i64, "vn_label");
    a.li(x, 2);
    offer(a, x, R_FALLBACK, y);
    a.jmp("matched");
    a.label("vn_label");
    cand_class_byte(a, C_LABEL, R_VARNAME);
    cand_char(a, b'}', R_VAR_END);
    offer_any(a, R_ANY, x);
    a.jmp("matched");
}

/// Moves `YYCURSOR` past the match and runs the winning rule's action.
fn emit_dispatch(a: &mut Asm<'_>) {
    let [_, p, c, x, y, _] = a.t;
    a.label("matched");
    a.load(p, TEXT);
    a.load(x, BEST);
    a.add(p, x);
    ops::ctx_store(a, p, C_CURSOR, y);
    a.load(c, RULE);
    for rule in 1..R_ANY {
        a.bri(Cond::Eq, c, rule, &format!("act_{rule}"));
    }
    a.jmp("end");
}

/// Sets the scanner state.
fn set_state(a: &mut Asm<'_>, state: i64) {
    let [_, _, _, x, y, _] = a.t;
    ops::ctx_store_const(a, state, C_STATE, [x, y]);
}

/// Pushes the current state and enters `state` (`yy_push_state`).
fn push_state(a: &mut Asm<'_>, state: i64) {
    let [_, _, c, x, y, z] = a.t;
    a.load(y, CTX);
    a.load_word(x, y, C_SSTACK);
    a.load_word(z, y, C_SDEPTH);
    a.load_word(c, y, C_STATE);
    a.strb(c, x, z);
    a.addi(z, 1);
    a.store_word(z, y, C_SDEPTH);
    a.li(c, state);
    a.store_word(c, y, C_STATE);
}

/// Returns to the state on top of the stack (`yy_pop_state`).
fn pop_state(a: &mut Asm<'_>) {
    let [_, _, c, x, y, z] = a.t;
    a.load(y, CTX);
    a.load_word(x, y, C_SSTACK);
    a.load_word(z, y, C_SDEPTH);
    a.subi(z, 1);
    a.store_word(z, y, C_SDEPTH);
    a.ldrb(c, x, z);
    a.store_word(c, y, C_STATE);
}

/// Counts one more line.
fn next_line(a: &mut Asm<'_>) {
    let [_, _, _, x, y, _] = a.t;
    ops::ctx_load(a, x, C_LINENO);
    a.addi(x, 1);
    ops::ctx_store(a, x, C_LINENO, y);
}

/// Stores the semantic value `[ty, low, high, 0]` into `yylval`.
fn set_lval(a: &mut Asm<'_>, ty: i64, low: &str, high: &str, [context, tmp]: [&str; 2]) {
    a.load(context, CTX);
    a.li(tmp, ty);
    a.store_word(tmp, context, C_LVAL + V_TYPE);
    a.store_word(low, context, C_LVAL + V_A);
    a.store_word(high, context, C_LVAL + V_B);
    a.li(tmp, 0);
    a.store_word(tmp, context, C_LVAL + V_EXTRA);
}

/// Stores the matched text as the token's string value.
fn text_value(a: &mut Asm<'_>) {
    let [b, p, c, x, y, _] = a.t;
    load_input(a, b, p);
    a.add(b, p);
    a.load(c, BEST);
    set_lval(a, T_STRING, b, c, [x, y]);
}

/// Stores the bytes from `start_slot` of length `len_slot` as the token's string value, after
/// php-src's `EAT_LEADING_WHITESPACE()` (when `leading`) and `EAT_TRAILING_WHITESPACE_EX()`,
/// which also strips `extra` when given.
fn trimmed_value(a: &mut Asm<'_>, start_slot: usize, len_slot: usize, leading: bool, extra: Option<u8>) {
    let [b, p, c, x, y, _] = a.t;
    ops::ctx_load(a, b, C_BUF);
    a.load(p, start_slot);
    a.load(c, len_slot);
    if leading {
        let looped = a.fresh("lead");
        let eat = a.fresh("lead_eat");
        let done = a.fresh("lead_done");
        a.bind(&looped);
        a.branch_const(Cond::Eq, c, 0, &done);
        a.ldrb(x, b, p);
        a.branch_const(Cond::Eq, x, b' ' as i64, &eat);
        a.branch_const(Cond::Ne, x, b'\t' as i64, &done);
        a.bind(&eat);
        a.addi(p, 1);
        a.subi(c, 1);
        abi::emit_jump(a.e, &looped);
        a.bind(&done);
    }
    let looped = a.fresh("trail");
    let cut = a.fresh("trail_cut");
    let done = a.fresh("trail_done");
    a.bind(&looped);
    a.branch_const(Cond::Eq, c, 0, &done);
    a.mov(y, p);
    a.add(y, c);
    a.subi(y, 1);
    a.ldrb(x, b, y);
    for byte in extra.into_iter().chain([b'\n', b'\r', b'\t', b' ']) {
        a.branch_const(Cond::Eq, x, i64::from(byte), &cut);
    }
    abi::emit_jump(a.e, &done);
    a.bind(&cut);
    a.subi(c, 1);
    abi::emit_jump(a.e, &looped);
    a.bind(&done);
    a.add(b, p);
    set_lval(a, T_STRING, b, c, [x, y]);
}

/// The actions of the rules that need no scanning of their own.
fn emit_simple_actions(a: &mut Asm<'_>) {
    let [b, p, c, x, y, _] = a.t;
    let ret = a.ret;

    a.label(&format!("act_{R_SECTION}"));
    ops::ctx_load(a, c, C_MODE);
    a.li(x, ST_SECTION_VALUE);
    a.bri(Cond::Ne, c, MODE_RAW, "section_state");
    a.li(x, ST_SECTION_RAW);
    a.label("section_state");
    ops::ctx_store(a, x, C_STATE, y);
    token(a, SYM_SECTION);

    a.label(&format!("act_{R_SINGLE_QUOTED}"));
    load_input(a, b, p);
    a.add(b, p);
    a.addi(b, 1);
    a.load(c, BEST);
    a.subi(c, 2);
    set_lval(a, T_STRING, b, c, [x, y]);
    token(a, SYM_RAW);

    a.label(&format!("act_{R_SECTION_END}"));
    set_state(a, ST_INITIAL);
    next_line(a);
    token(a, SYM_CLOSE_BRACKET);

    a.label(&format!("act_{R_LABEL_OFFSET}"));
    trimmed_value(a, TEXT, BEST, true, Some(b'['));
    set_state(a, ST_OFFSET);
    token(a, SYM_OFFSET);

    a.label(&format!("act_{R_OFFSET_END}"));
    set_state(a, ST_INITIAL);
    token(a, SYM_CLOSE_BRACKET);

    a.label(&format!("act_{R_DOLLAR_CURLY}"));
    push_state(a, ST_VARNAME);
    token(a, SYM_DOLLAR_CURLY);

    a.note("-- yy_pop_state() then yy_push_state(ST_VAR_FALLBACK): the stack is unchanged --");
    a.label(&format!("act_{R_FALLBACK}"));
    set_state(a, ST_VAR_FALLBACK);
    token(a, SYM_FALLBACK);

    a.label(&format!("act_{R_VAR_END}"));
    pop_state(a);
    token(a, SYM_CLOSE_BRACE);

    for (rule, symbol, typed, typed_value, text_len) in [
        (R_TRUE, SYM_BOOL_TRUE, T_BOOL, 1, 1),
        (R_FALSE, SYM_BOOL_FALSE, T_BOOL, 0, 0),
        (R_NULL, SYM_NULL, T_NULL, 0, 0),
    ] {
        let string = a.fresh("keyword_string");
        a.label(&format!("act_{rule}"));
        a.note("-- typed mode turns the keyword of an option value into a bool or null --");
        ops::ctx_load(a, x, C_MODE);
        a.branch_const(Cond::Ne, x, MODE_TYPED, &string);
        ops::ctx_load(a, x, C_STATE);
        a.branch_const(Cond::Ne, x, ST_VALUE, &string);
        a.li(b, typed_value);
        a.li(c, 0);
        set_lval(a, typed, b, c, [x, y]);
        token(a, symbol);
        a.bind(&string);
        a.symbol(b, "_ini_text_one");
        a.li(c, text_len);
        set_lval(a, T_STRING, b, c, [x, y]);
        token(a, symbol);
    }

    a.label(&format!("act_{R_LABEL}"));
    trimmed_value(a, TEXT, BEST, true, None);
    token(a, SYM_LABEL);

    a.label(&format!("act_{R_EQUALS}"));
    ops::ctx_load(a, c, C_MODE);
    a.li(x, ST_VALUE);
    a.bri(Cond::Ne, c, MODE_RAW, "equals_state");
    a.li(x, ST_RAW);
    a.label("equals_state");
    ops::ctx_store(a, x, C_STATE, y);
    token(a, SYM_EQUALS);

    a.label(&format!("act_{R_SECTION_RAW}"));
    text_value(a);
    token(a, SYM_RAW);

    a.label(&format!("act_{R_VALUE_NEWLINE}"));
    set_state(a, ST_INITIAL);
    next_line(a);
    token(a, SYM_END_OF_LINE);

    a.label(&format!("act_{R_CONSTANT}"));
    text_value(a);
    token(a, SYM_CONSTANT);

    a.label(&format!("act_{R_NUMBER}"));
    text_value(a);
    token(a, SYM_NUMBER);

    a.note("-- a one-byte token is the byte itself, which bison translates to its symbol --");
    a.label(&format!("act_{R_TOKEN}"));
    a.label(&format!("act_{R_OPERATOR}"));
    load_input(a, b, p);
    a.ldrb(c, b, p);
    a.symbol(x, TRANSLATE_TABLE);
    a.ldrb(ret, x, c);
    a.jmp("out");

    a.note("-- yyless(0): the `=` is scanned again in INITIAL, where it is an error --");
    a.label(&format!("act_{R_VALUE_EQUALS}"));
    a.load(p, TEXT);
    ops::ctx_store(a, p, C_CURSOR, y);
    set_state(a, ST_INITIAL);
    token(a, SYM_END_OF_LINE);

    for rule in [R_VALUE_CHARS, R_FALLBACK_CHARS, R_SECTION_CHARS] {
        a.label(&format!("act_{rule}"));
    }
    text_value(a);
    token(a, SYM_STRING);

    a.label(&format!("act_{R_QUOTE_OPEN}"));
    push_state(a, ST_DOUBLE_QUOTES);
    token(a, SYM_QUOTE);

    a.label(&format!("act_{R_QUOTE_CLOSE}"));
    pop_state(a);
    token(a, SYM_QUOTE);

    a.label(&format!("act_{R_WHITESPACE}"));
    text_value(a);
    token(a, SYM_WHITESPACE);

    a.label(&format!("act_{R_BLANK}"));
    a.jmp("restart");

    a.label(&format!("act_{R_NEWLINE}"));
    next_line(a);
    token(a, SYM_END_OF_LINE);

    a.label(&format!("act_{R_COMMENT}"));
    set_state(a, ST_INITIAL);
    next_line(a);
    token(a, SYM_END_OF_LINE);

    a.label(&format!("act_{R_VALUE_ANY}"));
    set_state(a, ST_INITIAL);
    token(a, SYM_END_OF_LINE);
}

/// `<ST_VARNAME>{LABEL_CHAR}`: php-src extends the one-byte match by hand up to a byte outside
/// `LABEL_CHAR` (NUL excepted) or a `:-`, and keeps the one-byte length when the input ends
/// first. A name of one byte followed by `:-` becomes the fallback marker itself.
fn emit_varname_action(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    a.label(&format!("act_{R_VARNAME}"));
    load_input(a, b, p);
    a.mov(x, p);
    a.addi(x, 1);
    a.ldrb(c, b, x);
    a.bri(Cond::Ne, c, b':' as i64, "vn_scan");
    byte_after(a, c, b, x, 1);
    a.bri(Cond::Ne, c, b'-' as i64, "vn_scan");
    a.addi(x, 1);
    ops::ctx_store(a, x, C_CURSOR, y);
    a.jmp(&format!("act_{R_FALLBACK}"));

    a.label("vn_scan");
    a.li(z, 1);
    a.store(z, S1);
    a.label("vn_next");
    a.load(y, LIMIT);
    a.br(Cond::Hs, x, y, "vn_done");
    a.ldrb(c, b, x);
    a.addi(x, 1);
    a.bri(Cond::Eq, c, 0, "vn_next");
    a.bri(Cond::Eq, c, b':' as i64, "vn_colon");
    class_of(a, y, c);
    let next = a.local("vn_next");
    ops::branch_bits_set(a, y, C_LABEL, &next);
    a.label("vn_break");
    a.subi(x, 1);
    a.mov(z, x);
    a.sub(z, p);
    a.store(z, S1);
    a.jmp("vn_done");
    a.label("vn_colon");
    a.ldrb(c, b, x);
    a.bri(Cond::Eq, c, b'-' as i64, "vn_break");
    a.jmp("vn_next");
    a.label("vn_done");
    ops::ctx_store(a, x, C_CURSOR, y);
    trimmed_value(a, TEXT, S1, true, None);
    token(a, SYM_VARNAME);
}

/// `<ST_RAW>{RAW_VALUE_CHARS}`: the rest of the line, cut at the first `;` unless a `"` after
/// it closes a value that starts with `"`, trimmed, and unquoted when quoted.
fn emit_raw_value_action(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    a.label(&format!("act_{R_RAW_VALUE}"));
    load_input(a, b, p);
    a.note("-- EAT_LEADING_WHITESPACE() on the one-byte match --");
    a.ldrb(c, b, p);
    a.bri(Cond::Eq, c, b' ' as i64, "raw_lead");
    a.bri(Cond::Ne, c, b'\t' as i64, "raw_start");
    a.label("raw_lead");
    a.addi(p, 1);
    a.label("raw_start");
    a.store(p, S0);
    a.load(x, TEXT);
    a.addi(x, 1);
    a.li(y, -1);
    a.store(y, S2);
    a.label("raw_next");
    a.load(z, LIMIT);
    a.br(Cond::Hs, x, z, "raw_end");
    a.ldrb(c, b, x);
    a.bri(Cond::Eq, c, b'\n' as i64, "raw_end");
    a.bri(Cond::Eq, c, b'\r' as i64, "raw_end");
    a.bri(Cond::Eq, c, b';' as i64, "raw_semicolon");
    a.bri(Cond::Eq, c, b'"' as i64, "raw_quote");
    a.label("raw_advance");
    a.addi(x, 1);
    a.jmp("raw_next");
    a.label("raw_semicolon");
    a.load(y, S2);
    a.bri(Cond::Ne, y, -1, "raw_advance");
    a.store(x, S2);
    a.jmp("raw_advance");
    a.label("raw_quote");
    a.load(p, S0);
    a.ldrb(c, b, p);
    a.bri(Cond::Ne, c, b'"' as i64, "raw_advance");
    a.li(y, -1);
    a.store(y, S2);
    a.jmp("raw_advance");
    a.label("raw_end");
    ops::ctx_store(a, x, C_CURSOR, y);
    a.load(y, S2);
    a.bri(Cond::Eq, y, -1, "raw_measure");
    a.mov(x, y);
    a.label("raw_measure");
    a.load(p, S0);
    a.sub(x, p);
    a.note("-- EAT_TRAILING_WHITESPACE() --");
    a.label("raw_trail");
    a.bri(Cond::Eq, x, 0, "raw_unquote");
    a.mov(y, p);
    a.add(y, x);
    a.subi(y, 1);
    a.ldrb(c, b, y);
    for byte in [b'\n', b'\r', b'\t', b' '] {
        a.bri(Cond::Eq, c, i64::from(byte), "raw_cut");
    }
    a.jmp("raw_unquote");
    a.label("raw_cut");
    a.subi(x, 1);
    a.jmp("raw_trail");
    a.label("raw_unquote");
    a.bri(Cond::Ls, x, 1, "raw_value");
    a.ldrb(c, b, p);
    a.bri(Cond::Ne, c, b'"' as i64, "raw_value");
    a.mov(y, p);
    a.add(y, x);
    a.subi(y, 1);
    a.ldrb(c, b, y);
    a.bri(Cond::Ne, c, b'"' as i64, "raw_value");
    a.addi(p, 1);
    a.subi(x, 2);
    a.label("raw_value");
    a.add(b, p);
    set_lval(a, T_STRING, b, x, [y, z]);
    token(a, SYM_RAW);
}

/// `<ST_DOUBLE_QUOTES>[^]`: php-src rescans from the token start up to a `"`, a `${`, or a
/// `\"` that ends the line or the input (a Windows path such as `"C:\dir\"`), then copies the
/// text with `\"`, `\\` and `\$` collapsed, counting the lines it spans.
fn emit_quoted_action(a: &mut Asm<'_>) {
    let [b, p, c, x, y, z] = a.t;
    a.label(&format!("act_{R_QUOTED}"));
    load_input(a, b, p);
    a.mov(x, p);
    a.load(z, LIMIT);
    a.label("q_next");
    a.br(Cond::Hs, x, z, "q_scanned");
    a.ldrb(c, b, x);
    a.addi(x, 1);
    a.bri(Cond::Eq, c, b'"' as i64, "q_back");
    a.bri(Cond::Eq, c, b'$' as i64, "q_dollar");
    a.bri(Cond::Ne, c, b'\\' as i64, "q_next");
    a.br(Cond::Hs, x, z, "q_next");
    a.ldrb(c, b, x);
    a.addi(x, 1);
    a.bri(Cond::Ne, c, b'"' as i64, "q_next");
    a.br(Cond::Hs, x, z, "q_back");
    a.ldrb(c, b, x);
    a.bri(Cond::Eq, c, b'\n' as i64, "q_back");
    a.bri(Cond::Eq, c, b'\r' as i64, "q_back");
    a.jmp("q_next");
    a.label("q_dollar");
    a.br(Cond::Hs, x, z, "q_next");
    a.ldrb(c, b, x);
    a.bri(Cond::Ne, c, b'{' as i64, "q_next");
    a.label("q_back");
    a.subi(x, 1);
    a.label("q_scanned");
    ops::ctx_store(a, x, C_CURSOR, y);
    a.sub(x, p);
    a.store(x, S1);
    a.note("-- the unescaped copy is never longer than the text --");
    let (context, size) = (a.arg(0), a.arg(1));
    a.load(size, S1);
    a.load(context, CTX);
    a.call(super::memory::ALLOC);
    let ret = a.ret;
    a.store(ret, S2);
    a.li(c, 0);
    a.store(c, S0);
    ops::ctx_load(a, b, C_BUF);
    a.load(x, TEXT);
    a.load(y, S1);
    a.add(y, x);
    a.load(z, S2);
    a.li(p, 0);
    a.label("e_next");
    a.br(Cond::Hs, x, y, "e_done");
    a.ldrb(c, b, x);
    a.bri(Cond::Ne, c, b'\\' as i64, "e_put");
    a.addi(x, 1);
    a.br(Cond::Lo, x, y, "e_escape");
    a.li(c, b'\\' as i64);
    a.strb(c, z, p);
    a.addi(p, 1);
    a.jmp("e_done");
    a.label("e_escape");
    a.ldrb(c, b, x);
    for byte in [b'"', b'\\', b'$'] {
        a.bri(Cond::Eq, c, i64::from(byte), "e_put");
    }
    a.addi(z, 1);
    a.strb(c, z, p);
    a.subi(z, 1);
    a.li(c, b'\\' as i64);
    a.strb(c, z, p);
    a.addi(p, 2);
    a.ldrb(c, b, x);
    a.jmp("e_line");
    a.label("e_put");
    a.strb(c, z, p);
    a.addi(p, 1);
    a.label("e_line");
    a.note("-- a \\n, or a \\r the copy does not follow with \\n, is a line --");
    a.bri(Cond::Eq, c, b'\n' as i64, "e_count");
    a.bri(Cond::Ne, c, b'\r' as i64, "e_advance");
    a.mov(c, x);
    a.addi(c, 1);
    a.br(Cond::Hs, c, y, "e_count");
    a.ldrb(c, b, c);
    a.bri(Cond::Eq, c, b'\n' as i64, "e_advance");
    a.label("e_count");
    a.load(c, S0);
    a.addi(c, 1);
    a.store(c, S0);
    a.label("e_advance");
    a.addi(x, 1);
    a.jmp("e_next");
    a.label("e_done");
    a.load(c, S0);
    ops::ctx_load(a, x, C_LINENO);
    a.add(x, c);
    ops::ctx_store(a, x, C_LINENO, y);
    a.load(x, S2);
    set_lval(a, T_STRING, x, p, [y, z]);
    token(a, SYM_QUOTED_STRING);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target emits the scanner with one action per rule and its helpers.
    #[test]
    fn scanner_is_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_ini_lex(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_ini_lex:"), "{name}");
            for rule in 1..R_ANY {
                assert!(assembly.contains(&format!("__rt_ini_lex_act_{rule}:")), "{name}: rule {rule}");
            }
            for symbol in [CLASS_TABLE, TRANSLATE_TABLE, super::super::memory::ALLOC] {
                assert!(assembly.contains(symbol), "{name}: {symbol}");
            }
        }
    }
}
