//! Purpose:
//! Emits the runtime behind `dir()` and the `Directory` methods: `__rt_dir`, which opens a
//! directory and builds the `Directory` object holding its path and handle, and
//! `__rt_directory_handle`, which hands a method the handle of such an object.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::io`.
//! - The lowerings in `crate::codegen::lower_inst::builtins::io::directory_object`.
//!
//! Key details:
//! - The helpers follow php-src's `ext/standard/dir.c` as of PHP 8.5: `dir()` is `opendir()`
//!   with an object around the stream, and a failed open warns
//!   `dir(<path>): Failed to open directory: <reason>` at the call's line and answers false.
//!   The reason is the stream wrapper's, as `php_stream_opendir()` reports it: `"Class::dir_opendir"
//!   call failed` or `"Class::dir_opendir" is not implemented` for a user wrapper, plain
//!   `not implemented` for `php://`, `Unable to find the wrapper "scheme"` first for an unknown
//!   scheme, and `strerror(errno)` for a libc failure. `__rt_opendir` and
//!   `__rt_user_wrapper_opendir` publish the reason through the `_rt_opfail_*` words; an empty
//!   path answers false without a warning, as `php_stream_opendir()` does.
//! - The object is the checker-injected internal `Directory` (`_directory_class_id`): the class
//!   id, then the typed properties in declaration order, `string $path` (owned pointer and
//!   length) and `mixed $handle` (a boxed directory resource, kind 4, and a zero metadata word).
//! - A method reads the handle php-src's way: a property that is not an open directory resource
//!   throws `Error("Internal directory stream has been altered")`, a closed one throws
//!   `TypeError("Directory::<method>(): cannot use Directory resource after it has been
//!   closed")`. The throwable's line is the method call's, which the call site published.

use crate::codegen_support::runtime::io::include_open::{
    finish, load_errno, send, send_strerror, send_symbol,
};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::{Arch, Target}, sentinels};

/// Offset of `$path` in the object: after the class id, the first property slot.
pub(crate) const PATH_SLOT: usize = 8;
/// Offset of `$handle` in the object: the second property slot.
pub(crate) const HANDLE_SLOT: usize = 24;
/// Payload size of a `Directory` object: the class id and two 16-byte property slots.
pub(crate) const OBJECT_SIZE: i64 = 40;
/// The resource kind a directory handle carries in its box's high word.
const DIRECTORY_KIND: i64 = 4;

/// The texts the helpers use: their symbols and contents.
const TEXTS: [(&str, &str); 12] = [
    ("_rt_dir_warning_prefix", "Warning: dir("),
    ("_rt_dir_warning_reason", "): Failed to open directory: "),
    ("_rt_dir_unknown_prefix", "Warning: dir(): Unable to find the wrapper \""),
    ("_rt_dir_unknown_suffix", "\" - did you forget to enable it when you configured PHP?"),
    ("_rt_dir_quote", "\""),
    ("_rt_dir_call_failed", "::dir_opendir\" call failed"),
    ("_rt_dir_not_impl", "::dir_opendir\" is not implemented"),
    ("_rt_dir_not_impl_plain", "not implemented"),
    ("_rt_directory_altered", "Internal directory stream has been altered"),
    ("_rt_directory_closed_read", "Directory::read(): cannot use Directory resource after it has been closed"),
    ("_rt_directory_closed_rewind", "Directory::rewind(): cannot use Directory resource after it has been closed"),
    ("_rt_directory_closed_close", "Directory::close(): cannot use Directory resource after it has been closed"),
];

// `__rt_dir`: the path and its length, the handle, the object, errno, the error text, the
// call's line and the failure reason code. The frame size counts the saved frame pointer and
// return address, so the slots stop 16 bytes short of it.
const D_PATH: usize = 8;
const D_LENGTH: usize = 16;
const D_HANDLE: usize = 24;
const D_OBJECT: usize = 32;
const D_ERRNO: usize = 40;
const D_TEXT: usize = 48;
const D_LINE: usize = 56;
const D_CODE: usize = 64;
const DIR_FRAME: usize = 80;

// The throw path of `__rt_directory_handle`: the class id and the message.
const T_CLASS: usize = 8;
const T_MESSAGE: usize = 16;
const T_LENGTH: usize = 24;
const THROW_FRAME: usize = 48;

/// Emits `__rt_dir` and `__rt_directory_handle`.
pub fn emit_directory_object(emitter: &mut Emitter) {
    emit_dir(emitter);
    emit_directory_handle(emitter);
}

/// Emits the texts, escaping `"` and `\` for the `.ascii` directive.
pub(crate) fn emit_directory_object_data(out: &mut String, _target: Target) {
    for (symbol, text) in TEXTS {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
}

/// The byte length of the text at `symbol`.
fn text_length(symbol: &str) -> usize {
    TEXTS.iter().find(|(name, _)| *name == symbol).map(|(_, text)| text.len())
        .expect("a directory text")
}

/// Stamps the heap kind `kind` into the header of the block in the result register.
fn stamp_heap_kind(a: &mut Asm<'_>, kind: u32) {
    if a.e.target.arch == Arch::X86_64 {
        let word = sentinels::x86_64_heap_kind_word(kind);
        a.e.instruction(&format!("mov r10, 0x{word:x}"));                       // materialize the x86_64 heap kind word
        a.e.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the kind in the uniform heap header
    } else {
        a.e.instruction(&format!("mov x9, #{kind}"));                           // select the heap kind of the new block
        a.e.instruction("str x9, [x0, #-8]");                                   // stamp the kind in the uniform heap header
    }
}

/// Emits `__rt_dir(path)`, which answers an owned boxed `Directory` object, or an owned boxed
/// false after php-src's warning when the directory does not open.
fn emit_dir(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: dir ---");
    emitter.label_global("__rt_dir");
    abi::emit_frame_prologue(emitter, DIR_FRAME);
    let mut a = Asm::new(emitter, "__rt_dir");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let [pointer, length] = a.text;
    a.store(pointer, D_PATH);
    a.store(length, D_LENGTH);
    a.note("-- php_stream_opendir() answers NULL for an empty path before any open or warning --");
    a.bri(Cond::Eq, length, 0, "false");
    a.note("-- the call's line: a user wrapper's dir_opendir() publishes the lines of its body --");
    abi::emit_load_symbol_to_reg(a.e, t1, "_php_diagnostic_line", 0);
    a.store(t1, D_LINE);
    a.call("__rt_opendir");
    a.bri(Cond::Lt, ret, 0, "failed");
    a.store(ret, D_HANDLE);

    a.note("-- the object: a fresh internal Directory --");
    a.li(ret, OBJECT_SIZE);
    a.call("__rt_heap_alloc");
    stamp_heap_kind(&mut a, 4);
    a.call("__rt_object_handle_acquire");
    a.store(ret, D_OBJECT);
    abi::emit_load_symbol_to_reg(a.e, t0, "_directory_class_id", 0);
    a.store_word(t0, ret, 0);

    a.note("-- $path: an owned copy of the path --");
    a.load(pointer, D_PATH);
    a.load(length, D_LENGTH);
    a.call("__rt_str_persist");
    a.load(t0, D_OBJECT);
    a.store_word(pointer, t0, PATH_SLOT);
    a.store_word(length, t0, PATH_SLOT + 8);

    a.note("-- $handle: the handle under a fresh resource id, boxed as a directory stream --");
    a.load(ret, D_HANDLE);
    a.call("__rt_resource_id_mint");
    let [tag, low, high] = a.boxed;
    a.mov(low, ret);
    a.li(high, DIRECTORY_KIND);
    a.li(tag, 9);
    a.call("__rt_mixed_from_value");
    a.load(t0, D_OBJECT);
    a.store_word(ret, t0, HANDLE_SLOT);
    a.li(t1, 0);
    a.store_word(t1, t0, HANDLE_SLOT + 8);

    a.note("-- the result: the object's reference moves into a Mixed cell --");
    a.li(ret, 24);
    a.call("__rt_heap_alloc");
    stamp_heap_kind(&mut a, 5);
    a.li(t0, 6);
    a.store_word(t0, ret, 0);
    a.load(t0, D_OBJECT);
    a.store_word(t0, ret, 8);
    a.li(t0, 0);
    a.store_word(t0, ret, 16);
    a.jmp("done");

    a.label("failed");
    a.note("-- php-src's warning at the call's line, then false --");
    load_errno(&mut a, t1);
    a.store(t1, D_ERRNO);
    a.load(t1, D_LINE);
    abi::emit_store_reg_to_symbol(a.e, t1, "_php_diagnostic_line", 0);
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_opfail_code", 0);                 // the reason __rt_opendir left behind
    a.store(t1, D_CODE);
    let t2 = a.t[2];
    a.load(t2, D_CODE);
    a.bri(Cond::Eq, t2, 4, "unknown_wrapper");                                  // an unknown scheme warns first
    a.jmp("warn");
    a.label("unknown_wrapper");
    a.note("-- php_stream_locate_url_wrapper's REPORT_ERRORS warning, same line --");
    send_symbol(&mut a, "_rt_dir_unknown_prefix", text_length("_rt_dir_unknown_prefix"));
    // NB: the load helper borrows t0's register (x9) as its scratch, so the length goes
    // into t1 FIRST — loading the pointer into t0 afterwards would be clobbered by the
    // first load otherwise.
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_opfail_scheme_len", 0);
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_opfail_scheme_ptr", 0);
    send(&mut a, t0, t1);
    send_symbol(&mut a, "_rt_dir_unknown_suffix", text_length("_rt_dir_unknown_suffix"));
    finish(&mut a);
    a.label("warn");
    a.note("-- restore the call's line: the unknown-wrapper warning's error handler may have moved it --");
    a.load(t1, D_LINE);
    abi::emit_store_reg_to_symbol(a.e, t1, "_php_diagnostic_line", 0);
    send_symbol(&mut a, "_rt_dir_warning_prefix", text_length("_rt_dir_warning_prefix"));
    a.load(t0, D_PATH);
    a.load(t1, D_LENGTH);
    send(&mut a, t0, t1);
    send_symbol(&mut a, "_rt_dir_warning_reason", text_length("_rt_dir_warning_reason"));
    a.load(t2, D_CODE);
    a.bri(Cond::Eq, t2, 1, "call_failed");
    a.bri(Cond::Eq, t2, 2, "not_impl");
    a.bri(Cond::Eq, t2, 3, "plain_not_impl");
    send_strerror(&mut a, D_ERRNO, D_TEXT);                                    // reason 0 or 4: libc's errno text
    a.jmp("warn_done");
    a.label("call_failed");
    a.note("-- \"Class::dir_opendir\" call failed --");
    send_symbol(&mut a, "_rt_dir_quote", text_length("_rt_dir_quote"));
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_opfail_class_len", 0);        // length into t1 first: the load borrows t0's register
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_opfail_class_ptr", 0);
    send(&mut a, t0, t1);
    send_symbol(&mut a, "_rt_dir_call_failed", text_length("_rt_dir_call_failed"));
    a.jmp("warn_done");
    a.label("not_impl");
    a.note("-- \"Class::dir_opendir\" is not implemented --");
    send_symbol(&mut a, "_rt_dir_quote", text_length("_rt_dir_quote"));
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_opfail_class_len", 0);
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_opfail_class_ptr", 0);
    send(&mut a, t0, t1);
    send_symbol(&mut a, "_rt_dir_not_impl", text_length("_rt_dir_not_impl"));
    a.jmp("warn_done");
    a.label("plain_not_impl");
    a.note("-- a built-in wrapper without a directory opener: plain \"not implemented\" --");
    send_symbol(&mut a, "_rt_dir_not_impl_plain", text_length("_rt_dir_not_impl_plain"));
    a.label("warn_done");
    finish(&mut a);
    a.label("false");
    let [tag, low, high] = a.boxed;
    a.li(low, 0);
    a.li(high, 0);
    a.li(tag, 3);
    a.call("__rt_mixed_from_value");

    a.label("done");
    abi::emit_frame_restore(a.e, DIR_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_directory_handle(object, method)`: the native handle of the object's open
/// directory resource and the resource's box, in the integer result pair (AArch64 `x0`/`x1`,
/// x86_64 `rax`/`rdx`). `method` is 0 for `read`, 1 for `rewind` and 2 for `close`, the method
/// a closed handle's `TypeError` names. Does not return when the handle is not usable.
fn emit_directory_handle(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: directory_handle ---");
    emitter.label_global("__rt_directory_handle");
    let mut a = Asm::new(emitter, "__rt_directory_handle");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let method = a.arg(1);
    let x86 = a.e.target.arch == Arch::X86_64;
    let second = if x86 { "rdx" } else { "x1" };

    a.note("-- an uninitialized $handle, or one that is not a directory resource, was altered --");
    a.load_word(t0, ret, HANDLE_SLOT + 8);
    a.li(t1, sentinels::UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    a.br(Cond::Eq, t0, t1, "altered");
    a.load_word(t0, ret, HANDLE_SLOT);
    a.bri(Cond::Eq, t0, 0, "altered");
    a.load_word(t1, t0, 0);
    a.bri(Cond::Ne, t1, 9, "altered");
    a.load_word(t2, t0, 8);
    a.bri(Cond::Lt, t2, 0, "closed");
    a.load_word(t1, t0, 16);
    a.bri(Cond::Ne, t1, DIRECTORY_KIND, "altered");
    a.mov(ret, t2);
    a.mov(second, t0);
    abi::emit_return(a.e);

    a.label("closed");
    abi::emit_load_symbol_to_reg(a.e, t0, "_spl_type_error_class_id", 0);
    for (index, symbol) in [(2, "_rt_directory_closed_close"), (1, "_rt_directory_closed_rewind")] {
        a.symbol(t1, symbol);
        a.li(t2, text_length(symbol) as i64);
        a.bri(Cond::Eq, method, index, "throw");
    }
    a.symbol(t1, "_rt_directory_closed_read");
    a.li(t2, text_length("_rt_directory_closed_read") as i64);
    a.jmp("throw");

    a.label("altered");
    abi::emit_load_symbol_to_reg(a.e, t0, "_spl_error_class_id", 0);
    a.symbol(t1, "_rt_directory_altered");
    a.li(t2, text_length("_rt_directory_altered") as i64);

    a.label("throw");
    a.note("-- the compact Throwable, created on the method call's line --");
    abi::emit_frame_prologue(a.e, THROW_FRAME);
    a.store(t0, T_CLASS);
    a.store(t1, T_MESSAGE);
    a.store(t2, T_LENGTH);
    a.li(ret, 56);
    a.call("__rt_heap_alloc");
    stamp_heap_kind(&mut a, 6);
    a.call("__rt_object_handle_acquire");
    a.load(t0, T_CLASS);
    a.store_word(t0, ret, 0);
    a.load(t0, T_MESSAGE);
    a.store_word(t0, ret, 8);
    a.load(t0, T_LENGTH);
    a.store_word(t0, ret, 16);
    a.li(t0, 0);
    a.store_word(t0, ret, 24);
    a.store_word(t0, ret, 40);
    sentinels::emit_throwable_creation_line_from_call_site(a.e, ret);
    abi::emit_store_reg_to_symbol(a.e, ret, "_exc_value", 0);
    abi::emit_frame_restore(a.e, THROW_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies both helpers are emitted on every supported target, and that the throw path
    /// enters the unwinder with PHP's two classes.
    #[test]
    fn directory_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_directory_object(&mut emitter);
            let assembly = emitter.output();
            for needle in [
                "__rt_dir:", "__rt_directory_handle:", "__rt_opendir", "_directory_class_id",
                "_spl_type_error_class_id", "_spl_error_class_id", "__rt_throw_current",
                "__rt_diag_warning",
            ] {
                assert!(assembly.contains(needle), "{name} lacks {needle}");
            }
        }
    }

    /// Verifies the frames keep the stack 16-byte aligned and that every slot fits in them.
    #[test]
    fn frames_keep_the_stack_aligned() {
        for (frame, last) in [(DIR_FRAME, D_CODE), (THROW_FRAME, T_LENGTH)] {
            assert_eq!(frame % 16, 0);
            assert!(last <= frame - 16);
        }
    }

    /// Verifies the failure path dispatches on the `_rt_opfail_code` reason word on every
    /// target, and that the wrapper texts are emitted with their quotes escaped.
    #[test]
    fn the_failure_path_dispatches_on_the_opfail_reason_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_directory_object(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("_rt_opfail_code"), "{name} must read the reason word");
            for needle in [
                "unknown_wrapper:", "call_failed:", "not_impl:", "plain_not_impl:",
                "_rt_dir_unknown_prefix", "_rt_dir_call_failed", "_rt_dir_not_impl",
                "_rt_dir_not_impl_plain", "_rt_opfail_class_ptr", "_rt_opfail_scheme_ptr",
            ] {
                assert!(assembly.contains(needle), "{name} lacks {needle}");
            }
            let mut data = String::new();
            emit_directory_object_data(&mut data, target);
            assert!(
                data.contains("_rt_dir_unknown_prefix:\n    .ascii \"Warning: dir(): Unable to find the wrapper \\\"\""),
                "{name}: the unknown-wrapper prefix must escape its quote:\n{data}"
            );
            assert!(
                data.contains("_rt_dir_call_failed:\n    .ascii \"::dir_opendir\\\" call failed\""),
                "{name}: the call-failed suffix must escape its quote:\n{data}"
            );
        }
    }

    /// Verifies the texts are php-src's: the warning parts and the three methods' refusals.
    #[test]
    fn texts_follow_php_src() {
        let warning = format!(
            "{}/missing{}No such file or directory",
            TEXTS[0].1, TEXTS[1].1
        );
        assert_eq!(warning, "Warning: dir(/missing): Failed to open directory: No such file or directory");
        for (symbol, method) in [
            ("_rt_directory_closed_read", "read"),
            ("_rt_directory_closed_rewind", "rewind"),
            ("_rt_directory_closed_close", "close"),
        ] {
            let text = TEXTS.iter().find(|(name, _)| *name == symbol).unwrap().1;
            assert_eq!(
                text,
                format!("Directory::{method}(): cannot use Directory resource after it has been closed")
            );
        }
    }
}
