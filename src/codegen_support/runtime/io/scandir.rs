//! Purpose:
//! Emits `__rt_scandir`, the directory listing behind `scandir()`, with its comparison thunk and
//! its cleanup callback.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - The lowering in `crate::codegen::lower_inst::builtins::io::filesystem_ops`.
//!
//! Key details:
//! - The listing follows php-src's `php_stream_scandir()`: it reads a stream opened as `opendir()`
//!   opens it, so `glob://` and user wrappers work, then sorts the names by `strcoll()`.
//! - A directory that does not open warns twice at the call's line, as `PHP_FUNCTION(scandir)`
//!   does. PHP answers `false` there; this helper answers an empty array, because the checker
//!   types the result as an array.
//! - A user wrapper and a warning handler run PHP code: the array and the handle are released by
//!   a cleanup record when that code throws. php-src does not call `dir_closedir()` then.
//! - The first warning leaves the path out from PHP 8.6.

use crate::codegen_support::runtime::io::include_open::{
    finish, load_errno, send, send_slots, send_strerror, send_symbol,
};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, compile_php_version, emit::Emitter, platform::Arch};
use crate::php_version::PhpVersion;

/// `SCANDIR_SORT_ASCENDING`.
pub(crate) const SCANDIR_SORT_ASCENDING: i64 = 0;
/// `SCANDIR_SORT_NONE`. Any other value sorts in descending order.
const SORT_NONE: i64 = 2;
/// The first synthetic handle of a user wrapper (`USER_WRAPPER_FD_BASE`).
const WRAPPER_BASE: i64 = 0x4000_0000;
/// Bytes of one string slot of an array, and of the header before the first one.
const SLOT: i64 = 16;
const HEADER: u32 = 24;

const OPEN_PREFIX: (&str, &str) = ("_scandir_w_open", "Warning: scandir(");
const OPEN_REASON: (&str, &str) = ("_scandir_w_reason", "): Failed to open directory: ");
const ERRNO_PREFIX: (&str, &str) = ("_scandir_w_errno", "Warning: scandir(): (errno ");
const ERRNO_REASON: (&str, &str) = ("_scandir_w_errno_reason", "): ");

/// Emits the warnings' texts.
pub(crate) fn emit_scandir_data(out: &mut String) {
    for (symbol, text) in [OPEN_PREFIX, OPEN_REASON, ERRNO_PREFIX, ERRNO_REASON] {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{text}\"\n"));
    }
}

// Frame slots of `__rt_scandir`, as distances below the frame pointer.
const PATH: usize = 8;
const LENGTH: usize = 16;
const ORDER: usize = 24;
const LINE: usize = 32;
const ERRNO: usize = 40;
const TEXT: usize = 48;
const NAME: usize = 56;
/// The block `__rt_scandir_release` drains: the array and the handle, which is -1 once closed.
const HANDLE: usize = 64;
const ARRAY: usize = 72;
/// The cleanup record takes the bottom of the frame, where the stack pointer is.
const RECORD: usize = ARRAY + abi::CALL_OPERAND_OWNER_RECORD_BYTES;
const FRAME: usize = (RECORD + 16).next_multiple_of(16);

/// Emits the three helpers.
pub fn emit_scandir(emitter: &mut Emitter) {
    emit_compare(emitter);
    emit_release(emitter);
    emit_listing(emitter);
}

/// Emits `__rt_scandir_compare(left, right, order)`, the merge sort's thunk over two string
/// slots: `strcoll()` of the names, reversed for a descending order.
fn emit_compare(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: scandir_compare ---");
    emitter.label_global("__rt_scandir_compare");
    abi::emit_frame_prologue(emitter, 32);
    let mut a = Asm::new(emitter, "__rt_scandir_compare");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let (left, right, order) = (a.arg(0), a.arg(1), a.arg(2));
    a.store(order, 8);
    a.mov(t0, left);
    a.mov(t1, right);
    let first = usize::from(a.e.target.arch == Arch::AArch64);
    for (index, (slot, offset)) in [(t0, 0), (t0, 8), (t1, 0), (t1, 8)].into_iter().enumerate() {
        let operand = a.arg(first + index);
        a.load_word(operand, slot, offset);
    }
    a.call("__rt_strcoll");
    a.load(t0, 8);
    a.bri(Cond::Eq, t0, SCANDIR_SORT_ASCENDING, "done");
    a.mov(t0, ret);
    a.li(ret, 0);
    a.sub(ret, t0);
    a.label("done");
    abi::emit_frame_restore(a.e, 32);
    abi::emit_return(a.e);
}

/// Emits `__rt_scandir_release(block)`, the cleanup callback of a listing a PHP exception ends:
/// it frees the array and the handle the block holds, without calling `dir_closedir()`.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: scandir_release ---");
    emitter.label_global("__rt_scandir_release");
    abi::emit_frame_prologue(emitter, 32);
    let mut a = Asm::new(emitter, "__rt_scandir_release");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let argument = a.arg(0);
    a.store(argument, 8);
    a.load(t0, 8);
    a.load_word(ret, t0, 0);
    a.li(t1, 0);
    a.store_word(t1, t0, 0);
    a.bri(Cond::Eq, ret, 0, "array_done");
    a.call("__rt_decref_array");
    a.label("array_done");
    a.load(t0, 8);
    a.load_word(t1, t0, 8);
    a.li(t2, -1);
    a.store_word(t2, t0, 8);
    a.bri(Cond::Lt, t1, 0, "done");
    a.li(t2, WRAPPER_BASE);
    a.br(Cond::Ge, t1, t2, "wrapper");
    a.mov(argument, t1);
    a.call("__rt_closedir");
    a.jmp("done");
    a.label("wrapper");
    a.sub(t1, t2);
    a.shl(t1, 3);
    a.symbol(t2, "_user_wrapper_handles");
    a.add(t2, t1);
    a.li(t0, 0);
    a.store_word(t0, t2, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, 32);
    abi::emit_return(a.e);
}

/// Calls the native or the user wrapper's form of a directory operation on the open handle.
fn on_handle(a: &mut Asm<'_>, native: &str, wrapper: &str) {
    let [t0, ..] = a.t;
    let handle = a.arg(0);
    let (other, done) = (a.fresh("wrapper"), a.fresh("handled"));
    a.load(handle, HANDLE);
    a.li(t0, WRAPPER_BASE);
    a.branch(Cond::Ge, handle, t0, &other);
    a.call(native);
    abi::emit_jump(a.e, &done);
    a.bind(&other);
    a.call(wrapper);
    a.bind(&done);
}

/// Publishes the call's line, which a handler or a wrapper's method may have replaced.
fn restore_line(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    a.load(t0, LINE);
    abi::emit_store_reg_to_symbol(a.e, t0, "_php_diagnostic_line", 0);
}

/// Emits `__rt_scandir(path, order)`, which answers a new array of the directory's entry names.
///
/// Input: the path in the string result registers and the sorting order in the first C argument
/// register. The path must not be empty.
fn emit_listing(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: scandir ---");
    emitter.label_global("__rt_scandir");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_scandir");
    let [t0, ..] = a.t;
    let ret = a.ret;
    let [pointer, length] = a.text;
    let (first, second) = (a.arg(0), a.arg(1));
    a.store(pointer, PATH);
    a.store(length, LENGTH);
    a.store(first, ORDER);
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_diagnostic_line", 0);
    a.store(t0, LINE);
    a.load(pointer, PATH);
    a.load(length, LENGTH);
    a.call("__rt_opendir");
    a.store(ret, HANDLE);
    a.bri(Cond::Ge, ret, 0, "opened");
    emit_warnings(&mut a);
    a.li(first, 1);
    a.li(second, SLOT);
    a.call("__rt_array_new");
    a.jmp("return");

    a.label("opened");
    a.li(first, 32);
    a.li(second, SLOT);
    a.call("__rt_array_new");
    a.store(ret, ARRAY);
    let owner = abi::tertiary_scratch_reg(a.e);
    a.area(owner, ARRAY);
    abi::emit_link_call_operand_custom_cleanup_at_stack(
        a.e,
        owner,
        "__rt_scandir_release",
        "__rt_gc_operand_frame_owners",
        0,
    );

    a.label("read");
    on_handle(&mut a, "__rt_readdir", "__rt_user_wrapper_dir_readdir");
    a.bri(Cond::Eq, pointer, 0, "close");
    a.store(pointer, NAME);
    a.note("-- the append copies the name, so the one read is freed after it --");
    if a.e.target.arch == Arch::X86_64 {
        a.mov(second, pointer);
    }
    a.load(first, ARRAY);
    a.call("__rt_array_push_str");
    a.store(ret, ARRAY);
    a.load(ret, NAME);
    a.call("__rt_heap_free_safe");
    a.jmp("read");

    a.label("close");
    on_handle(&mut a, "__rt_closedir", "__rt_user_wrapper_dir_closedir");
    a.li(t0, -1);
    a.store(t0, HANDLE);
    a.load(t0, ORDER);
    a.bri(Cond::Eq, t0, SORT_NONE, "sorted");
    let (size, thunk, order) = (a.arg(2), a.arg(3), a.arg(4));
    a.mov(order, t0);
    a.load(first, ARRAY);
    a.load_word(second, first, 0);
    a.shl(second, SLOT.trailing_zeros());
    a.addi(first, HEADER);
    a.li(size, SLOT);
    a.symbol(thunk, "__rt_scandir_compare");
    a.call("__rt_merge_sort");
    a.label("sorted");
    abi::emit_unlink_call_operand_owner_at_stack(a.e, 0);
    a.load(ret, ARRAY);
    a.label("return");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits php's two warnings for a directory that did not open. Nothing is owned here, so a
/// handler may throw.
fn emit_warnings(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    load_errno(a, t0);
    a.store(t0, ERRNO);
    restore_line(a);
    send_symbol(a, OPEN_PREFIX.0, OPEN_PREFIX.1.len());
    if compile_php_version() < PhpVersion::Php86 {
        send_slots(a, PATH, LENGTH);
    }
    send_symbol(a, OPEN_REASON.0, OPEN_REASON.1.len());
    send_strerror(a, ERRNO, TEXT);
    finish(a);
    // -- php reads errno again for the second warning: a handler may have changed it --
    load_errno(a, t0);
    a.store(t0, ERRNO);
    restore_line(a);
    send_symbol(a, ERRNO_PREFIX.0, ERRNO_PREFIX.1.len());
    let ret = a.ret;
    let [pointer, length] = a.text;
    a.load(ret, ERRNO);
    a.call("__rt_itoa");
    send(a, pointer, length);
    send_symbol(a, ERRNO_REASON.0, ERRNO_REASON.1.len());
    send_strerror(a, ERRNO, TEXT);
    finish(a);
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::{Arch, Platform, Target};

    use super::emit_scandir;

    /// A directory that did not open must not be read, on every architecture: AArch64 once
    /// reached `readdir(NULL)` and crashed where x86_64 tested the handle.
    #[test]
    fn scandir_tests_the_handle_before_reading_on_every_target() {
        for (platform, arch, branch) in [
            (Platform::MacOS, Arch::AArch64, "b.ge __rt_scandir_opened"),
            (Platform::Linux, Arch::AArch64, "b.ge __rt_scandir_opened"),
            (Platform::Linux, Arch::X86_64, "jge __rt_scandir_opened"),
        ] {
            let mut emitter = Emitter::new(Target::new(platform, arch));
            emit_scandir(&mut emitter);
            let asm = emitter.output();
            let open_at = asm.find("__rt_opendir").expect("scandir opens the directory");
            let read_at = asm.find("__rt_scandir_read:").expect("scandir reads the directory");
            assert!(asm[open_at..read_at].contains(branch), "{platform:?}/{arch:?}:\n{asm}");
        }
    }

    /// `scandir()` must copy each entry name exactly once, through `__rt_array_push_str`, on
    /// BOTH architectures. The AArch64 loop also called `__rt_str_persist` first, so the array
    /// owned the second copy and the first one leaked for every entry (#2932).
    #[test]
    fn scandir_persists_each_entry_name_once_on_every_target() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(Target::new(platform, arch));
            emit_scandir(&mut emitter);
            let asm = emitter.output();
            assert!(
                !asm.contains("__rt_str_persist"),
                "{platform:?}/{arch:?}: __rt_array_push_str already persists the name:\n{asm}"
            );
            assert!(asm.contains("__rt_array_push_str"), "{platform:?}/{arch:?}: names are appended");
        }
    }
}
