//! Purpose:
//! Emits the startup half of `get_browser()`: php-src's `PHP_MINIT_FUNCTION(browscap)`, which
//! reads the `browscap` file once before any script code runs, the messages that step prints,
//! and the capture of the startup environment's `HTTP_USER_AGENT`.
//!
//! Called from:
//! - Main's prologue and a `--web` master (`crate::codegen::frame`), and a library's startup
//!   check (`crate::codegen::frame::emit_library_startup`), only when the `browscap` directive
//!   is set.
//! - The table's callbacks (`super::table`), for the long-pattern warning and the parent fatal.
//!
//! Key details:
//! - The file is opened relative to the working directory, read to its end and parsed with the
//!   native ini parser in raw, browscap mode. A file that cannot be opened ends the process
//!   with php's two startup messages and status 254; a directory or an unreadable file opens
//!   and loads an empty table, as `fopen()` and a failed read do in php-src.
//! - The parse borrows the PHP heap for its scratch data; `memory_limit` is lifted while it
//!   runs and the peak usage restarts afterwards, since php-src parses into persistent memory
//!   that neither counts.
//! - Startup messages follow php-src's `php_error_cb()` before the module is initialized:
//!   logged to stderr as `PHP Warning:  ...` when `display_errors` or
//!   `display_startup_errors` is off, otherwise displayed on stdout after an empty line, or on
//!   stderr for `display_errors=stderr`. A fatal one adds php's stack trace lines.
//! - A program's fatal startup error ends the process with status 254. A library's
//!   (`STARTUP_STATUS`) prints the same messages, records the failure and answers 1, so the
//!   host gets a runtime failure status and stays alive; the table callbacks then skip the rest
//!   of the file, and every later startup check answers 1 again without printing.

use super::*;
use crate::codegen_support::abi;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::system::ini_parse::{CORE, FLAG_BROWSCAP, FLAG_FILE};

/// `(path, length, display, flags)`: loads the table once and answers 0, or 1 after a failure
/// in status mode; `path` is NUL-terminated and lasts for the process.
pub(crate) const STARTUP: &str = "__rt_browscap_startup";
/// `STARTUP` flag: a fatal startup error answers 1 instead of ending the process (a library).
pub(crate) const STARTUP_STATUS: i64 = 1;
/// `STARTUP` flag: copy the startup environment's `HTTP_USER_AGENT` when the table loads.
pub(crate) const STARTUP_CAPTURE: i64 = 2;
/// Copies the startup environment's `HTTP_USER_AGENT`, when it is set.
pub(super) const CAPTURE_AGENT: &str = "__rt_browscap_capture_agent";
/// `(length)`: the warning for a section php-src skips.
pub(super) const LONG_PATTERN: &str = "__rt_browscap_long_pattern";
/// The fatal error for a section that names itself as its parent; never returns.
pub(super) const SAME_PARENT: &str = "__rt_browscap_same_parent";
/// The empty lookup tables a raw parse is given.
pub(super) const ENV: &str = "_browscap_env";
/// `(pointer, length)`: writes to the stream startup messages go to.
const WRITE: &str = "__rt_browscap_write";
/// `(fatal)`: the start of a startup message, up to its text.
const BEGIN: &str = "__rt_browscap_begin";
/// `(fatal)`: the end of a startup message, after its text.
const END: &str = "__rt_browscap_end";

/// `INI_SCANNER_RAW`.
const SCANNER_RAW: i64 = 1;
/// The bytes the read buffer starts with.
const READ_CHUNK: i64 = 65536;
/// `E_WARNING`'s bit in `error_reporting`.
const E_WARNING_SHIFT: u32 = 1;
/// The status php exits with when startup fails.
const STARTUP_FAILURE: i64 = 254;

/// Emits every startup routine.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_write(emitter);
    emit_begin(emitter);
    emit_end(emitter);
    emit_long_pattern(emitter);
    emit_same_parent(emitter);
    emit_startup(emitter);
    emit_capture_agent(emitter);
}

/// After a fatal startup message: ends the process with status 254, or in status mode records
/// the failure and jumps to the helper-local label `failed`.
fn fail_or_exit(a: &mut Asm<'_>, failed: &str) {
    let [t0, t1, ..] = a.t;
    a.symbol(t0, STATE);
    a.load_word(t1, t0, S_STATUS);
    a.bri(Cond::Ne, t1, 0, "status_failure");
    let status = a.arg(0);
    a.li(status, STARTUP_FAILURE);
    a.e.bl_c("_exit");
    a.label("status_failure");
    a.li(t1, 1);
    a.store_word(t1, t0, S_FAILED);
    a.jmp(failed);
}

/// Writes one of the fixed texts through `WRITE`.
fn write_text(a: &mut Asm<'_>, symbol: &str) {
    write_prefix(a, symbol, text_len(symbol));
}

/// Writes the first `count` bytes of the fixed text `symbol` through `WRITE`.
fn write_prefix(a: &mut Asm<'_>, symbol: &str, count: usize) {
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.symbol(pointer, symbol);
    a.li(length, count as i64);
    a.call(WRITE);
}

/// Writes the `browscap` file name through `WRITE`.
fn write_path(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.symbol(t0, STATE);
    a.load_word(length, t0, S_PATH_LEN);
    a.load_word(pointer, t0, S_PATH);
    a.call(WRITE);
}

/// Emits `__rt_browscap_write(pointer, length)`: stdout when startup messages are displayed
/// there, stderr otherwise.
fn emit_write(emitter: &mut Emitter) {
    const POINTER: usize = 8;
    const LEN: usize = 16;
    const FRAME: usize = 32;
    emitter.blank();
    emitter.comment("--- runtime: browscap startup message write ---");
    emitter.label_global(WRITE);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, WRITE);
    let [t0, t1, ..] = a.t;
    a.store(a.arg(0), POINTER);
    a.store(a.arg(1), LEN);
    let (fd, buffer, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.symbol(t0, STATE);
    a.load_word(t1, t0, S_DISPLAY);
    a.li(fd, 2);
    a.bri(Cond::Ne, t1, DISPLAY_STDOUT, "fd");
    a.li(fd, 1);
    a.label("fd");
    a.load(buffer, POINTER);
    a.load(count, LEN);
    a.e.bl_c("write");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_begin(fatal)`: the empty line or the `PHP ` of the log, the type and
/// its colon, which the log follows with two spaces.
fn emit_begin(emitter: &mut Emitter) {
    const FATAL: usize = 8;
    const FRAME: usize = 32;
    emitter.blank();
    emitter.comment("--- runtime: browscap startup message start ---");
    emitter.label_global(BEGIN);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, BEGIN);
    let [t0, t1, ..] = a.t;
    a.store(a.arg(0), FATAL);
    a.symbol(t0, STATE);
    a.load_word(t1, t0, S_DISPLAY);
    a.bri(Cond::Ne, t1, DISPLAY_STDOUT, "not_stdout");
    write_text(&mut a, "_browscap_newline");
    a.jmp("type");
    a.label("not_stdout");
    a.bri(Cond::Ne, t1, DISPLAY_LOG, "type");
    write_text(&mut a, "_browscap_log");
    a.label("type");
    a.load(t0, FATAL);
    a.bri(Cond::Ne, t0, 0, "fatal");
    write_text(&mut a, "_browscap_warning");
    a.jmp("colon");
    a.label("fatal");
    write_text(&mut a, "_browscap_fatal");
    a.label("colon");
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.symbol(t0, STATE);
    a.load_word(t1, t0, S_DISPLAY);
    a.li(length, 2);
    a.bri(Cond::Ne, t1, DISPLAY_LOG, "colon_length");
    a.li(length, 3);
    a.label("colon_length");
    a.symbol(pointer, "_browscap_colon");
    a.call(WRITE);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_end(fatal)`: the location php gives startup messages, and the stack
/// trace of a fatal one.
fn emit_end(emitter: &mut Emitter) {
    const FATAL: usize = 8;
    const FRAME: usize = 32;
    emitter.blank();
    emitter.comment("--- runtime: browscap startup message end ---");
    emitter.label_global(END);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, END);
    let [t0, ..] = a.t;
    a.store(a.arg(0), FATAL);
    write_text(&mut a, "_browscap_location");
    a.load(t0, FATAL);
    a.bri(Cond::Eq, t0, 0, "done");
    write_text(&mut a, "_browscap_trace");
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_long_pattern(length)`: php-src's `E_WARNING`, shown only when
/// `error_reporting` includes it.
fn emit_long_pattern(emitter: &mut Emitter) {
    const LEN: usize = 8;
    const DIGITS: usize = 48;
    const FRAME: usize = 64;
    emitter.blank();
    emitter.comment("--- runtime: browscap long pattern warning ---");
    emitter.label_global(LONG_PATTERN);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, LONG_PATTERN);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.store(a.arg(0), LEN);
    a.symbol(t0, "_php_error_reporting");
    a.load_word(t0, t0, 0);
    a.shr(t0, E_WARNING_SHIFT);
    a.keep_low(t0, 1);
    a.bri(Cond::Eq, t0, 0, "done");
    let fatal = a.arg(0);
    a.li(fatal, 0);
    a.call(BEGIN);
    write_text(&mut a, "_browscap_long");
    a.area(t0, DIGITS);
    a.li(t1, 0);
    a.load(t2, LEN);
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.mov(length, t1);
    a.area(pointer, DIGITS);
    a.call(WRITE);
    let fatal = a.arg(0);
    a.li(fatal, 0);
    a.call(END);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_same_parent()`: php-src's `E_CORE_ERROR` for a section that is its
/// own parent, which ends the process, or in status mode records the failure and returns.
fn emit_same_parent(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: browscap parent fatal error ---");
    emitter.label_global(SAME_PARENT);
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, SAME_PARENT);
    let [t0, t1, t2, ..] = a.t;
    let fatal = a.arg(0);
    a.li(fatal, 1);
    a.call(BEGIN);
    write_text(&mut a, "_browscap_same_parent");
    load_table(&mut a, t0);
    a.load_word(t1, t0, T_CURRENT);
    a.subi(t1, 1);
    a.shl(t1, E_SHIFT);
    a.load_word(t2, t0, T_ENTRIES);
    a.add(t2, t1);
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.load_word(length, t2, E_LEN);
    a.load_word(pointer, t2, E_PATTERN);
    a.call(WRITE);
    write_text(&mut a, "_browscap_in_file");
    write_path(&mut a);
    write_text(&mut a, "_browscap_close");
    let fatal = a.arg(0);
    a.li(fatal, 1);
    a.call(END);
    fail_or_exit(&mut a, "failed");
    a.label("failed");
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_browscap_startup(path, length, display, flags)`.
fn emit_startup(emitter: &mut Emitter) {
    const FILE: usize = 8;
    const BUFFER: usize = 16;
    const LEN: usize = 24;
    const CAPACITY: usize = 32;
    const LIMIT: usize = 40;
    const BOX: usize = 48;
    const CAPTURE: usize = 56;
    const FRAME: usize = 80;
    emitter.blank();
    emitter.comment("--- runtime: browscap startup ---");
    emitter.label_global(STARTUP);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, STARTUP);
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    a.note("-- a library entered again keeps the table it loaded, or its failure --");
    a.symbol(t0, STATE);
    a.load_word(t1, t0, S_FAILED);
    a.bri(Cond::Ne, t1, 0, "failed");
    load_table(&mut a, t0);
    a.bri(Cond::Ne, t0, 0, "loaded");
    a.symbol(t0, STATE);
    a.store_word(a.arg(0), t0, S_PATH);
    a.store_word(a.arg(1), t0, S_PATH_LEN);
    a.store_word(a.arg(2), t0, S_DISPLAY);
    a.mov(t1, a.arg(3));
    a.keep_low(t1, 1);
    a.store_word(t1, t0, S_STATUS);
    a.store(a.arg(3), CAPTURE);
    a.load(t1, CAPTURE);
    a.shr(t1, 1);
    a.keep_low(t1, 1);
    a.bri(Cond::Eq, t1, 0, "open");
    a.call(CAPTURE_AGENT);
    a.label("open");

    a.note("-- php-src opens the file with VCWD_FOPEN(filename, \"r\") --");
    let (path, mode) = (a.arg(0), a.arg(1));
    a.symbol(t0, STATE);
    a.load_word(path, t0, S_PATH);
    a.symbol(mode, "_browscap_mode_r");
    a.e.bl_c("fopen");
    a.bri(Cond::Eq, ret, 0, "cannot_open");
    a.store(ret, FILE);

    a.note("-- read it to its end; a read that fails ends it --");
    a.li(t0, READ_CHUNK);
    a.store(t0, CAPACITY);
    let size = a.arg(0);
    a.mov(size, t0);
    a.call(table::ALLOC);
    a.store(ret, BUFFER);
    a.li(t0, 0);
    a.store(t0, LEN);
    a.label("read");
    a.load(t0, BUFFER);
    a.load(t1, LEN);
    a.add(t0, t1);
    let (destination, item, count, stream) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.mov(destination, t0);
    a.li(item, 1);
    a.load(t2, CAPACITY);
    a.load(t1, LEN);
    a.sub(t2, t1);
    a.mov(count, t2);
    a.load(stream, FILE);
    a.e.bl_c("fread");
    a.bri(Cond::Eq, ret, 0, "read_done");
    a.load(t1, LEN);
    a.add(t1, ret);
    a.store(t1, LEN);
    a.load(t2, CAPACITY);
    a.br(Cond::Lo, t1, t2, "read");
    a.shl(t2, 1);
    a.store(t2, CAPACITY);
    let (buffer, size) = (a.arg(0), a.arg(1));
    a.mov(size, t2);
    a.load(buffer, BUFFER);
    a.call(table::RESIZE);
    a.store(ret, BUFFER);
    a.jmp("read");
    a.label("read_done");
    let stream = a.arg(0);
    a.load(stream, FILE);
    a.e.bl_c("fclose");

    a.note("-- an empty table: records, pairs and an empty section hash --");
    let size = a.arg(0);
    a.li(size, T_SIZE as i64);
    a.call(table::ALLOC);
    a.symbol(t0, STATE);
    a.store_word(ret, t0, S_TABLE);
    a.li(t1, 0);
    for offset in (0..T_SIZE).step_by(8) {
        a.store_word(t1, ret, offset);
    }
    for (bytes, count, words) in [
        (INITIAL_ENTRIES << E_SHIFT, INITIAL_ENTRIES, (T_ENTRIES, T_CAP)),
        (INITIAL_KVS << KV_SHIFT, INITIAL_KVS, (T_KVS, T_KV_CAP)),
    ] {
        let size = a.arg(0);
        a.li(size, bytes);
        a.call(table::ALLOC);
        load_table(&mut a, t0);
        a.store_word(ret, t0, words.0);
        a.li(t1, count);
        a.store_word(t1, t0, words.1);
    }
    let size = a.arg(0);
    a.li(size, INITIAL_SLOTS * 8);
    a.call(table::ALLOC);
    load_table(&mut a, t0);
    a.store_word(ret, t0, T_SLOTS);
    a.li(t1, INITIAL_SLOTS - 1);
    a.store_word(t1, t0, T_MASK);
    a.li(t2, 0);
    a.li(t3, 0);
    a.label("zero");
    a.bri(Cond::Hs, t3, INITIAL_SLOTS * 8, "zeroed");
    a.mov(t4, ret);
    a.add(t4, t3);
    a.store_word(t2, t4, 0);
    a.addi(t3, 8);
    a.jmp("zero");
    a.label("zeroed");

    a.note("-- php-src's parse is persistent: memory_limit does not bound its small heap answer --");
    a.symbol(t0, "_heap_limit");
    a.load_word(t1, t0, 0);
    a.store(t1, LIMIT);
    a.symbol(t2, "_heap_max");
    a.load_word(t2, t2, 0);
    a.store_word(t2, t0, 0);
    let (input, length, scanner, flags, env, name) =
        (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    a.symbol(name, STATE);
    a.addi(name, S_PATH as u32);
    a.symbol(env, ENV);
    a.li(flags, FLAG_FILE | FLAG_BROWSCAP);
    a.li(scanner, SCANNER_RAW);
    a.load(length, LEN);
    a.load(input, BUFFER);
    a.call(CORE);
    a.store(ret, BOX);
    a.symbol(t0, "_heap_limit");
    a.load(t1, LIMIT);
    a.store_word(t1, t0, 0);
    a.note("-- the parser's answer is an empty array or false: nothing to keep --");
    a.load(ret, BOX);
    a.call("__rt_decref_mixed");
    a.call("__rt_memory_reset_peak_usage");
    let buffer = a.arg(0);
    a.load(buffer, BUFFER);
    a.e.bl_c("free");
    a.note("-- a parent fatal in status mode was recorded during the parse --");
    a.symbol(t0, STATE);
    a.load_word(t0, t0, S_FAILED);
    a.bri(Cond::Ne, t0, 0, "failed");
    a.label("loaded");
    a.li(ret, 0);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
    a.label("failed");
    a.li(ret, 1);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);

    a.label("cannot_open");
    a.note("-- E_CORE_WARNING, then the module fails to start: status 254, or 1 answered --");
    let fatal = a.arg(0);
    a.li(fatal, 0);
    a.call(BEGIN);
    write_text(&mut a, "_browscap_cannot_open");
    write_path(&mut a);
    write_text(&mut a, "_browscap_for_reading");
    let fatal = a.arg(0);
    a.li(fatal, 0);
    a.call(END);
    let fatal = a.arg(0);
    a.li(fatal, 1);
    a.call(BEGIN);
    write_text(&mut a, "_browscap_unable");
    let fatal = a.arg(0);
    a.li(fatal, 1);
    a.call(END);
    fail_or_exit(&mut a, "failed");
}

/// Emits `__rt_browscap_capture_agent()`: `$_SERVER['HTTP_USER_AGENT']` of the CLI is the
/// environment variable as the process started.
fn emit_capture_agent(emitter: &mut Emitter) {
    const VALUE: usize = 8;
    const LEN: usize = 16;
    const FRAME: usize = 32;
    emitter.blank();
    emitter.comment("--- runtime: browscap user agent capture ---");
    emitter.label_global(CAPTURE_AGENT);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, CAPTURE_AGENT);
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let name = a.arg(0);
    a.symbol(name, "_browscap_agent_name");
    a.e.bl_c("getenv");
    a.bri(Cond::Eq, ret, 0, "done");
    a.store(ret, VALUE);
    a.mov(t0, ret);
    a.li(t1, 0);
    a.label("measure");
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Eq, t2, 0, "measured");
    a.addi(t1, 1);
    a.jmp("measure");
    a.label("measured");
    a.store(t1, LEN);
    let (pointer, length, fold) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(length, t1);
    a.mov(pointer, t0);
    a.li(fold, 0);
    a.call(table::COPY);
    a.symbol(t0, STATE);
    a.store_word(ret, t0, S_AGENT);
    a.load(t1, LEN);
    a.store_word(t1, t0, S_AGENT_LEN);
    a.li(t1, 1);
    a.store_word(t1, t0, S_AGENT_SET);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}
