//! Purpose:
//! Emits the runtime state behind PHP's `error_get_last()` and `error_clear_last()`: the
//! recorder the diagnostic paths call, the reader that builds PHP's array and the reset.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - `__rt_diag_warning` (`warning_dispatch.rs`) and the `trigger_error()` default path
//!   (`core_builtins/handlers.rs`), which call `__rt_last_error_record`.
//!
//! Key details:
//! - php-src's `php_error_cb` stores the last error whenever the default error path runs:
//!   no handler, a handler whose mask excludes the level, or a handler that returned
//!   `false`. It stores it before `error_reporting` and `@` are consulted, so the callers
//!   record before their own reporting checks.
//! - The message and the file are copied into raw heap blocks the runtime owns, because the
//!   diagnostic buffer and an `eval()` file name do not outlive the diagnostic. An empty
//!   file becomes php-src's `Unknown`. The copies live in the elephc heap, not in `malloc`
//!   blocks, so a request reset that reclaims the heap (`--emit phpext` resets the whole
//!   runtime state after every native call) reclaims them too.
//! - `__rt_error_get_last` returns a fresh `Mixed` cell: boxed `null`, or a boxed
//!   associative array with the keys `type`, `message`, `file` and `line` in PHP's order.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The data symbols of the recorded error, every one an eight-byte word.
pub(crate) const LAST_ERROR_WORDS: [&str; 6] = [
    "_rt_last_error_type",
    "_rt_last_error_message",
    "_rt_last_error_message_len",
    "_rt_last_error_file",
    "_rt_last_error_file_len",
    "_rt_last_error_line",
];

/// The array keys and the file name php-src reports when there is none.
pub(crate) const LAST_ERROR_TEXTS: [(&str, &str); 5] = [
    ("_rt_last_error_k_type", "type"),
    ("_rt_last_error_k_message", "message"),
    ("_rt_last_error_k_file", "file"),
    ("_rt_last_error_k_line", "line"),
    ("_rt_last_error_unknown", "Unknown"),
];

const TAG_INT: i64 = 0;
const TAG_STRING: i64 = 1;
const TAG_HASH: i64 = 5;
const TAG_NULL: i64 = 8;
const HASH_VALUE_MIXED: i64 = 7;

const R_TYPE: usize = 8;
const R_MESSAGE: usize = 16;
const R_MESSAGE_LEN: usize = 24;
const R_FILE: usize = 32;
const R_FILE_LEN: usize = 40;
const R_LINE: usize = 48;
const R_COPY: usize = 56;
const RECORD_FRAME: usize = 80;

const G_HASH: usize = 8;
const G_RESULT: usize = 16;
const GET_FRAME: usize = 32;

const CLEAR_FRAME: usize = 16;

/// Emits `__rt_last_error_record`, `__rt_error_clear_last`, `__rt_error_get_last` and the
/// field readers backing the internal `__elephc_last_error_int` / `_str` builtins.
pub fn emit_last_error(emitter: &mut Emitter) {
    assert!(RECORD_FRAME - 16 >= R_COPY && GET_FRAME - 16 >= G_RESULT);
    emit_record(emitter);
    emit_clear(emitter);
    emit_get(emitter);
    emit_legacy_int_reader(emitter);
    emit_legacy_str_reader(emitter);
}

/// Emits `__rt_last_error_int(field)`: 0 = type, 1 = line, 2 = clear the record (answer 0).
fn emit_legacy_int_reader(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: last_error int reader ---");
    emitter.label_global("__rt_last_error_int");
    let result = abi::int_result_reg(emitter);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #2");                                  // field 2 clears the record
            emitter.instruction("b.eq __rt_last_error_int_clear");              // run the clear and answer 0
            emitter.instruction("cmp x0, #1");                                  // field 1 reads the line
            emitter.instruction("b.eq __rt_last_error_int_line");               // answer the recorded line
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rdi, 2");                                  // field 2 clears the record
            emitter.instruction("je __rt_last_error_int_clear");                // run the clear and answer 0
            emitter.instruction("cmp rdi, 1");                                  // field 1 reads the line
            emitter.instruction("je __rt_last_error_int_line");                 // answer the recorded line
        }
    }
    abi::emit_load_symbol_to_reg(emitter, result, "_rt_last_error_type", 0);
    emitter.instruction("ret");                                                 // answer the recorded level, 0 when none
    emitter.label("__rt_last_error_int_line");
    abi::emit_load_symbol_to_reg(emitter, result, "_rt_last_error_line", 0);
    emitter.instruction("ret");                                                 // answer the recorded line
    emitter.label("__rt_last_error_int_clear");
    abi::emit_frame_prologue(emitter, 16);
    abi::emit_call_label(emitter, "__rt_error_clear_last");
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_frame_restore(emitter, 16);
    emitter.instruction("ret");                                                 // the clear answers 0
}

/// Emits `__rt_last_error_str(field)`: 0 = message, 1 = file, as a fresh owned string.
fn emit_legacy_str_reader(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: last_error string reader ---");
    emitter.label_global("__rt_last_error_str");
    abi::emit_frame_prologue(emitter, 16);
    let (ptr, len) = abi::string_result_regs(emitter);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #1");                                  // field 1 reads the file
            emitter.instruction("b.eq __rt_last_error_str_file");               // load the recorded file
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rdi, 1");                                  // field 1 reads the file
            emitter.instruction("je __rt_last_error_str_file");                 // load the recorded file
        }
    }
    abi::emit_load_symbol_to_reg(emitter, ptr, "_rt_last_error_message", 0);
    abi::emit_load_symbol_to_reg(emitter, len, "_rt_last_error_message_len", 0);
    abi::emit_jump(emitter, "__rt_last_error_str_loaded");
    emitter.label("__rt_last_error_str_file");
    abi::emit_load_symbol_to_reg(emitter, ptr, "_rt_last_error_file", 0);
    abi::emit_load_symbol_to_reg(emitter, len, "_rt_last_error_file_len", 0);
    emitter.label("__rt_last_error_str_loaded");
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("cbnz x2, __rt_last_error_str_copy"), // a recorded string has bytes to copy
        Arch::X86_64 => {
            emitter.instruction("test rdx, rdx");                               // a recorded string has bytes to copy
            emitter.instruction("jnz __rt_last_error_str_copy");                // copy it into an owned string
        }
    }
    abi::emit_symbol_address(emitter, ptr, "_rt_warning_prefix");
    emitter.label("__rt_last_error_str_copy");
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_frame_restore(emitter, 16);
    emitter.instruction("ret");                                                 // the caller owns the copy
}

/// Emits `__rt_last_error_record(type, message, message_len, file, file_len, line)`.
///
/// Takes the six values in the C argument registers, frees the previous copies and keeps
/// owned copies of the two strings. It follows the C ABI, so callers that hold live
/// volatile registers save them first.
fn emit_record(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: last_error record ---");
    emitter.label_global("__rt_last_error_record");
    abi::emit_frame_prologue(emitter, RECORD_FRAME);
    let memcpy = emitter.target.extern_symbol("memcpy");
    let mut a = Asm::new(emitter, "__rt_last_error_record");
    let [t0, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [R_TYPE, R_MESSAGE, R_MESSAGE_LEN, R_FILE, R_FILE_LEN, R_LINE].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.call("__rt_error_clear_last");

    a.note("-- php-src names a missing file Unknown --");
    a.load(t0, R_FILE_LEN);
    a.bri(Cond::Ne, t0, 0, "file_known");
    a.symbol(t0, "_rt_last_error_unknown");
    a.store(t0, R_FILE);
    a.li(t0, 7);
    a.store(t0, R_FILE_LEN);
    a.label("file_known");

    for (source, length, symbol, symbol_len) in [
        (R_MESSAGE, R_MESSAGE_LEN, "_rt_last_error_message", "_rt_last_error_message_len"),
        (R_FILE, R_FILE_LEN, "_rt_last_error_file", "_rt_last_error_file_len"),
    ] {
        a.note("-- keep an owned copy: the caller's bytes do not outlive the diagnostic --");
        a.load(ret, length);
        a.addi(ret, 1);
        a.call("__rt_heap_alloc");
        a.store(ret, R_COPY);
        let (destination, from, count) = (a.arg(0), a.arg(1), a.arg(2));
        a.mov(destination, ret);
        a.load(from, source);
        a.load(count, length);
        a.call(&memcpy);
        a.load(t0, R_COPY);
        abi::emit_store_reg_to_symbol(a.e, t0, symbol, 0);
        a.load(t0, length);
        abi::emit_store_reg_to_symbol(a.e, t0, symbol_len, 0);
    }
    a.load(t0, R_TYPE);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_last_error_type", 0);
    a.load(t0, R_LINE);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_last_error_line", 0);
    abi::emit_frame_restore(a.e, RECORD_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_error_clear_last`, which frees the copies and forgets the error.
fn emit_clear(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: error_clear_last ---");
    emitter.label_global("__rt_error_clear_last");
    abi::emit_frame_prologue(emitter, CLEAR_FRAME);
    let mut a = Asm::new(emitter, "__rt_error_clear_last");
    for symbol in ["_rt_last_error_message", "_rt_last_error_file"] {
        let block = a.ret;
        abi::emit_load_symbol_to_reg(a.e, block, symbol, 0);
        a.call("__rt_heap_free_safe");
    }
    for symbol in LAST_ERROR_WORDS {
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    abi::emit_frame_restore(a.e, CLEAR_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_error_get_last`, which returns a fresh `Mixed` cell in the result register.
fn emit_get(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: error_get_last ---");
    emitter.label_global("__rt_error_get_last");
    abi::emit_frame_prologue(emitter, GET_FRAME);
    let mut a = Asm::new(emitter, "__rt_error_get_last");
    let [t0, ..] = a.t;
    let ret = a.ret;
    let [tag, low, high] = a.boxed;
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_last_error_type", 0);
    a.bri(Cond::Eq, t0, 0, "none");

    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 8);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, G_HASH);
    insert_word(&mut a, "_rt_last_error_k_type", 4, "_rt_last_error_type");
    insert_string(&mut a, "_rt_last_error_k_message", 7, "_rt_last_error_message", "_rt_last_error_message_len");
    insert_string(&mut a, "_rt_last_error_k_file", 4, "_rt_last_error_file", "_rt_last_error_file_len");
    insert_word(&mut a, "_rt_last_error_k_line", 4, "_rt_last_error_line");

    a.note("-- box the hash; the box takes its own reference --");
    a.load(low, G_HASH);
    a.li(high, 0);
    a.li(tag, TAG_HASH);
    a.call("__rt_mixed_from_value");
    a.store(ret, G_RESULT);
    a.load(ret, G_HASH);
    a.call("__rt_decref_hash");
    a.load(ret, G_RESULT);
    a.jmp("done");

    a.label("none");
    a.li(low, 0);
    a.li(high, 0);
    a.li(tag, TAG_NULL);
    a.call("__rt_mixed_from_value");
    a.label("done");
    abi::emit_frame_restore(a.e, GET_FRAME);
    abi::emit_return(a.e);
}

/// Inserts the integer word at `symbol` under the key `key`.
fn insert_word(a: &mut Asm<'_>, key: &str, key_len: i64, symbol: &str) {
    let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
    abi::emit_load_symbol_to_reg(a.e, low, symbol, 0);
    a.li(high, 0);
    a.li(tag, TAG_INT);
    set_entry(a, key, key_len);
}

/// Inserts a heap copy of the recorded string at `symbol` under the key `key`.
fn insert_string(a: &mut Asm<'_>, key: &str, key_len: i64, symbol: &str, symbol_len: &str) {
    let [pointer, length] = a.text;
    abi::emit_load_symbol_to_reg(a.e, pointer, symbol, 0);
    abi::emit_load_symbol_to_reg(a.e, length, symbol_len, 0);
    a.call("__rt_str_persist");
    let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
    a.mov(low, pointer);
    a.mov(high, length);
    a.li(tag, TAG_STRING);
    set_entry(a, key, key_len);
}

/// Calls `__rt_hash_set` with the value already in the fourth to sixth argument registers.
fn set_entry(a: &mut Asm<'_>, key: &str, key_len: i64) {
    let (hash, key_ptr, key_length) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(hash, G_HASH);
    a.symbol(key_ptr, key);
    a.li(key_length, key_len);
    a.call("__rt_hash_set");
    let ret = a.ret;
    a.store(ret, G_HASH);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the three helpers are emitted on both architectures and call what they need.
    #[test]
    fn last_error_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_last_error(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_last_error_record:",
                "__rt_error_clear_last:",
                "__rt_error_get_last:",
                "__rt_last_error_int:",
                "__rt_last_error_str:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in ["__rt_heap_alloc", "memcpy", "__rt_heap_free_safe", "__rt_hash_new", "__rt_hash_set", "__rt_str_persist", "__rt_mixed_from_value", "__rt_decref_hash"] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
        }
    }
}
