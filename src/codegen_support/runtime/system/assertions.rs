//! Purpose:
//! Emits the runtime half of PHP's assertions: `assert()`, `assert_options()`, the live
//! `zend.assertions` and `assert.*` directives behind `ini_get()` / `ini_set()` /
//! `ini_restore()`, and their reset at request start and end.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The lowering of the assertion builtins (`crate::codegen::lower_inst::builtins::assert`).
//! - The main and web handler prologues and epilogues, the web request reset and the
//!   application lifecycle (`__rt_assert_reset`).
//!
//! Key details:
//! - The directives are indexed as `ASSERT_DIRECTIVES` lists them: `zend.assertions`, then
//!   `assert.active`, `assert.bail`, `assert.warning`, `assert.callback`, `assert.exception`.
//!   `_assert_values` holds the value each one parses to (the callback's word stays 0),
//!   `_assert_texts` an owned copy of each text once the program changed it (a zero pointer
//!   means "never modified", which is what `ini_restore()` checks), and `_assert_callback` the
//!   callback `assert_options()` or `ini_set()` installed, as an owned `Mixed` cell.
//! - The startup values and texts come from `--ini` / `elephc.toml` and live in the program's
//!   data (`_assert_startup_values`, `_assert_startup_texts`), because this runtime object is
//!   shared between programs; `__rt_assert_reset` installs them.
//! - php-src's handlers set the value first and then raise their deprecation, and the text
//!   changes after the handler succeeded. The helpers follow that order and own nothing while
//!   a diagnostic runs, so an error handler that throws leaks nothing; the text then stays the
//!   previous one, where php-src would have stored the new one.
//! - `assert()` follows php-src's `PHP_FUNCTION(assert)`: nothing happens while
//!   `zend.assertions` is not above 0 or `assert.active` is off; the description then binds
//!   like php's `Throwable|string|null` parameter, by the caller's `strict_types`, before the
//!   assertion's truth is looked at; a Throwable description is thrown as it is; `assert.exception` throws `AssertionError` (code 1, the description as
//!   its message, cut at a NUL byte like php's C string), uncatchable under `assert.bail`;
//!   otherwise `assert.warning` warns and `assert.bail` ends the program with status 0.
//! - Before that, a failed assertion calls the `assert.callback` callback with the file, the
//!   line, null and, when one was given, the whole description. Compiled code binds each
//!   callback to a descriptor where it is installed (`ir_lower::expr::assert_callback`), and the
//!   startup one when `{main}` starts: `_assert_bindings` holds the descriptor, the scope word
//!   and php-src's `Invalid callback ...` text of the current callback and of the startup one,
//!   and `_assert_callback_pending` tells that `_assert_callback` changed since it was bound.
//!   What an error handler throws for the `assert.callback` deprecation waits in
//!   `_assert_deferred_throw` until that code has bound the new callback and called
//!   `__rt_assert_callback_settle`; `__rt_assert_reset` releases one still waiting, so it never
//!   reaches a later program or request.
//!   An exception the callback throws, or the `Error` of an invalid one, is handled as php-src
//!   does. Under `assert.exception=1` it becomes the previous exception of the
//!   `AssertionError`, and `assert.bail` reports that as a fatal uncaught exception and exits
//!   with status 255. Under `assert.exception=0` no `AssertionError` is built: the warning is
//!   skipped when a user error handler takes warnings, the exception is thrown, and
//!   `assert.bail` reports it as `Warning: Uncaught ...` (following `display_errors`, hidden
//!   like a warning) and exits with status 0.
//! - An object of an eval-declared class carries its compiled parent's class id, so with the
//!   eval bridge linked `assert()` asks the bridge, before the class-id tables, whether a
//!   description converts to a string and which class name a refusal prints.
//! - Converting a value to a string can run an object's `__toString()`, which can throw: an
//!   owned cell stays published in a cleanup record of the helper's frame meanwhile, so the
//!   unwinder releases it.

use crate::codegen_support::data_section::comm_directive;
use crate::codegen_support::runtime::exceptions::{emit_protected, UNCAUGHT_WARNING_MODE};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{
    abi, emit::Emitter, emit_array_value_type_stamp, emit_box_current_owned_value_as_mixed,
    emit_box_current_value_as_mixed, platform::Arch, ASSERT_DIRECTIVES,
};
use crate::types::PhpType;

use super::ini_config::{branch_if_space, branch_unless_digit};

/// The defaults of `_assert_values`, which `__rt_assert_reset` replaces with the program's
/// startup values before any PHP code runs.
const DEFAULT_VALUES: [i64; 6] = [1, 1, 0, 1, 0, 1];

/// The fixed pieces of the assertion diagnostics.
pub(crate) const ASSERT_TEXTS: [(&str, &str); 10] = [
    ("_assert_function", "assert(): "),
    ("_assert_default_description", "Assertion"),
    ("_assert_failed", " failed\n"),
    ("_assert_ini_set", "ini_set(): "),
    ("_assert_ini_restore", "ini_restore(): "),
    ("_assert_deprecated", " INI setting is deprecated\n"),
    ("_assert_setting", "Invalid \"zend.assertions\" setting. "),
    ("_assert_php_ini_only", "zend.assertions may be completely enabled or disabled only in php.ini\n"),
    ("_assert_description_type", "assert(): Argument #2 ($description) must be of type Throwable|string|null, "),
    ("_assert_given", " given"),
];

/// The `ValueError` message of an unknown `assert_options()` option.
const OPTIONS_ERROR: (&str, &str) =
    ("_assert_options_error", "assert_options(): Argument #1 ($option) must be an ASSERT_* constant");

/// Directive indexes of `_assert_values` and `_assert_texts`.
const ZEND_ASSERTIONS: i64 = 0;
const ACTIVE: usize = 1;
const BAIL: i64 = 2;
const WARNING: usize = 3;
const CALLBACK: i64 = 4;
const EXCEPTION: usize = 5;

/// `__rt_ini_assert_set` modes, multiplied by 8 and added to the directive index (`ini_set()`
/// is mode 0, the plain index).
const MODE_RESTORE: i64 = 1;
const MODE_OPTIONS: i64 = 2;

/// Runtime value tags of `Mixed` cells.
const TAG_INT: i64 = 0;
const TAG_STRING: i64 = 1;
const TAG_FLOAT: i64 = 2;
const TAG_BOOL: i64 = 3;
const TAG_ARRAY: i64 = 4;
const TAG_ASSOC: i64 = 5;
const TAG_OBJECT: i64 = 6;
const TAG_NULL: i64 = 8;
const TAG_RESOURCE: i64 = 9;
const TAG_CLOSURE: i64 = 10;

/// The `{pointer, length}` rows of `_assert_type_rows`: php's names of the types a description
/// cannot have, the shape of `_class_name_entries`, which names a rejected object's class.
const TYPE_ROWS: [(&str, usize); 8] = [
    ("_unser_type_int", 3),
    ("_unser_type_float", 5),
    ("_unser_type_true", 4),
    ("_unser_type_false", 5),
    ("_unser_type_array", 5),
    ("_unser_type_resource", 8),
    ("_sprintf_closure_class_name", 7),
    ("_unser_type_object", 6),
];
const ROW_INT: i64 = 0;
const ROW_FLOAT: i64 = 1;
const ROW_TRUE: i64 = 2;
const ROW_FALSE: i64 = 3;
const ROW_ARRAY: i64 = 4;
const ROW_RESOURCE: i64 = 5;
const ROW_CLOSURE: i64 = 6;
const ROW_OBJECT: i64 = 7;

/// The flag `__rt_assert`'s description kind carries for a caller under `strict_types`.
pub(crate) const DESCRIPTION_STRICT: i64 = 8;

/// php's `E_ERROR`, the code of an `AssertionError`.
const ASSERTION_ERROR_CODE: i64 = 1;

/// Bytes of one `_assert_bindings` entry: the descriptor, the scope word, and the pointer and
/// length of the `Invalid callback ...` text when the callback cannot be called.
const BINDING_BYTES: usize = 32;
const BINDING_DESCRIPTOR: usize = 0;
const BINDING_SCOPE: usize = 8;
const BINDING_ERROR: usize = 16;
const BINDING_ERROR_LEN: usize = 24;

/// The `_assert_bindings` entry of the callback installed at run time.
pub(crate) const BINDING_CURRENT: i64 = 0;
/// The `_assert_bindings` entry of the startup `assert.callback`.
pub(crate) const BINDING_STARTUP: i64 = 1;
/// The `_assert_bindings` entry a failed `assert()` resolves its callback into, in the scope of
/// the code that called `assert()`, and drops once the callback returned.
pub(crate) const BINDING_FAILURE: i64 = 2;
/// The number of `_assert_bindings` entries.
const BINDINGS: usize = 3;

/// The resolve mode of `__rt_assert` for a callable wrapper's call: the resolver runs only for a
/// callback that no compiled code bound since it was stored.
pub(crate) const RESOLVE_UNBOUND_ONLY: i64 = 1;

/// Appends the data directives of this module.
pub(crate) fn emit_assertions_data(out: &mut String, target: crate::codegen_support::platform::Target) {
    out.push_str(".p2align 3\n.globl _assert_values\n_assert_values:\n");
    for value in DEFAULT_VALUES {
        out.push_str(&format!("    .quad {value}\n"));
    }
    out.push_str(&comm_directive("_assert_texts", 16 * ASSERT_DIRECTIVES.len(), target));
    out.push_str(&comm_directive("_assert_callback", 8, target));
    out.push_str(&comm_directive("_assert_bindings", BINDING_BYTES * BINDINGS, target));
    out.push_str(&comm_directive("_assert_callback_pending", 8, target));
    out.push_str(&comm_directive("_assert_deferred_throw", 8, target));
    out.push_str(".p2align 3\n.globl _assert_names\n_assert_names:\n");
    for (index, name) in ASSERT_DIRECTIVES.iter().enumerate() {
        out.push_str(&format!("    .quad _assert_name_{index}\n    .quad {}\n", name.len()));
    }
    for (index, name) in ASSERT_DIRECTIVES.iter().enumerate() {
        out.push_str(&format!("_assert_name_{index}:\n    .ascii \"{name}\"\n"));
    }
    for (symbol, value) in ASSERT_TEXTS.iter().chain([&OPTIONS_ERROR]) {
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
    out.push_str(".p2align 3\n.globl _assert_type_rows\n_assert_type_rows:\n");
    for (symbol, len) in TYPE_ROWS {
        out.push_str(&format!("    .quad {symbol}\n    .quad {len}\n"));
    }
}

/// Returns the byte length of the text stored at `symbol`.
fn text_len(symbol: &str) -> usize {
    ASSERT_TEXTS
        .iter()
        .chain([&OPTIONS_ERROR])
        .find(|(name, _)| *name == symbol)
        .map(|(_, value)| value.len())
        .expect("known assertion text")
}

// Frame of `__rt_assert`.
const A_TRUTH: usize = 8;
const A_KIND: usize = 16;
const A_FIRST: usize = 24;
const A_SECOND: usize = 32;
const A_MESSAGE: usize = 40;
const A_MESSAGE_LEN: usize = 48;
const A_MESSAGE_OWNED: usize = 56;
const A_DESCRIBED: usize = 64;
const A_THROWABLE: usize = 72;
const A_CELL: usize = 80;
const A_TAG: usize = 88;
const A_PAYLOAD: usize = 96;
const A_STRICT: usize = 104;
/// The exception the callback left, owned until it is thrown or chained.
const A_PENDING: usize = 112;
/// The bit of `E_WARNING` (2) in the `error_reporting` mask.
const E_WARNING_BIT: u32 = 1;
/// The description's length before the NUL cut: the callback receives all of it.
const A_FULL_LEN: usize = 120;
const A_DESCRIPTOR: usize = 128;
const A_SCOPE: usize = 136;
/// The call site, which the callback's own calls republish: put back once it returns.
const A_DIAG_FILE: usize = 144;
const A_DIAG_FILE_LEN: usize = 152;
const A_DIAG_LINE: usize = 160;
const A_ARGS: usize = 168;
const A_ERROR: usize = 176;
const A_ERROR_LEN: usize = 184;
/// The `{pointer, length}` row of a rejected eval class's name. It shares the callback error's
/// slots, which a rejection never reaches; the pointer is the lower word.
const A_NAME: usize = A_ERROR_LEN;
const A_NAME_LEN: usize = A_ERROR;
/// The 24-byte eval bridge result of the class-name lookup: kind, value cell, throwable cell.
/// It shares the cleanup record's area, which is linked only after the result was read.
const A_BRIDGE: usize = A_GUARD;
const A_BRIDGE_VALUE: usize = A_BRIDGE - 8;
/// The call site's compiled resolver, or 0, and its mode: 0, or [`RESOLVE_UNBOUND_ONLY`].
const A_RESOLVER: usize = 192;
const A_RESOLVE_MODE: usize = 200;
/// Whether the callback was resolved into [`BINDING_FAILURE`], which goes once it returned.
const A_RESOLVED: usize = 208;
/// The 48-byte cleanup record that publishes `A_CELL` while a conversion can throw.
const A_GUARD: usize = 256;
const A_FRAME: usize = 272;

// Frame of `__rt_assert_options`.
const O_OPTION: usize = 8;
const O_GIVEN: usize = 16;
const O_CELL: usize = 24;
const O_DIRECTIVE: usize = 32;
const O_OLD: usize = 40;
const O_RESULT: usize = 48;
const O_TAG: usize = 56;
const O_TEXT: usize = 64;
const O_TEXT_LEN: usize = 72;
/// The 48-byte cleanup record that publishes `O_CELL` while its conversion can throw.
const O_GUARD: usize = 128;
const O_FRAME: usize = 144;

// Frame of `__rt_ini_assert_set`.
const S_DIRECTIVE: usize = 8;
const S_MODE: usize = 16;
const S_TEXT: usize = 24;
const S_TEXT_LEN: usize = 32;
const S_VALUE: usize = 40;
const S_NULL: usize = 48;
const S_OLD: usize = 56;
const S_OLD_LEN: usize = 64;
const S_RESULT: usize = 72;
const S_NEGATIVE: usize = 80;
const S_THROWN: usize = 88;
const S_FRAME: usize = 112;

// Frame of `__rt_ini_assert_get` and `__rt_assert_reset`.
const G_DIRECTIVE: usize = 8;
const G_FRAME: usize = 32;

// Frame of the callback binding helpers.
const B_WHICH: usize = 8;
const B_FIRST: usize = 16;
const B_SECOND: usize = 24;
const B_FRAME: usize = 48;

/// Emits every helper of this module. `eval_bridge` tells that the program links the eval
/// bridge, whose symbols `assert()` references only then.
pub fn emit_assertions(emitter: &mut Emitter, eval_bridge: bool) {
    assert!(A_FRAME - 16 >= A_GUARD && A_GUARD - 48 >= A_RESOLVED);
    assert!(O_FRAME - 16 >= O_TEXT_LEN);
    assert!(S_FRAME - 16 >= S_THROWN);
    assert!(G_FRAME - 16 >= G_DIRECTIVE);
    emit_reset(emitter);
    emit_ini_get(emitter);
    emit_ini_set(emitter);
    emit_protected(emitter, "__rt_ini_assert_deprecate", deprecate_body);
    emit_protected(emitter, "__rt_ini_assert_release", release_body);
    emit_protected(emitter, "__rt_ini_assert_unbind", unbind_body);
    emit_protected(emitter, "__rt_assert_resolve", resolve_body);
    emit_assert(emitter, eval_bridge);
    emit_assert_options(emitter);
    emit_callback_bindings(emitter);
    emit_callback_call(emitter);
}

/// Loads into `dst` the address of the `stride`-byte entry `index_slot` names in the table at
/// `symbol`; `scratch` is clobbered.
fn entry_address(a: &mut Asm<'_>, dst: &str, scratch: &str, symbol: &str, index_slot: usize, stride_bits: u32) {
    a.symbol(dst, symbol);
    a.load(scratch, index_slot);
    a.shl(scratch, stride_bits);
    a.add(dst, scratch);
}

/// Boxes a constant tag with zero payload words into a fresh `Mixed` cell in `ret`.
fn box_constant(a: &mut Asm<'_>, tag: i64, payload: i64) {
    let [kind, low, high] = a.boxed;
    a.li(kind, tag);
    a.li(low, payload);
    a.li(high, 0);
    a.call("__rt_mixed_from_value");
}

/// Sends `count` bytes at the data symbol `symbol` as a diagnostic fragment.
fn send_symbol(a: &mut Asm<'_>, symbol: &str, count: usize) {
    let [pointer, length] = a.message;
    a.symbol(pointer, symbol);
    a.li(length, count as i64);
    a.call("__rt_diag_warning_fragment");
}

/// Finishes a diagnostic with this module's text `symbol`, which ends with its newline.
fn raise_with(a: &mut Asm<'_>, symbol: &str) {
    let [pointer, length] = a.message;
    a.symbol(pointer, symbol);
    a.li(length, text_len(symbol) as i64);
    a.call("__rt_diag_warning");
}

/// Emits `__rt_assert_reset`: frees the texts and the callback the program installed, drops the
/// binding a failed assertion's callback left when it exited, releases an exception still
/// waiting in `_assert_deferred_throw`, and puts the startup values back. The prologues call it before any PHP code, the exit path, the end
/// of a web request and the next request's reset after the shutdown functions.
fn emit_reset(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: assertion directives reset ---");
    emitter.label_global("__rt_assert_reset");
    abi::emit_frame_prologue(emitter, G_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_reset");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    for index in 0..ASSERT_DIRECTIVES.len() {
        a.symbol(t1, "_assert_texts");
        a.load_word(ret, t1, 16 * index);
        a.li(t0, 0);
        a.store_word(t0, t1, 16 * index);
        a.store_word(t0, t1, 16 * index + 8);
        a.call("__rt_heap_free_safe");
    }
    a.note("-- RSHUTDOWN drops the callback --");
    a.symbol(t1, "_assert_callback");
    a.load_word(ret, t1, 0);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.bri(Cond::Eq, ret, 0, "unbind");
    a.call("__rt_decref_mixed");
    a.label("unbind");
    drop_current_binding(&mut a);
    a.note("-- an exit inside a failed assertion's callback leaves its failure binding --");
    let which = a.arg(0);
    a.li(which, BINDING_FAILURE);
    a.call("__rt_assert_callback_drop");
    a.note("-- a deferred exception no binding settled goes with the program or request --");
    a.symbol(t1, "_assert_deferred_throw");
    a.load_word(ret, t1, 0);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.bri(Cond::Eq, ret, 0, "values");
    a.call("__rt_decref_object");
    a.label("values");
    a.symbol(t1, "_assert_startup_values");
    a.symbol(t2, "_assert_values");
    for index in 0..ASSERT_DIRECTIVES.len() {
        a.load_word(t0, t1, 8 * index);
        a.store_word(t0, t2, 8 * index);
    }
    abi::emit_frame_restore(a.e, G_FRAME);
    abi::emit_return(a.e);
}

/// Loads the directive's current text into the text registers, or its startup text when the
/// program has not changed it; a zero pointer means the directive has no value.
fn load_current_text(a: &mut Asm<'_>, directive_slot: usize, prefix: &str) {
    let [t0, t1, t2, ..] = a.t;
    let [pointer, length] = a.text;
    let startup = format!("{prefix}_startup");
    let loaded = format!("{prefix}_loaded");
    entry_address(a, t1, t2, "_assert_texts", directive_slot, 4);
    a.load_word(t0, t1, 0);
    a.branch_const(Cond::Eq, t0, 0, &startup);
    a.load_word(length, t1, 8);
    a.mov(pointer, t0);
    abi::emit_jump(a.e, &loaded);
    a.bind(&startup);
    entry_address(a, t1, t2, "_assert_startup_texts", directive_slot, 4);
    a.load_word(t0, t1, 0);
    a.load_word(length, t1, 8);
    a.mov(pointer, t0);
    a.bind(&loaded);
}

/// Boxes the text in the text registers as a fresh `Mixed` string, or null for a zero pointer.
fn box_text(a: &mut Asm<'_>, prefix: &str) {
    let [pointer, length] = a.text;
    let [kind, low, high] = a.boxed;
    let null = format!("{prefix}_box_null");
    let boxed = format!("{prefix}_boxed");
    a.branch_const(Cond::Eq, pointer, 0, &null);
    // The text and box registers overlap differently on each target: move the length first,
    // the pointer second, through a temporary that neither set uses.
    let [t0, ..] = a.t;
    a.mov(t0, pointer);
    a.mov(high, length);
    a.mov(low, t0);
    a.li(kind, TAG_STRING);
    a.call("__rt_mixed_from_value");
    abi::emit_jump(a.e, &boxed);
    a.bind(&null);
    box_constant(a, TAG_NULL, 0);
    a.bind(&boxed);
}

/// Emits `__rt_ini_assert_get(directive)`: a fresh `Mixed` string with the directive's text,
/// or null for an `assert.callback` nothing configured.
fn emit_ini_get(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: assertion directive read ---");
    emitter.label_global("__rt_ini_assert_get");
    abi::emit_frame_prologue(emitter, G_FRAME);
    let mut a = Asm::new(emitter, "__rt_ini_assert_get");
    let directive = a.arg(0);
    a.store(directive, G_DIRECTIVE);
    load_current_text(&mut a, G_DIRECTIVE, "__rt_ini_assert_get");
    box_text(&mut a, "__rt_ini_assert_get");
    abi::emit_frame_restore(a.e, G_FRAME);
    abi::emit_return(a.e);
}

/// Parses the text in `S_TEXT` / `S_TEXT_LEN` as php's `zend_ini_parse_bool()` and stores 0 or
/// 1 in `S_VALUE`: `true`, `yes` and `on` in any case, else whether glibc's `atoi()` is
/// nonzero, which is `strtol()` truncated to an `int`.
fn parse_bool(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.load(t0, S_TEXT);
    a.load(t1, S_TEXT_LEN);
    for word in ["true", "yes", "on"] {
        let next = a.fresh("bool_word");
        a.branch_const(Cond::Ne, t1, word.len() as i64, &next);
        for (index, letter) in word.bytes().enumerate() {
            let matched = a.fresh("bool_letter");
            a.li(t2, index as i64);
            a.ldrb(t3, t0, t2);
            a.branch_const(Cond::Eq, t3, i64::from(letter), &matched);
            a.branch_const(Cond::Ne, t3, i64::from(letter.to_ascii_uppercase()), &next);
            a.bind(&matched);
        }
        a.li(t5, 1);
        a.jmp("bool_done");
        a.bind(&next);
    }
    a.note("-- atoi(): spaces, a sign, then decimal digits --");
    a.li(t2, 0);
    a.label("bool_space");
    a.br(Cond::Hs, t2, t1, "bool_zero");
    a.ldrb(t3, t0, t2);
    let next_space = a.local("bool_next_space");
    branch_if_space(a, t3, t4, &next_space);
    a.jmp("bool_sign");
    a.label("bool_next_space");
    a.addi(t2, 1);
    a.jmp("bool_space");
    a.label("bool_sign");
    a.li(t4, 0);
    a.store(t4, S_NEGATIVE);
    a.bri(Cond::Eq, t3, 43, "bool_skip_sign");
    a.bri(Cond::Ne, t3, 45, "bool_digits");
    a.li(t4, 1);
    a.store(t4, S_NEGATIVE);
    a.label("bool_skip_sign");
    a.addi(t2, 1);
    a.label("bool_digits");
    a.li(t5, 0);
    a.label("bool_digit");
    a.br(Cond::Hs, t2, t1, "bool_number");
    a.ldrb(t3, t0, t2);
    let number = a.local("bool_number");
    branch_unless_digit(a, t3, t4, &number);
    a.addi(t2, 1);
    a.subi(t3, 48);
    a.note("-- strtol() saturates once acc * 10 + digit leaves the long range --");
    a.li(t4, i64::MAX / 10);
    a.br(Cond::Hi, t5, t4, "bool_saturated");
    a.br(Cond::Lo, t5, t4, "bool_accumulate");
    a.bri(Cond::Gt, t3, i64::MAX % 10, "bool_saturated");
    a.label("bool_accumulate");
    a.mov(t4, t5);
    a.shl(t4, 3);
    a.shl(t5, 1);
    a.add(t5, t4);
    a.add(t5, t3);
    a.jmp("bool_digit");
    a.label("bool_saturated");
    a.note("-- LONG_MAX keeps nonzero low bits as an int, LONG_MIN does not --");
    a.load(t4, S_NEGATIVE);
    a.bri(Cond::Ne, t4, 0, "bool_zero");
    a.li(t5, 1);
    a.jmp("bool_done");
    a.label("bool_number");
    a.note("-- the int keeps the low 32 bits, and negating them keeps them nonzero --");
    a.shl(t5, 32);
    a.bri(Cond::Eq, t5, 0, "bool_zero");
    a.li(t5, 1);
    a.jmp("bool_done");
    a.label("bool_zero");
    a.li(t5, 0);
    a.label("bool_done");
    a.store(t5, S_VALUE);
}

/// Emits `__rt_ini_assert_set(code, text, text_len)`: changes one directive the way php-src's
/// `zend_alter_ini_entry_ex()` and `zend_restore_ini_entry()` do and answers the previous text
/// as a fresh `Mixed` string (null for a directive without one), null for the restore of an
/// unmodified directive, or false when the handler refuses the value.
///
/// `code` is the directive index plus 8 times the mode: 0 is `ini_set()`, 1 is
/// `ini_restore()`, which ignores the text and goes back to the startup one, and 2 is
/// `assert_options()`, whose stage raises no deprecation.
///
/// The deprecation comes where php-src's handlers raise it: after a switch's value, and
/// between dropping the old callback and storing the new one. An exception an error handler
/// throws for it is rethrown once the value and the text have changed, because php-src's
/// handler and `zend_alter_ini_entry_ex()` go on with the exception pending.
fn emit_ini_set(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: assertion directive write ---");
    emitter.label_global("__rt_ini_assert_set");
    abi::emit_frame_prologue(emitter, S_FRAME);
    let mut a = Asm::new(emitter, "__rt_ini_assert_set");
    let [t0, t1, t2, ..] = a.t;
    let (code, text, text_len_reg) = (a.arg(0), a.arg(1), a.arg(2));
    a.store(text, S_TEXT);
    a.store(text_len_reg, S_TEXT_LEN);
    a.mov(t0, code);
    a.mov(t1, t0);
    a.shr(t1, 3);
    a.store(t1, S_MODE);
    a.keep_low(t0, 3);
    a.store(t0, S_DIRECTIVE);
    a.li(t0, 0);
    a.store(t0, S_NULL);
    a.store(t0, S_THROWN);

    a.load(t0, S_MODE);
    a.bri(Cond::Ne, t0, MODE_RESTORE, "value");
    a.note("-- ini_restore() only acts on a modified directive, with its startup text --");
    entry_address(&mut a, t1, t2, "_assert_texts", S_DIRECTIVE, 4);
    a.load_word(t0, t1, 0);
    a.bri(Cond::Ne, t0, 0, "restore");
    box_constant(&mut a, TAG_NULL, 0);
    a.jmp("done");
    a.label("restore");
    entry_address(&mut a, t1, t2, "_assert_startup_texts", S_DIRECTIVE, 4);
    a.load_word(t0, t1, 0);
    a.store(t0, S_TEXT);
    a.load_word(t0, t1, 8);
    a.store(t0, S_TEXT_LEN);
    a.load(t0, S_TEXT);
    a.bri(Cond::Ne, t0, 0, "value");
    a.li(t0, 1);
    a.store(t0, S_NULL);

    a.label("value");
    a.load(t0, S_DIRECTIVE);
    a.bri(Cond::Eq, t0, ZEND_ASSERTIONS, "assertions");
    a.bri(Cond::Eq, t0, CALLBACK, "callback");
    a.note("-- the switches: php's handlers set the value, then deprecate turning them off --");
    parse_bool(&mut a);
    entry_address(&mut a, t1, t2, "_assert_values", S_DIRECTIVE, 3);
    a.load(t0, S_VALUE);
    a.store_word(t0, t1, 0);
    a.load(t1, S_DIRECTIVE);
    a.bri(Cond::Eq, t1, BAIL, "bail_value");
    a.bri(Cond::Eq, t0, 0, "deprecated");
    a.jmp("texts");
    a.label("bail_value");
    a.bri(Cond::Ne, t0, 0, "deprecated");
    a.jmp("texts");

    a.label("assertions");
    a.note("-- OnUpdateAssertions(): a quantity, refused when it crosses below 0 --");
    let (value, value_len, setting, setting_len) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.load(value, S_TEXT);
    a.load(value_len, S_TEXT_LEN);
    a.symbol(setting, "_assert_setting");
    a.li(setting_len, text_len("_assert_setting") as i64);
    a.call("__rt_ini_parse_quantity_setting");
    let ret = a.ret;
    a.store(ret, S_VALUE);
    a.symbol(t1, "_assert_values");
    a.load_word(t0, t1, 0);
    a.load(t2, S_VALUE);
    a.br(Cond::Eq, t0, t2, "texts");
    a.bri(Cond::Lt, t0, 0, "refused");
    a.bri(Cond::Lt, t2, 0, "refused");
    a.store_word(t2, t1, 0);
    a.jmp("texts");
    a.label("refused");
    send_symbol(&mut a, "_rt_warning_prefix", "Warning: ".len());
    raise_with(&mut a, "_assert_php_ini_only");
    box_constant(&mut a, TAG_BOOL, 0);
    a.jmp("done");

    a.label("callback");
    a.note("-- OnChangeCallback() at run time: the callback restarts from the new text --");
    release_callback(&mut a, "callback_dropped");
    unbind_current(&mut a, "callback_dropped_unbound");
    a.load(t0, S_NULL);
    a.bri(Cond::Ne, t0, 0, "texts");
    a.load(t0, S_TEXT_LEN);
    a.bri(Cond::Eq, t0, 0, "texts");
    a.note("-- the deprecation comes between dropping the old callback and storing the new one --");
    deprecate(&mut a, "callback");
    a.note("-- the error handler may have installed a callback meanwhile: the new one replaces it --");
    release_callback(&mut a, "callback_replaced");
    unbind_current(&mut a, "callback_replaced_unbound");
    let [kind, low, high] = a.boxed;
    a.load(high, S_TEXT_LEN);
    a.load(low, S_TEXT);
    a.li(kind, TAG_STRING);
    a.call("__rt_mixed_from_value");
    a.symbol(t1, "_assert_callback");
    a.store_word(ret, t1, 0);
    mark_callback_pending(&mut a);
    a.jmp("texts");

    a.label("deprecated");
    deprecate(&mut a, "switch");

    a.label("texts");
    a.note("-- the handler succeeded: the text changes hands and the caller gets the old one --");
    entry_address(&mut a, t1, t2, "_assert_texts", S_DIRECTIVE, 4);
    a.load_word(t0, t1, 0);
    a.store(t0, S_OLD);
    a.load_word(t0, t1, 8);
    a.store(t0, S_OLD_LEN);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.store_word(t0, t1, 8);
    a.load(t0, S_MODE);
    a.bri(Cond::Eq, t0, MODE_RESTORE, "answer");
    let [pointer, length] = a.text;
    a.load(pointer, S_TEXT);
    a.load(length, S_TEXT_LEN);
    a.call("__rt_str_persist");
    a.mov(t0, pointer);
    entry_address(&mut a, t1, t2, "_assert_texts", S_DIRECTIVE, 4);
    a.store_word(t0, t1, 0);
    a.store_word(length, t1, 8);

    a.label("answer");
    a.load(t0, S_OLD);
    a.bri(Cond::Eq, t0, 0, "answer_startup");
    a.load(pointer, S_OLD);
    a.load(length, S_OLD_LEN);
    box_text(&mut a, "__rt_ini_assert_set_old");
    a.store(ret, S_RESULT);
    a.load(ret, S_OLD);
    a.call("__rt_heap_free_safe");
    a.load(ret, S_RESULT);
    a.jmp("done");
    a.label("answer_startup");
    entry_address(&mut a, t1, t2, "_assert_startup_texts", S_DIRECTIVE, 4);
    a.load_word(t0, t1, 0);
    a.load_word(length, t1, 8);
    a.mov(pointer, t0);
    box_text(&mut a, "__rt_ini_assert_set_startup");

    a.label("done");
    a.load(t0, S_THROWN);
    a.bri(Cond::Eq, t0, 0, "return");
    a.load(t1, S_DIRECTIVE);
    a.bri(Cond::Eq, t1, CALLBACK, "deferred");
    a.note("-- the change is complete: what the error handler threw leaves the call now --");
    a.call("__rt_decref_mixed");
    a.load(t0, S_THROWN);
    a.symbol(t1, "_exc_value");
    a.store_word(t0, t1, 0);
    abi::emit_frame_restore(a.e, S_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("deferred");
    a.note("-- the caller binds the new callback first, then __rt_assert_callback_settle throws --");
    a.symbol(t1, "_assert_deferred_throw");
    a.store_word(t0, t1, 0);
    a.label("return");
    abi::emit_frame_restore(a.e, S_FRAME);
    abi::emit_return(a.e);
}

/// Takes the callback cell out of `_assert_callback` and releases it through
/// `__rt_ini_assert_release`, then binds `tag`. A destructor that throws does not stop the
/// change: as php-src's `zend_objects_destroy_object()` does, the new exception takes the one
/// waiting in `S_THROWN` as its previous and waits there in turn.
fn release_callback(a: &mut Asm<'_>, tag: &str) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, tag);
    let cell = a.arg(0);
    a.mov(cell, t0);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.call("__rt_ini_assert_release");
    a.bri(Cond::Eq, ret, 0, tag);
    wait_thrown(a, &format!("{tag}_thrown"));
    a.label(tag);
}

/// Moves the throwable a protected helper left in `_exc_value` into `S_THROWN`, as
/// [`chain_thrown`] does; `skip` is a fresh local label name.
fn wait_thrown(a: &mut Asm<'_>, skip: &str) {
    chain_thrown(a, S_THROWN, skip);
}

/// Moves the throwable in `_exc_value` into the frame slot `slot`, chaining the one already
/// waiting there as its previous (`zend_exception_set_previous()`); `skip` is a fresh local
/// label name.
fn chain_thrown(a: &mut Asm<'_>, slot: usize, skip: &str) {
    let [t0, t1, t2, ..] = a.t;
    a.symbol(t1, "_exc_value");
    a.load_word(t0, t1, 0);
    a.li(t2, 0);
    a.store_word(t2, t1, 0);
    a.load(t2, slot);
    a.store(t0, slot);
    a.bri(Cond::Eq, t2, 0, skip);
    let (current, previous) = if a.e.target.arch == Arch::X86_64 {
        (a.ret, a.arg(0))
    } else {
        (a.arg(0), a.arg(1))
    };
    a.mov(previous, t2);
    a.mov(current, t0);
    a.call("__rt_exception_chain");
    a.label(skip);
}

/// The body of `__rt_ini_assert_release(cell)`, an exception boundary that answers 2 when the
/// destructor that releasing the `Mixed` cell runs throws.
fn release_body(emitter: &mut Emitter) {
    let ret = abi::int_result_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, ret, 224);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
}

/// Drops the binding of the current callback like `drop_current_binding`, through
/// `__rt_ini_assert_unbind`: the descriptor can hold the last reference to an object callback,
/// whose destructor's exception waits in `S_THROWN` as `release_callback` says; `tag` names
/// a fresh local label.
fn unbind_current(a: &mut Asm<'_>, tag: &str) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let which = a.arg(0);
    a.li(which, BINDING_CURRENT);
    a.call("__rt_ini_assert_unbind");
    a.bri(Cond::Eq, ret, 0, tag);
    wait_thrown(a, &format!("{tag}_thrown"));
    a.label(tag);
    a.li(t0, 0);
    a.symbol(t1, "_assert_callback_pending");
    a.store_word(t0, t1, 0);
}

/// The body of `__rt_assert_resolve(resolver)`, an exception boundary around the call of the
/// compiled resolver at `resolver`, which takes no argument and answers nothing: it binds the
/// callback in use into [`BINDING_FAILURE`], in the scope it was compiled for.
fn resolve_body(emitter: &mut Emitter) {
    let resolver = abi::int_result_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, resolver, 224);
    abi::emit_call_reg(emitter, resolver);
}

/// The body of `__rt_ini_assert_unbind(which)`, an exception boundary around
/// `__rt_assert_callback_drop(which)` that answers 2 when a destructor it runs throws.
fn unbind_body(emitter: &mut Emitter) {
    let which = abi::int_arg_reg_name(emitter.target, 0);
    abi::emit_load_temporary_stack_slot(emitter, which, 224);
    abi::emit_call_label(emitter, "__rt_assert_callback_drop");
}

/// Raises php-src's `ini_set(): assert.X INI setting is deprecated` (or `ini_restore()`'s) for
/// the directive `__rt_ini_assert_set` is changing, unless `assert_options()` is. An error
/// handler that throws does not stop the change: php-src's handler goes on with the exception
/// pending, so the throwable waits in `S_THROWN` until the store is complete.
fn deprecate(a: &mut Asm<'_>, tag: &str) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let done = format!("{tag}_deprecated");
    a.load(t0, S_MODE);
    a.bri(Cond::Eq, t0, MODE_OPTIONS, &done);
    let (name, name_len, mode) = (a.arg(0), a.arg(1), a.arg(2));
    entry_address(a, t1, t2, "_assert_names", S_DIRECTIVE, 4);
    a.load_word(name_len, t1, 8);
    a.load_word(name, t1, 0);
    a.load(mode, S_MODE);
    a.call("__rt_ini_assert_deprecate");
    a.bri(Cond::Eq, ret, 0, &done);
    wait_thrown(a, &format!("{tag}_thrown"));
    a.label(&done);
}

/// The body of `__rt_ini_assert_deprecate(name, name_len, mode)`, an exception boundary that
/// answers 2 when the error handler throws: the deprecation of the directive `name` names,
/// for `ini_restore()` when `mode` is its mode and for `ini_set()` otherwise.
fn deprecate_body(emitter: &mut Emitter) {
    let mut a = Asm::new(emitter, "__rt_ini_assert_deprecate");
    let [t0, ..] = a.t;
    send_symbol(&mut a, "_rt_deprecated_prefix", "Deprecated: ".len());
    abi::emit_load_temporary_stack_slot(a.e, t0, 240);
    a.bri(Cond::Eq, t0, MODE_RESTORE, "restore");
    send_symbol(&mut a, "_assert_ini_set", text_len("_assert_ini_set"));
    a.jmp("name");
    a.label("restore");
    send_symbol(&mut a, "_assert_ini_restore", text_len("_assert_ini_restore"));
    a.label("name");
    let [pointer, length] = a.message;
    abi::emit_load_temporary_stack_slot(a.e, pointer, 224);
    abi::emit_load_temporary_stack_slot(a.e, length, 232);
    a.call("__rt_diag_warning_fragment");
    raise_with(&mut a, "_assert_deprecated");
}

/// Converts the `Mixed` cell in `cell_slot` with `__rt_mixed_cast_string`, leaving the string
/// in the text registers. An object's `__toString()` can throw, so the cell `owner_slot` owns
/// stays published in the cleanup record at `guard_slot` meanwhile, and the unwinder releases
/// it; a zero `owner_slot`, the borrowed cell's, leaves the cleanup nothing to do.
fn cast_guarded(a: &mut Asm<'_>, cell_slot: usize, owner_slot: usize, guard_slot: usize) {
    let owner = abi::tertiary_scratch_reg(a.e);
    a.area(owner, owner_slot);
    abi::emit_link_call_operand_owner_in_frame(a.e, owner, guard_slot);
    let ret = a.ret;
    a.load(ret, cell_slot);
    a.call("__rt_mixed_cast_string");
    abi::emit_unlink_call_operand_owner_in_frame(a.e, guard_slot);
}

/// Releases what `__rt_assert` owns: a converted description and an owned description cell.
/// Safe to run more than once.
fn release_description(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    let kept = a.fresh("message_kept");
    let cell_kept = a.fresh("cell_kept");
    a.load(t0, A_MESSAGE_OWNED);
    a.branch_const(Cond::Eq, t0, 0, &kept);
    a.load(ret, A_MESSAGE);
    a.call("__rt_heap_free_safe");
    a.li(t0, 0);
    a.store(t0, A_MESSAGE_OWNED);
    a.bind(&kept);
    a.load(ret, A_CELL);
    a.branch_const(Cond::Eq, ret, 0, &cell_kept);
    a.call("__rt_decref_mixed");
    a.li(t0, 0);
    a.store(t0, A_CELL);
    a.bind(&cell_kept);
}

/// Loads every argument of `__rt_spl_throw_offset_type` for a rejected description, except the
/// name row its caller puts in the third one.
fn load_type_error_texts(a: &mut Asm<'_>) {
    let (prefix, prefix_len, suffix, suffix_len) = (a.arg(0), a.arg(1), a.arg(3), a.arg(4));
    a.symbol(prefix, "_assert_description_type");
    a.li(prefix_len, text_len("_assert_description_type") as i64);
    a.symbol(suffix, "_assert_given");
    a.li(suffix_len, text_len("_assert_given") as i64);
}

/// Throws the `TypeError` of a rejected description whose class `eval()` declared, naming that
/// class; an object the bridge does not know falls through. The bridge returns the name in an
/// owned cell: it takes the description's place in `A_CELL` and stays published in the cleanup
/// record, so the unwinder releases it once the message was copied.
fn reject_eval_class(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    a.note("-- a class declared by eval() is named by the bridge --");
    a.li(t0, 0);
    a.store(t0, A_BRIDGE_VALUE);
    let (object, lookup, out) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(object, A_PAYLOAD);
    a.li(lookup, 0);
    a.area(out, A_BRIDGE);
    let class_name = a.e.target.extern_symbol("__elephc_eval_dynamic_object_class_name");
    a.call(&class_name);
    a.load(t0, A_BRIDGE_VALUE);
    a.bri(Cond::Eq, t0, 0, "native_class");
    a.store(t0, A_NAME);
    release_description(a);
    a.load(t0, A_NAME);
    a.store(t0, A_CELL);
    let ret = a.ret;
    a.load(ret, A_CELL);
    a.call("__rt_mixed_unbox");
    let [_, pointer, length] = a.unboxed;
    a.store(pointer, A_NAME);
    a.store(length, A_NAME_LEN);
    let owner = abi::tertiary_scratch_reg(a.e);
    a.area(owner, A_CELL);
    abi::emit_link_call_operand_owner_in_frame(a.e, owner, A_GUARD);
    let row = a.arg(2);
    a.area(row, A_NAME);
    load_type_error_texts(a);
    a.call("__rt_spl_throw_offset_type");
    a.label("native_class");
}

/// Allocates a Throwable payload of the class whose id `class_symbol` holds (`fallback`'s when
/// that one is unregistered), with the message `message_slot` / `message_len_slot` names, the
/// code `code` and the call site's line, and publishes it as `_exc_value`. The payload is left
/// in `t[2]`.
fn build_throwable(
    a: &mut Asm<'_>,
    class_symbol: &str,
    fallback: &str,
    message: (usize, usize),
    code: i64,
    payload_slot: usize,
) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.li(ret, 56);
    a.call("__rt_heap_alloc");
    match a.e.target.arch {
        Arch::AArch64 => {
            a.e.instruction("mov x9, #6");                                      // heap kind 6 = object instance
            a.e.instruction("str x9, [x0, #-8]");                               // stamp the allocation as a runtime object
        }
        Arch::X86_64 => {
            a.e.instruction(&format!(
                "mov r10, 0x{:x}",
                crate::codegen_support::sentinels::x86_64_heap_kind_word(6)
            ));                                                                 // the canonical x86_64 heap-kind word for an object
            a.e.instruction("mov QWORD PTR [rax - 8], r10");                    // stamp the allocation as a runtime object
        }
    }
    a.call("__rt_object_handle_acquire");
    a.store(ret, payload_slot);
    let known = a.fresh("class_known");
    a.symbol(t1, class_symbol);
    a.load_word(t0, t1, 0);
    a.branch_const(Cond::Ne, t0, -1, &known);
    a.symbol(t1, fallback);
    a.load_word(t0, t1, 0);
    a.bind(&known);
    a.load(t2, payload_slot);
    a.store_word(t0, t2, 0);
    a.load(t0, message.0);
    a.store_word(t0, t2, 8);
    a.load(t0, message.1);
    a.store_word(t0, t2, 16);
    a.li(t0, code);
    a.store_word(t0, t2, 24);
    crate::codegen_support::sentinels::emit_throwable_creation_line_from_call_site(a.e, t2);
    a.li(t0, 0);
    a.store_word(t0, t2, 40);
    a.symbol(t1, "_exc_value");
    a.store_word(t2, t1, 0);
}

/// Drops the binding of the callback installed at run time and clears the pending flag: the
/// callback is about to change.
fn drop_current_binding(a: &mut Asm<'_>) {
    let which = a.arg(0);
    a.li(which, BINDING_CURRENT);
    a.call("__rt_assert_callback_drop");
    let [t0, t1, ..] = a.t;
    a.li(t0, 0);
    a.symbol(t1, "_assert_callback_pending");
    a.store_word(t0, t1, 0);
}

/// Flags the callback just stored in `_assert_callback` for the compiled code to bind.
fn mark_callback_pending(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    a.li(t0, 1);
    a.symbol(t1, "_assert_callback_pending");
    a.store_word(t0, t1, 0);
}

/// Moves the throwable the unwinder published in `_exc_value` into `A_PENDING`.
fn take_exception(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    a.symbol(t1, "_exc_value");
    a.load_word(t0, t1, 0);
    a.store(t0, A_PENDING);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
}

/// Appends the `Mixed` cell in the result register to the argument array in `A_ARGS`.
fn push_argument(a: &mut Asm<'_>) {
    let ret = a.ret;
    let (array, value) = (a.arg(0), a.arg(1));
    a.mov(value, ret);
    a.load(array, A_ARGS);
    a.call("__rt_array_push_int");
    a.store(ret, A_ARGS);
}

/// Builds the callback's arguments in `A_ARGS` as an owned `Mixed` array, as php-src's
/// `assert()` passes them: the file, the line, null and, for a string description, all of it,
/// NUL bytes included.
fn callback_arguments(a: &mut Asm<'_>) {
    let ret = a.ret;
    let (capacity, width) = (a.arg(0), a.arg(1));
    a.li(capacity, 4);
    a.li(width, 8);
    a.call("__rt_array_new");
    emit_array_value_type_stamp(a.e, ret, &PhpType::Mixed);
    a.store(ret, A_ARGS);
    let [pointer, length] = a.text;
    a.load(pointer, A_DIAG_FILE);
    a.load(length, A_DIAG_FILE_LEN);
    emit_box_current_value_as_mixed(a.e, &PhpType::Str);
    push_argument(a);
    a.load(ret, A_DIAG_LINE);
    emit_box_current_value_as_mixed(a.e, &PhpType::Int);
    push_argument(a);
    box_constant(a, TAG_NULL, 0);
    push_argument(a);
    let [t0, ..] = a.t;
    a.load(t0, A_DESCRIBED);
    a.bri(Cond::Eq, t0, 0, "arguments_built");
    a.load(pointer, A_MESSAGE);
    a.load(length, A_FULL_LEN);
    emit_box_current_value_as_mixed(a.e, &PhpType::Str);
    push_argument(a);
    a.label("arguments_built");
    a.load(ret, A_ARGS);
    emit_box_current_owned_value_as_mixed(a.e, &PhpType::Array(Box::new(PhpType::Mixed)));
    a.store(ret, A_ARGS);
}

/// Calls the callback of a failed assertion as php-src's `assert()` does, before its exception,
/// warning or bail, and keeps what the call throws in `A_PENDING`. The callback is the one in
/// use, else the startup `assert.callback` when it started with a value.
///
/// php-src resolves it now, in the scope of the code that called `assert()`: a direct call's
/// compiled resolver (`A_RESOLVER`) binds it into [`BINDING_FAILURE`], which goes once the
/// callback returned. A callable wrapper's call (mode [`RESOLVE_UNBOUND_ONLY`]) keeps the
/// binding the installing code made, and resolves only a callback no compiled code bound since
/// it was stored. Without a resolver the binding is the installing code's. A callback that
/// cannot be called leaves php-src's `Error`, with the text its binding kept.
fn call_callback(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let diagnostic_site = [
        ("_php_diagnostic_file", A_DIAG_FILE),
        ("_php_diagnostic_file_len", A_DIAG_FILE_LEN),
        ("_php_diagnostic_line", A_DIAG_LINE),
    ];
    a.note("-- the callback in use, else the startup assert.callback, which ASSERTG(cb) keeps --");
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Ne, t0, 0, "callback_present");
    a.symbol(t1, "_assert_startup_texts");
    a.load_word(t0, t1, 16 * CALLBACK as usize + 8);
    a.bri(Cond::Eq, t0, 0, "callback_done");
    a.label("callback_present");
    a.note("-- the resolver's and the callback's calls republish their own sites --");
    for (symbol, slot) in diagnostic_site {
        a.symbol(t1, symbol);
        a.load_word(t0, t1, 0);
        a.store(t0, slot);
    }
    a.load(t0, A_RESOLVER);
    a.bri(Cond::Eq, t0, 0, "callback_bound");
    a.load(t0, A_RESOLVE_MODE);
    a.bri(Cond::Eq, t0, 0, "callback_resolve");
    a.note("-- a wrapper's call resolves only a run-time callback that nothing bound yet --");
    a.symbol(t1, "_assert_callback_pending");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "callback_bound");
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "callback_bound");
    a.label("callback_resolve");
    a.note("-- zend_call_function() resolves the callback in the scope of assert()'s caller --");
    let resolver = a.arg(0);
    a.load(resolver, A_RESOLVER);
    a.call("__rt_assert_resolve");
    a.li(t0, 1);
    a.store(t0, A_RESOLVED);
    restore_diagnostic_site(a);
    a.bri(Cond::Eq, ret, 0, "callback_resolved");
    a.note("-- a throw while resolving stays pending, and nothing is called --");
    chain_thrown(a, A_PENDING, "callback_resolve_thrown");
    a.jmp("callback_done");
    a.label("callback_resolved");
    a.symbol(t1, "_assert_bindings");
    a.addi(t1, (BINDING_BYTES * BINDING_FAILURE as usize) as u32);
    a.jmp("callback_binding");
    a.label("callback_bound");
    a.note("-- the installing code's binding: the run-time callback's, else the startup one --");
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.symbol(t1, "_assert_bindings");
    a.bri(Cond::Ne, t0, 0, "callback_binding");
    a.addi(t1, BINDING_BYTES as u32);
    a.label("callback_binding");
    a.load_word(t0, t1, BINDING_ERROR);
    a.bri(Cond::Ne, t0, 0, "callback_invalid");
    a.load_word(t0, t1, BINDING_DESCRIPTOR);
    a.bri(Cond::Eq, t0, 0, "callback_done");
    a.store(t0, A_DESCRIPTOR);
    a.load_word(t0, t1, BINDING_SCOPE);
    a.store(t0, A_SCOPE);
    a.note("-- the call owns a retained descriptor: the callback may install another one --");
    a.load(ret, A_DESCRIPTOR);
    a.call("__rt_incref");
    callback_arguments(a);
    let (descriptor, arguments, scope) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(descriptor, A_DESCRIPTOR);
    a.load(arguments, A_ARGS);
    a.load(scope, A_SCOPE);
    a.call("__rt_assert_callback_call");
    a.bri(Cond::Eq, ret, 0, "callback_returned");
    a.note("-- a throw stays pending while assert() goes on, as EG(exception) does --");
    take_exception(a);
    a.label("callback_returned");
    a.note("-- the callback's calls republished their own sites: the warning names the assert() --");
    restore_diagnostic_site(a);
    a.jmp("callback_done");

    a.label("callback_invalid");
    a.note("-- zend_call_function(): Error(\"Invalid callback NAME, REASON\") --");
    let [pointer, length] = a.text;
    a.load_word(length, t1, BINDING_ERROR_LEN);
    a.mov(pointer, t0);
    a.call("__rt_str_persist");
    a.store(pointer, A_ERROR);
    a.store(length, A_ERROR_LEN);
    build_throwable(a, "_spl_error_class_id", "_spl_error_class_id", (A_ERROR, A_ERROR_LEN), 0, A_ARGS);
    take_exception(a);
    a.label("callback_done");
    a.load(t0, A_RESOLVED);
    a.bri(Cond::Eq, t0, 0, "callback_kept");
    a.note("-- the failure binding goes: it can hold the last reference to a replaced callback --");
    let which = a.arg(0);
    a.li(which, BINDING_FAILURE);
    a.call("__rt_ini_assert_unbind");
    a.bri(Cond::Eq, ret, 0, "callback_unbound");
    a.note("-- a destructor's throw takes the pending exception as its previous --");
    chain_thrown(a, A_PENDING, "callback_unbind_thrown");
    a.label("callback_unbound");
    a.note("-- a destructor's calls republished their own sites: the warning names the assert() --");
    restore_diagnostic_site(a);
    a.label("callback_kept");
}

/// Puts back the `assert()` call site that `call_callback` kept in its frame.
fn restore_diagnostic_site(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    for (symbol, slot) in [
        ("_php_diagnostic_file", A_DIAG_FILE),
        ("_php_diagnostic_file_len", A_DIAG_FILE_LEN),
        ("_php_diagnostic_line", A_DIAG_LINE),
    ] {
        a.load(t0, slot);
        a.symbol(t1, symbol);
        a.store_word(t0, t1, 0);
    }
}

/// Leaves the helper's frame and enters the unwinder with `_exc_value`.
fn throw_current(a: &mut Asm<'_>, frame: usize) {
    abi::emit_frame_restore(a.e, frame);
    abi::emit_jump(a.e, "__rt_throw_current");
}

/// Emits `__rt_assert(truth, kind, first, second, resolver, mode)`, php-src's `assert()` after
/// the assertion was evaluated: `truth` is its PHP truthiness and the description is `kind` 0
/// (none), 1 (a borrowed string in `first` / `second`), 3 (a borrowed `Mixed` cell in `first`)
/// or 4 (an owned cell, released here), plus [`DESCRIPTION_STRICT`] when the caller is under
/// `strict_types`. `resolver` is the compiled function that resolves the callback in the call
/// site's scope, or 0, and `mode` 0 or [`RESOLVE_UNBOUND_ONLY`], as [`call_callback`] says.
/// Answers 1 or 0, unless it throws or ends the program.
fn emit_assert(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: assert ---");
    emitter.label_global("__rt_assert");
    abi::emit_frame_prologue(emitter, A_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert");
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    let arguments = [A_TRUTH, A_KIND, A_FIRST, A_SECOND, A_RESOLVER, A_RESOLVE_MODE];
    for (index, slot) in arguments.into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.li(t0, 0);
    let cleared = [A_MESSAGE_OWNED, A_DESCRIBED, A_THROWABLE, A_CELL, A_STRICT, A_PENDING, A_RESOLVED];
    for slot in cleared {
        a.store(t0, slot);
    }
    a.load(t0, A_KIND);
    a.bri(Cond::Lt, t0, DESCRIPTION_STRICT, "kind_split");
    a.subi(t0, DESCRIPTION_STRICT as u32);
    a.store(t0, A_KIND);
    a.li(t1, 1);
    a.store(t1, A_STRICT);
    a.label("kind_split");
    a.bri(Cond::Ne, t0, 4, "inactive_check");
    a.load(t0, A_FIRST);
    a.store(t0, A_CELL);
    a.label("inactive_check");
    a.note("-- php answers true before parsing the parameters while assertions are off --");
    a.symbol(t1, "_assert_values");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Le, t0, 0, "passed");
    a.load_word(t0, t1, 8 * ACTIVE);
    a.bri(Cond::Eq, t0, 0, "passed");

    a.note("-- the description: a string, a Throwable, or a value converted to a string --");
    a.load(t0, A_KIND);
    a.bri(Cond::Eq, t0, 0, "described");
    a.bri(Cond::Ne, t0, 1, "cell");
    a.load(t0, A_FIRST);
    a.store(t0, A_MESSAGE);
    a.load(t0, A_SECOND);
    a.store(t0, A_MESSAGE_LEN);
    a.li(t0, 1);
    a.store(t0, A_DESCRIBED);
    a.jmp("described");
    a.label("cell");
    a.load(ret, A_FIRST);
    a.call("__rt_mixed_unbox");
    let [tag, low, _] = a.unboxed;
    a.store(low, A_PAYLOAD);
    a.store(tag, A_TAG);
    a.note("-- php's Throwable|string|null parameter: scalars and Stringable objects convert, unless strict --");
    a.load(t0, A_TAG);
    a.bri(Cond::Eq, t0, TAG_NULL, "described");
    a.bri(Cond::Eq, t0, TAG_STRING, "convert");
    a.bri(Cond::Eq, t0, TAG_OBJECT, "object");
    let rejected_tags = [
        (TAG_ARRAY, ROW_ARRAY),
        (TAG_ASSOC, ROW_ARRAY),
        (TAG_RESOURCE, ROW_RESOURCE),
        (TAG_CLOSURE, ROW_CLOSURE),
    ];
    let strict_tags = [(TAG_INT, ROW_INT), (TAG_FLOAT, ROW_FLOAT)];
    for (tag, row) in rejected_tags {
        a.bri(Cond::Eq, t0, tag, &format!("rejected_{row}"));
    }
    a.load(t1, A_STRICT);
    a.bri(Cond::Eq, t1, 0, "convert");
    for (tag, row) in strict_tags {
        a.bri(Cond::Eq, t0, tag, &format!("rejected_{row}"));
    }
    a.bri(Cond::Ne, t0, TAG_BOOL, "convert");
    a.load(t1, A_PAYLOAD);
    a.bri(Cond::Eq, t1, 0, &format!("rejected_{ROW_FALSE}"));
    a.jmp(&format!("rejected_{ROW_TRUE}"));

    a.label("object");
    let (cell, interface, is_interface) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(cell, A_FIRST);
    a.symbol(interface, "_throwable_interface_id");
    a.load_word(interface, interface, 0);
    a.li(is_interface, 1);
    a.call("__rt_mixed_instanceof");
    a.bri(Cond::Eq, ret, 0, "not_throwable");
    a.load(t0, A_PAYLOAD);
    a.store(t0, A_THROWABLE);
    a.jmp("described");
    a.label("not_throwable");
    a.load(t0, A_STRICT);
    a.bri(Cond::Ne, t0, 0, "rejected_class");
    if eval_bridge {
        a.note("-- an eval class carries its compiled parent's id: ask the bridge before the table --");
        a.load(t0, A_PAYLOAD);
        abi::emit_eval_object_has_to_string(a.e, t0);
        a.bri(Cond::Ne, ret, 0, "convert");
    }
    a.note("-- a Stringable object is one whose class has a __toString() --");
    a.load(t1, A_PAYLOAD);
    a.load_word(t0, t1, 0);
    a.note("-- the synthetic ids of eval-declared and incomplete classes have no table row: convert --");
    a.bri(Cond::Lt, t0, 0, "convert");
    a.symbol(t1, "_class_tostring_count");
    a.load_word(t1, t1, 0);
    a.br(Cond::Hs, t0, t1, "rejected_class");
    a.symbol(t1, "_class_tostring_ptrs");
    a.shl(t0, 3);
    a.add(t1, t0);
    a.load_word(t1, t1, 0);
    a.bri(Cond::Ne, t1, 0, "convert");
    a.label("rejected_class");
    if eval_bridge {
        reject_eval_class(&mut a);
    }
    a.note("-- a rejected object is named by its class --");
    a.load(t1, A_PAYLOAD);
    a.load_word(t0, t1, 0);
    a.bri(Cond::Lt, t0, 0, &format!("rejected_{ROW_OBJECT}"));
    a.symbol(t1, "_class_name_count");
    a.load_word(t1, t1, 0);
    a.br(Cond::Hs, t0, t1, &format!("rejected_{ROW_OBJECT}"));
    a.symbol(t1, "_class_name_entries");
    a.shl(t0, 4);
    a.add(t1, t0);
    a.store(t1, A_MESSAGE);
    a.jmp("rejected");
    for row in [ROW_INT, ROW_FLOAT, ROW_TRUE, ROW_FALSE, ROW_ARRAY, ROW_RESOURCE, ROW_CLOSURE, ROW_OBJECT] {
        a.label(&format!("rejected_{row}"));
        a.li(t0, row * 16);
        a.jmp("rejected_row");
    }
    a.label("rejected_row");
    a.symbol(t1, "_assert_type_rows");
    a.add(t1, t0);
    a.store(t1, A_MESSAGE);
    a.label("rejected");
    a.note("-- zend_argument_type_error(2, ...): only an owned cell is held, and the row is static --");
    release_description(&mut a);
    let row = a.arg(2);
    a.load(row, A_MESSAGE);
    load_type_error_texts(&mut a);
    abi::emit_frame_restore(a.e, A_FRAME);
    abi::emit_jump(a.e, "__rt_spl_throw_offset_type");

    a.label("convert");
    cast_guarded(&mut a, A_FIRST, A_CELL, A_GUARD);
    let [pointer, length] = a.text;
    a.store(pointer, A_MESSAGE);
    a.store(length, A_MESSAGE_LEN);
    a.load(t0, A_TAG);
    a.bri(Cond::Eq, t0, TAG_STRING, "converted");
    a.bri(Cond::Eq, t0, TAG_OBJECT, "converted");
    a.note("-- the other conversions answer scratch storage: keep a copy --");
    a.load(pointer, A_MESSAGE);
    a.load(length, A_MESSAGE_LEN);
    a.call("__rt_str_persist");
    a.store(pointer, A_MESSAGE);
    a.store(length, A_MESSAGE_LEN);
    a.label("converted");
    a.li(t0, 1);
    a.store(t0, A_MESSAGE_OWNED);
    a.store(t0, A_DESCRIBED);

    a.label("described");
    a.note("-- php prints the description as a C string: a NUL byte ends it --");
    a.load(t0, A_DESCRIBED);
    a.bri(Cond::Eq, t0, 0, "truth");
    a.load(t1, A_MESSAGE);
    a.load(t2, A_MESSAGE_LEN);
    a.store(t2, A_FULL_LEN);
    a.li(t3, 0);
    a.label("nul_scan");
    a.br(Cond::Hs, t3, t2, "truth");
    a.ldrb(t4, t1, t3);
    a.bri(Cond::Eq, t4, 0, "nul_found");
    a.addi(t3, 1);
    a.jmp("nul_scan");
    a.label("nul_found");
    a.store(t3, A_MESSAGE_LEN);

    a.label("truth");
    a.load(t0, A_TRUTH);
    a.bri(Cond::Ne, t0, 0, "passed");
    a.load(t0, A_THROWABLE);
    a.bri(Cond::Eq, t0, 0, "failed_plain");
    a.note("-- a Throwable description is thrown as it is --");
    a.mov(ret, t0);
    a.call("__rt_incref");
    release_description(&mut a);
    a.load(t0, A_THROWABLE);
    a.symbol(t1, "_exc_value");
    a.store_word(t0, t1, 0);
    throw_current(&mut a, A_FRAME);

    a.label("failed_plain");
    call_callback(&mut a);
    a.symbol(t1, "_assert_values");
    a.load_word(t0, t1, 8 * EXCEPTION);
    a.bri(Cond::Eq, t0, 0, "warning");
    a.note("-- assert.exception: the AssertionError takes the description as its message --");
    a.load(t0, A_DESCRIBED);
    a.bri(Cond::Ne, t0, 0, "message_given");
    a.symbol(t0, "_assert_function");
    a.store(t0, A_MESSAGE);
    a.li(t0, 0);
    a.store(t0, A_MESSAGE_LEN);
    a.jmp("message_ready");
    a.label("message_given");
    a.load(t0, A_MESSAGE_OWNED);
    a.bri(Cond::Ne, t0, 0, "message_taken");
    a.load(pointer, A_MESSAGE);
    a.load(length, A_MESSAGE_LEN);
    a.call("__rt_str_persist");
    a.store(pointer, A_MESSAGE);
    a.store(length, A_MESSAGE_LEN);
    a.label("message_taken");
    a.li(t0, 0);
    a.store(t0, A_MESSAGE_OWNED);
    a.label("message_ready");
    release_description(&mut a);
    build_throwable(
        &mut a,
        "_assertion_error_class_id",
        "_spl_error_class_id",
        (A_MESSAGE, A_MESSAGE_LEN),
        ASSERTION_ERROR_CODE,
        A_PAYLOAD,
    );
    a.note("-- zend_throw_exception() makes the callback's exception the previous one --");
    a.load(t0, A_PENDING);
    a.store_word(t0, t2, 40);
    a.li(t0, 0);
    a.store(t0, A_PENDING);
    a.symbol(t1, "_assert_values");
    a.load_word(t0, t1, 8 * BAIL as usize);
    a.bri(Cond::Eq, t0, 0, "throw");
    a.note("-- assert.bail: the AssertionError is reported as uncaught right away --");
    a.call("__rt_report_uncaught_exception");
    a.label("throw");
    throw_current(&mut a, A_FRAME);

    a.label("warning");
    a.load_word(t0, t1, 8 * WARNING);
    a.bri(Cond::Eq, t0, 0, "bail");
    a.note("-- with an exception pending, zend_call_function() skips a user error handler --");
    a.load(t0, A_PENDING);
    a.bri(Cond::Eq, t0, 0, "warning_shown");
    a.symbol(t1, "_php_error_handler_callable");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "warning_shown");
    a.symbol(t1, "_php_error_handler_mask");
    a.load_word(t0, t1, 0);
    a.shr(t0, 1);
    a.keep_low(t0, 1);
    a.bri(Cond::Ne, t0, 0, "bail");
    a.label("warning_shown");
    a.note("-- assert.warning: the fragments are copied, so the description goes before the dispatch --");
    send_symbol(&mut a, "_rt_warning_prefix", "Warning: ".len());
    send_symbol(&mut a, "_assert_function", text_len("_assert_function"));
    a.load(t0, A_DESCRIBED);
    a.bri(Cond::Ne, t0, 0, "warning_description");
    send_symbol(&mut a, "_assert_default_description", text_len("_assert_default_description"));
    a.jmp("warning_raise");
    a.label("warning_description");
    let [message, message_len] = a.message;
    a.load(message_len, A_MESSAGE_LEN);
    a.load(message, A_MESSAGE);
    a.call("__rt_diag_warning_fragment");
    a.label("warning_raise");
    release_description(&mut a);
    raise_with(&mut a, "_assert_failed");

    a.label("bail");
    release_description(&mut a);
    a.symbol(t1, "_assert_values");
    a.load_word(t0, t1, 8 * BAIL as usize);
    a.bri(Cond::Eq, t0, 0, "failed");
    a.load(t0, A_PENDING);
    a.bri(Cond::Eq, t0, 0, "unwind_exit");
    a.note("-- zend_exception_error(E_WARNING) goes through php_error_cb: @, error_reporting --");
    a.note("-- and display_errors=0 hide the report, and the exit comes all the same --");
    a.symbol(t1, "_rt_diag_suppression");
    a.load_word(t2, t1, 0);
    a.bri(Cond::Ne, t2, 0, "bail_hidden");
    a.symbol(t1, "_php_error_reporting");
    a.load_word(t2, t1, 0);
    a.shr(t2, E_WARNING_BIT);
    a.keep_low(t2, 1);
    a.bri(Cond::Eq, t2, 0, "bail_hidden");
    a.symbol(t1, "_rt_display_errors");
    a.load_word(t2, t1, 0);
    a.bri(Cond::Eq, t2, 0, "bail_hidden");
    a.note("-- zend_exception_error(E_WARNING) reports the callback's exception, then the exit --");
    a.symbol(t1, "_exc_value");
    a.store_word(t0, t1, 0);
    a.li(t0, UNCAUGHT_WARNING_MODE);
    a.symbol(t1, "_uncaught_report_mode");
    a.store_word(t0, t1, 0);
    abi::emit_frame_restore(a.e, A_FRAME);
    abi::emit_jump(a.e, "__rt_report_uncaught_exception");
    a.label("bail_hidden");
    let ret = a.ret;
    a.mov(ret, t0);
    a.call("__rt_decref_object");
    a.label("unwind_exit");
    a.note("-- assert.bail without an exception: zend_throw_unwind_exit() --");
    a.note("-- the shutdown functions, then the hosted extensions' shutdown, as any exit --");
    abi::emit_runtime_exit(a.e, 0);
    a.label("failed");
    a.load(t0, A_PENDING);
    a.bri(Cond::Eq, t0, 0, "answer_false");
    a.note("-- the callback's exception propagates once assert() returned --");
    a.symbol(t1, "_exc_value");
    a.store_word(t0, t1, 0);
    throw_current(&mut a, A_FRAME);
    a.label("answer_false");
    a.li(ret, 0);
    a.jmp("done");

    a.label("passed");
    release_description(&mut a);
    a.li(ret, 1);
    a.label("done");
    abi::emit_frame_restore(a.e, A_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_assert_options(option, given, cell)`: php-src's `assert_options()`. `given`
/// tells whether `$value` was passed; its value then arrives as an owned `Mixed` cell, which
/// becomes the callback or is released here. Answers a fresh `Mixed` cell.
fn emit_assert_options(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: assert_options ---");
    emitter.label_global("__rt_assert_options");
    abi::emit_frame_prologue(emitter, O_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_options");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [O_OPTION, O_GIVEN, O_CELL].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.load(t0, O_OPTION);
    a.note("-- ASSERT_ACTIVE 1, ASSERT_BAIL 3, ASSERT_WARNING 4 and ASSERT_EXCEPTION 5 --");
    for (option, directive) in [(1, ACTIVE as i64), (3, BAIL), (4, WARNING as i64), (5, EXCEPTION as i64)] {
        let next = a.fresh("option");
        a.branch_const(Cond::Ne, t0, option, &next);
        a.li(t1, directive);
        a.store(t1, O_DIRECTIVE);
        a.jmp("switch");
        a.bind(&next);
    }
    a.bri(Cond::Eq, t0, 2, "callback");
    a.note("-- zend_argument_value_error(1, ...) --");
    a.load(ret, O_CELL);
    a.bri(Cond::Eq, ret, 0, "invalid");
    a.call("__rt_decref_mixed");
    a.label("invalid");
    a.symbol(t0, OPTIONS_ERROR.0);
    a.store(t0, O_TEXT);
    a.li(t0, text_len(OPTIONS_ERROR.0) as i64);
    a.store(t0, O_TEXT_LEN);
    build_throwable(&mut a, "_spl_value_error_class_id", "_spl_error_class_id", (O_TEXT, O_TEXT_LEN), 0, O_RESULT);
    throw_current(&mut a, O_FRAME);

    a.label("switch");
    entry_address(&mut a, t1, t2, "_assert_values", O_DIRECTIVE, 3);
    a.load_word(t0, t1, 0);
    a.store(t0, O_OLD);
    a.load(t0, O_GIVEN);
    a.bri(Cond::Eq, t0, 0, "answer");
    a.note("-- zval_try_get_string(), then zend_alter_ini_entry_ex() at the assert_options() stage --");
    a.load(ret, O_CELL);
    a.call("__rt_mixed_unbox");
    let [tag, ..] = a.unboxed;
    a.store(tag, O_TAG);
    cast_guarded(&mut a, O_CELL, O_CELL, O_GUARD);
    let [pointer, length] = a.text;
    a.store(pointer, O_TEXT);
    a.store(length, O_TEXT_LEN);
    let (code, text, text_length) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(text, O_TEXT);
    a.load(text_length, O_TEXT_LEN);
    a.load(code, O_DIRECTIVE);
    a.addi(code, (8 * MODE_OPTIONS) as u32);
    a.call("__rt_ini_assert_set");
    a.call("__rt_decref_mixed");
    a.load(t0, O_TAG);
    a.bri(Cond::Eq, t0, TAG_STRING, "free_text");
    a.bri(Cond::Ne, t0, TAG_OBJECT, "release_value");
    a.label("free_text");
    a.load(ret, O_TEXT);
    a.call("__rt_heap_free_safe");
    a.label("release_value");
    a.load(ret, O_CELL);
    a.call("__rt_decref_mixed");
    a.label("answer");
    let [kind, low, high] = a.boxed;
    a.load(low, O_OLD);
    a.li(kind, TAG_INT);
    a.li(high, 0);
    a.call("__rt_mixed_from_value");
    a.jmp("done");

    a.label("callback");
    a.note("-- the callback in use, else the startup assert.callback, else null --");
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "callback_startup");
    a.store(t0, O_RESULT);
    a.mov(ret, t0);
    a.call("__rt_incref");
    a.jmp("callback_set");
    a.label("callback_startup");
    a.symbol(t1, "_assert_startup_texts");
    a.load_word(t0, t1, 16 * CALLBACK as usize);
    a.load_word(length, t1, 16 * CALLBACK as usize + 8);
    a.mov(pointer, t0);
    box_text(&mut a, "__rt_assert_options_startup");
    a.store(ret, O_RESULT);
    a.label("callback_set");
    a.load(t0, O_GIVEN);
    a.bri(Cond::Eq, t0, 0, "callback_done");
    a.note("-- a given value replaces the callback; null forgets it --");
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.store(t0, O_OLD);
    a.load(ret, O_CELL);
    a.call("__rt_mixed_unbox");
    a.load(t0, O_CELL);
    a.bri(Cond::Ne, tag, TAG_NULL, "callback_store");
    a.load(ret, O_CELL);
    a.call("__rt_decref_mixed");
    a.li(t0, 0);
    a.label("callback_store");
    a.symbol(t1, "_assert_callback");
    a.store_word(t0, t1, 0);
    a.store(t0, O_TEXT);
    a.load(ret, O_OLD);
    a.bri(Cond::Eq, ret, 0, "callback_unbind");
    a.call("__rt_decref_mixed");
    a.label("callback_unbind");
    a.note("-- the new callback is bound by the compiled code after the call --");
    drop_current_binding(&mut a);
    a.load(t0, O_TEXT);
    a.bri(Cond::Eq, t0, 0, "callback_done");
    mark_callback_pending(&mut a);
    a.label("callback_done");
    a.load(ret, O_RESULT);

    a.label("done");
    abi::emit_frame_restore(a.e, O_FRAME);
    abi::emit_return(a.e);
}

/// Loads into `dst` the address of the `_assert_bindings` entry `B_WHICH` names; `scratch` is
/// clobbered.
fn binding_address(a: &mut Asm<'_>, dst: &str, scratch: &str) {
    entry_address(a, dst, scratch, "_assert_bindings", B_WHICH, 5);
}

/// Emits the helpers behind a callback's binding, each taking the `_assert_bindings` entry
/// ([`BINDING_CURRENT`] or [`BINDING_STARTUP`]) first:
/// - `__rt_assert_callback_drop(which)` releases the descriptor and the refusal text;
/// - `__rt_assert_callback_bind(which, descriptor, scope)` stores a descriptor whose owner it
///   takes, and the scope word of the site that bound it;
/// - `__rt_assert_callback_refuse(which, text, length)` stores a copy of php-src's
///   `Invalid callback ...` text for a callback that cannot be called;
/// - `__rt_assert_callback_take()` answers the callback stored since the last binding, retained,
///   or null, and clears the pending flag;
/// - `__rt_assert_callback_current()` answers the callback a failed `assert()` calls: the one
///   stored at run time, retained, else a string cell with the startup `assert.callback`, else
///   null;
/// - `__rt_assert_callback_release_startup()` drops the startup binding when the program or
///   a web request ends, and before a web request's heap arena is reset;
/// - `__rt_assert_callback_settle()` throws what an error handler threw for the deprecation of
///   the `assert.callback` change just bound, if anything.
fn emit_callback_bindings(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: assertion callback binding drop ---");
    emitter.label_global("__rt_assert_callback_drop");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_drop");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let which = a.arg(0);
    a.store(which, B_WHICH);
    binding_address(&mut a, t1, t2);
    a.load_word(ret, t1, BINDING_DESCRIPTOR);
    a.li(t0, 0);
    a.store_word(t0, t1, BINDING_DESCRIPTOR);
    a.store_word(t0, t1, BINDING_SCOPE);
    a.bri(Cond::Eq, ret, 0, "text");
    a.call("__rt_callable_descriptor_release");
    a.label("text");
    binding_address(&mut a, t1, t2);
    a.load_word(ret, t1, BINDING_ERROR);
    a.li(t0, 0);
    a.store_word(t0, t1, BINDING_ERROR);
    a.store_word(t0, t1, BINDING_ERROR_LEN);
    a.call("__rt_heap_free_safe");
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion callback binding ---");
    emitter.label_global("__rt_assert_callback_bind");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_bind");
    let [t0, t1, t2, ..] = a.t;
    for (index, slot) in [B_WHICH, B_FIRST, B_SECOND].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    let which = a.arg(0);
    a.load(which, B_WHICH);
    a.call("__rt_assert_callback_drop");
    binding_address(&mut a, t1, t2);
    a.load(t0, B_FIRST);
    a.store_word(t0, t1, BINDING_DESCRIPTOR);
    a.load(t0, B_SECOND);
    a.store_word(t0, t1, BINDING_SCOPE);
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion callback refusal ---");
    emitter.label_global("__rt_assert_callback_refuse");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_refuse");
    let [t0, t1, t2, ..] = a.t;
    for (index, slot) in [B_WHICH, B_FIRST, B_SECOND].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    let which = a.arg(0);
    a.load(which, B_WHICH);
    a.call("__rt_assert_callback_drop");
    let [pointer, length] = a.text;
    a.load(pointer, B_FIRST);
    a.load(length, B_SECOND);
    a.call("__rt_str_persist");
    a.mov(t0, pointer);
    binding_address(&mut a, t1, t2);
    a.store_word(t0, t1, BINDING_ERROR);
    a.store_word(length, t1, BINDING_ERROR_LEN);
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion callback take ---");
    emitter.label_global("__rt_assert_callback_take");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_take");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.symbol(t1, "_assert_callback_pending");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "none");
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "none");
    a.store(t0, B_FIRST);
    a.mov(ret, t0);
    a.call("__rt_incref");
    a.load(ret, B_FIRST);
    a.jmp("done");
    a.label("none");
    box_constant(&mut a, TAG_NULL, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion callback in use ---");
    emitter.label_global("__rt_assert_callback_current");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_current");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "startup");
    a.store(t0, B_FIRST);
    a.mov(ret, t0);
    a.call("__rt_incref");
    a.load(ret, B_FIRST);
    a.jmp("done");
    a.label("startup");
    a.note("-- php-src's assert() copies ASSERTG(cb), the startup text, when none was stored --");
    let [kind, low, high] = a.boxed;
    a.symbol(t1, "_assert_startup_texts");
    a.load_word(high, t1, 16 * CALLBACK as usize + 8);
    a.bri(Cond::Eq, high, 0, "none");
    a.load_word(low, t1, 16 * CALLBACK as usize);
    a.li(kind, TAG_STRING);
    a.call("__rt_mixed_from_value");
    a.jmp("done");
    a.label("none");
    box_constant(&mut a, TAG_NULL, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion startup callback release ---");
    emitter.label_global("__rt_assert_callback_release_startup");
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), BINDING_STARTUP);
    abi::emit_jump(emitter, "__rt_assert_callback_drop");

    emitter.blank();
    emitter.comment("--- runtime: assertion callback settle ---");
    emitter.label_global("__rt_assert_callback_settle");
    let mut a = Asm::new(emitter, "__rt_assert_callback_settle");
    let [t0, t1, ..] = a.t;
    a.symbol(t1, "_assert_deferred_throw");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "none");
    a.note("-- the callback is bound: what the deprecation's error handler threw leaves now --");
    let zero = a.t[2];
    a.li(zero, 0);
    a.store_word(zero, t1, 0);
    a.symbol(t1, "_exc_value");
    a.store_word(t0, t1, 0);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("none");
    abi::emit_return(a.e);
}

/// Emits `__rt_assert_callback_call(descriptor, arguments, scope)`, which calls the callback
/// below its own exception boundary: it consumes the descriptor owner and the boxed argument
/// array, discards the result, and answers 0, or 2 with the throwable left in `_exc_value`.
fn emit_callback_call(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: assertion callback call ---");
    emit_protected(emitter, "__rt_assert_callback_call", callback_call_body);
}

/// Invokes the callback with the inputs `emit_protected` kept and releases its result.
fn callback_call_body(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x0, [sp, #224]");                          // the retained descriptor, consumed by the call
            emitter.instruction("ldr x1, [sp, #232]");                          // the boxed argument array, consumed by the call
            emitter.instruction("ldr x2, [sp, #240]");                          // the scope word of the site that bound the callback
            emitter.instruction("bl __rt_callable_invoke_owned_descriptor_args"); // call the callback as call_user_function() does
            emitter.instruction("bl __rt_decref_mixed");                        // php-src discards the callback's return value
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, QWORD PTR [rsp + 224]");              // the retained descriptor, consumed by the call
            emitter.instruction("mov rsi, QWORD PTR [rsp + 232]");              // the boxed argument array, consumed by the call
            emitter.instruction("mov rdx, QWORD PTR [rsp + 240]");              // the scope word of the site that bound the callback
            emitter.instruction("call __rt_callable_invoke_owned_descriptor_args"); // call the callback as call_user_function() does
            emitter.instruction("call __rt_decref_mixed");                      // php-src discards the callback's return value
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Arch, Platform, Target};

    /// `assert.bail` ends the program from the runtime, whose emitter knows no program's exit
    /// hook: its exits, with or without a hidden callback report, still shut the hosted PHP
    /// extensions down after the shutdown functions, as the visible report's exit does.
    #[test]
    fn assert_bail_exits_through_the_hosted_extension_shutdown() {
        for target in [
            Target::new(Platform::Linux, Arch::X86_64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::MacOS, Arch::AArch64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_assertions(&mut emitter, false);
            let asm = emitter.output();
            let start = asm.find("__rt_assert:\n").expect("__rt_assert is emitted");
            let end = start + asm[start..].find("__rt_assert_options:\n").expect("assert_options follows");
            let body = &asm[start..end];
            let shutdown = body.find("__rt_shutdown_hook").expect("the shutdown functions run");
            let hook = body.find("__rt_run_exit_hook").unwrap_or_else(|| panic!("{target:?}: no extension shutdown"));
            assert!(shutdown < hook, "{target:?}: the extensions shut down after the shutdown functions");
        }
    }

    /// The reset that ends a program or a web request releases and clears an exception still
    /// deferred for `__rt_assert_callback_settle`, so a later `ini_set()` or the next request
    /// never throws a stale or freed object.
    #[test]
    fn assert_reset_releases_a_deferred_exception() {
        for target in [
            Target::new(Platform::Linux, Arch::X86_64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::MacOS, Arch::AArch64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_assertions(&mut emitter, false);
            let asm = emitter.output();
            let start = asm.find("__rt_assert_reset:\n").expect("__rt_assert_reset is emitted");
            let end = start + asm[start..].find("__rt_ini_assert_get:\n").expect("ini_assert_get follows");
            let body = &asm[start..end];
            let deferred = body.find("_assert_deferred_throw").unwrap_or_else(|| panic!("{target:?}: no deferred slot"));
            assert!(
                body[deferred..].contains("__rt_decref_object"),
                "{target:?}: the deferred exception is released"
            );
        }
    }

    /// The reset that ends a program or a web request drops the failure binding as well as the
    /// current one: a callback that exits while a failed assertion calls it never reaches the
    /// drop in `__rt_assert`, and the next request must not release a descriptor that lived in
    /// the previous request's heap arena.
    #[test]
    fn assert_reset_drops_the_failure_binding() {
        for target in [
            Target::new(Platform::Linux, Arch::X86_64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::MacOS, Arch::AArch64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_assertions(&mut emitter, false);
            let asm = emitter.output();
            let start = asm.find("__rt_assert_reset:\n").expect("__rt_assert_reset is emitted");
            let end = start + asm[start..].find("__rt_ini_assert_get:\n").expect("ini_assert_get follows");
            let body = &asm[start..end];
            let failure = body.find("failure binding").unwrap_or_else(|| panic!("{target:?}: no failure drop"));
            assert!(
                body[failure..].contains("__rt_assert_callback_drop"),
                "{target:?}: the failure binding is dropped"
            );
            assert_eq!(body.matches("__rt_assert_callback_drop").count(), 2, "{target:?}");
        }
    }
}
