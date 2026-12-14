//! Purpose:
//! Emits the runtime helpers of PHP's ini configuration functions: the live `include_path`
//! directive behind `get_include_path()` / `set_include_path()`, the `get_cfg_var()` table
//! lookup and `ini_parse_quantity()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The program exit path and the web request reset, which call `__rt_include_path_release`.
//!
//! Key details:
//! - `_include_path_ptr` / `_include_path_len` hold the directive once a program changed it: a
//!   heap copy the runtime owns. A zero pointer means "unchanged", and the readers then answer
//!   the startup value the caller passes in, which the lowering emits from `--ini` /
//!   `elephc.toml` (`.` by default). `__rt_include_path_release` drops the copy, which is both
//!   program exit and the per-request reset of a web worker.
//! - Results are fresh `Mixed` cells; `__rt_mixed_from_value` copies a string, so a copy the
//!   runtime is about to free can be boxed first.
//! - `__rt_get_cfg_var` reads a table of `[name, name_len, value, value_len]` words that the
//!   lowering emits into the program's data, one row per configured name.
//! - `__rt_ini_parse_quantity` ports php-src's `zend_ini_parse_quantity_internal()` with the
//!   signed result: trimming, sign, `0x`/`0o`/`0b` and leading-zero octal prefixes, `strtoul`
//!   with its `ERANGE` result, and the `k`/`m`/`g` multipliers. Each php-src diagnostic is
//!   rebuilt byte for byte, including `smart_str_append_escaped()`'s escaping, and sent as
//!   fragments to the warning dispatcher, the escaped value through a 64-byte frame buffer:
//!   no heap block of the helper is live when an error handler runs and throws.

use elephc_memoir::{ValueTag, values::mixed_boxing::{self, TagWidth}};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The words of the live `include_path` copy.
pub(crate) const INCLUDE_PATH_WORDS: [&str; 2] = ["_include_path_ptr", "_include_path_len"];

/// The fixed pieces of the `ini_parse_quantity()` diagnostics.
pub(crate) const INI_QUANTITY_TEXTS: [(&str, &str); 9] = [
    ("_ini_q_quantity", "Invalid quantity \""),
    ("_ini_q_prefix", "Invalid prefix \"0"),
    ("_ini_q_prefix_tail", "\", interpreting as \"0\" for backwards compatibility"),
    ("_ini_q_leading", "\": no valid leading digits, interpreting as \"0\" for backwards compatibility"),
    ("_ini_q_after_prefix", "\": no digits after base prefix, interpreting as \"0\" for backwards compatibility"),
    ("_ini_q_unknown", "\": unknown multiplier \""),
    ("_ini_q_interpreting", "\", interpreting as \""),
    ("_ini_q_compat", "\" for backwards compatibility"),
    ("_ini_q_range", "\": value is out of range, using overflow result for backwards compatibility"),
];

/// Appends the data directives of this module: the `include_path` words and the diagnostic
/// texts, escaped for `.ascii`.
pub(crate) fn emit_ini_config_data(out: &mut String, target: crate::codegen_support::platform::Target) {
    for symbol in INCLUDE_PATH_WORDS {
        out.push_str(&crate::codegen_support::data_section::comm_directive(symbol, 8, target));
    }
    for (symbol, value) in INI_QUANTITY_TEXTS {
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
}

/// Returns the byte length of the text stored at `symbol`.
fn text_len(symbol: &str) -> usize {
    INI_QUANTITY_TEXTS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, value)| value.len())
        .expect("known ini quantity text")
}


// Frame slots of the include_path helpers.
const IP_NEW: usize = 8;
const IP_NEW_LEN: usize = 16;
const IP_STARTUP: usize = 24;
const IP_STARTUP_LEN: usize = 32;
const IP_RESULT: usize = 40;
const IP_COPY: usize = 48;
const IP_ALLOW_NUL: usize = 56;
const IP_FRAME: usize = 80;

// Frame slots of the get_cfg_var lookup.
const CFG_NAME: usize = 8;
const CFG_NAME_LEN: usize = 16;
const CFG_TABLE: usize = 24;
const CFG_COUNT: usize = 32;
const CFG_INDEX: usize = 40;
const CFG_FRAME: usize = 64;

// Frame slots of ini_parse_quantity.
const Q_PTR: usize = 8;
const Q_LEN: usize = 16;
const Q_START: usize = 24;
const Q_END: usize = 32;
const Q_NEG: usize = 40;
const Q_BASE: usize = 48;
const Q_DIGITS_END: usize = 56;
const Q_ACC: usize = 64;
const Q_OVERFLOW: usize = 72;
const Q_KIND: usize = 80;
const Q_RANGE: usize = 88;
const Q_CUTOFF: usize = 96;
const Q_CUTLIM: usize = 104;
const Q_CHAR: usize = 112;
const Q_FILL: usize = 120;
const Q_INDEX: usize = 128;
const Q_ESC_END: usize = 136;
const Q_LAST: usize = 144;
// The `Invalid "<directive>" setting. ` text an ini directive's parse puts before the
// diagnostic, or a zero pointer for `ini_parse_quantity()` itself.
const Q_SETTING: usize = 152;
const Q_SETTING_LEN: usize = 160;
// The 64-byte frame buffer of escaped bytes, between the last slot and the frame footer.
const Q_BUF: usize = 224;
const Q_BUF_SIZE: usize = 64;
const Q_FRAME: usize = 240;
// Flush the buffer before an escape once this many bytes wait: an escape writes at most four,
// and the closing newline one more.
const Q_FLUSH_AT: i64 = 59;

// The diagnostic kinds of ini_parse_quantity, in php-src's order.
const KIND_NO_LEADING: i64 = 1;
const KIND_PREFIX: i64 = 2;
const KIND_AFTER_PREFIX: i64 = 3;
const KIND_UNKNOWN: i64 = 4;
const KIND_TRAILING: i64 = 5;
const KIND_RANGE: i64 = 6;

/// Emits every helper of this module.
pub fn emit_ini_config(emitter: &mut Emitter) {
    assert!(IP_FRAME - 16 >= IP_COPY && CFG_FRAME - 16 >= CFG_INDEX);
    assert!(Q_BUF - Q_BUF_SIZE >= Q_SETTING_LEN && Q_FRAME - 16 >= Q_BUF);
    emit_get_include_path(emitter);
    emit_set_include_path(emitter);
    emit_include_path_release(emitter);
    emit_get_cfg_var(emitter);
    emit_parse_quantity(emitter);
}

/// Boxes the live `include_path` (or the startup value in `IP_STARTUP`) as a `Mixed` string.
fn box_current_include_path(a: &mut Asm<'_>, prefix: &str) {
    let [t0, ..] = a.t;
    let [_, low, high] = a.boxed;
    let startup = format!("{prefix}_startup");
    let boxed = format!("{prefix}_box");
    abi::emit_load_symbol_to_reg(a.e, t0, INCLUDE_PATH_WORDS[0], 0);
    a.branch_const(Cond::Eq, t0, 0, &startup);
    a.store(t0, IP_COPY);
    abi::emit_load_symbol_to_reg(a.e, t0, INCLUDE_PATH_WORDS[1], 0);
    a.load(low, IP_COPY);
    a.mov(high, t0);
    abi::emit_jump(a.e, &boxed);
    a.bind(&startup);
    a.load(low, IP_STARTUP);
    a.load(high, IP_STARTUP_LEN);
    a.bind(&boxed);
    mixed_boxing::emit_tagged(a.e, ValueTag::STRING, TagWidth::Word64);
}

/// Emits `__rt_get_include_path(startup, startup_len)`: a fresh `Mixed` string of the live
/// directive, or of the startup value while the program has not changed it.
fn emit_get_include_path(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: get_include_path ---");
    emitter.label_global("__rt_get_include_path");
    abi::emit_frame_prologue(emitter, IP_FRAME);
    let mut a = Asm::new(emitter, "__rt_get_include_path");
    let (first, second) = (a.arg(0), a.arg(1));
    a.store(first, IP_STARTUP);
    a.store(second, IP_STARTUP_LEN);
    box_current_include_path(&mut a, "__rt_get_include_path");
    abi::emit_frame_restore(a.e, IP_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_set_include_path(new, new_len, startup, startup_len, allow_nul)`.
///
/// Returns `0` when the new path holds a NUL byte and `allow_nul` is zero (the caller throws
/// `set_include_path()`'s `ValueError`; `ini_set()` stores such a value), a boxed `false` for
/// an empty path, which `OnUpdateStringUnempty` refuses, and otherwise a boxed copy of the
/// previous value after installing an owned copy of the new one.
fn emit_set_include_path(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: set_include_path ---");
    emitter.label_global("__rt_set_include_path");
    abi::emit_frame_prologue(emitter, IP_FRAME);
    let mut a = Asm::new(emitter, "__rt_set_include_path");
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [IP_NEW, IP_NEW_LEN, IP_STARTUP, IP_STARTUP_LEN, IP_ALLOW_NUL].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }

    a.note("-- a NUL byte is a ValueError unless the caller is ini_set() --");
    a.load(t1, IP_NEW);
    a.load(t2, IP_NEW_LEN);
    a.load(t0, IP_ALLOW_NUL);
    a.bri(Cond::Ne, t0, 0, "scanned");
    a.li(t0, 0);
    a.label("scan");
    a.br(Cond::Hs, t0, t2, "scanned");
    a.ldrb(t3, t1, t0);
    a.bri(Cond::Eq, t3, 0, "nul");
    a.addi(t0, 1);
    a.jmp("scan");
    a.label("nul");
    a.li(ret, 0);
    a.jmp("done");

    a.label("scanned");
    a.note("-- an empty path is refused with false --");
    a.bri(Cond::Ne, t2, 0, "accept");
    let [_, low, high] = a.boxed;
    a.li(low, 0);
    a.li(high, 0);
    mixed_boxing::emit_tagged(a.e, ValueTag::BOOL, TagWidth::Word64);
    a.jmp("done");

    a.label("accept");
    a.note("-- answer the previous value, then own a copy of the new one --");
    box_current_include_path(&mut a, "__rt_set_include_path_old");
    a.store(ret, IP_RESULT);
    let [pointer, length] = a.text;
    a.load(pointer, IP_NEW);
    a.load(length, IP_NEW_LEN);
    a.call("__rt_str_persist");
    a.store(pointer, IP_COPY);
    abi::emit_load_symbol_to_reg(a.e, ret, INCLUDE_PATH_WORDS[0], 0);
    elephc_memoir::buffers::owned_bytes::emit_release_safe(a.e, ret);
    a.load(t0, IP_COPY);
    abi::emit_store_reg_to_symbol(a.e, t0, INCLUDE_PATH_WORDS[0], 0);
    a.load(t0, IP_NEW_LEN);
    abi::emit_store_reg_to_symbol(a.e, t0, INCLUDE_PATH_WORDS[1], 0);
    a.load(ret, IP_RESULT);
    a.label("done");
    abi::emit_frame_restore(a.e, IP_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_include_path_release`, which frees the owned copy so the startup value is
/// live again: program exit and the web request reset call it.
fn emit_include_path_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: include_path release ---");
    emitter.label_global("__rt_include_path_release");
    abi::emit_frame_prologue(emitter, 16);
    let a = Asm::new(emitter, "__rt_include_path_release");
    let block = a.ret;
    abi::emit_load_symbol_to_reg(a.e, block, INCLUDE_PATH_WORDS[0], 0);
    elephc_memoir::buffers::owned_bytes::emit_release_safe(a.e, block);
    for symbol in INCLUDE_PATH_WORDS {
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_get_cfg_var(name, name_len, table, count)`: a boxed copy of the value whose row
/// matches the name byte for byte, or a boxed `false`.
fn emit_get_cfg_var(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: get_cfg_var ---");
    emitter.label_global("__rt_get_cfg_var");
    abi::emit_frame_prologue(emitter, CFG_FRAME);
    let mut a = Asm::new(emitter, "__rt_get_cfg_var");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    for (index, slot) in [CFG_NAME, CFG_NAME_LEN, CFG_TABLE, CFG_COUNT].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.li(t0, 0);
    a.label("row");
    a.load(t1, CFG_COUNT);
    a.br(Cond::Hs, t0, t1, "missing");
    a.note("-- the row's address: table + index * 32 --");
    a.mov(t1, t0);
    a.shl(t1, 5);
    a.load(t2, CFG_TABLE);
    a.add(t1, t2);
    a.load_word(t2, t1, 8);
    a.load(t3, CFG_NAME_LEN);
    a.br(Cond::Ne, t2, t3, "next");
    a.store(t0, CFG_INDEX);
    a.load_word(t2, t1, 0);
    a.load(t3, CFG_NAME);
    a.li(t4, 0);
    a.label("compare");
    a.load(t0, CFG_NAME_LEN);
    a.br(Cond::Hs, t4, t0, "found");
    a.ldrb(t5, t2, t4);
    a.ldrb(t0, t3, t4);
    a.br(Cond::Ne, t5, t0, "differs");
    a.addi(t4, 1);
    a.jmp("compare");
    a.label("differs");
    a.load(t0, CFG_INDEX);
    a.label("next");
    a.addi(t0, 1);
    a.jmp("row");

    a.label("found");
    let [_, low, high] = a.boxed;
    a.load_word(t0, t1, 24);
    a.load_word(t1, t1, 16);
    a.mov(low, t1);
    a.mov(high, t0);
    mixed_boxing::emit_tagged(a.e, ValueTag::STRING, TagWidth::Word64);
    a.jmp("done");

    a.label("missing");
    a.li(low, 0);
    a.li(high, 0);
    mixed_boxing::emit_tagged(a.e, ValueTag::BOOL, TagWidth::Word64);
    a.label("done");
    abi::emit_frame_restore(a.e, CFG_FRAME);
    abi::emit_return(a.e);
}

/// Branches to `label` when the byte in `byte` is php-src whitespace (space, `\t`, `\n`,
/// `\v`, `\f`, `\r`); `scratch` is clobbered.
pub(super) fn branch_if_space(a: &mut Asm<'_>, byte: &str, scratch: &str, label: &str) {
    a.branch_const(Cond::Eq, byte, 32, label);
    a.mov(scratch, byte);
    a.subi(scratch, 9);
    a.branch_const(Cond::Ls, scratch, 4, label);
}

/// Branches to `label` unless the byte in `byte` is an ASCII digit; `scratch` is clobbered.
pub(super) fn branch_unless_digit(a: &mut Asm<'_>, byte: &str, scratch: &str, label: &str) {
    a.mov(scratch, byte);
    a.subi(scratch, 48);
    a.branch_const(Cond::Hi, scratch, 9, label);
}

/// Stores the integer `value` into the frame slot `slot` through `scratch`.
fn store_const(a: &mut Asm<'_>, scratch: &str, value: i64, slot: usize) {
    a.li(scratch, value);
    a.store(scratch, slot);
}

/// Emits `__rt_ini_parse_quantity(value, value_len)`, which returns the parsed integer, and
/// `__rt_ini_parse_quantity_setting(value, value_len, setting, setting_len)`, the parse of an ini
/// directive's value: its diagnostic starts with the `setting` text, as
/// `zend_ini_parse_quantity_warn()` prefixes `Invalid "<directive>" setting. `.
///
/// The plain entry is its own helper that tail-calls the setting entry without a setting, so
/// neither global symbol branches into a label of the other: each stays one atom under macOS
/// `-dead_strip` and one section under `--gc-sections`.
fn emit_parse_quantity(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ini_parse_quantity ---");
    emitter.label_global("__rt_ini_parse_quantity");
    let target = emitter.target;
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 2), 0);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 3), 0);
    abi::emit_jump(emitter, "__rt_ini_parse_quantity_setting");
    emitter.label_global("__rt_ini_parse_quantity_setting");
    abi::emit_frame_prologue(emitter, Q_FRAME);
    let mut a = Asm::new(emitter, "__rt_ini_parse_quantity");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let (first, second) = (a.arg(0), a.arg(1));
    let (setting, setting_len) = (a.arg(2), a.arg(3));
    a.note("-- a null setting text selects ini_parse_quantity()'s own diagnostic --");
    a.store(setting, Q_SETTING);
    a.store(setting_len, Q_SETTING_LEN);
    a.store(first, Q_PTR);
    a.store(second, Q_LEN);
    for slot in [Q_NEG, Q_ACC, Q_OVERFLOW, Q_KIND, Q_RANGE] {
        store_const(&mut a, t0, 0, slot);
    }

    a.note("-- trim php-src whitespace from both ends --");
    a.load(t0, Q_PTR);
    a.li(t1, 0);
    a.load(t2, Q_LEN);
    a.label("lead");
    a.br(Cond::Hs, t1, t2, "trail");
    a.ldrb(t3, t0, t1);
    let lead_skip = a.local("lead_skip");
    branch_if_space(&mut a, t3, t4, &lead_skip);
    a.jmp("trail");
    a.label("lead_skip");
    a.addi(t1, 1);
    a.jmp("lead");
    a.label("trail");
    a.br(Cond::Hs, t1, t2, "trimmed");
    a.mov(t4, t2);
    a.subi(t4, 1);
    a.ldrb(t3, t0, t4);
    let trail_skip = a.local("trail_skip");
    branch_if_space(&mut a, t3, t5, &trail_skip);
    a.jmp("trimmed");
    a.label("trail_skip");
    a.subi(t2, 1);
    a.jmp("trail");
    a.label("trimmed");
    a.store(t2, Q_END);
    a.br(Cond::Eq, t1, t2, "zero");

    a.note("-- an optional sign, then a digit is required --");
    a.ldrb(t3, t0, t1);
    a.bri(Cond::Eq, t3, 43, "plus");
    a.bri(Cond::Ne, t3, 45, "signed");
    store_const(&mut a, t4, 1, Q_NEG);
    a.label("plus");
    a.addi(t1, 1);
    a.label("signed");
    a.store(t1, Q_START);
    a.br(Cond::Hs, t1, t2, "no_leading");
    a.ldrb(t3, t0, t1);
    let no_leading = a.local("no_leading");
    branch_unless_digit(&mut a, t3, t4, &no_leading);

    a.note("-- a 0 followed by a non-digit is a prefix, a multiplier or an error --");
    a.bri(Cond::Ne, t3, 48, "decimal");
    a.mov(t4, t1);
    a.addi(t4, 1);
    a.br(Cond::Eq, t4, t2, "zero");
    a.ldrb(t3, t0, t4);
    let not_digit = a.local("prefixed");
    branch_unless_digit(&mut a, t3, t5, &not_digit);
    a.jmp("octal");
    a.label("prefixed");
    for letter in [b'g', b'G', b'm', b'M', b'k', b'K'] {
        a.bri(Cond::Eq, t3, i64::from(letter), "octal");
    }
    for (letter, base) in [(b'x', 16), (b'X', 16), (b'o', 8), (b'O', 8), (b'b', 2), (b'B', 2)] {
        let next = a.fresh("not_prefix");
        a.branch_const(Cond::Ne, t3, i64::from(letter), &next);
        a.li(t5, base);
        a.jmp("base_prefix");
        a.bind(&next);
    }
    a.store(t3, Q_CHAR);
    store_const(&mut a, t4, KIND_PREFIX, Q_KIND);
    a.jmp("warn");

    a.label("base_prefix");
    a.note("-- digits must follow the prefix directly: no space, sign or second prefix --");
    a.store(t5, Q_BASE);
    a.addi(t1, 2);
    a.store(t1, Q_START);
    a.br(Cond::Eq, t1, t2, "after_prefix");
    a.ldrb(t3, t0, t1);
    let after_prefix = a.local("after_prefix");
    branch_if_space(&mut a, t3, t4, &after_prefix);
    a.bri(Cond::Eq, t3, 43, "after_prefix");
    a.bri(Cond::Eq, t3, 45, "after_prefix");
    a.bri(Cond::Ne, t3, 48, "set_limits");
    a.mov(t4, t1);
    a.addi(t4, 1);
    a.br(Cond::Eq, t4, t2, "set_limits");
    a.ldrb(t3, t0, t4);
    for letter in [b'x', b'X', b'o', b'O'] {
        a.bri(Cond::Eq, t3, i64::from(letter), "after_prefix");
    }
    a.bri(Cond::Eq, t5, 16, "set_limits");
    a.bri(Cond::Eq, t3, i64::from(b'b'), "after_prefix");
    a.bri(Cond::Eq, t3, i64::from(b'B'), "after_prefix");
    a.jmp("set_limits");

    a.label("octal");
    a.li(t5, 8);
    a.store(t5, Q_BASE);
    a.jmp("set_limits");
    a.label("decimal");
    a.li(t5, 10);
    a.store(t5, Q_BASE);

    a.label("set_limits");
    a.note("-- strtoul's cutoff and cutlim for the base --");
    for (base, cutoff, cutlim) in [
        (2_i64, u64::MAX / 2, 1_i64),
        (8, u64::MAX / 8, 7),
        (10, u64::MAX / 10, 5),
        (16, u64::MAX / 16, 15),
    ] {
        let next = a.fresh("limits");
        a.branch_const(Cond::Ne, t5, base, &next);
        a.li(t3, cutoff as i64);
        a.store(t3, Q_CUTOFF);
        store_const(&mut a, t3, cutlim, Q_CUTLIM);
        a.bind(&next);
    }

    a.note("-- strtoul: accumulate the digits of the base, saturating on overflow --");
    a.load(t4, Q_PTR);
    a.load(t1, Q_START);
    a.li(t2, 0);
    a.label("digit");
    a.load(t0, Q_END);
    a.br(Cond::Hs, t1, t0, "digits_done");
    a.ldrb(t3, t4, t1);
    a.subi(t3, 48);
    a.bri(Cond::Ls, t3, 9, "digit_value");
    a.subi(t3, 17);
    a.bri(Cond::Ls, t3, 25, "letter_value");
    a.subi(t3, 32);
    a.bri(Cond::Ls, t3, 25, "letter_value");
    a.jmp("digits_done");
    a.label("letter_value");
    a.addi(t3, 10);
    a.label("digit_value");
    a.br(Cond::Hs, t3, t5, "digits_done");
    a.load(t0, Q_CUTOFF);
    a.br(Cond::Hi, t2, t0, "saturate");
    a.br(Cond::Lo, t2, t0, "accumulate");
    a.load(t0, Q_CUTLIM);
    a.br(Cond::Hi, t3, t0, "saturate");
    a.label("accumulate");
    a.bri(Cond::Eq, t5, 10, "times_ten");
    a.bri(Cond::Eq, t5, 16, "times_sixteen");
    a.bri(Cond::Eq, t5, 8, "times_eight");
    a.shl(t2, 1);
    a.jmp("add_digit");
    a.label("times_eight");
    a.shl(t2, 3);
    a.jmp("add_digit");
    a.label("times_sixteen");
    a.shl(t2, 4);
    a.jmp("add_digit");
    a.label("times_ten");
    a.mov(t0, t2);
    a.shl(t2, 3);
    a.shl(t0, 1);
    a.add(t2, t0);
    a.label("add_digit");
    a.add(t2, t3);
    a.jmp("next_digit");
    a.label("saturate");
    store_const(&mut a, t0, 1, Q_RANGE);
    a.label("next_digit");
    a.addi(t1, 1);
    a.jmp("digit");

    a.label("digits_done");
    a.store(t1, Q_DIGITS_END);
    a.note("-- ERANGE keeps ULONG_MAX; otherwise apply the sign to the signed result --");
    a.load(t0, Q_RANGE);
    a.bri(Cond::Eq, t0, 0, "in_range");
    a.li(t2, -1);
    store_const(&mut a, t0, 1, Q_OVERFLOW);
    a.jmp("signed_done");
    a.label("in_range");
    a.load(t0, Q_NEG);
    a.bri(Cond::Ge, t2, 0, "fits");
    a.bri(Cond::Eq, t0, 0, "too_large");
    a.li(t3, i64::MIN);
    a.br(Cond::Eq, t2, t3, "signed_done");
    a.label("too_large");
    store_const(&mut a, t0, 1, Q_OVERFLOW);
    a.jmp("signed_done");
    a.label("fits");
    a.bri(Cond::Eq, t0, 0, "signed_done");
    a.li(t3, 0);
    a.sub(t3, t2);
    a.mov(t2, t3);
    a.label("signed_done");
    a.store(t2, Q_ACC);

    a.load(t0, Q_START);
    a.br(Cond::Eq, t1, t0, "no_leading");
    a.note("-- whitespace may separate the digits from the multiplier --");
    a.load(t4, Q_PTR);
    a.load(t5, Q_END);
    a.label("gap");
    a.br(Cond::Hs, t1, t5, "gap_done");
    a.ldrb(t3, t4, t1);
    let gap_skip = a.local("gap_skip");
    branch_if_space(&mut a, t3, t0, &gap_skip);
    a.jmp("gap_done");
    a.label("gap_skip");
    a.addi(t1, 1);
    a.jmp("gap");
    a.label("gap_done");
    a.store(t1, Q_DIGITS_END);
    a.br(Cond::Eq, t1, t5, "end");

    a.note("-- the last byte is the multiplier --");
    a.mov(t0, t5);
    a.subi(t0, 1);
    a.ldrb(t3, t4, t0);
    for (letters, bits) in [([b'g', b'G'], 30_u32), ([b'm', b'M'], 20), ([b'k', b'K'], 10)] {
        let label = format!("factor_{bits}");
        for letter in letters {
            a.bri(Cond::Eq, t3, i64::from(letter), &label);
        }
    }
    store_const(&mut a, t0, KIND_UNKNOWN, Q_KIND);
    a.jmp("warn");
    for bits in [30_u32, 20, 10] {
        a.label(&format!("factor_{bits}"));
        let factor = 1_i64 << bits;
        let checked = a.fresh("factor_checked");
        let negative = a.fresh("factor_negative");
        a.load(t0, Q_OVERFLOW);
        a.branch_const(Cond::Ne, t0, 0, &checked);
        a.load(t2, Q_ACC);
        a.branch_const(Cond::Le, t2, 0, &negative);
        a.li(t3, i64::MAX / factor);
        a.branch(Cond::Le, t2, t3, &checked);
        store_const(&mut a, t0, 1, Q_OVERFLOW);
        abi::emit_jump(a.e, &checked);
        a.bind(&negative);
        a.li(t3, i64::MIN / factor);
        a.branch(Cond::Ge, t2, t3, &checked);
        store_const(&mut a, t0, 1, Q_OVERFLOW);
        a.bind(&checked);
        a.load(t2, Q_ACC);
        a.shl(t2, bits);
        a.store(t2, Q_ACC);
        a.jmp("multiplied");
    }
    a.label("multiplied");
    a.load(t1, Q_DIGITS_END);
    a.load(t0, Q_END);
    a.subi(t0, 1);
    a.br(Cond::Eq, t1, t0, "end");
    store_const(&mut a, t0, KIND_TRAILING, Q_KIND);
    a.jmp("warn");

    a.label("end");
    a.load(t0, Q_OVERFLOW);
    a.bri(Cond::Eq, t0, 0, "done");
    store_const(&mut a, t0, KIND_RANGE, Q_KIND);
    a.jmp("warn");

    a.label("no_leading");
    store_const(&mut a, t0, KIND_NO_LEADING, Q_KIND);
    a.jmp("warn");
    a.label("after_prefix");
    store_const(&mut a, t0, KIND_AFTER_PREFIX, Q_KIND);
    a.jmp("warn");
    a.label("zero");
    store_const(&mut a, t0, 0, Q_ACC);
    a.jmp("done");

    emit_quantity_warning(&mut a);

    a.label("done");
    a.load(ret, Q_ACC);
    abi::emit_frame_restore(a.e, Q_FRAME);
    abi::emit_return(a.e);
}

/// Sends the bytes waiting in the frame buffer as a warning fragment and empties it.
fn flush(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let empty = a.fresh("flush_empty");
    a.load(t0, Q_FILL);
    a.branch_const(Cond::Eq, t0, 0, &empty);
    let [pointer, length] = a.message;
    a.load(length, Q_FILL);
    a.area(pointer, Q_BUF);
    a.call("__rt_diag_warning_fragment");
    store_const(a, t0, 0, Q_FILL);
    a.bind(&empty);
}

/// Sends `count` bytes of the data symbol `symbol` as a warning fragment, after the buffer.
fn send_symbol(a: &mut Asm<'_>, symbol: &str, count: usize) {
    flush(a);
    let [pointer, length] = a.message;
    a.symbol(pointer, symbol);
    a.li(length, count as i64);
    a.call("__rt_diag_warning_fragment");
}

/// Sends one of this module's diagnostic texts as a warning fragment.
fn send_text(a: &mut Asm<'_>, symbol: &str) {
    send_symbol(a, symbol, text_len(symbol));
}

/// Buffers the value bytes from the index in `start` (0 when `None`) up to the index in
/// `end_slot`, escaped as `smart_str_append_escaped()` does: a byte below 32, a backslash or
/// a byte above 126 becomes `\n`, `\r`, `\t`, `\f`, `\v`, `\\`, `\e` or `\xHH`.
fn append_escaped(a: &mut Asm<'_>, start: Option<usize>, end_slot: usize) {
    let [t0, t1, t2, t3, ..] = a.t;
    let looped = a.fresh("escape");
    let room = a.fresh("escape_room");
    let escape = a.fresh("escape_byte");
    let put = a.fresh("escape_put");
    let done = a.fresh("escape_done");
    match start {
        Some(slot) => a.load(t0, slot),
        None => a.li(t0, 0),
    }
    a.store(t0, Q_INDEX);
    a.load(t0, end_slot);
    a.store(t0, Q_ESC_END);
    a.bind(&looped);
    a.load(t0, Q_INDEX);
    a.load(t1, Q_ESC_END);
    a.branch(Cond::Hs, t0, t1, &done);
    a.load(t1, Q_FILL);
    a.branch_const(Cond::Lo, t1, Q_FLUSH_AT, &room);
    flush(a);
    a.bind(&room);
    a.load(t0, Q_INDEX);
    a.load(t2, Q_PTR);
    a.ldrb(t3, t2, t0);
    a.area(t2, Q_BUF);
    a.load(t1, Q_FILL);
    a.branch_const(Cond::Lo, t3, 32, &escape);
    a.branch_const(Cond::Eq, t3, 92, &escape);
    a.branch_const(Cond::Hi, t3, 126, &escape);
    a.mov(t0, t3);
    abi::emit_jump(a.e, &put);
    a.bind(&escape);
    a.li(t0, 92);
    a.strb(t0, t2, t1);
    a.addi(t1, 1);
    for (byte, letter) in [(10, b'n'), (13, b'r'), (9, b't'), (12, b'f'), (11, b'v'), (92, b'\\'), (27, b'e')] {
        let other = a.fresh("escape_other");
        a.branch_const(Cond::Ne, t3, byte, &other);
        a.li(t0, i64::from(letter));
        abi::emit_jump(a.e, &put);
        a.bind(&other);
    }
    a.li(t0, i64::from(b'x'));
    a.strb(t0, t2, t1);
    a.addi(t1, 1);
    for high in [true, false] {
        let decimal = a.fresh("hex_decimal");
        let ready = a.fresh("hex_ready");
        a.mov(t0, t3);
        if high {
            a.shr(t0, 4);
        } else {
            a.keep_low(t0, 4);
        }
        a.branch_const(Cond::Lo, t0, 10, &decimal);
        a.addi(t0, u32::from(b'A') - 10);
        abi::emit_jump(a.e, &ready);
        a.bind(&decimal);
        a.addi(t0, u32::from(b'0'));
        a.bind(&ready);
        if high {
            a.strb(t0, t2, t1);
            a.addi(t1, 1);
        }
    }
    a.bind(&put);
    a.strb(t0, t2, t1);
    a.addi(t1, 1);
    a.store(t1, Q_FILL);
    a.load(t0, Q_INDEX);
    a.addi(t0, 1);
    a.store(t0, Q_INDEX);
    abi::emit_jump(a.e, &looped);
    a.bind(&done);
}

/// Emits the `warn` block: sends the diagnostic of `Q_KIND` as fragments and raises it. Kinds
/// 1 to 3 answer 0, the others the value already stored in `Q_ACC`.
///
/// The pieces go to `__rt_diag_warning_fragment` straight from their data symbols, and the
/// escaped value through a frame buffer, so nothing this helper owns is live when the
/// dispatcher runs an error handler that may throw.
fn emit_quantity_warning(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    a.label("warn");
    a.load(t0, Q_KIND);
    a.bri(Cond::Gt, t0, KIND_AFTER_PREFIX, "message");
    store_const(a, t0, 0, Q_ACC);
    a.label("message");
    store_const(a, t0, 0, Q_FILL);
    send_symbol(a, "_rt_warning_prefix", "Warning: ".len());
    a.load(t0, Q_SETTING);
    a.bri(Cond::Eq, t0, 0, "setting_sent");
    let [pointer, length] = a.message;
    a.load(length, Q_SETTING_LEN);
    a.load(pointer, Q_SETTING);
    a.call("__rt_diag_warning_fragment");
    a.label("setting_sent");
    a.load(t0, Q_KIND);
    a.bri(Cond::Ne, t0, KIND_PREFIX, "quantity_message");
    send_text(a, "_ini_q_prefix");
    a.note("-- php-src prints the byte with %c, so a NUL ends the message --");
    a.load(t0, Q_CHAR);
    a.bri(Cond::Eq, t0, 0, "raise");
    a.area(t1, Q_BUF);
    a.li(t2, 0);
    a.strb(t0, t1, t2);
    store_const(a, t0, 1, Q_FILL);
    send_text(a, "_ini_q_prefix_tail");
    a.jmp("raise");

    a.label("quantity_message");
    send_text(a, "_ini_q_quantity");
    append_escaped(a, None, Q_LEN);
    a.load(t0, Q_KIND);
    for (kind, symbol) in [
        (KIND_NO_LEADING, "_ini_q_leading"),
        (KIND_AFTER_PREFIX, "_ini_q_after_prefix"),
        (KIND_RANGE, "_ini_q_range"),
    ] {
        let next = a.fresh("kind");
        a.branch_const(Cond::Ne, t0, kind, &next);
        send_text(a, symbol);
        a.jmp("raise");
        a.bind(&next);
        a.load(t0, Q_KIND);
    }
    a.note("-- the multiplier diagnostics quote the last byte and what was read before it --");
    a.load(t1, Q_END);
    a.subi(t1, 1);
    a.store(t1, Q_LAST);
    a.bri(Cond::Ne, t0, KIND_UNKNOWN, "trailing_message");
    send_text(a, "_ini_q_unknown");
    append_escaped(a, Some(Q_LAST), Q_END);
    send_text(a, "_ini_q_interpreting");
    append_escaped(a, None, Q_DIGITS_END);
    send_text(a, "_ini_q_compat");
    a.jmp("raise");
    a.label("trailing_message");
    send_text(a, "_ini_q_interpreting");
    append_escaped(a, None, Q_DIGITS_END);
    append_escaped(a, Some(Q_LAST), Q_END);
    send_text(a, "_ini_q_compat");

    a.label("raise");
    a.note("-- the closing newline completes the warning --");
    a.load(t1, Q_FILL);
    a.area(t0, Q_BUF);
    a.li(t2, 10);
    a.strb(t2, t0, t1);
    a.addi(t1, 1);
    let [pointer, length] = a.message;
    a.mov(length, t1);
    a.area(pointer, Q_BUF);
    a.call("__rt_diag_warning");
    a.jmp("done");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every helper is emitted on both architectures and calls what it needs.
    #[test]
    fn ini_config_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_ini_config(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_get_include_path:",
                "__rt_set_include_path:",
                "__rt_include_path_release:",
                "__rt_get_cfg_var:",
                "__rt_ini_parse_quantity:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in ["__rt_mixed_from_value", "__rt_str_persist", "__rt_heap_free_safe", "__rt_diag_warning_fragment", "__rt_diag_warning"] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
        }
    }

    /// Verifies the diagnostic texts are emitted with their quotes escaped for `.ascii`.
    #[test]
    fn ini_quantity_texts_escape_their_quotes() {
        let mut out = String::new();
        emit_ini_config_data(&mut out, Target::parse("linux-x86_64").expect("supported target"));
        assert!(out.contains("_ini_q_quantity:\n    .ascii \"Invalid quantity \\\"\""), "{out}");
        assert!(out.contains("_include_path_ptr"));
    }
}
