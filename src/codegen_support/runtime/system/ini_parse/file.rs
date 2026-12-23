//! Purpose:
//! Emits `__rt_parse_ini_file`, the reader behind `parse_ini_file()`: the shared include-style
//! read of the named file (`__rt_stream_include_read`), ending in `__rt_parse_ini_core`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::ini_parse::emit_parse_ini()`.
//! - The lowering of `parse_ini_file()` (`crate::codegen::lower_inst::builtins::parse_ini`).
//!
//! Key details:
//! - Arguments: the name record (a pointer to the caller's `[pointer, length]` of the name as
//!   passed, which holds no NUL byte and is not empty), the scanner mode, the sections flag,
//!   the program's lookup tables and the startup `include_path`, which the shared reader
//!   publishes for `__rt_stream_include_open`. The answer is the core's boxed `Mixed`, or
//!   `false`.
//! - The shared reader sends php's open and read diagnostics under this function's name; a
//!   `php://temp/maxmemory:` below zero comes back as a status, and this reader throws php's
//!   `ValueError`, naming its second parameter.
//! - The core takes the read buffer over (flag bit 1) and frees it.

use elephc_memoir::buffers::owned_bytes;
use super::ops;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::io::include_read::{READ, READ_DONE, READ_FAILED};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The entry point's symbol.
pub(crate) const FILE: &str = "__rt_parse_ini_file";

// Frame slots.
/// The caller's name record, which the core's diagnostics name.
const RECORD: usize = 96;
/// The `errno` a notice reports.
const ERRNO: usize = 104;
/// Whether the read in progress was retried after `EINTR`.
const RETRY: usize = 112;
/// The `strerror()` text while its length is measured.
const TEXT: usize = 120;
/// The out record of `__rt_stream_include_open`: descriptor, size, wrapper.
const OUT: usize = 144;
const OUT_BYTES: usize = 24;
/// The cleanup record: the previous activation, the callback, its data (this frame's
/// pointer), two unused words and the GC owner visitor.
const GUARD: usize = 192;
const GUARD_BYTES: usize = elephc_memoir::activation_records::EXTENDED_BYTES;
/// The `struct stat` of the open descriptor (macOS's 144 bytes is the largest layout).
const STAT: usize = 352;
const STAT_BYTES: usize = 160;
const FRAME: usize = 368;

/// The cleanup callback's frame.
const UNWIND_FRAME: usize = 32;

/// The read chunk php's `zend_stream_fixup()` starts with when the size is unknown.
const CHUNK: i64 = 4096;

/// The fixed texts of the diagnostics.
const TEXTS: [(&str, &str); 2] = [
    ("_ini_file_name", "parse_ini_file"),
    ("_ini_file_negative_memory", "parse_ini_file(): Argument #2 ($process_sections) must be greater than or equal to 0"),
];

/// Returns the length of one of the fixed texts.
fn text_len(symbol: &str) -> usize {
    TEXTS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, text)| text.len())
        .unwrap_or_else(|| panic!("unknown parse_ini_file text {symbol}"))
}

/// Returns the assembly of the fixed texts.
pub(super) fn emit_file_data() -> String {
    let mut out = String::new();
    for (symbol, text) in TEXTS {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
    out
}

/// Emits `__rt_parse_ini_file`.
pub(super) fn emit_parse_ini_file(emitter: &mut Emitter) {
    assert!(FRAME - 16 >= OUT && FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: parse_ini_file ---");
    emitter.label_global(FILE);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, FILE);
    read(&mut a);
    parse(&mut a);
    negative_memory(&mut a);
    fail(&mut a);
}

/// Stores the arguments, publishes the startup `include_path`, copies the name into a C string
/// and links the cleanup record.
fn setup(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    for (index, slot) in [RECORD, MODE, SECTIONS, ENV].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.note("-- the startup include_path, for the include-style opens this call makes --");
    let (pointer, length) = (a.arg(4), a.arg(5));
    a.note("-- x86_64 passes them in r8/r9, the first two temporaries --");
    a.symbol(t2, STARTUP_INCLUDE_PATH_WORDS[0]);
    a.store_word(pointer, t2, 0);
    a.symbol(t2, STARTUP_INCLUDE_PATH_WORDS[1]);
    a.store_word(length, t2, 0);
    a.load(t0, RECORD);
    a.load_word(t1, t0, 0);
    a.load_word(t2, t0, 8);
    a.store(t1, NAME);
    a.store(t2, NAME_LEN);
    a.li(t0, 0);
    for slot in [WORK, BUF, SIZE] {
        a.store(t0, slot);
    }
    a.li(t0, -1);
    a.store(t0, FD);

    a.note("-- a warning's error handler can throw: the record releases the buffers then --");
    owned_bytes::emit_reader_guard(a.e, GUARD, UNWIND);

    a.note("-- the name as a C string --");
    a.load(ret, NAME_LEN);
    a.addi(ret, 1);
    owned_bytes::emit_allocate(a.e);
    a.store(ret, WORK);
    a.li(t1, 0);
    a.load(t3, NAME);
    a.load(t2, NAME_LEN);
    a.append_bytes(ret, t1, t3, t2, [t4, t5]);
    a.li(t2, 0);
    a.strb(t2, ret, t1);
}

/// php's include-style open: a plain file opens with its size, a wrapper with an opener of its
/// own goes to that opener, and anything else answers false after php's warnings.
fn open(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    let (name, name_len, function, function_len, flags, out) =
        (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    a.load(name, NAME);
    a.load(name_len, NAME_LEN);
    a.symbol(function, "_ini_file_name");
    a.li(function_len, text_len("_ini_file_name") as i64);
    a.li(flags, INCLUDE_REPORT);
    a.area(out, OUT);
    a.call(INCLUDE_OPEN);
    a.bri(Cond::Eq, ret, 0, "false");
    a.bri(Cond::Eq, ret, INCLUDE_WRAPPER, "wrapper");
    a.area(t0, OUT);
    a.load_word(ret, t0, 0);
    a.store(ret, FD);
    a.load_word(ret, t0, 8);
    a.store(ret, SIZE);
    a.jmp("read");

    a.label("wrapper");
    a.area(t0, OUT);
    a.load_word(t0, t0, 16);
    a.bri(Cond::Eq, t0, W_PHP, "open_php");
    a.bri(Cond::Eq, t0, W_PHAR, "open_phar");
    for wrapper in [W_ZLIB, W_BZIP2, W_FILTER] {
        a.bri(Cond::Eq, t0, wrapper, "open_layered");
    }
    a.jmp("open_refused");
}

/// php's `php://` opener for an include, after `__rt_stream_include_open` refused `input`,
/// `stdin` and `fd/` and sent `filter/` to the layered reader: `temp` and `memory` streams
/// start empty (a negative `/maxmemory:` throws php's `ValueError`, naming this function's
/// second parameter), the output stream cannot be read, `stdout` and `stderr` read a duplicate
/// of the descriptor, and any other name warns before the open fails.
fn php_open(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    a.label("open_php");
    a.load(t0, WORK);
    a.addi(t0, 6);
    let not_temp = a.local("php_not_temp");
    let empty = a.local("php_empty");
    ci_prefix(a, t0, "temp", &not_temp, [t1, t2, t3]);
    a.addi(t0, 4);
    ci_prefix(a, t0, "/maxmemory:", &empty, [t1, t2, t3]);
    a.addi(t0, 11);
    let (text, end, base) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(text, t0);
    a.li(end, 0);
    a.li(base, 10);
    libc(a, "strtol");
    a.bri(Cond::Ge, ret, 0, "php_empty");
    a.note("-- the ValueError unwinds through the cleanup record --");
    let message = "_ini_file_negative_memory";
    if a.e.target.arch == Arch::X86_64 {
        // The thrower opens a frame as a callee does, on a stack 8 bytes off a 16-byte boundary,
        // so its allocation call is aligned. This frame stays live, as the cleanup record in
        // it unwinds the throw; the unwinder never returns here.
        a.e.instruction("sub rsp, 8");                                          // enter the thrower where a call leaves its callee
        crate::codegen_support::runtime::arrays::value_error::emit_throw_value_error_x86_64(a.e, message, text_len(message));
    } else {
        crate::codegen_support::runtime::arrays::value_error::emit_throw_value_error_aarch64(a.e, message, text_len(message));
    }

    a.label("php_not_temp");
    for (name, target) in [
        ("memory", "php_empty"),
        ("output", "false"),
        ("stdout", "php_stdout"),
        ("stderr", "php_stderr"),
    ] {
        let next = a.fresh("php_not_name");
        a.load(t0, WORK);
        a.addi(t0, 6);
        ci_equal(a, t0, name, &next, [t1, t2, t3]);
        a.jmp(target);
        a.bind(&next);
    }
    send_text(a, "_rt_warning_prefix");
    send_text(a, "_ini_file_call_prefix");
    send_text(a, "_ini_file_invalid_php");
    finish(a);
    a.label("open_refused");
    send_text(a, "_rt_warning_prefix");
    send_text(a, "_ini_file_open_prefix");
    send_slots(a, NAME, NAME_LEN);
    send_text(a, "_ini_file_failed");
    send_text(a, "_ini_file_operation_failed");
    finish(a);
    a.jmp("false");

    a.label("php_empty");
    a.li(ret, 8);
    owned_bytes::emit_allocate(a.e);
    a.store(ret, BUF);
    a.jmp("parse");

    a.note("-- php://stdout and php://stderr: a duplicate, its size from fstat() --");
    let descriptor = a.arg(0);
    a.label("php_stdout");
    a.li(descriptor, 1);
    a.jmp("php_dup");
    a.label("php_stderr");
    a.li(descriptor, 2);
    a.label("php_dup");
    libc(a, "dup");
    a.sign_extend(ret, 4);
    a.bri(Cond::Lt, ret, 0, "open_refused");
    a.store(ret, FD);
    stat_size(a);
    a.jmp("read");
}

/// `phar://`: the phar bridge extracts the entry into a descriptor, sized by `fstat()`.
fn phar_open(a: &mut Asm<'_>) {
    let ret = a.ret;
    a.label("open_phar");
    let (url, url_len) = (a.arg(0), a.arg(1));
    a.load(url, NAME);
    a.load(url_len, NAME_LEN);
    a.call("__rt_phar_read_entry");
    a.bri(Cond::Lt, ret, 0, "open_refused");
    a.store(ret, FD);
    stat_size(a);
    a.jmp("read");
}

/// `compress.zlib://`, `compress.bzip2://` and `php://filter/`: the stream layer reads the
/// whole stream, opening its inner resource as an include opens it, and warns itself when the
/// open fails.
fn layered_open(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    a.label("open_layered");
    let x86 = a.e.target.arch == Arch::X86_64;
    let (url, url_len, name, name_len, flags) =
        if x86 { ("rax", "rdx", "rdi", "rsi", "rcx") } else { ("x1", "x2", "x3", "x4", "x5") };
    a.symbol(name, "_ini_file_name");
    a.li(name_len, text_len("_ini_file_name") as i64);
    a.li(flags, FLAG_INCLUDE as i64);
    a.load(url, NAME);
    a.load(url_len, NAME_LEN);
    a.call("__rt_stream_url_contents");
    let [pointer, length] = a.text;
    a.bri(Cond::Eq, pointer, 0, "false");
    a.store(length, SIZE);
    a.mov(t0, pointer);
    a.store(t0, BUF);
    a.jmp("parse");
}

/// Sets `SIZE` to the `st_size` of `FD`, or zero when `fstat()` fails, as php's stream sizer
/// does.
fn stat_size(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let (descriptor, buffer) = (a.arg(0), a.arg(1));
    a.load(descriptor, FD);
    a.area(buffer, STAT);
    fstat(a);
    a.li(t0, 0);
    a.store(t0, SIZE);
    let unknown = a.fresh("size_unknown");
    a.branch_const(Cond::Ne, ret, 0, &unknown);
    a.area(t0, STAT);
    let size_offset = a.e.platform.stat_size_offset();
    a.load_word(t1, t0, size_offset);
    a.store(t1, SIZE);
    a.bind(&unknown);
}

/// `zend_stream_fixup()`: `st_size` bytes, or 4096-byte chunks doubling the buffer when the
/// size is zero; then the descriptor closes.
fn read(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.label("read");
    a.load(t0, SIZE);
    a.li(t1, 0);
    a.store(t1, SIZE);
    a.bri(Cond::Eq, t0, 0, "chunked");
    a.store(t0, REMAIN);
    a.mov(ret, t0);
    owned_bytes::emit_allocate(a.e);
    a.store(ret, BUF);
    a.label("sized_read");
    a.load(t0, REMAIN);
    a.load(t1, SIZE);
    a.sub(t0, t1);
    read_once(a, t0);
    a.bri(Cond::Ne, ret, 0, "sized_read");
    a.jmp("read_done");

    a.label("chunked");
    a.li(ret, CHUNK);
    a.store(ret, REMAIN);
    owned_bytes::emit_allocate(a.e);
    a.store(ret, BUF);
    a.label("chunk_read");
    a.load(t0, REMAIN);
    read_once(a, t0);
    a.bri(Cond::Eq, ret, 0, "read_done");
    a.load(t0, REMAIN);
    a.sub(t0, ret);
    a.store(t0, REMAIN);
    a.bri(Cond::Ne, t0, 0, "chunk_read");
    a.note("-- the buffer is full: twice the size, with as much room again --");
    grow_buffer(a);
    a.jmp("chunk_read");

    a.label("read_done");
    let descriptor = a.arg(0);
    a.load(descriptor, FD);
    elephc_memoir::buffers::native_fd_owner::emit_close_transferred_fd(a.e);
    a.li(t0, -1);
    a.store(t0, FD);
}

/// Reads up to `count` bytes at `BUF + SIZE` the way php's plain-files read does: one retry
/// after `EINTR`; then `EAGAIN` reads as the end, a second `EINTR` fails quietly, and any other
/// failure warns with php's `E_NOTICE`, both answering false. Leaves the byte count in `ret`
/// (zero at the end) and adds it to `SIZE`.
fn read_once(a: &mut Asm<'_>, count: &str) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let (eintr, eagain) = if a.e.platform == Platform::MacOS { (4, 35) } else { (4, 11) };
    let again = a.fresh("read_again");
    let error = a.fresh("read_error");
    let notice = a.fresh("read_notice");
    let done = a.fresh("read_done");
    a.store(count, REQUEST);
    a.li(t0, 0);
    a.store(t0, RETRY);
    a.bind(&again);
    let (descriptor, buffer, length) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(t0, BUF);
    a.load(t1, SIZE);
    a.add(t0, t1);
    a.load(length, REQUEST);
    a.mov(buffer, t0);
    a.load(descriptor, FD);
    libc(a, "read");
    a.branch_const(Cond::Ge, ret, 0, &done);
    load_errno(a, t0);
    a.store(t0, ERRNO);
    a.load(t1, RETRY);
    a.branch_const(Cond::Ne, t0, eintr, &error);
    a.branch_const(Cond::Ne, t1, 0, &error);
    a.li(t1, 1);
    a.store(t1, RETRY);
    abi::emit_jump(a.e, &again);
    a.bind(&error);
    a.note("-- EAGAIN is the end; a second EINTR fails without a notice, as in php --");
    a.branch_const(Cond::Ne, t0, eagain, &notice);
    a.li(ret, 0);
    abi::emit_jump(a.e, &done);
    a.bind(&notice);
    a.bri(Cond::Eq, t0, eintr, "false");
    read_notice(a);
    a.jmp("false");
    a.bind(&done);
    a.load(t0, SIZE);
    a.add(t0, ret);
    a.store(t0, SIZE);
}

/// `Notice: parse_ini_file(): Read of N bytes failed with errno=E <strerror>`.
fn read_notice(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    send_text(a, "_rt_notice_prefix");
    send_text(a, "_ini_file_call_prefix");
    send_text(a, "_ini_file_read");
    a.note("-- the digits go into the stat buffer, which the read no longer needs --");
    a.area(t0, STAT);
    a.li(t1, 0);
    a.load(t2, REQUEST);
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    send(a, t0, t1);
    send_text(a, "_ini_file_read_errno");
    a.area(t0, STAT);
    a.li(t1, 0);
    a.load(t2, ERRNO);
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    send(a, t0, t1);
    send_text(a, "_ini_file_space");
    send_strerror(a, ERRNO, TEXT);
    finish(a);
}

/// Doubles the read buffer: a block of twice `SIZE` bytes takes the bytes read, and `REMAIN`
/// becomes `SIZE`.
fn grow_buffer(a: &mut Asm<'_>) {
    owned_bytes::emit_double_full_buffer(a, BUF, SIZE, REMAIN);
}

/// Releases the name copy, unlinks the record and hands the bytes over to the core.
fn parse(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let (input, length, mode, flags, env, name) =
        (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    a.load(t0, SECTIONS);
    a.mov(flags, t0);
    a.li(t0, 2);
    ops::or(a, flags, t0);
    a.area(t0, OUT);
    a.load_word(input, t0, 0);
    a.load_word(length, t0, 8);
    a.load(mode, MODE);
    a.load(env, ENV);
    a.load(name, RECORD);
    a.call(super::CORE);
    a.jmp("done");
}

/// Unlinks the cleanup record, then frees the name copy.
fn unlink_and_release(a: &mut Asm<'_>) {
    owned_bytes::emit_detach_reader(a.e, GUARD);
    let ret = a.ret;
    a.load(ret, WORK);
    owned_bytes::emit_release_safe_result(a.e);
}

/// The failure path: the reader sent php's warnings and holds nothing; the answer is false.
fn fail(a: &mut Asm<'_>) {
    a.label("false");
    unlink_and_release(a);
    a.load(ret, BUF);
    owned_bytes::emit_release_safe_result(a.e);
    a.load(t0, FD);
    a.bri(Cond::Lt, t0, 0, "closed");
    let descriptor = a.arg(0);
    a.mov(descriptor, t0);
    elephc_memoir::buffers::native_fd_owner::emit_close_transferred_fd(a.e);
    a.label("closed");
    elephc_memoir::values::mixed_boxing::emit_false(a.e, elephc_memoir::values::mixed_boxing::TagWidth::Word64);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_parse_ini_file_unwind(frame)`: frees the buffers and closes the descriptor of
/// a `__rt_parse_ini_file` whose warning handler threw.
fn emit_unwind(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: parse_ini_file unwind cleanup ---");
    emitter.label_global(UNWIND);
    abi::emit_frame_prologue(emitter, UNWIND_FRAME);
    let mut a = Asm::new(emitter, UNWIND);
    let [t0, ..] = a.t;
    owned_bytes::emit_reader_unwind(&mut a, [WORK, BUF], FD);
    a.bri(Cond::Lt, t0, 0, "closed");
    let descriptor = a.arg(0);
    a.mov(descriptor, t0);
    elephc_memoir::buffers::native_fd_owner::emit_close_transferred_fd(a.e);
    a.label("closed");
    abi::emit_frame_restore(a.e, UNWIND_FRAME);
    abi::emit_return(a.e);
}
