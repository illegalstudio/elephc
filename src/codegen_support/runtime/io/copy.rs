//! Purpose:
//! Emits `__rt_copy`, which copies one local file to another for `copy()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - The lowering in `crate::codegen::lower_inst::builtins::io::filesystem_ops`.
//!
//! Key details:
//! - It follows php-src's `php_copy_file_ctx()`: a directory on either side is refused, a file is
//!   never copied onto itself, and the destination is opened, which empties it, only once the
//!   source is open.
//! - The bytes go through one fixed buffer, so the size of the file does not matter to the heap.
//! - The descriptors and the buffer are released before a warning is raised: its handler may
//!   throw, and nothing is owned then.
//! - The warnings leave the path out from PHP 8.6.

use crate::codegen_support::runtime::arrays::value_error;
use crate::codegen_support::runtime::io::include_open::{
    finish, load_errno, send_slots, send_strerror, send_symbol, stat_mode_field,
};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{
    abi, compile_php_version,
    emit::Emitter,
    platform::{Arch, Platform},
};
use crate::php_version::PhpVersion;

const CALL: (&str, &str) = ("_copy_w_call", "Warning: copy(");
const REASON: (&str, &str) = ("_copy_w_reason", "): Failed to open stream: ");
const FROM_DIRECTORY: (&str, &str) = (
    "_copy_w_from_directory",
    "): The first argument to copy() function cannot be a directory",
);
const TO_DIRECTORY: (&str, &str) = (
    "_copy_w_to_directory",
    "): The second argument to copy() function cannot be a directory",
);
const EMPTY_PATH: (&str, &str) = ("_copy_empty_path", "Path must not be empty");

/// Emits the texts.
pub(crate) fn emit_copy_data(out: &mut String) {
    for (symbol, text) in [CALL, REASON, FROM_DIRECTORY, TO_DIRECTORY, EMPTY_PATH] {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{text}\"\n"));
    }
}

/// Bytes copied at a time.
const CHUNK: i64 = 8192;
/// The mode of a destination that is created, which the umask then narrows.
const CREATE_MODE: i64 = 0o666;
/// The file-type bits of a mode, without the twelve permission bits, and a directory's.
const TYPE_SHIFT: u32 = 12;
const TYPE_DIRECTORY: i64 = 0o4;
/// `EINTR` on every supported system.
const EINTR: i64 = 4;

// Frame slots, as distances below the frame pointer.
const FROM: usize = 8;
const FROM_LEN: usize = 16;
const TO: usize = 24;
const TO_LEN: usize = 32;
const ERRNO: usize = 40;
const TEXT: usize = 48;
const SOURCE: usize = 56;
const TARGET: usize = 64;
/// The heap block: the C string of the source, the one of the destination, then the buffer.
const BLOCK: usize = 72;
const TO_C: usize = 80;
const BUFFER: usize = 88;
const CURSOR: usize = 96;
const LEFT: usize = 104;
const DEVICE: usize = 112;
const INODE: usize = 120;
/// The `struct stat`, which no supported system makes larger than this.
const STAT_BYTES: usize = 160;
const STAT: usize = INODE + STAT_BYTES;
const FRAME: usize = (STAT + 16).next_multiple_of(16);

/// A system call this helper makes: its C library name, Darwin's number, and whether its result
/// is a byte count, wider than an `int`.
struct SystemCall(&'static str, u32, bool);

const STAT_CALL: SystemCall = SystemCall("stat", 338, false);
const OPEN: SystemCall = SystemCall("open", 5, false);
const READ: SystemCall = SystemCall("read", 3, true);
const WRITE: SystemCall = SystemCall("write", 4, true);
const CLOSE: SystemCall = SystemCall("close", 6, false);

/// Emits `__rt_copy(from, to)`, which answers 1 when the whole file was copied, else 0.
///
/// Input: the source path in the string result registers; the destination's pointer and length in
/// `x3`/`x4` on AArch64 and `rdi`/`rsi` on x86_64. The call site has published its line.
pub(crate) fn emit_copy(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: copy ---");
    emitter.label_global("__rt_copy");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_copy");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let [pointer, length] = a.text;
    let (to, to_len) = if a.e.target.arch == Arch::X86_64 { ("rdi", "rsi") } else { ("x3", "x4") };
    for (register, slot) in [(pointer, FROM), (length, FROM_LEN), (to, TO), (to_len, TO_LEN)] {
        a.store(register, slot);
    }
    a.load(t0, FROM_LEN);
    a.bri(Cond::Eq, t0, 0, "empty");
    path_strings(&mut a);
    compare_files(&mut a);

    a.note("-- the source is opened first: a destination must survive a source that is not there --");
    let (path, flags) = (a.arg(0), a.arg(1));
    a.load(path, BLOCK);
    a.li(flags, 0);
    system_call(&mut a, &OPEN);
    a.bri(Cond::Lt, ret, 0, "no_source");
    a.store(ret, SOURCE);
    a.load(t0, TO_LEN);
    a.bri(Cond::Eq, t0, 0, "no_target_name");
    let truncate = i64::from(a.e.platform.o_wronly_creat_trunc());
    let (path, flags, mode) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(path, TO_C);
    a.li(flags, truncate);
    a.li(mode, CREATE_MODE);
    system_call(&mut a, &OPEN);
    a.bri(Cond::Lt, ret, 0, "no_target");
    a.store(ret, TARGET);

    transfer(&mut a);

    a.label("copied");
    a.li(t0, 1);
    a.store(t0, LEFT);
    a.jmp("close");
    a.label("broken");
    a.li(t0, 0);
    a.store(t0, LEFT);
    a.label("close");
    close(&mut a, TARGET);
    close(&mut a, SOURCE);
    release_block(&mut a);
    a.load(ret, LEFT);
    a.jmp("return");

    a.label("same");
    release_block(&mut a);
    a.jmp("failed");
    for (name, text) in [("from_directory", FROM_DIRECTORY), ("to_directory", TO_DIRECTORY)] {
        a.label(name);
        release_block(&mut a);
        send_symbol(&mut a, CALL.0, CALL.1.len());
        send_symbol(&mut a, text.0, text.1.len());
        finish(&mut a);
        a.jmp("failed");
    }
    a.label("no_source");
    release_block(&mut a);
    warn_not_opened(&mut a, FROM, FROM_LEN);
    a.jmp("failed");
    a.label("no_target");
    a.load(t1, ERRNO);
    a.store(t1, CURSOR);
    close(&mut a, SOURCE);
    a.load(t1, CURSOR);
    a.store(t1, ERRNO);
    release_block(&mut a);
    warn_not_opened(&mut a, TO, TO_LEN);
    a.label("failed");
    a.li(ret, 0);
    a.label("return");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);

    a.label("no_target_name");
    close(&mut a, SOURCE);
    release_block(&mut a);
    a.label("empty");
    let class_id = "_spl_value_error_class_id";
    if a.e.target.arch == Arch::X86_64 {
        // The thrower opens a frame as a callee does, on a stack 8 bytes off a 16-byte boundary,
        // so its allocation call is aligned.
        a.e.instruction("sub rsp, 8");                                          // enter the thrower where a call leaves its callee
        value_error::emit_throw_static_message_x86_64(a.e, class_id, EMPTY_PATH.0, EMPTY_PATH.1.len());
    } else {
        value_error::emit_throw_static_message_aarch64(a.e, class_id, EMPTY_PATH.0, EMPTY_PATH.1.len());
    }
}

/// Makes `call` with the arguments already in the C argument registers: through the C library on
/// x86_64 and as a system call on AArch64, as the other file helpers do. Leaves a negative result
/// in `ret` and its `errno` in `ERRNO` when it fails.
fn system_call(a: &mut Asm<'_>, call: &SystemCall) {
    let SystemCall(name, number, wide) = *call;
    let ret = a.ret;
    let done = a.fresh("called");
    if a.e.target.arch == Arch::X86_64 {
        a.li(ret, 0);
        a.e.bl_c(name);
        if !wide {
            a.sign_extend(ret, 4);
        }
        a.branch_const(Cond::Ge, ret, 0, &done);
        let [t0, ..] = a.t;
        load_errno(a, t0);
        a.store(t0, ERRNO);
    } else {
        a.e.syscall(number);
        if a.e.platform.needs_cmp_before_error_branch() {
            a.e.instruction("cmp x0, #0");                                      // Linux: a negative result is -errno
        }
        let succeeded = a.e.platform.branch_on_syscall_success(&done);
        a.e.instruction(&succeeded);                                            // keep the result of a successful call
        if a.e.platform == Platform::Linux {
            a.e.instruction("neg x0, x0");                                      // errno as a positive number, as Darwin answers it
        }
        a.store(ret, ERRNO);
    }
    a.li(ret, -1);
    a.bind(&done);
}

/// Allocates the block and writes both paths into it as C strings.
fn path_strings(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.load(ret, FROM_LEN);
    a.load(t0, TO_LEN);
    a.add(ret, t0);
    a.li(t0, CHUNK + 2);
    a.add(ret, t0);
    a.call("__rt_heap_alloc");
    a.store(ret, BLOCK);
    a.li(t0, 0);
    for (source, count, next) in [(FROM, FROM_LEN, TO_C), (TO, TO_LEN, BUFFER)] {
        a.load(t1, source);
        a.load(t2, count);
        a.append_bytes(ret, t0, t1, t2, [t3, t4]);
        a.li(t3, 0);
        a.strb(t3, ret, t0);
        a.addi(t0, 1);
        a.mov(t5, ret);
        a.add(t5, t0);
        a.store(t5, next);
    }
}

/// Refuses a directory on either side, and jumps to `same` when both paths name one file. A path
/// that cannot be examined is left to `open()`, whose `errno` the warning names.
fn compare_files(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    let (mode_at, mode_width) = stat_mode_field(a);
    let device_width = if a.e.platform == Platform::MacOS { 4 } else { 8 };
    for (path, refusal) in [(BLOCK, "from_directory"), (TO_C, "to_directory")] {
        let (name, buffer) = (a.arg(0), a.arg(1));
        a.load(name, path);
        a.area(buffer, STAT);
        system_call(a, &STAT_CALL);
        a.bri(Cond::Lt, ret, 0, "open");
        a.area(t0, STAT);
        a.li(t1, mode_at);
        a.load_le(t2, t0, t1, mode_width);
        a.keep_low(t2, 16);
        a.shr(t2, TYPE_SHIFT);
        a.bri(Cond::Eq, t2, TYPE_DIRECTORY, refusal);
        a.li(t1, 0);
        a.load_le(t2, t0, t1, device_width);
        a.load_word(t3, t0, 8);
        if path == BLOCK {
            a.store(t2, DEVICE);
            a.store(t3, INODE);
        }
    }
    a.load(t0, INODE);
    a.br(Cond::Ne, t0, t3, "open");
    a.load(t0, DEVICE);
    a.br(Cond::Eq, t0, t2, "same");
    a.label("open");
}

/// Copies until the source ends: jumps to `broken` on an error and falls through at the end.
fn transfer(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.label("read");
    let (descriptor, buffer, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(descriptor, SOURCE);
    a.load(buffer, BUFFER);
    a.li(count, CHUNK);
    system_call(a, &READ);
    a.bri(Cond::Eq, ret, 0, "copied");
    a.bri(Cond::Gt, ret, 0, "write");
    a.load(t0, ERRNO);
    a.bri(Cond::Eq, t0, EINTR, "read");
    a.jmp("broken");
    a.label("write");
    a.store(ret, LEFT);
    a.load(t0, BUFFER);
    a.store(t0, CURSOR);
    a.label("rest");
    let (descriptor, buffer, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(descriptor, TARGET);
    a.load(buffer, CURSOR);
    a.load(count, LEFT);
    system_call(a, &WRITE);
    a.bri(Cond::Gt, ret, 0, "wrote");
    a.bri(Cond::Eq, ret, 0, "broken");
    a.load(t0, ERRNO);
    a.bri(Cond::Eq, t0, EINTR, "rest");
    a.jmp("broken");
    a.label("wrote");
    a.load(t0, CURSOR);
    a.add(t0, ret);
    a.store(t0, CURSOR);
    a.load(t1, LEFT);
    a.sub(t1, ret);
    a.store(t1, LEFT);
    a.bri(Cond::Gt, t1, 0, "rest");
    a.jmp("read");
}

/// Closes the descriptor in `slot`.
fn close(a: &mut Asm<'_>, slot: usize) {
    let descriptor = a.arg(0);
    a.load(descriptor, slot);
    system_call(a, &CLOSE);
}

/// Frees the block.
fn release_block(a: &mut Asm<'_>) {
    let ret = a.ret;
    a.load(ret, BLOCK);
    a.call("__rt_heap_free");
}

/// Raises php's warning for the path in two slots, which did not open for the reason in `ERRNO`.
fn warn_not_opened(a: &mut Asm<'_>, path: usize, length: usize) {
    send_symbol(a, CALL.0, CALL.1.len());
    if compile_php_version() < PhpVersion::Php86 {
        send_slots(a, path, length);
    }
    send_symbol(a, REASON.0, REASON.1.len());
    send_strerror(a, ERRNO, TEXT);
    finish(a);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// The destination may be opened, which empties it, only after the source was opened and its
    /// result was tested.
    #[test]
    fn copy_opens_the_source_before_it_truncates_the_destination() {
        for (platform, arch, open, failed) in [
            (Platform::MacOS, Arch::AArch64, "mov x16, #5", "b.lt __rt_copy_no_source"),
            (Platform::Linux, Arch::AArch64, "mov x8, #56", "b.lt __rt_copy_no_source"),
            (Platform::Linux, Arch::X86_64, "call open", "jl __rt_copy_no_source"),
        ] {
            let mut emitter = Emitter::new(Target::new(platform, arch));
            emit_copy(&mut emitter);
            let asm = emitter.output();
            let (_, after_source) = asm.split_once(open).expect("the source is opened");
            let (between, _) = after_source.split_once(open).expect("the destination is opened");
            assert!(between.contains(failed), "{platform:?}/{arch:?}:\n{asm}");
        }
    }
}
