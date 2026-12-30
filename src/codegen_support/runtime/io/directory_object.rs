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
//!   `dir(<path>): Failed to open directory: <strerror(errno)>` at the call's line and answers
//!   false. An empty path answers false without a warning, as `php_stream_opendir()` does.
//! - The object is the checker-injected internal `Directory` (`_directory_class_id`): the class
//!   id, then the typed properties in declaration order, `string $path` (owned pointer and
//!   length) and `mixed $handle` (a boxed directory resource, kind 4, and a zero metadata word).
//! - A method reads the handle php-src's way: a property that is not an open directory resource
//!   throws `Error("Internal directory stream has been altered")`, a closed one throws
//!   `TypeError("Directory::<method>(): cannot use Directory resource after it has been
//!   closed")`. The throwable's line is the method call's, which the call site published.
//! - Two texts follow the `--php-version` profile: from PHP 8.6 the warning leaves the path out,
//!   and before PHP 8.5 the two method errors have the words of php-src's `FETCH_DIRP()`.

use crate::codegen_support::runtime::io::include_open::{
    finish, load_errno, send, send_strerror, send_symbol,
};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, compile_php_version, emit::Emitter, platform::{Arch, Target}, sentinels};
use crate::php_version::PhpVersion;

use elephc_memoir::values::{directory_object, mixed_boxing, throwable_storage};

/// The resource kind a directory handle carries in its box's high word.
const DIRECTORY_KIND: i64 = elephc_memoir::ResourceKind::DIRECTORY.abi_i64();

/// The texts the helpers use: their symbols and contents, as of PHP 8.5.
const TEXTS: [(&str, &str); 6] = [
    ("_rt_dir_warning_prefix", "Warning: dir("),
    ("_rt_dir_warning_reason", "): Failed to open directory: "),
    ("_rt_directory_altered", "Internal directory stream has been altered"),
    ("_rt_directory_closed_read", "Directory::read(): cannot use Directory resource after it has been closed"),
    ("_rt_directory_closed_rewind", "Directory::rewind(): cannot use Directory resource after it has been closed"),
    ("_rt_directory_closed_close", "Directory::close(): cannot use Directory resource after it has been closed"),
];

/// The texts of `TEXTS` whose words differ before PHP 8.5.
const TEXTS_BEFORE_8_5: [(&str, &str); 4] = [
    ("_rt_directory_altered", "Unable to find my handle property"),
    ("_rt_directory_closed_read", "Directory::read(): supplied resource is not a valid Directory resource"),
    ("_rt_directory_closed_rewind", "Directory::rewind(): supplied resource is not a valid Directory resource"),
    ("_rt_directory_closed_close", "Directory::close(): supplied resource is not a valid Directory resource"),
];

// `__rt_dir`: the path and its length, the handle, the object, errno, the error text and the
// call's line. The frame size counts the saved frame pointer and return address, so the slots
// stop 16 bytes short of it.
const D_PATH: usize = 8;
const D_LENGTH: usize = 16;
const D_HANDLE: usize = 24;
const D_OBJECT: usize = 32;
const D_ERRNO: usize = 40;
const D_TEXT: usize = 48;
const D_LINE: usize = 56;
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

/// Emits the texts.
pub(crate) fn emit_directory_object_data(out: &mut String, _target: Target) {
    for (symbol, _) in TEXTS {
        let text = text_of(symbol, compile_php_version());
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{text}\"\n"));
    }
}

/// The text at `symbol` in the profile `version`.
fn text_of(symbol: &str, version: PhpVersion) -> &'static str {
    let older: &[(&str, &'static str)] = if version < PhpVersion::Php85 { &TEXTS_BEFORE_8_5 } else { &[] };
    older.iter().chain(&TEXTS).find(|(name, _)| *name == symbol).map(|(_, text)| *text)
        .expect("a directory text")
}

/// The byte length of the text at `symbol` in the program's profile.
fn text_length(symbol: &str) -> usize {
    text_of(symbol, compile_php_version()).len()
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
    directory_object::emit_allocate(&mut a, "_directory_class_id");
    a.store(ret, D_OBJECT);

    a.note("-- $path: an owned copy of the path --");
    a.load(pointer, D_PATH);
    a.load(length, D_LENGTH);
    elephc_memoir::strings::str_persist::emit_persist_prepared(a.e);
    a.load(t0, D_OBJECT);
    directory_object::emit_store_path(a.e, t0, pointer, length);

    a.note("-- $handle: the handle under a fresh resource id, boxed as a directory stream --");
    a.load(ret, D_HANDLE);
    a.call("__rt_resource_id_mint");
    let [tag, low, high] = a.boxed;
    a.mov(low, ret);
    a.li(high, DIRECTORY_KIND);
    elephc_memoir::emit_load_value_tag(a.e, tag, elephc_memoir::ValueTag::RESOURCE);
    mixed_boxing::emit_prepared(a.e);
    a.load(t0, D_OBJECT);
    directory_object::emit_store_handle(a.e, t0, ret);

    a.note("-- the result: the object's reference moves into a Mixed cell --");
    directory_object::emit_box_owned_object(&mut a, D_OBJECT);
    a.jmp("done");

    a.label("failed");
    a.note("-- php-src's warning at the call's line, then false --");
    load_errno(&mut a, t1);
    a.store(t1, D_ERRNO);
    a.load(t1, D_LINE);
    abi::emit_store_reg_to_symbol(a.e, t1, "_php_diagnostic_line", 0);
    send_symbol(&mut a, "_rt_dir_warning_prefix", text_length("_rt_dir_warning_prefix"));
    if compile_php_version() < PhpVersion::Php86 {
        a.load(t0, D_PATH);
        a.load(t1, D_LENGTH);
        send(&mut a, t0, t1);
    }
    send_symbol(&mut a, "_rt_dir_warning_reason", text_length("_rt_dir_warning_reason"));
    send_strerror(&mut a, D_ERRNO, D_TEXT);
    finish(&mut a);
    a.label("false");
    let [tag, low, high] = a.boxed;
    a.li(low, 0);
    a.li(high, 0);
    elephc_memoir::emit_load_value_tag(a.e, tag, elephc_memoir::ValueTag::BOOL);
    mixed_boxing::emit_prepared(a.e);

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
    directory_object::emit_load_handle_metadata(a.e, ret, t0);
    a.li(t1, sentinels::UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    a.br(Cond::Eq, t0, t1, "altered");
    directory_object::emit_load_handle(a.e, ret, t0);
    a.bri(Cond::Eq, t0, 0, "altered");
    elephc_memoir::layout::emit_load_mixed_tag(a.e, t1, t0);
    a.bri(Cond::Ne, t1, elephc_memoir::ValueTag::RESOURCE.abi_i64(), "altered");
    elephc_memoir::layout::emit_load_mixed_low(a.e, t2, t0);
    a.bri(Cond::Lt, t2, 0, "closed");
    elephc_memoir::layout::emit_load_mixed_high(a.e, t1, t0);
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
    throwable_storage::emit_allocate(a.e);
    a.load(t0, T_CLASS);
    elephc_memoir::values::object_storage::emit_store_class_id(a.e, t0, ret);
    a.load(t0, T_MESSAGE);
    a.load(t1, T_LENGTH);
    throwable_storage::emit_store_message_pair(a.e, ret, t0, t1);
    a.li(t0, 0);
    throwable_storage::emit_store_code(a.e, ret, t0);
    throwable_storage::emit_store_previous(a.e, ret, t0);
    sentinels::emit_throwable_creation_line_from_call_site(a.e, ret);
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(a.e, ret);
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
        for (frame, last) in [(DIR_FRAME, D_TEXT), (THROW_FRAME, T_LENGTH)] {
            assert_eq!(frame % 16, 0);
            assert!(last <= frame - 16);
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
            assert_eq!(
                text_of(symbol, PhpVersion::Php85),
                format!("Directory::{method}(): cannot use Directory resource after it has been closed")
            );
            assert_eq!(
                text_of(symbol, PhpVersion::Php84),
                format!("Directory::{method}(): supplied resource is not a valid Directory resource")
            );
        }
    }
}
