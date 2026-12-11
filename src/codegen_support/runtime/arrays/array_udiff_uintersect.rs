//! Purpose:
//! Selects boxed PHP-array entries through user comparators over values, keys or both.
//!
//! Called from:
//! - The backend paths of `array_udiff`, `array_uintersect` and their eight key-aware
//!   relatives, from `array_diff_ukey` to `array_uintersect_uassoc`.
//!
//! Key details:
//! - Consumes up to two descriptors and borrows two validated array triples.
//! - The mode word (fourth ABI argument) combines the `SET_*` bits: whether a match keeps or
//!   drops the entry, how values are matched (value comparator, PHP string cast, or not at
//!   all) and how keys are matched (not at all, identical key, or key comparator).
//! - A pair is tested cheapest first: identical keys, then values, then the key comparator,
//!   which therefore only runs for a pair whose values already matched.
//! - The fifth ABI argument carries the invocation-site lexical class id to nested callbacks,
//!   the sixth the key comparator descriptor, or zero. The mode also carries the
//!   invocation-site comparison policy.
//! - Independent payload snapshots preserve iteration across callback mutation.
//! - The O(n*m) scan preserves first-array keys, duplicate values and value ownership.
//! - A resumable native exception boundary owns all intermediate cells.

use crate::codegen_support::{abi, arrays, emit::Emitter, platform::Arch, value_boxing};
use crate::codegen_support::try_handlers::{
    TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET, TRY_HANDLER_SLOT_SIZE,
};
use crate::types::PhpType;

const FRAME: usize = TRY_HANDLER_SLOT_SIZE + 304;
const HANDLER: usize = FRAME - 16;
const CALLBACK: usize = 8;
const BORROWED_FIRST: usize = 16;
const BORROWED_SECOND: usize = 24;
const MODE: usize = 32;
const FIRST: usize = 40;
const SECOND: usize = 48;
const FIRST_PAYLOAD: usize = 56;
const SECOND_PAYLOAD: usize = 64;
const INPUT: usize = 72;
const KEY: usize = 80;
const ARGUMENTS: usize = 88;
const NEXT: usize = 96;
const ANSWER: usize = 104;
const FIRST_CURSOR: usize = 112;
const SECOND_CURSOR: usize = 120;
const ENTRY: usize = 144;
const KEY_LO: usize = 152;
const KEY_HI: usize = 160;
const COMPARISON: usize = 168;
const PREVIOUS: usize = 176;
const PENDING: usize = 184;
const OTHER: usize = 192;
const INVOCATION_SCOPE: usize = 200;
const KEY_CALLBACK: usize = 208;
const OTHER_KEY: usize = 216;
const OTHER_KEY_LO: usize = 224;
const OTHER_KEY_HI: usize = 232;
const TEXT_PTR: usize = 240;
const TEXT_LEN: usize = 248;
const TEXT_OWNER: usize = 256;
const OTHER_TEXT_OWNER: usize = 264;

/// Mode bit: keep the entries that have a match instead of those that have none.
pub const SET_INTERSECT: i64 = 1;
/// Mode bit: values take no part in the match, so no value comparator is called.
pub const SET_VALUES_IGNORED: i64 = 2;
/// Mode bit: values match when their PHP string casts are identical.
pub const SET_VALUES_AS_STRINGS: i64 = 4;
/// Mode bit: a pair is only considered when both entries have the same key.
pub const SET_KEYS_IDENTICAL: i64 = 8;
/// Mode bit: keys match when the key comparator returns zero.
pub const SET_KEYS_BY_CALLBACK: i64 = 16;
/// Requires an exact integer result at the comparator boundary.
pub const SET_CHECKED_COMPARISON: i64 = 32;

/// Takes descriptor/first/second/mode/scope/key-descriptor in C arguments and returns an
/// owned boxed keyed array. The mode is a combination of the `SET_*` bits; zero is
/// `array_udiff` and `SET_INTERSECT` alone is `array_uintersect`.
pub fn emit_array_udiff_uintersect(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_array_udiff_uintersect");
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, offset) in [CALLBACK, BORROWED_FIRST, BORROWED_SECOND, MODE].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    abi::store_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter.target, 4),
        INVOCATION_SCOPE,
    );
    abi::store_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter.target, 5),
        KEY_CALLBACK,
    );
    for offset in [
        FIRST, SECOND, INPUT, OTHER, KEY, OTHER_KEY, ARGUMENTS, NEXT, ANSWER, FIRST_CURSOR, PENDING,
        TEXT_OWNER, OTHER_TEXT_OWNER,
    ] {
        clear_slot(emitter, offset);
    }
    install_boundary(emitter);
    for (borrowed, payload, owner) in [
        (BORROWED_FIRST, FIRST_PAYLOAD, FIRST), (BORROWED_SECOND, SECOND_PAYLOAD, SECOND),
    ] {
        abi::load_at_offset(emitter, result, borrowed);
        abi::emit_call_label(emitter, "__rt_mixed_unbox");
        abi::store_at_offset(emitter, value_low_reg(emitter), payload);
        box_unboxed_value(emitter);
        abi::store_at_offset(emitter, result, owner);
    }
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 4);
    abi::emit_call_label(emitter, "__rt_hash_new");
    value_boxing::emit_box_current_owned_value_as_mixed(emitter, &PhpType::AssocArray {
        key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed),
    });
    abi::store_at_offset(emitter, result, ANSWER);

    // -- retain each candidate and its logical key independently of either source layout --
    emitter.label("__rt_array_udiff_uintersect_outer");
    iterate(emitter, FIRST_PAYLOAD, FIRST_CURSOR, "__rt_array_udiff_uintersect_cleanup", [KEY_LO, KEY_HI]);
    box_entry(emitter, INPUT);
    box_key(emitter, [KEY_LO, KEY_HI], "__rt_array_udiff_uintersect_string_key");
    abi::store_at_offset(emitter, result, KEY);
    clear_slot(emitter, SECOND_CURSOR);

    emitter.label("__rt_array_udiff_uintersect_inner");
    iterate(
        emitter, SECOND_PAYLOAD, SECOND_CURSOR, "__rt_array_udiff_uintersect_absent",
        [OTHER_KEY_LO, OTHER_KEY_HI],
    );
    // -- an identical-key form rejects the pair before any user code runs --
    branch_on_mode(emitter, SET_KEYS_IDENTICAL, false, "__rt_array_udiff_uintersect_values");
    branch_unless_same_key(emitter, "__rt_array_udiff_uintersect_inner");

    // -- match the values: not at all, by string cast, or through the value comparator --
    emitter.label("__rt_array_udiff_uintersect_values");
    branch_on_mode(emitter, SET_VALUES_IGNORED, true, "__rt_array_udiff_uintersect_keys");
    box_entry(emitter, OTHER);
    branch_on_mode(emitter, SET_VALUES_AS_STRINGS, true, "__rt_array_udiff_uintersect_texts");
    invoke(emitter, CALLBACK, INPUT, OTHER);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_array_udiff_uintersect_inner");
    abi::emit_jump(emitter, "__rt_array_udiff_uintersect_keys");
    emitter.label("__rt_array_udiff_uintersect_texts");
    compare_as_strings(emitter);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_array_udiff_uintersect_inner");

    // -- match the keys through the key comparator when the form has one --
    emitter.label("__rt_array_udiff_uintersect_keys");
    branch_on_mode(emitter, SET_KEYS_BY_CALLBACK, false, "__rt_array_udiff_uintersect_matched");
    box_key(emitter, [OTHER_KEY_LO, OTHER_KEY_HI], "__rt_array_udiff_uintersect_other_string_key");
    abi::store_at_offset(emitter, result, OTHER_KEY);
    invoke(emitter, KEY_CALLBACK, KEY, OTHER_KEY);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_array_udiff_uintersect_inner");

    emitter.label("__rt_array_udiff_uintersect_matched");
    branch_on_mode(emitter, SET_INTERSECT, false, "__rt_array_udiff_uintersect_advance");
    abi::emit_jump(emitter, "__rt_array_udiff_uintersect_keep");

    emitter.label("__rt_array_udiff_uintersect_absent");
    branch_on_mode(emitter, SET_INTERSECT, true, "__rt_array_udiff_uintersect_advance");
    emitter.label("__rt_array_udiff_uintersect_keep");
    for (index, offset) in [ANSWER, KEY_LO, KEY_HI, INPUT].into_iter().enumerate() {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    clear_slot(emitter, INPUT);
    abi::emit_call_label(emitter, "__rt_mixed_array_set");

    emitter.label("__rt_array_udiff_uintersect_advance");
    release_slot(emitter, INPUT, "__rt_decref_mixed");
    release_slot(emitter, KEY, "__rt_decref_mixed");
    abi::emit_jump(emitter, "__rt_array_udiff_uintersect_outer");
    emit_cleanup(emitter);
}

/// Advances an array iterator, saving the complete value triple and the entry's key words.
fn iterate(emitter: &mut Emitter, payload: usize, cursor: usize, done: &str, key: [usize; 2]) {
    for (index, offset) in [payload, cursor].into_iter().enumerate() {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    abi::emit_call_label(emitter, "__rt_array_iter_next");
    ins(emitter, "cmn x0, #1", "cmp rax, -1");
    ins(emitter, &format!("b.eq {done}"), &format!("je {done}"));
    abi::store_at_offset(emitter, abi::int_result_reg(emitter), cursor);
    let (keys, values) = if emitter.target.arch == Arch::AArch64 {
        (["x1", "x2"], ["x3", "x4", "x5"])
    } else { (["rcx", "rdx"], ["r8", "r9", "r10"]) };
    for (reg, offset) in keys.into_iter().zip(key) {
        abi::store_at_offset(emitter, reg, offset);
    }
    for (reg, offset) in values.into_iter().zip([ENTRY, ENTRY - 8, ENTRY - 16]) {
        abi::store_at_offset(emitter, reg, offset);
    }
}

/// Branches to `target` when the mode word has `bit` set (`when_set`) or clear.
fn branch_on_mode(emitter: &mut Emitter, bit: i64, when_set: bool, target: &str) {
    abi::load_at_offset(emitter, abi::int_result_reg(emitter), MODE);
    match (emitter.target.arch, when_set) {
        (Arch::AArch64, true) => {
            emitter.instruction(&format!("tbnz x0, #{}, {target}", bit.trailing_zeros())); // the form has this mode bit
        }
        (Arch::AArch64, false) => {
            emitter.instruction(&format!("tbz x0, #{}, {target}", bit.trailing_zeros())); // the form lacks this mode bit
        }
        (Arch::X86_64, _) => {
            emitter.instruction(&format!("test rax, {bit}"));                   // does the form have this mode bit?
            if when_set {
                emitter.instruction(&format!("jnz {target}"));                  // yes
            } else {
                emitter.instruction(&format!("jz {target}"));                   // no
            }
        }
    }
}

/// Branches to `differ` unless the two saved keys are the same array key: two integers of
/// equal value, or two strings of equal bytes. A negative high word marks an integer key.
fn branch_unless_same_key(emitter: &mut Emitter, differ: &str) {
    let registers = if emitter.target.arch == Arch::AArch64 {
        ["x1", "x2", "x3", "x4"]
    } else {
        ["rdi", "rsi", "rdx", "rcx"]
    };
    for (register, offset) in registers.into_iter().zip([KEY_LO, KEY_HI, OTHER_KEY_LO, OTHER_KEY_HI]) {
        abi::load_at_offset(emitter, register, offset);
    }
    let integer = "__rt_array_udiff_uintersect_same_key_integer";
    let same = "__rt_array_udiff_uintersect_same_key";
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("tbnz x2, #63, {integer}"));           // the first key is an integer
            emitter.instruction(&format!("tbnz x4, #63, {differ}"));            // a string key never equals an integer key
            emitter.instruction("bl __rt_str_eq");                              // compare the two string keys
            emitter.instruction(&format!("cbz x0, {differ}"));                  // different bytes: different keys
            emitter.instruction(&format!("b {same}"));                          // the same string key
            emitter.label(integer);
            emitter.instruction(&format!("tbz x4, #63, {differ}"));             // an integer key never equals a string key
            emitter.instruction("cmp x1, x3");                                  // compare the two integer keys
            emitter.instruction(&format!("b.ne {differ}"));                     // different integers: different keys
        }
        Arch::X86_64 => {
            emitter.instruction("test rsi, rsi");                               // is the first key an integer?
            emitter.instruction(&format!("js {integer}"));                      // yes
            emitter.instruction("test rcx, rcx");                               // is the second key an integer?
            emitter.instruction(&format!("js {differ}"));                       // a string key never equals an integer key
            emitter.instruction("call __rt_str_eq");                            // compare the two string keys
            emitter.instruction("test rax, rax");                               // are the bytes equal?
            emitter.instruction(&format!("jz {differ}"));                       // different bytes: different keys
            emitter.instruction(&format!("jmp {same}"));                        // the same string key
            emitter.label(integer);
            emitter.instruction("test rcx, rcx");                               // is the second key an integer too?
            emitter.instruction(&format!("jns {differ}"));                      // an integer key never equals a string key
            emitter.instruction("cmp rdi, rdx");                                // compare the two integer keys
            emitter.instruction(&format!("jne {differ}"));                      // different integers: different keys
        }
    }
    emitter.label(same);
}

/// Calls a comparator with the retained `left` cell and the transferred `right` cell, and
/// leaves its result, cast to int, in the result register.
fn invoke(emitter: &mut Emitter, descriptor: usize, left: usize, right: usize) {
    let result = abi::int_result_reg(emitter);
    prepare_arguments(emitter, left, right);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), descriptor);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 1), ARGUMENTS);
    abi::load_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter.target, 2),
        INVOCATION_SCOPE,
    );
    clear_slot(emitter, ARGUMENTS);
    abi::emit_call_label(emitter, "__rt_callable_invoke_owned_args");
    abi::store_at_offset(emitter, result, NEXT);
    if emitter.semantic_profile.contains(elephc_semantics::StrictFeature::Comparisons) {
        let cast = format!("__rt_array_udiff_uintersect_cast_result_{descriptor}");
        let ready = format!("__rt_array_udiff_uintersect_have_result_{descriptor}");
        branch_on_mode(emitter, SET_CHECKED_COMPARISON, false, &cast);
        abi::load_at_offset(emitter, result, NEXT);
        abi::emit_call_label(emitter, "__rt_strict_comparator");
        abi::emit_jump(emitter, &ready);
        emitter.label(&cast);
        abi::load_at_offset(emitter, result, NEXT);
        abi::emit_call_label(emitter, "__rt_mixed_cast_int");
        emitter.label(&ready);
    } else {
        abi::emit_call_label(emitter, "__rt_mixed_cast_int");
    }
    abi::store_at_offset(emitter, result, COMPARISON);
    release_slot(emitter, NEXT, "__rt_decref_mixed");
    abi::load_at_offset(emitter, result, COMPARISON);
}

/// Compares the candidate and the other value by PHP string cast, releases the other value,
/// and leaves one for identical strings or zero in the result register.
///
/// `__rt_mixed_cast_string` takes the box in the integer result register and reports in
/// `x15` / `r11` whether the text it returns is a fresh owned copy (a string payload, an
/// object's `__toString()` result) or borrowed scratch. An owned text is parked in its owner
/// slot, so the cleanup frees it as well when a `__toString()` throws between the two casts.
fn compare_as_strings(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let (pointer, length) = if emitter.target.arch == Arch::AArch64 {
        ("x1", "x2")
    } else {
        ("rax", "rdx")
    };
    abi::load_at_offset(emitter, result, INPUT);
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    park_owned_text(emitter, TEXT_OWNER);
    abi::store_at_offset(emitter, pointer, TEXT_PTR);
    abi::store_at_offset(emitter, length, TEXT_LEN);
    abi::load_at_offset(emitter, result, OTHER);
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    park_owned_text(emitter, OTHER_TEXT_OWNER);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x3, x1");                                  // the other string is the right operand
            emitter.instruction("mov x4, x2");                                  // with its length
            abi::load_at_offset(emitter, "x1", TEXT_PTR);
            abi::load_at_offset(emitter, "x2", TEXT_LEN);
        }
        Arch::X86_64 => {
            emitter.instruction("mov rcx, rdx");                                // the other string's length, right operand
            emitter.instruction("mov rdx, rax");                                // the other string, right operand
            abi::load_at_offset(emitter, "rdi", TEXT_PTR);
            abi::load_at_offset(emitter, "rsi", TEXT_LEN);
        }
    }
    abi::emit_call_label(emitter, "__rt_str_eq");
    abi::store_at_offset(emitter, result, COMPARISON);
    release_slot(emitter, TEXT_OWNER, "__rt_heap_free_safe");
    release_slot(emitter, OTHER_TEXT_OWNER, "__rt_heap_free_safe");
    release_slot(emitter, OTHER, "__rt_decref_mixed");
    abi::load_at_offset(emitter, result, COMPARISON);
}

/// Stores the text a string cast just returned in `owner` when the cast reports it as an
/// owned copy, and zero otherwise. The text registers are left as the cast returned them.
fn park_owned_text(emitter: &mut Emitter, owner: usize) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x15, #0");                                 // did the cast return an owned copy?
            emitter.instruction("csel x10, x1, xzr, ne");                       // an owned text is freed after the comparison
            abi::store_at_offset(emitter, "x10", owner);
        }
        Arch::X86_64 => {
            emitter.instruction("xor r10d, r10d");                              // a borrowed text has no owner to free
            emitter.instruction("test r11, r11");                               // did the cast return an owned copy?
            emitter.instruction("cmovnz r10, rax");                             // an owned text is freed after the comparison
            abi::store_at_offset(emitter, "r10", owner);
        }
    }
}

/// Acquires an iterator entry's payload in a fresh Mixed owner, including nested arrays and objects.
fn box_entry(emitter: &mut Emitter, owner: usize) {
    abi::emit_frame_slot_address(emitter, abi::int_result_reg(emitter), ENTRY);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    box_unboxed_value(emitter);
    abi::store_at_offset(emitter, abi::int_result_reg(emitter), owner);
}

/// Keeps string key bytes alive while comparator callbacks mutate or retire original sources.
/// `key` names the saved key words and `string_key` the label this use binds.
fn box_key(emitter: &mut Emitter, key: [usize; 2], string_key: &str) {
    abi::load_at_offset(emitter, value_low_reg(emitter), key[0]);
    abi::load_at_offset(emitter, value_high_reg(emitter), key[1]);
    ins(emitter, "cmp x2, #0", "cmp rsi, 0");
    ins(emitter, "cset x0, ge", "setge al");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("movzx eax, al");                                   // select integer or string key tag without stale upper bits
    }
    abi::emit_branch_if_int_result_nonzero(emitter, string_key);
    abi::emit_load_int_immediate(emitter, value_high_reg(emitter), 0);
    emitter.label(string_key);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
}

/// Builds a two-cell argument array, retaining the `left` cell and transferring the `right` one.
fn prepare_arguments(emitter: &mut Emitter, left: usize, right: usize) {
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);
    abi::emit_load_int_immediate(emitter, arg0, 2);
    abi::emit_load_int_immediate(emitter, arg1, 8);
    abi::emit_call_label(emitter, "__rt_array_new");
    arrays::emit_array_value_type_stamp(emitter, result, &PhpType::Mixed);
    abi::store_at_offset(emitter, result, ARGUMENTS);
    abi::load_at_offset(emitter, result, left);
    abi::emit_call_label(emitter, "__rt_incref");
    for offset in [left, right] {
        abi::load_at_offset(emitter, arg1, offset);
        abi::load_at_offset(emitter, arg0, ARGUMENTS);
        if offset == right { clear_slot(emitter, right); }
        abi::emit_call_label(emitter, "__rt_array_push_int");
        abi::store_at_offset(emitter, result, ARGUMENTS);
    }
    value_boxing::emit_box_current_owned_value_as_mixed(emitter, &PhpType::Array(Box::new(PhpType::Mixed)));
    abi::store_at_offset(emitter, result, ARGUMENTS);
}

/// Clears owner slots before release and resumes cleanup if a callback or destructor throws.
fn emit_cleanup(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.label("__rt_array_udiff_uintersect_cleanup");
    for (offset, helper) in [
        (INPUT, "__rt_decref_mixed"), (OTHER, "__rt_decref_mixed"), (KEY, "__rt_decref_mixed"),
        (OTHER_KEY, "__rt_decref_mixed"), (ARGUMENTS, "__rt_decref_any"), (NEXT, "__rt_decref_mixed"),
        (TEXT_OWNER, "__rt_heap_free_safe"), (OTHER_TEXT_OWNER, "__rt_heap_free_safe"),
    ] { release_slot(emitter, offset, helper); }
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_array_udiff_uintersect_release_sources");
    release_slot(emitter, ANSWER, "__rt_decref_mixed");
    emitter.label("__rt_array_udiff_uintersect_release_sources");
    release_slot(emitter, FIRST, "__rt_decref_mixed");
    release_slot(emitter, SECOND, "__rt_decref_mixed");
    for (descriptor, absent) in [
        (CALLBACK, "__rt_array_udiff_uintersect_no_value_comparator"),
        (KEY_CALLBACK, "__rt_array_udiff_uintersect_no_key_comparator"),
    ] {
        // A form without that comparator passes zero, which is not a descriptor to release.
        abi::load_at_offset(emitter, result, descriptor);
        abi::emit_branch_if_int_result_zero(emitter, absent);
        release_slot(emitter, descriptor, "__rt_callable_descriptor_release");
        emitter.label(absent);
    }
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_array_udiff_uintersect_return");
    abi::load_at_offset(emitter, value_low_reg(emitter), PREVIOUS);
    clear_slot(emitter, PREVIOUS);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    restore_boundary(emitter);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_jump(emitter, "__rt_throw_current");

    emitter.label("__rt_array_udiff_uintersect_return");
    abi::load_at_offset(emitter, result, PREVIOUS);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    restore_boundary(emitter);
    abi::load_at_offset(emitter, result, ANSWER);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);

    emitter.label("__rt_array_udiff_uintersect_caught");
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::load_at_offset(emitter, value_low_reg(emitter), PENDING);
    abi::store_at_offset(emitter, result, PENDING);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    abi::emit_jump(emitter, "__rt_array_udiff_uintersect_cleanup");
}

/// Adapts the iterator's unboxed high word to the retaining Mixed constructor's x86_64 ABI.
fn box_unboxed_value(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("mov rsi, rdx");                                    // preserve paired payloads before constructing an owned cell
    }
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
}

/// Registers a native handler before acquiring snapshots or constructing the result.
fn install_boundary(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    for (symbol, offset) in [
        ("_exc_value", PREVIOUS), ("_exc_handler_top", HANDLER),
        ("_exc_call_frame_top", HANDLER - 8),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::store_at_offset(emitter, result, offset);
    }
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::emit_frame_slot_address(emitter, result, HANDLER);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_handler_top", 0);
    abi::emit_frame_slot_address(emitter, abi::int_arg_reg_name(emitter.target, 0), HANDLER - TRY_HANDLER_JMP_BUF_OFFSET);
    emitter.save_exception_handler();                                           // preserve every comparator owner across callback and cleanup throws
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_array_udiff_uintersect_caught");
}

/// Restores the enclosing handler and warning-suppression depth after all temporary owners retire.
fn restore_boundary(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    for (symbol, offset) in [
        ("_exc_handler_top", HANDLER),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::load_at_offset(emitter, result, offset);
        abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    }
}

/// Clears a frame slot without clobbering the current owner or any of the first four C arguments.
fn clear_slot(emitter: &mut Emitter, offset: usize) {
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_int_immediate(emitter, scratch, 0);
    abi::store_at_offset(emitter, scratch, offset);
}

/// Retires a previously published owner exactly once, including resumable exceptional cleanup.
fn release_slot(emitter: &mut Emitter, offset: usize, helper: &str) {
    abi::load_at_offset(emitter, abi::int_result_reg(emitter), offset);
    clear_slot(emitter, offset);
    abi::emit_call_label(emitter, helper);
}

/// Returns the unboxed low-word and older-exception argument register.
fn value_low_reg(emitter: &Emitter) -> &'static str {
    if emitter.target.arch == Arch::AArch64 { "x1" } else { "rdi" }
}

/// Returns the high-word register expected by the retaining Mixed constructor.
fn value_high_reg(emitter: &Emitter) -> &'static str {
    if emitter.target.arch == Arch::AArch64 { "x2" } else { "rsi" }
}

/// Emits equivalent storage-neutral comparator control flow for each native architecture.
fn ins(emitter: &mut Emitter, arm: &str, x86: &str) {
    emitter.instruction(if emitter.target.arch == Arch::AArch64 { arm } else { x86 }); // keep comparator decisions equivalent across targets
}

#[cfg(test)]
mod tests {
    //! Verifies comparator snapshots, descriptor invocation and cleanup on every target.

    use super::*;
    use crate::codegen_support::platform::Target;

    /// The native boundary covers both source snapshots and every callback-owned cell.
    #[test]
    fn boxed_set_comparator_boundary_covers_every_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_array_udiff_uintersect(&mut emitter);
            let asm = emitter.output();
            let boundary = asm.find(&target.extern_symbol("_setjmp")).unwrap();
            let snapshot = asm.find("__rt_mixed_from_value").unwrap();
            let iterator = asm.find("__rt_array_iter_next").unwrap();
            let callback = asm.find("__rt_callable_invoke_owned_args").unwrap();
            assert!(boundary < snapshot && snapshot < iterator && iterator < callback, "{name}");
            assert!(asm.contains("__rt_mixed_cast_int"), "{name}");
            assert_eq!(asm.matches("__rt_callable_invoke_owned_args").count(), 2, "{name}");
            assert!(asm.contains("__rt_mixed_cast_string"), "{name}");
            assert!(asm.contains("__rt_str_eq"), "{name}");
            assert!(asm.contains("__rt_array_udiff_uintersect_same_key:"), "{name}");
            assert!(asm.contains("__rt_array_udiff_uintersect_no_key_comparator:"), "{name}");
            assert!(asm.contains("__rt_mixed_array_set"), "{name}");
            assert!(asm.contains("__rt_array_udiff_uintersect_caught:"), "{name}");
            assert!(asm.contains("__rt_callable_descriptor_release"), "{name}");
            assert!(asm.contains("__rt_exception_chain"), "{name}");
            assert!(asm.contains("__rt_throw_current"), "{name}");
            assert!(!asm.contains("__rt_mixed_clone"), "{name}");
        }
    }
}
