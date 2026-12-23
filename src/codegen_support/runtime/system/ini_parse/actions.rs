//! Purpose:
//! Emits `__rt_ini_action`, the semantic actions of the ini grammar, and `__rt_ini_int`, the
//! integer operand of its bitwise expressions.
//!
//! Called from:
//! - `__rt_ini_parse` (`super::parser`), once per reduction.
//!
//! Key details:
//! - The rule numbers are bison's (`yyr1`/`yyr2` indices), the `case` labels of php-src's
//!   generated `zend_ini_parser.c`. A rule without an action keeps `$$ = $1`.
//! - The actions port `zend_ini_add_string()`, `zend_ini_get_constant()`,
//!   `zend_ini_get_var()`, `zend_ini_do_op()` and `normalize_value()`, and the callbacks
//!   `parse_ini_string()` passes: `php_simple_ini_parser_cb()` and
//!   `php_ini_parser_cb_with_sections()` of `ext/standard/basic_functions.c`. A browscap parse
//!   (`C_BROWSCAP`) hands sections and `name = value` entries to `php_browscap_parser_cb()`'s
//!   port instead, and ignores `name[offset] = value` as php-src does.
//! - Constants and configuration directives come from the program's lookup tables (`ENV_*`),
//!   which the lowering builds from the constants the program knows and its `get_cfg_var()`
//!   table. A float constant is formatted at run time at `precision` 14, `PHP_BINARY` is read
//!   at run time, and an array constant reads `Array` after PHP's "Array to string
//!   conversion" warning.
//! - A value stored in the result is persisted first; the arena strings die with the parse.
//! - A concatenation copies into an arena string twice its length, and a later one whose left
//!   side still ends that string appends in place (`C_GROW*`), so a chain of N pieces uses
//!   memory linear in its length instead of keeping every intermediate copy.

use super::layout::*;
use super::ops::{self, CTX};
use super::tables::text_len;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The actions' symbol.
pub(super) const ACTION: &str = "__rt_ini_action";
/// The integer operand's symbol.
const INT: &str = "__rt_ini_int";

// Frame slots.
const RULE: usize = 16;
const KEY: usize = 24;
const KEY_HIGH: usize = 32;
const LOW: usize = 40;
const HIGH: usize = 48;
const TAG: usize = 56;
const INNER: usize = 64;
const OP: usize = 72;
const LEFT: usize = 80;
const ROW: usize = 88;
const COUNT: usize = 96;
const NAME: usize = 104;
const NAME_LEN: usize = 112;
const FRAME: usize = 128;

/// The rules whose value is the empty string: `zend_ini_init_string()`.
const EMPTY_RULES: [i64; 5] = [10, 15, 17, 20, 43];
/// `$$ = $1 . $2`, as `zend_ini_add_string()`.
const CONCAT_SECOND: [i64; 6] = [18, 19, 24, 25, 30, 31];
/// `$$ = $1 . $3`.
const CONCAT_THIRD: [i64; 2] = [26, 32];
/// `$$ = $2`.
const TAKE_SECOND: [i64; 3] = [23, 29, 39];
/// The spare bytes a concatenation's copy reserves beyond twice its length.
const GROW_MIN: u32 = 16;

/// Emits both routines.
pub(crate) fn emit_ini_actions(emitter: &mut Emitter) {
    emit_action(emitter);
    emit_int(emitter);
}

/// Loads the address of `$k` of a rule of `n` symbols into `dst`; `scratch` is clobbered.
fn operand(a: &mut Asm<'_>, dst: &str, k: u32, n: u32, scratch: &str) {
    a.load(scratch, CTX);
    a.load_word(dst, scratch, C_SP);
    if n > k {
        a.subi(dst, n - k);
    }
    a.shl(dst, VALUE_SHIFT);
    a.load_word(scratch, scratch, C_VS);
    a.add(dst, scratch);
}

/// Loads the address of `yyval` into `dst`.
fn yyval(a: &mut Asm<'_>, dst: &str) {
    a.load(dst, CTX);
    a.addi(dst, C_YYVAL as u32);
}

/// Sets `yyval` to the string `pointer`/`length`, keeping its extra word.
fn set_string(a: &mut Asm<'_>, pointer: &str, length: &str, [value, tmp]: [&str; 2]) {
    yyval(a, value);
    a.li(tmp, T_STRING);
    a.store_word(tmp, value, V_TYPE);
    a.store_word(pointer, value, V_A);
    a.store_word(length, value, V_B);
}

/// Emits `__rt_ini_action(ctx, rule)`.
fn emit_action(emitter: &mut Emitter) {
    assert!(FRAME - 16 >= NAME_LEN && FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: ini parser actions ---");
    emitter.label_global(ACTION);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, ACTION);
    let [t0, ..] = a.t;
    let (context, rule) = (a.arg(0), a.arg(1));
    a.store(context, CTX);
    a.store(rule, RULE);
    a.mov(t0, rule);
    for (rules, block) in [
        (&[4][..], "section"),
        (&[5][..], "entry"),
        (&[6][..], "pop_entry"),
        (&EMPTY_RULES[..], "empty"),
        (&[11][..], "normalize"),
        (&CONCAT_SECOND[..], "concat_second"),
        (&CONCAT_THIRD[..], "concat_third"),
        (&TAKE_SECOND[..], "take_second"),
        (&[34, 35, 36][..], "binary"),
        (&[37, 38][..], "unary"),
        (&[40, 41][..], "variable"),
        (&[49][..], "constant"),
        (&[51][..], "number"),
    ] {
        for rule in rules {
            a.bri(Cond::Eq, t0, *rule, block);
        }
    }
    a.jmp("done");

    emit_strings(&mut a);
    emit_operators(&mut a);
    emit_variable(&mut a);
    emit_constant(&mut a);
    emit_callbacks(&mut a);

    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// The string rules: the empty string, concatenation, `$$ = $2`, typed-mode normalization
/// and the number marker.
fn emit_strings(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;

    a.label("empty");
    yyval(a, t0);
    a.li(t1, T_STRING);
    a.store_word(t1, t0, V_TYPE);
    a.symbol(t1, "_ini_text_one");
    a.store_word(t1, t0, V_A);
    a.li(t1, 0);
    a.store_word(t1, t0, V_B);
    a.store_word(t1, t0, V_EXTRA);
    a.jmp("done");

    a.label("take_second");
    operand(a, t1, 2, 3, t2);
    yyval(a, t0);
    for word in [V_TYPE, V_A, V_B, V_EXTRA] {
        a.load_word(t2, t1, word);
        a.store_word(t2, t0, word);
    }
    a.jmp("done");

    a.label("number");
    a.note("-- constant_string: TC_NUMBER marks the value INI_ZVAL_IS_NUMBER --");
    yyval(a, t0);
    a.li(t1, 1);
    a.store_word(t1, t0, V_EXTRA);
    a.jmp("done");

    a.label("concat_second");
    operand(a, t0, 2, 2, t1);
    a.store(t0, LEFT);
    a.jmp("concat");
    a.label("concat_third");
    operand(a, t0, 3, 4, t1);
    a.store(t0, LEFT);
    a.label("concat");
    a.note("-- yyval holds $1; an empty side leaves the other as it is --");
    a.load(t0, LEFT);
    a.load_word(t1, t0, V_B);
    a.bri(Cond::Eq, t1, 0, "done");
    yyval(a, t2);
    a.load_word(t3, t2, V_B);
    a.bri(Cond::Ne, t3, 0, "concat_both");
    a.load_word(t3, t0, V_A);
    a.store_word(t3, t2, V_A);
    a.store_word(t1, t2, V_B);
    a.jmp("done");
    a.label("concat_both");
    a.add(t1, t3);
    a.store(t1, COUNT);
    a.note("-- $1 still ends the string the last copy made, and the rest fits: append in place --");
    a.load_word(t4, t2, V_A);
    ops::ctx_load(a, t5, C_GROW);
    a.br(Cond::Ne, t4, t5, "concat_copy");
    ops::ctx_load(a, t5, C_GROW_LEN);
    a.br(Cond::Ne, t3, t5, "concat_copy");
    ops::ctx_load(a, t5, C_GROW_CAP);
    a.br(Cond::Hi, t1, t5, "concat_copy");
    a.mov(t0, t4);
    a.store(t0, ROW);
    a.mov(t1, t3);
    a.jmp("concat_right");

    a.label("concat_copy");
    a.note("-- a copy with room to grow: a chain of pieces costs memory linear in its length --");
    let (context, size) = (a.arg(0), a.arg(1));
    a.load(size, COUNT);
    a.shl(size, 1);
    a.addi(size, GROW_MIN);
    a.load(context, CTX);
    a.call(super::memory::ALLOC);
    a.mov(t0, ret);
    a.store(t0, ROW);
    ops::ctx_store(a, t0, C_GROW, t1);
    a.load(t1, COUNT);
    a.shl(t1, 1);
    a.addi(t1, GROW_MIN);
    ops::ctx_store(a, t1, C_GROW_CAP, t2);
    a.load(t0, ROW);
    a.li(t1, 0);
    yyval(a, t2);
    a.load_word(t3, t2, V_A);
    a.load_word(t2, t2, V_B);
    a.append_bytes(t0, t1, t3, t2, [t4, t5]);
    a.label("concat_right");
    a.load(t2, LEFT);
    a.load_word(t3, t2, V_A);
    a.load_word(t2, t2, V_B);
    a.append_bytes(t0, t1, t3, t2, [t4, t5]);
    ops::ctx_store(a, t1, C_GROW_LEN, t2);
    a.load(t0, ROW);
    a.load(t1, COUNT);
    set_string(a, t0, t1, [t2, t3]);
    a.jmp("done");

    a.label("normalize");
    a.note("-- typed mode turns a value that starts with TC_NUMBER into a number --");
    ops::ctx_load(a, t0, C_MODE);
    a.bri(Cond::Ne, t0, MODE_TYPED, "done");
    yyval(a, t0);
    a.load_word(t1, t0, V_EXTRA);
    a.bri(Cond::Ne, t1, 1, "done");
    a.load_word(t1, t0, V_TYPE);
    a.bri(Cond::Ne, t1, T_STRING, "done");
    let [pointer, length] = a.text;
    a.load_word(length, t0, V_B);
    a.load_word(pointer, t0, V_A);
    a.call("__rt_str_numeric_ex");
    let x86 = ops::x86(a);
    let (numeric, kind, overflow, value) =
        if x86 { ("rax", "rdx", "rcx", "r8") } else { ("x0", "x1", "x2", "x3") };
    a.bri(Cond::Eq, numeric, 0, "done");
    a.bri(Cond::Ne, kind, 1, "normalize_double");
    a.note("-- the exact value may sit in r8, the first temporary on x86_64 --");
    a.mov(t1, value);
    yyval(a, t0);
    a.store_word(t1, t0, V_A);
    a.li(t1, T_LONG);
    a.store_word(t1, t0, V_TYPE);
    a.jmp("done");
    a.label("normalize_double");
    a.bri(Cond::Ne, overflow, 0, "done");
    ops::float_result_bits(a, t1);
    yyval(a, t0);
    a.store_word(t1, t0, V_A);
    a.li(t1, T_DOUBLE);
    a.store_word(t1, t0, V_TYPE);
    a.jmp("done");
}

/// `zend_ini_do_op()`: the operands as C `int`s, the result as a decimal string, or an integer
/// in typed mode.
fn emit_operators(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;

    a.label("binary");
    operand(a, t0, 1, 3, t1);
    int_operand(a, t0);
    a.store(ret, LEFT);
    operand(a, t0, 3, 3, t1);
    int_operand(a, t0);
    a.load(t0, LEFT);
    a.load(t1, RULE);
    a.bri(Cond::Eq, t1, 35, "binary_and");
    a.bri(Cond::Eq, t1, 36, "binary_xor");
    ops::or(a, t0, ret);
    a.jmp("operated");
    a.label("binary_and");
    ops::and(a, t0, ret);
    a.jmp("operated");
    a.label("binary_xor");
    ops::xor(a, t0, ret);
    a.jmp("operated");

    a.label("unary");
    operand(a, t0, 2, 2, t1);
    int_operand(a, t0);
    a.mov(t0, ret);
    a.load(t1, RULE);
    a.bri(Cond::Eq, t1, 38, "unary_not");
    ops::not(a, t0);
    a.jmp("operated");
    a.label("unary_not");
    ops::logical_not(a, t0);

    a.label("operated");
    a.sign_extend(t0, 4);
    a.store(t0, OP);
    ops::ctx_load(a, t1, C_MODE);
    a.bri(Cond::Ne, t1, MODE_TYPED, "operated_string");
    yyval(a, t1);
    a.store_word(t0, t1, V_A);
    a.li(t2, T_LONG);
    a.store_word(t2, t1, V_TYPE);
    a.jmp("done");
    a.label("operated_string");
    a.note("-- sprintf(\"%d\") into the arena --");
    let (context, size) = (a.arg(0), a.arg(1));
    a.li(size, 16);
    a.load(context, CTX);
    a.call(super::memory::ALLOC);
    a.store(ret, ROW);
    a.mov(t0, ret);
    a.li(t1, 0);
    a.load(t2, OP);
    a.bri(Cond::Ge, t2, 0, "operated_digits");
    a.li(t3, b'-' as i64);
    a.strb(t3, t0, t1);
    a.li(t1, 1);
    a.li(t3, 0);
    a.sub(t3, t2);
    a.mov(t2, t3);
    a.label("operated_digits");
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    a.load(t0, ROW);
    set_string(a, t0, t1, [t2, t3]);
    a.jmp("done");
}

/// Calls `__rt_ini_int` on the value at the address in `value`; the result is in `ret`.
fn int_operand(a: &mut Asm<'_>, value: &str) {
    let argument = a.arg(0);
    a.mov(argument, value);
    a.call(INT);
}


/// Branches to `differ` when the `count` bytes at `left` and `right` differ.
fn bytes_differ(
    a: &mut Asm<'_>,
    left: &str,
    right: &str,
    count: &str,
    [index, left_byte, right_byte]: [&str; 3],
    differ: &str,
) {
    let looped = a.fresh("cmp");
    let same = a.fresh("cmp_same");
    a.li(index, 0);
    a.bind(&looped);
    a.branch(Cond::Hs, index, count, &same);
    a.ldrb(left_byte, left, index);
    a.ldrb(right_byte, right, index);
    a.branch(Cond::Ne, left_byte, right_byte, differ);
    a.addi(index, 1);
    abi::emit_jump(a.e, &looped);
    a.bind(&same);
}

/// Branches to `differ` unless the `word.len()` bytes at `text` are `word`, ASCII case
/// ignored (`word` is lowercase letters).
fn letters_differ(a: &mut Asm<'_>, text: &str, word: &str, [index, byte]: [&str; 2], differ: &str) {
    for (offset, letter) in word.bytes().enumerate() {
        a.li(index, offset as i64);
        a.ldrb(byte, text, index);
        a.li(index, 0x20);
        ops::or(a, byte, index);
        a.branch_const(Cond::Ne, byte, i64::from(letter), differ);
    }
}

/// Copies `count_slot` bytes from the pointer in `source_slot` into a new arena string,
/// frees the source heap copy, and makes the copy `yyval`.
fn adopt_heap_string(a: &mut Asm<'_>, source_slot: usize, count_slot: usize) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let (context, size) = (a.arg(0), a.arg(1));
    a.load(size, count_slot);
    a.load(context, CTX);
    a.call(super::memory::ALLOC);
    a.store(ret, ROW);
    a.mov(t0, ret);
    a.li(t1, 0);
    a.load(t3, source_slot);
    a.load(t2, count_slot);
    a.append_bytes(t0, t1, t3, t2, [t4, t5]);
    a.load(ret, source_slot);
    a.call("__rt_heap_free_safe");
    a.load(t0, ROW);
    a.load(t1, count_slot);
    set_string(a, t0, t1, [t2, t3]);
}

/// `zend_ini_get_var()`: the configuration directive, else the environment variable, else
/// the fallback up to its first NUL, else the empty string.
fn emit_variable(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("variable");
    a.load(t1, RULE);
    a.li(t2, 3);
    a.bri(Cond::Eq, t1, 40, "variable_name");
    a.li(t2, 5);
    a.label("variable_name");
    a.note("-- $2 of `${name}` or `${name:-fallback}` --");
    a.load(t3, CTX);
    a.load_word(t0, t3, C_SP);
    a.sub(t0, t2);
    a.addi(t0, 2);
    a.shl(t0, VALUE_SHIFT);
    a.load_word(t3, t3, C_VS);
    a.add(t0, t3);
    a.load_word(t1, t0, V_A);
    a.store(t1, NAME);
    a.load_word(t1, t0, V_B);
    a.store(t1, NAME_LEN);

    a.note("-- the configuration hash: [name, name_len, value, value_len] rows --");
    ops::ctx_load(a, t0, C_ENV);
    a.load_word(t1, t0, ENV_CONFIG_COUNT);
    a.store(t1, COUNT);
    a.load_word(t1, t0, ENV_CONFIG);
    a.store(t1, ROW);
    a.label("config_row");
    a.load(t1, COUNT);
    a.bri(Cond::Eq, t1, 0, "environment");
    a.load(t0, ROW);
    a.load_word(t2, t0, 8);
    a.load(t3, NAME_LEN);
    a.br(Cond::Ne, t2, t3, "config_next");
    a.load_word(t2, t0, 0);
    a.load(t4, NAME);
    let next = a.local("config_next");
    bytes_differ(a, t2, t4, t3, [t0, t1, t5], &next);
    a.load(t0, ROW);
    a.load_word(t1, t0, 16);
    a.load_word(t2, t0, 24);
    set_string(a, t1, t2, [t3, t4]);
    a.jmp("done");
    a.label("config_next");
    a.load(t0, ROW);
    a.addi(t0, 32);
    a.store(t0, ROW);
    a.load(t1, COUNT);
    a.subi(t1, 1);
    a.store(t1, COUNT);
    a.jmp("config_row");

    a.label("environment");
    let [pointer, length] = a.text;
    a.load(length, NAME_LEN);
    a.load(pointer, NAME);
    a.call("__rt_getenv");
    a.bri(Cond::Eq, pointer, 0, "fallback");
    a.store(pointer, LEFT);
    a.store(length, COUNT);
    adopt_heap_string(a, LEFT, COUNT);
    a.jmp("done");

    a.label("fallback");
    a.load(t1, RULE);
    a.bri(Cond::Eq, t1, 40, "variable_empty");
    operand(a, t0, 4, 5, t1);
    a.load_word(t1, t0, V_A);
    a.load_word(t2, t0, V_B);
    a.note("-- the fallback is copied with strlen() --");
    a.li(t3, 0);
    a.label("fallback_measure");
    a.br(Cond::Hs, t3, t2, "fallback_measured");
    a.ldrb(t4, t1, t3);
    a.bri(Cond::Eq, t4, 0, "fallback_measured");
    a.addi(t3, 1);
    a.jmp("fallback_measure");
    a.label("fallback_measured");
    set_string(a, t1, t3, [t4, t5]);
    a.jmp("done");

    a.label("variable_empty");
    a.symbol(t1, "_ini_text_one");
    a.li(t2, 0);
    set_string(a, t1, t2, [t3, t4]);
    a.jmp("done");
}

/// `zend_ini_get_constant()`: a name holding `:` is left alone; a known constant reads as its
/// string form; `true`, `false` and `null` in any case read as `1`, `` and ``; any other name
/// stays.
fn emit_constant(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.label("constant");
    yyval(a, t0);
    a.load_word(t1, t0, V_A);
    a.store(t1, NAME);
    a.load_word(t2, t0, V_B);
    a.store(t2, NAME_LEN);
    a.note("-- bug #26893: a name with a colon is not a constant --");
    a.li(t3, 0);
    a.label("colon_scan");
    a.br(Cond::Hs, t3, t2, "constant_lookup");
    a.ldrb(t4, t1, t3);
    a.bri(Cond::Eq, t4, b':' as i64, "done");
    a.addi(t3, 1);
    a.jmp("colon_scan");

    a.label("constant_lookup");
    ops::ctx_load(a, t0, C_ENV);
    a.load_word(t1, t0, ENV_CONSTANT_COUNT);
    a.store(t1, COUNT);
    a.load_word(t1, t0, ENV_CONSTANTS);
    a.store(t1, ROW);
    a.label("constant_row");
    a.load(t1, COUNT);
    a.bri(Cond::Eq, t1, 0, "constant_special");
    a.load(t0, ROW);
    a.load_word(t2, t0, 8);
    a.load(t3, NAME_LEN);
    a.br(Cond::Ne, t2, t3, "constant_next");
    a.load_word(t2, t0, 0);
    a.load(t4, NAME);
    let next = a.local("constant_next");
    bytes_differ(a, t2, t4, t3, [t0, t1, t5], &next);
    a.load(t0, ROW);
    a.load_word(t1, t0, 16);
    a.bri(Cond::Eq, t1, K_FLOAT, "constant_float");
    a.bri(Cond::Eq, t1, K_ARRAY, "constant_array");
    a.bri(Cond::Eq, t1, K_BINARY, "constant_binary");
    a.load_word(t2, t0, 24);
    a.load_word(t3, t0, 32);
    set_string(a, t2, t3, [t4, t5]);
    a.jmp("done");
    a.label("constant_next");
    a.load(t0, ROW);
    a.addi(t0, CONST_ROW as u32);
    a.store(t0, ROW);
    a.load(t1, COUNT);
    a.subi(t1, 1);
    a.store(t1, COUNT);
    a.jmp("constant_row");

    a.label("constant_float");
    a.note("-- convert_to_string(): the double at precision 14 --");
    let (context, size) = (a.arg(0), a.arg(1));
    a.li(size, 48);
    a.load(context, CTX);
    a.call(super::memory::ALLOC);
    a.store(ret, LEFT);
    a.load(t0, ROW);
    a.load_word(t1, t0, 24);
    a.bits_to_float_arg(t1);
    let destination = if ops::x86(a) { "rsi" } else { "x1" };
    a.load(destination, LEFT);
    a.call("__rt_ftoa_into");
    let [pointer, length] = a.text;
    set_string(a, pointer, length, [t0, t1]);
    a.jmp("done");

    a.label("constant_array");
    a.note("-- convert_to_string() of an array warns, then reads Array --");
    let [message, message_len] = a.message;
    a.symbol(message, "_diag_sprintf_array_to_string");
    a.li(message_len, "Warning: Array to string conversion\n".len() as i64);
    a.call("__rt_diag_warning");
    a.symbol(t0, "_ini_text_array");
    a.li(t1, text_len("_ini_text_array") as i64);
    set_string(a, t0, t1, [t2, t3]);
    a.jmp("done");

    a.label("constant_binary");
    a.call("__rt_php_binary");
    let [pointer, length] = a.text;
    a.store(pointer, LEFT);
    a.store(length, COUNT);
    adopt_heap_string(a, LEFT, COUNT);
    a.jmp("done");

    a.label("constant_special");
    a.note("-- zend_get_special_const(): true, false and null in any case --");
    a.load(t0, NAME);
    a.load(t1, NAME_LEN);
    a.bri(Cond::Eq, t1, 5, "special_false");
    a.bri(Cond::Ne, t1, 4, "done");
    letters_differ(a, t0, "true", [t2, t3], &a.local("special_null"));
    a.symbol(t0, "_ini_text_one");
    a.li(t1, 1);
    set_string(a, t0, t1, [t2, t3]);
    a.jmp("done");
    a.label("special_null");
    letters_differ(a, t0, "null", [t2, t3], &a.local("done"));
    a.jmp("special_empty");
    a.label("special_false");
    letters_differ(a, t0, "false", [t2, t3], &a.local("done"));
    a.label("special_empty");
    a.symbol(t0, "_ini_text_one");
    a.li(t1, 0);
    set_string(a, t0, t1, [t2, t3]);
    a.jmp("done");
}

/// Loads the hash entries are added to into `dst`: the active section, or the result.
fn load_target(a: &mut Asm<'_>, dst: &str) {
    let result = a.fresh("target_result");
    let done = a.fresh("target_done");
    ops::ctx_load(a, dst, C_ACTIVE);
    a.branch_const(Cond::Eq, dst, 0, &result);
    abi::emit_jump(a.e, &done);
    a.bind(&result);
    ops::ctx_load(a, dst, C_RESULT);
    a.bind(&done);
}

/// Stores the hash in `ret` back where `load_target` found it.
fn store_target(a: &mut Asm<'_>, [active, context]: [&str; 2]) {
    let ret = a.ret;
    let result = a.fresh("store_result");
    let done = a.fresh("store_done");
    a.load(context, CTX);
    a.load_word(active, context, C_ACTIVE);
    a.branch_const(Cond::Eq, active, 0, &result);
    a.store_word(ret, context, C_ACTIVE);
    abi::emit_jump(a.e, &done);
    a.bind(&result);
    a.store_word(ret, context, C_RESULT);
    a.bind(&done);
}

/// Normalizes the string key at `$k` of a rule of `n` symbols as `zend_symtable_update()`
/// does, into `KEY`/`KEY_HIGH`.
fn symtable_key(a: &mut Asm<'_>, k: u32, n: u32) {
    let [t0, t1, ..] = a.t;
    operand(a, t0, k, n, t1);
    let [pointer, length] = a.text;
    a.load_word(length, t0, V_B);
    a.load_word(pointer, t0, V_A);
    a.call("__rt_hash_normalize_key");
    a.store(pointer, KEY);
    a.store(length, KEY_HIGH);
}

/// Converts the value at `$k` of a rule of `n` symbols into a runtime value the result owns,
/// in `LOW`/`HIGH`/`TAG`.
fn runtime_value(a: &mut Asm<'_>, k: u32, n: u32) {
    let [t0, t1, t2, ..] = a.t;
    let string = a.fresh("value_string");
    let done = a.fresh("value_done");
    operand(a, t0, k, n, t1);
    a.load_word(t1, t0, V_TYPE);
    a.branch_const(Cond::Eq, t1, T_STRING, &string);
    a.load_word(t2, t0, V_A);
    a.store(t2, LOW);
    a.li(t2, 0);
    a.store(t2, HIGH);
    for (ty, tag) in [(T_LONG, TAG_INT), (T_DOUBLE, TAG_FLOAT), (T_BOOL, TAG_BOOL)] {
        let other = a.fresh("value_type");
        a.branch_const(Cond::Ne, t1, ty, &other);
        a.li(t2, tag);
        a.store(t2, TAG);
        abi::emit_jump(a.e, &done);
        a.bind(&other);
    }
    a.li(t2, TAG_NULL);
    a.store(t2, TAG);
    a.li(t2, NULL_PAYLOAD);
    a.store(t2, LOW);
    abi::emit_jump(a.e, &done);
    a.bind(&string);
    let [pointer, length] = a.text;
    a.load_word(length, t0, V_B);
    a.load_word(pointer, t0, V_A);
    a.call("__rt_str_persist");
    a.store(pointer, LOW);
    a.store(length, HIGH);
    a.li(t2, TAG_STRING);
    a.store(t2, TAG);
    a.bind(&done);
}

/// Calls `__rt_hash_set(table, KEY, KEY_HIGH, LOW, HIGH, TAG)` on the hash in `table_slot`
/// (or the target when `None`); the result is in `ret`. The table goes to its register first:
/// on x86_64 the temporaries `r8` and `r9` are the fifth and sixth arguments.
fn hash_set(a: &mut Asm<'_>, table_slot: Option<usize>) {
    let (table, key, key_high, low, high, tag) =
        (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    match table_slot {
        Some(slot) => a.load(table, slot),
        None => load_target(a, table),
    }
    a.load(key, KEY);
    a.load(key_high, KEY_HIGH);
    a.load(low, LOW);
    a.load(high, HIGH);
    a.load(tag, TAG);
    a.call("__rt_hash_set");
}

/// Allocates an empty array of boxed values into `INNER`.
fn new_array(a: &mut Asm<'_>) {
    let ret = a.ret;
    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 8);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, INNER);
}

/// The array name's integer key is `(zend_ulong) strtoul(name, NULL, 0)`, not the decimal value
/// `is_numeric_string()` read: after the blanks and the sign, a `0` starts an octal number that
/// stops at the first byte outside `0`-`7` (`+010` is 8, `+08` is 0, `-010` is -8). Replaces
/// the decimal value in `OP` when the name is octal; the name is the string at `KEY`/`KEY_HIGH`.
fn strtoul_octal(a: &mut Asm<'_>) {
    let [text, length, index, byte, negative, total] = a.t;
    a.load(text, KEY);
    a.load(length, KEY_HIGH);
    a.li(index, 0);
    a.label("octal_blank");
    a.br(Cond::Hs, index, length, "octal_done");
    a.ldrb(byte, text, index);
    a.bri(Cond::Eq, byte, b' ' as i64, "octal_blank_next");
    a.bri(Cond::Lo, byte, 9, "octal_sign");
    a.bri(Cond::Hi, byte, 13, "octal_sign");
    a.label("octal_blank_next");
    a.addi(index, 1);
    a.jmp("octal_blank");
    a.label("octal_sign");
    a.li(negative, 0);
    a.bri(Cond::Eq, byte, b'+' as i64, "octal_signed");
    a.bri(Cond::Ne, byte, b'-' as i64, "octal_first");
    a.li(negative, 1);
    a.label("octal_signed");
    a.addi(index, 1);
    a.br(Cond::Hs, index, length, "octal_done");
    a.ldrb(byte, text, index);
    a.label("octal_first");
    a.bri(Cond::Ne, byte, b'0' as i64, "octal_done");
    a.li(total, 0);
    a.label("octal_digit");
    a.addi(index, 1);
    a.br(Cond::Hs, index, length, "octal_read");
    a.ldrb(byte, text, index);
    a.subi(byte, b'0' as u32);
    a.bri(Cond::Hi, byte, 7, "octal_read");
    a.shl(total, 3);
    a.add(total, byte);
    a.jmp("octal_digit");
    a.label("octal_read");
    a.bri(Cond::Eq, negative, 0, "octal_store");
    a.li(byte, 0);
    a.sub(byte, total);
    a.mov(total, byte);
    a.label("octal_store");
    a.store(total, OP);
    a.label("octal_done");
}

/// The parser callbacks: a section, `name = value` and `name[offset] = value`.
fn emit_callbacks(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;

    a.label("section");
    ops::ctx_load(a, t0, C_BROWSCAP);
    a.bri(Cond::Ne, t0, 0, "browscap_section");
    a.note("-- php_ini_parser_cb_with_sections(): a new array becomes the active section --");
    ops::ctx_load(a, t0, C_SECTIONS);
    a.bri(Cond::Eq, t0, 0, "done");
    new_array(a);
    symtable_key(a, 2, 3);
    a.load(t0, INNER);
    a.store(t0, LOW);
    a.li(t0, 0);
    a.store(t0, HIGH);
    a.li(t0, TAG_HASH);
    a.store(t0, TAG);
    ops::ctx_load(a, t0, C_RESULT);
    a.store(t0, ROW);
    hash_set(a, Some(ROW));
    ops::ctx_store(a, ret, C_RESULT, t0);
    a.load(t1, INNER);
    ops::ctx_store(a, t1, C_ACTIVE, t0);
    a.jmp("done");

    a.label("entry");
    ops::ctx_load(a, t0, C_BROWSCAP);
    a.bri(Cond::Ne, t0, 0, "browscap_entry");
    a.note("-- php_simple_ini_parser_cb(): zend_symtable_update(name, value) --");
    symtable_key(a, 1, 3);
    runtime_value(a, 3, 3);
    hash_set(a, None);
    store_target(a, [t0, t1]);
    a.jmp("done");

    a.label("pop_entry");
    ops::ctx_load(a, t0, C_BROWSCAP);
    a.bri(Cond::Ne, t0, 0, "done");
    a.note("-- the array key: an integer unless it is a longer string starting with 0 --");
    operand(a, t0, 1, 5, t1);
    a.load_word(t1, t0, V_A);
    a.store(t1, KEY);
    a.load_word(t2, t0, V_B);
    a.store(t2, KEY_HIGH);
    a.bri(Cond::Ls, t2, 1, "pop_numeric");
    a.li(t3, 0);
    a.ldrb(t3, t1, t3);
    a.bri(Cond::Eq, t3, b'0' as i64, "pop_find");
    a.label("pop_numeric");
    let [pointer, length] = a.text;
    a.mov(length, t2);
    a.mov(pointer, t1);
    a.call("__rt_str_numeric_ex");
    let (numeric, kind, value) =
        if ops::x86(a) { ("rax", "rdx", "r8") } else { ("x0", "x1", "x3") };
    a.bri(Cond::Eq, numeric, 0, "pop_find");
    a.bri(Cond::Ne, kind, 1, "pop_find");
    a.store(value, OP);
    strtoul_octal(a);
    a.load(t0, OP);
    a.store(t0, KEY);
    a.li(t0, INT_KEY);
    a.store(t0, KEY_HIGH);
    a.label("pop_find");
    a.note("-- an existing array is reused; anything else is replaced by a new one in place --");
    let (table, key, key_high) = (a.arg(0), a.arg(1), a.arg(2));
    load_target(a, t0);
    a.load(key, KEY);
    a.load(key_high, KEY_HIGH);
    a.mov(table, t0);
    a.call("__rt_hash_get");
    let (found, old, old_tag) =
        if ops::x86(a) { ("rax", "rdi", "rcx") } else { ("x0", "x1", "x3") };
    a.bri(Cond::Eq, found, 0, "pop_new");
    a.bri(Cond::Ne, old_tag, TAG_HASH, "pop_new");
    a.store(old, INNER);
    a.jmp("pop_value");
    a.label("pop_new");
    new_array(a);
    a.load(t0, INNER);
    a.store(t0, LOW);
    a.li(t0, 0);
    a.store(t0, HIGH);
    a.li(t0, TAG_HASH);
    a.store(t0, TAG);
    hash_set(a, None);
    store_target(a, [t0, t1]);
    a.label("pop_value");
    operand(a, t0, 2, 5, t1);
    a.load_word(t1, t0, V_B);
    a.bri(Cond::Ne, t1, 0, "pop_offset");
    a.note("-- an empty offset appends; add_next_index_zval() past PHP_INT_MAX fails silently --");
    let list = a.arg(0);
    a.load(list, INNER);
    a.call("__rt_hash_try_next_index");
    let (index, available) = if ops::x86(a) { ("rax", "rdx") } else { ("x0", "x1") };
    a.bri(Cond::Eq, available, 0, "done");
    a.store(index, KEY);
    a.li(t0, INT_KEY);
    a.store(t0, KEY_HIGH);
    a.jmp("pop_store");
    a.label("pop_offset");
    symtable_key(a, 2, 5);
    a.label("pop_store");
    runtime_value(a, 5, 5);
    hash_set(a, Some(INNER));
    a.jmp("done");

    a.label("browscap_section");
    a.note("-- php_browscap_parser_cb(): ZEND_INI_PARSER_SECTION with the section's name --");
    operand(a, t0, 2, 3, t1);
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.load_word(length, t0, V_B);
    a.load_word(pointer, t0, V_A);
    a.call(crate::codegen_support::runtime::system::browscap::SECTION);
    a.jmp("done");

    a.label("browscap_entry");
    a.note("-- php_browscap_parser_cb(): ZEND_INI_PARSER_ENTRY; a raw value is always a string --");
    operand(a, t0, 1, 3, t1);
    a.load_word(t2, t0, V_A);
    a.store(t2, KEY);
    a.load_word(t2, t0, V_B);
    a.store(t2, KEY_HIGH);
    operand(a, t0, 3, 3, t1);
    a.load_word(t1, t0, V_TYPE);
    a.load_word(t2, t0, V_A);
    a.load_word(t3, t0, V_B);
    a.bri(Cond::Eq, t1, T_STRING, "browscap_value");
    a.li(t3, 0);
    a.label("browscap_value");
    let (key, key_len, value, value_len) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.mov(value, t2);
    a.mov(value_len, t3);
    a.load(key, KEY);
    a.load(key_len, KEY_HIGH);
    a.call(crate::codegen_support::runtime::system::browscap::ENTRY);
    a.jmp("done");
}

// Frame slots of `__rt_ini_int`.
const NEGATIVE: usize = 8;
const INT_FRAME: usize = 32;

/// Emits `__rt_ini_int(value)`: `get_int_val()`, the C `int` of an integer value, or C's
/// `atoi()` of a string one: blanks skipped, a sign, then digits, saturating at the `long`
/// bounds before the cast to `int`.
fn emit_int(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ini parser integer operand ---");
    emitter.label_global(INT);
    abi::emit_frame_prologue(emitter, INT_FRAME);
    let mut a = Asm::new(emitter, INT);
    let [value, len, i, c, acc, digits] = a.t;
    let ret = a.ret;
    let argument = a.arg(0);
    a.mov(value, argument);
    a.load_word(c, value, V_TYPE);
    a.bri(Cond::Ne, c, T_LONG, "string");
    a.load_word(ret, value, V_A);
    a.sign_extend(ret, 4);
    a.jmp("done");

    a.label("string");
    a.load_word(len, value, V_B);
    a.load_word(value, value, V_A);
    a.li(i, 0);
    a.label("blank");
    a.br(Cond::Hs, i, len, "sign");
    a.ldrb(c, value, i);
    a.bri(Cond::Eq, c, b' ' as i64, "blank_next");
    a.bri(Cond::Lo, c, 9, "sign");
    a.bri(Cond::Hi, c, 13, "sign");
    a.label("blank_next");
    a.addi(i, 1);
    a.jmp("blank");
    a.label("sign");
    a.li(c, 0);
    a.store(c, NEGATIVE);
    a.br(Cond::Hs, i, len, "digits");
    a.ldrb(c, value, i);
    a.bri(Cond::Eq, c, b'+' as i64, "signed");
    a.bri(Cond::Ne, c, b'-' as i64, "digits");
    a.li(c, 1);
    a.store(c, NEGATIVE);
    a.label("signed");
    a.addi(i, 1);
    a.label("digits");
    a.li(acc, 0);
    a.li(digits, 0);
    a.label("digit");
    a.br(Cond::Hs, i, len, "parsed");
    a.ldrb(c, value, i);
    a.subi(c, b'0' as u32);
    a.bri(Cond::Hi, c, 9, "parsed");
    a.addi(i, 1);
    a.note("-- leading zeros are not significant; a twentieth digit overflows --");
    a.bri(Cond::Ne, acc, 0, "significant");
    a.bri(Cond::Eq, c, 0, "digit");
    a.label("significant");
    a.addi(digits, 1);
    a.bri(Cond::Hi, digits, 19, "digit");
    ops::mul10_add(&mut a, acc, c);
    a.jmp("digit");

    a.label("parsed");
    a.bri(Cond::Hi, digits, 19, "overflow");
    a.load(c, NEGATIVE);
    a.li(len, i64::MAX);
    a.bri(Cond::Eq, c, 0, "bounded");
    a.li(len, i64::MIN);
    a.label("bounded");
    a.br(Cond::Hi, acc, len, "overflow");
    a.mov(ret, acc);
    a.bri(Cond::Eq, c, 0, "cast");
    a.li(ret, 0);
    a.sub(ret, acc);
    a.label("cast");
    a.sign_extend(ret, 4);
    a.jmp("done");
    a.label("overflow");
    a.note("-- strtol() saturates: LONG_MAX casts to -1, LONG_MIN to 0 --");
    a.load(c, NEGATIVE);
    a.li(ret, -1);
    a.bri(Cond::Eq, c, 0, "done");
    a.li(ret, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, INT_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target emits the actions with the runtime helpers they rely on.
    #[test]
    fn actions_are_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_ini_actions(&mut emitter);
            let assembly = emitter.output();
            for symbol in [
                ACTION,
                INT,
                "__rt_hash_set",
                "__rt_hash_get",
                "__rt_hash_try_next_index",
                "__rt_hash_normalize_key",
                "__rt_str_persist",
                "__rt_str_numeric_ex",
                "__rt_getenv",
                "__rt_ftoa_into",
                "__rt_php_binary",
                "__rt_diag_warning",
            ] {
                assert!(assembly.contains(symbol), "{name}: {symbol}");
            }
        }
    }
}
