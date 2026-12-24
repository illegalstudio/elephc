//! Purpose:
//! Emits `__rt_highlight(kind, a, b, flags, include_path, include_path_len)`, the entry of the
//! four builtins, and its cleanup callback: the source (a string, or a file read as an include
//! reads it), the internal output buffer of return mode, the scan, the render or the strip,
//! and php's result.
//!
//! Called from:
//! - The lowering of `highlight_string()`, `highlight_file()`, `show_source()` and
//!   `php_strip_whitespace()` (`crate::codegen::lower_inst::builtins::highlight`).
//!
//! Key details:
//! - `kind` is `KIND_SOURCE` (then `a` and `b` are the source) or a file builtin (then `a` is
//!   the name record, a pointer to the caller's `[pointer, length]` of the name, which holds no
//!   NUL byte). `flags` is `FLAG_RETURN` and `FLAG_BOX`. The answer is a boxed `Mixed` with
//!   `FLAG_BOX`, else the returned text in the string result pair with `FLAG_RETURN`, else
//!   0 or 1 in the integer result register.
//! - php-src starts the internal default output buffer before it opens the file, so the open's
//!   warnings go into it and `php_output_end()` flushes them to the parent when the open fails;
//!   on success the buffer's bytes are the result and it is discarded. `highlight_string()`
//!   starts it before the scan and runs with `error_reporting` at `E_ERROR`.
//! - A file builtin skips a leading `#!` line, through the first `\n`, or the whole source when
//!   there is none, as php's `SHEBANG` scanner state does.
//! - An open php refuses with a `ValueError` (an empty name, a `php://temp/maxmemory:` below
//!   zero) still raises `highlight_file()`'s "Failed opening" warning first, which php then
//!   hands to no user handler: a pending exception keeps `zend_call_function()` from calling it.
//! - The body (the render or the strip) counts in `_ob_hold`: an output callback that throws
//!   while it writes has its exception held, later user handlers are skipped and disabled, and
//!   the exception is released when the body ends, as `zend_highlight()` and `zend_strip()` end
//!   with `zend_clear_exception()`. The call then returns its ordinary result.
//! - Return mode and the strip start a buffer, which inside a running output handler is php's
//!   fatal naming the builtin (`__rt_ob_handler_fatal`).
//! - The cleanup record releases the scan, the file bytes, the swapped `error_reporting` and the
//!   internal output buffer, which it flushes to the parent as `php_output_end()` would, when an
//!   error handler or an output callback throws outside the body.

use elephc_memoir::buffers::owned_bytes;
use super::*;
use crate::codegen_support::runtime::io::include_open::{finish, send, send_symbol, send_url};
use crate::codegen_support::runtime::io::include_read::{READ, READ_DONE, READ_FAILED};
use crate::codegen_support::runtime::io::ob_handler_fatal::OB_HANDLER_FATAL;
use crate::codegen_support::runtime::io::OB_MAX_LEVELS;
use crate::codegen_support::runtime::portable::Cond;
use crate::codegen_support::abi;

/// The cleanup callback's symbol.
const UNWIND: &str = "__rt_highlight_unwind";
/// The cleanup callback's frame: the dead frame's pointer and the flushed bytes.
const UNWIND_FRAME: usize = 48;

/// The boxed `Mixed` tag of a boolean.
const TAG_BOOL: i64 = elephc_memoir::ValueTag::BOOL.abi_i64();
/// The boxed `Mixed` tag of a string.
const TAG_STRING: i64 = elephc_memoir::ValueTag::STRING.abi_i64();

/// Emits the entry point and its cleanup callback.
pub(super) fn emit(emitter: &mut Emitter) {
    assert!(GUARD - 48 >= OUT && OUT - 16 >= CALLER && CALLER - 16 >= HOLD && HOLD - 8 >= PREV_SPACE);
    assert!(REFUSED - 8 >= GUARD && FRAME - 16 >= REFUSED && FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: highlight ---");
    emitter.label_global(HIGHLIGHT);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, HIGHLIGHT);
    setup(&mut a);
    file_source(&mut a);
    string_source(&mut a);
    scan(&mut a);
    super::render::emit(&mut a);
    super::strip::emit(&mut a);
    rendered(&mut a);
    open_failed(&mut a);
    no_buffer(&mut a);
    in_handler(&mut a);
    results(&mut a);
    emit_unwind(emitter);
}

/// Stores the arguments, clears the owned slots and links the cleanup record.
fn setup(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    for (index, slot) in [KIND, ARG_A, ARG_B, FLAGS, INC, INC_LEN].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.li(t0, 0);
    for slot in [BUFFER, SCAN, LEVEL, SWAPPED, PENDING, TOKENS, WARNINGS, TOKEN, WARNING, RESULT, RESULT_LEN, HOLD] {
        a.store(t0, slot);
    }
    a.note("-- an error handler or an output callback can throw: the record cleans up then --");
    link_guard(a, GUARD, UNWIND);
    a.load(t0, KIND);
    a.bri(Cond::Eq, t0, KIND_SOURCE, "string_source");
}

/// Starts the internal default output buffer and records its level. Inside a running output
/// handler that is php's fatal. Nothing is owned yet at either call site, so a buffer that
/// cannot start (elephc's nesting limit, which php does not have) throws php's `Unable to start
/// output handler` instead of answering a wrong result.
fn push_level(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    elephc_memoir::buffers::output::emit_control_address(a.e, t0, elephc_memoir::buffers::output::ControlField::InHandler);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Ne, t0, 0, "in_handler");
    elephc_memoir::buffers::output::emit_depth_address(a.e, t0);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Ge, t0, OB_MAX_LEVELS, "no_buffer");
    a.call("__rt_ob_start");
    a.bri(Cond::Eq, ret, 0, "no_buffer");
    elephc_memoir::buffers::output::emit_depth_address(a.e, t0);
    a.load_word(t0, t0, 0);
    a.store(t0, LEVEL);
}

/// The internal buffer did not start: the cleanup record is unlinked and php's `Error` thrown.
fn no_buffer(a: &mut Asm<'_>) {
    a.label("no_buffer");
    unlink_guard(a, GUARD);
    throw_class(a, "_spl_error_class_id", "_highlight_no_buffer");
}

/// Return mode, or the strip, inside a running output handler: php's located fatal, naming the
/// builtin. Never returns.
fn in_handler(a: &mut Asm<'_>) {
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.label("in_handler");
    function_name(a, pointer, length);
    a.call(OB_HANDLER_FATAL);
}

/// The file builtins: the internal buffer where php starts it, the name's checks, the
/// include-style read, and the `#!` line.
fn file_source(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    a.note("-- php starts the internal buffer before the open, in return mode and to strip --");
    a.load(t0, KIND);
    a.bri(Cond::Eq, t0, KIND_STRIP, "file_push");
    a.load(t0, FLAGS);
    a.keep_low(t0, 1);
    a.bri(Cond::Eq, t0, 0, "file_named");
    a.label("file_push");
    push_level(a);
    a.label("file_named");
    a.load(t0, ARG_A);
    a.load_word(t1, t0, 8);
    a.bri(Cond::Ne, t1, 0, "file_open");
    a.li(t0, PENDING_EMPTY);
    a.store(t0, PENDING);
    a.jmp("open_failed");

    a.label("file_open");
    a.note("-- the caller record: the name the open and read diagnostics carry --");
    function_name(a, t1, t2);
    a.area(t0, CALLER);
    a.store_word(t1, t0, 0);
    a.store_word(t2, t0, 8);
    let (record, caller, out, include, include_len) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4));
    a.load(record, ARG_A);
    a.area(caller, CALLER);
    a.area(out, OUT);
    a.load(include, INC);
    a.load(include_len, INC_LEN);
    a.call(READ);
    a.bri(Cond::Eq, ret, READ_FAILED, "open_failed");
    a.bri(Cond::Eq, ret, READ_DONE, "file_read");
    a.li(t0, PENDING_NEGATIVE);
    a.store(t0, PENDING);
    a.jmp("open_failed");

    a.label("file_read");
    a.area(t0, OUT);
    a.load_word(t1, t0, 0);
    a.load_word(t2, t0, 8);
    a.store(t1, BUFFER);
    a.store(t1, SOURCE);
    a.store(t2, SOURCE_LEN);
    a.note("-- php's SHEBANG state: a leading #! line goes, the whole source without a \\n --");
    a.bri(Cond::Lo, t2, 2, "scan");
    a.li(t0, 0);
    a.ldrb(t3, t1, t0);
    a.bri(Cond::Ne, t3, i64::from(b'#'), "scan");
    a.li(t0, 1);
    a.ldrb(t3, t1, t0);
    a.bri(Cond::Ne, t3, i64::from(b'!'), "scan");
    a.li(t0, 2);
    a.label("shebang");
    a.br(Cond::Hs, t0, t2, "shebang_all");
    a.ldrb(t3, t1, t0);
    a.addi(t0, 1);
    a.bri(Cond::Ne, t3, i64::from(b'\n'), "shebang");
    a.add(t1, t0);
    a.sub(t2, t0);
    a.store(t1, SOURCE);
    a.store(t2, SOURCE_LEN);
    a.jmp("scan");
    a.label("shebang_all");
    a.li(t2, 0);
    a.store(t2, SOURCE_LEN);
    a.jmp("scan");
}

/// Loads the pointer and length of the calling builtin's name into `pointer` and `length`.
fn function_name(a: &mut Asm<'_>, pointer: &str, length: &str) {
    let [t0, ..] = a.t;
    assert!(pointer != t0 && length != t0);
    let done = a.fresh("named");
    let not_string = a.fresh("not_string");
    let not_show = a.fresh("not_show");
    let not_strip = a.fresh("not_strip");
    a.load(t0, KIND);
    a.branch_const(Cond::Ne, t0, KIND_SOURCE, &not_string);
    a.symbol(pointer, "_highlight_name_string");
    a.li(length, text_len("_highlight_name_string") as i64);
    abi::emit_jump(a.e, &done);
    a.bind(&not_string);
    a.branch_const(Cond::Ne, t0, KIND_SHOW, &not_show);
    a.symbol(pointer, "_highlight_name_show");
    a.li(length, text_len("_highlight_name_show") as i64);
    abi::emit_jump(a.e, &done);
    a.bind(&not_show);
    a.branch_const(Cond::Ne, t0, KIND_STRIP, &not_strip);
    a.symbol(pointer, "_highlight_name_strip");
    a.li(length, text_len("_highlight_name_strip") as i64);
    abi::emit_jump(a.e, &done);
    a.bind(&not_strip);
    a.symbol(pointer, "_highlight_name_file");
    a.li(length, text_len("_highlight_name_file") as i64);
    a.bind(&done);
}

/// `highlight_string()`: the internal buffer in return mode, and `error_reporting` at
/// `E_ERROR` while the source is highlighted.
fn string_source(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    a.label("string_source");
    a.load(t0, ARG_A);
    a.store(t0, SOURCE);
    a.load(t0, ARG_B);
    a.store(t0, SOURCE_LEN);
    a.load(t0, FLAGS);
    a.keep_low(t0, 1);
    a.bri(Cond::Eq, t0, 0, "string_reporting");
    push_level(a);
    a.label("string_reporting");
    a.note("-- php highlights a string at error_reporting = E_ERROR, then puts the mask back --");
    a.symbol(t0, "_php_error_reporting");
    a.load_word(t1, t0, 0);
    a.store(t1, REPORTING);
    a.li(t1, 1);
    a.store_word(t1, t0, 0);
    a.store(t1, SWAPPED);
}

/// Scans the source through the published scanner and loads the scan's words and counts; an
/// unpublished scanner or a refused source leaves no token. A `memory_limit` charge the host
/// refused (only inside a library boundary; an executable stops in the charge itself) takes
/// the exit of a heap allocation over the limit, with the cleanup record still linked.
fn scan(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.label("scan");
    a.symbol(t0, SCAN_FN);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Eq, t0, 0, "scanned");
    let (source, length, refused) = (a.arg(0), a.arg(1), a.arg(2));
    a.area(refused, REFUSED);
    a.li(t1, 0);
    a.store_word(t1, refused, 0);
    a.load(source, SOURCE);
    a.load(length, SOURCE_LEN);
    abi::emit_call_reg(a.e, t0);
    a.store(ret, SCAN);
    a.bri(Cond::Ne, ret, 0, "scan_kept");
    a.note("-- no scan: a refused charge fails as a heap allocation over memory_limit does --");
    a.area(t1, REFUSED);
    a.load_word(t1, t1, 0);
    a.bri(Cond::Eq, t1, 0, "scanned");
    a.mov(ret, t1);
    abi::emit_jump(a.e, "__rt_heap_allocation_failed");
    a.label("scan_kept");
    a.load_word(t1, ret, 0);
    a.store(t1, WORDS);
    a.load_word(t1, ret, 8);
    a.store(t1, TOKENS);
    a.load_word(t1, ret, 16);
    a.store(t1, WARNINGS);
    a.label("scanned");
    a.note("-- the body: an output callback's exception is held, then discarded at its end --");
    elephc_memoir::buffers::output::emit_control_address(a.e, t0, elephc_memoir::buffers::output::ControlField::Hold);
    a.load_word(t1, t0, 0);
    a.addi(t1, 1);
    a.store_word(t1, t0, 0);
    a.li(t1, 1);
    a.store(t1, HOLD);
    a.load(t0, KIND);
    a.bri(Cond::Eq, t0, KIND_STRIP, "strip");
    a.jmp("render");
}

/// Releases the scan and the file bytes, puts `error_reporting` back, takes the internal
/// buffer's bytes as the result, and unlinks the cleanup record.
fn rendered(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.label("rendered");
    a.note("-- zend_clear_exception(): the body's held exception is discarded --");
    elephc_memoir::buffers::output::emit_control_address(a.e, t0, elephc_memoir::buffers::output::ControlField::Hold);
    a.load_word(t1, t0, 0);
    a.subi(t1, 1);
    a.store_word(t1, t0, 0);
    a.li(t1, 0);
    a.store(t1, HOLD);
    release_held(a);
    release_scan(a);
    a.load(t0, SWAPPED);
    a.bri(Cond::Eq, t0, 0, "reporting_kept");
    a.load(t1, REPORTING);
    a.symbol(t0, "_php_error_reporting");
    a.store_word(t1, t0, 0);
    a.li(t0, 0);
    a.store(t0, SWAPPED);
    a.label("reporting_kept");
    a.load(ret, BUFFER);
    owned_bytes::emit_release_safe_result(a.e);
    a.li(t0, 0);
    a.store(t0, BUFFER);
    a.load(t0, FLAGS);
    a.keep_low(t0, 1);
    a.bri(Cond::Eq, t0, 0, "contents_taken");
    a.note("-- php_output_get_contents() then php_output_discard() --");
    a.load(t0, LEVEL);
    a.bri(Cond::Eq, t0, 0, "contents_empty");
    elephc_memoir::buffers::output::emit_depth_address(a.e, t1);
    a.load_word(t1, t1, 0);
    a.br(Cond::Ne, t0, t1, "contents_empty");
    a.call("__rt_ob_contents");
    let [pointer, length] = a.text;
    a.mov(t0, pointer);
    a.store(t0, RESULT);
    a.store(length, RESULT_LEN);
    a.li(t0, 0);
    a.store(t0, LEVEL);
    a.call("__rt_ob_pop_free");
    a.jmp("contents_taken");
    a.label("contents_empty");
    a.li(t0, 0);
    a.store(t0, LEVEL);
    empty_result(a);
    a.label("contents_taken");
    unlink_guard(a, GUARD);
    a.jmp("success");
}

/// Stores a fresh empty string into the result slots.
fn empty_result(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let [pointer, length] = a.text;
    a.symbol(pointer, "_highlight_space");
    a.li(length, 0);
    a.call("__rt_str_persist");
    a.mov(t0, pointer);
    a.store(t0, RESULT);
    a.store(length, RESULT_LEN);
}

/// Releases the exception a highlight body holds, if any, and clears the slot.
fn release_held(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let done = a.fresh("held_released");
    elephc_memoir::buffers::output::emit_control_address(a.e, t0, elephc_memoir::buffers::output::ControlField::HeldException);
    a.load_word(ret, t0, 0);
    a.branch_const(Cond::Eq, ret, 0, &done);
    a.li(t1, 0);
    a.store_word(t1, t0, 0);
    elephc_memoir::reference_count::release(a.e);
    a.bind(&done);
}

/// Releases the scan through the published release function.
fn release_scan(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let done = a.fresh("scan_released");
    a.load(t0, SCAN);
    a.branch_const(Cond::Eq, t0, 0, &done);
    a.symbol(t0, RELEASE_FN);
    a.load_word(t0, t0, 0);
    a.branch_const(Cond::Eq, t0, 0, &done);
    let scan = a.arg(0);
    a.load(scan, SCAN);
    abi::emit_call_reg(a.e, t0);
    a.bind(&done);
    a.li(t0, 0);
    a.store(t0, SCAN);
}

/// An open that failed: `highlight_file()`'s "Failed opening" warning, the internal buffer
/// flushed to the parent as `php_output_end()` does, then a pending `ValueError` or php's
/// failure result.
fn open_failed(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    a.label("open_failed");
    a.load(t0, KIND);
    a.bri(Cond::Eq, t0, KIND_STRIP, "failure_reported");
    a.note("-- with a ValueError pending, php calls no user handler and so shows nothing --");
    a.load(t0, PENDING);
    a.bri(Cond::Eq, t0, PENDING_NONE, "failure_warning");
    a.symbol(t0, "_php_error_handler_callable");
    a.load_word(t0, t0, 0);
    a.bri(Cond::Eq, t0, 0, "failure_warning");
    a.symbol(t0, "_php_error_handler_mask");
    a.load_word(t0, t0, 0);
    a.li(t1, 2);
    crate::codegen_support::runtime::io::include_open::and(a, t0, t1);
    a.bri(Cond::Ne, t0, 0, "failure_reported");
    a.label("failure_warning");
    send_symbol(a, "_rt_warning_prefix", text_len("_rt_warning_prefix"));
    function_name(a, t1, t2);
    send(a, t1, t2);
    send_symbol(a, "_highlight_failed", text_len("_highlight_failed"));
    a.note("-- php_strip_url_passwd(): the name without its URL password --");
    a.load(t0, ARG_A);
    a.load_word(t1, t0, 0);
    a.load_word(t2, t0, 8);
    send_url(a, t1, t2);
    send_symbol(a, "_highlight_failed_end", text_len("_highlight_failed_end"));
    finish(a);
    a.label("failure_reported");
    flush_level(a);
    unlink_guard(a, GUARD);
    a.load(t0, PENDING);
    a.bri(Cond::Eq, t0, PENDING_NONE, "failure");
    a.bri(Cond::Eq, t0, PENDING_EMPTY, "throw_empty");
    a.load(t0, KIND);
    a.bri(Cond::Eq, t0, KIND_SHOW, "throw_show");
    a.bri(Cond::Eq, t0, KIND_STRIP, "throw_strip");
    throw(a, "_highlight_negative_file");
    a.label("throw_show");
    throw(a, "_highlight_negative_show");
    a.label("throw_strip");
    throw(a, "_highlight_negative_strip");
    a.label("throw_empty");
    throw(a, "_highlight_empty_path");
}

/// Throws php's `ValueError` with one of the fixed texts. The frame holds nothing then; the
/// unwinder never returns here.
fn throw(a: &mut Asm<'_>, message: &str) {
    throw_class(a, "_spl_value_error_class_id", message);
}

/// Throws the Throwable class whose id `class_id` holds, with one of the fixed texts.
fn throw_class(a: &mut Asm<'_>, class_id: &str, message: &str) {
    use crate::codegen_support::runtime::arrays::value_error;
    if a.e.target.arch == Arch::X86_64 {
        // The thrower opens a frame as a callee does, on a stack 8 bytes off a 16-byte boundary,
        // so its allocation call is aligned.
        a.e.instruction("sub rsp, 8");                                          // enter the thrower where a call leaves its callee
        value_error::emit_throw_static_message_x86_64(a.e, class_id, message, text_len(message));
    } else {
        value_error::emit_throw_static_message_aarch64(a.e, class_id, message, text_len(message));
    }
}

/// `php_output_end()` for the internal buffer: its bytes go to the parent level and it closes.
/// A buffer a handler already closed is left alone.
fn flush_level(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let done = a.fresh("flushed");
    a.load(t0, LEVEL);
    a.branch_const(Cond::Eq, t0, 0, &done);
    elephc_memoir::buffers::output::emit_depth_address(a.e, t1);
    a.load_word(t1, t1, 0);
    let gone = a.fresh("level_gone");
    a.branch(Cond::Ne, t0, t1, &gone);
    a.call("__rt_ob_contents");
    let [pointer, length] = a.text;
    a.mov(t0, pointer);
    a.store(t0, RESULT);
    a.store(length, RESULT_LEN);
    a.li(t0, 0);
    a.store(t0, LEVEL);
    a.call("__rt_ob_pop_free");
    let (bytes, count) = (a.arg(0), a.arg(1));
    a.load(count, RESULT_LEN);
    a.load(bytes, RESULT);
    a.call("__rt_stdout_write");
    a.load(ret, RESULT);
    owned_bytes::emit_release_safe_result(a.e);
    a.li(t0, 0);
    a.store(t0, RESULT);
    abi::emit_jump(a.e, &done);
    a.bind(&gone);
    a.li(t0, 0);
    a.store(t0, LEVEL);
    a.bind(&done);
}

/// php's results: the returned text, `true`, `false`, or the strip's empty string.
fn results(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let [tag, low, high] = a.boxed;
    a.label("success");
    a.load(t0, FLAGS);
    a.mov(t1, t0);
    a.keep_low(t1, 1);
    a.bri(Cond::Eq, t1, 0, "true");
    a.shr(t0, 1);
    a.bri(Cond::Ne, t0, 0, "box_text");
    let [pointer, length] = a.text;
    a.load(length, RESULT_LEN);
    a.load(pointer, RESULT);
    a.jmp("return");
    a.label("box_text");
    a.load(high, RESULT_LEN);
    a.load(low, RESULT);
    a.li(tag, TAG_STRING);
    elephc_memoir::values::mixed_boxing::emit_prepared(a.e);
    a.store(ret, RESULT_LEN);
    a.load(ret, RESULT);
    owned_bytes::emit_release_safe_result(a.e);
    a.load(ret, RESULT_LEN);
    a.jmp("return");

    a.label("true");
    a.li(t1, 1);
    a.jmp("boolean");
    a.label("failure");
    a.load(t0, FLAGS);
    a.mov(t1, t0);
    a.shr(t1, 1);
    a.bri(Cond::Ne, t1, 0, "false");
    a.keep_low(t0, 1);
    a.bri(Cond::Eq, t0, 0, "false");
    a.note("-- php_strip_whitespace() answers an empty string when the open fails --");
    empty_result(a);
    a.load(length, RESULT_LEN);
    a.load(pointer, RESULT);
    a.jmp("return");
    a.label("false");
    a.li(t1, 0);
    a.label("boolean");
    a.load(t0, FLAGS);
    a.shr(t0, 1);
    let unboxed = a.fresh("unboxed");
    a.branch_const(Cond::Eq, t0, 0, &unboxed);
    a.mov(low, t1);
    a.li(high, 0);
    a.li(tag, TAG_BOOL);
    elephc_memoir::values::mixed_boxing::emit_prepared(a.e);
    a.jmp("return");
    a.bind(&unboxed);
    a.mov(ret, t1);
    a.label("return");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_highlight_unwind(frame)`: the cleanup of a `__rt_highlight` whose error
/// handler or output callback threw.
fn emit_unwind(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: highlight unwind cleanup ---");
    emitter.label_global(UNWIND);
    abi::emit_frame_prologue(emitter, UNWIND_FRAME);
    let mut a = Asm::new(emitter, UNWIND);
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let frame = a.arg(0);
    a.store(frame, 8);
    a.note("-- the scan, through the published release function --");
    dead_slot(&mut a, t1, SCAN);
    a.bri(Cond::Eq, t1, 0, "scan_released");
    a.symbol(t0, RELEASE_FN);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Eq, t0, 0, "scan_released");
    let scan = a.arg(0);
    a.mov(scan, t1);
    abi::emit_call_reg(a.e, t0);
    a.label("scan_released");
    a.note("-- a body that did not end: its count in _ob_hold, and a held exception --");
    dead_slot(&mut a, t0, HOLD);
    a.bri(Cond::Eq, t0, 0, "hold_kept");
    elephc_memoir::buffers::output::emit_control_address(a.e, t0, elephc_memoir::buffers::output::ControlField::Hold);
    a.load_word(t1, t0, 0);
    a.subi(t1, 1);
    a.store_word(t1, t0, 0);
    release_held(&mut a);
    a.label("hold_kept");
    a.note("-- highlight_string()'s error_reporting --");
    dead_slot(&mut a, t0, SWAPPED);
    a.bri(Cond::Eq, t0, 0, "reporting_kept");
    dead_slot(&mut a, t1, REPORTING);
    a.symbol(t0, "_php_error_reporting");
    a.store_word(t1, t0, 0);
    a.label("reporting_kept");
    for slot in [BUFFER, RESULT] {
        dead_slot(&mut a, ret, slot);
        owned_bytes::emit_release_safe_result(a.e);
    }
    a.note("-- php_output_end(): the internal buffer's bytes reach the parent level --");
    dead_slot(&mut a, t0, LEVEL);
    a.bri(Cond::Eq, t0, 0, "done");
    elephc_memoir::buffers::output::emit_depth_address(a.e, t1);
    a.load_word(t1, t1, 0);
    a.br(Cond::Ne, t0, t1, "done");
    a.call("__rt_ob_contents");
    let [pointer, length] = a.text;
    a.mov(t0, pointer);
    a.store(t0, 16);
    a.store(length, 24);
    a.call("__rt_ob_pop_free");
    let (bytes, count) = (a.arg(0), a.arg(1));
    a.load(count, 24);
    a.load(bytes, 16);
    a.call("__rt_stdout_write");
    a.load(ret, 16);
    owned_bytes::emit_release_safe_result(a.e);
    a.label("done");
    abi::emit_frame_restore(a.e, UNWIND_FRAME);
    abi::emit_return(a.e);
}

/// Loads the word the dead `__rt_highlight` frame (its pointer in slot 8) holds at `slot`.
fn dead_slot(a: &mut Asm<'_>, dst: &str, slot: usize) {
    a.load(dst, 8);
    a.subi(dst, slot as u32);
    a.load_word(dst, dst, 0);
}
