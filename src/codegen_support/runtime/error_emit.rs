//! Purpose:
//! Emits `__rt_php_error_emit`, the one runtime path that renders a PHP diagnostic the way
//! php-src's `php_error_cb()` does once an error reached the default path: the `error_log`
//! copy when `log_errors` is on, then the display copy `display_errors` and `html_errors`
//! select. Also emits `__rt_set_error_ini`, the runtime half of `ini_set()` for
//! `html_errors`, `log_errors` and `error_log`, and `__rt_error_capture_append`, the sink
//! a fatal report writes into while its message is being assembled.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//! - `__rt_diag_warning` (runtime and prelude warnings), the lowered `trigger_error()` default
//!   path and `__rt_report_uncaught_exception` call `__rt_php_error_emit`; eval's default
//!   diagnostics reach it through the `__elephc_eval_php_error` bridge trampoline.
//! - `__rt_stdout_write` calls `__rt_error_capture_append` for `_rt_fatal_route` = 4.
//!
//! Key details:
//! - Arguments follow the C ABI: type, message pointer, message length, file pointer, file
//!   length, line. A null file with line 0 omits the ` in <file> on line <n>` suffix (elephc
//!   knows no site); a null file with a line names the entry file (line-only allocation
//!   sites); empty names and line 0 print.
//!   `_rt_error_emit_flags` carries two more bits and is cleared on entry: bit 0 escapes the
//!   message for HTML, bit 1 marks a message that already holds its own category text. Under
//!   html_errors php escapes `E_ERROR`/`E_PARSE` messages in the display copy only
//!   (`php_error_cb`), substituting U+FFFD for invalid UTF-8. An internal function's message
//!   is escaped once by its producer (`php_verror`, see `error_docref`), so it arrives here
//!   already escaped for the log and display copies alike.
//!   `_rt_error_emit_trace_ptr` / `_rt_error_emit_trace_len` name an optional block
//!   (`\nStack trace:\n#0 {main}`), also cleared on entry: php prints it after the location in the
//!   log and plain display copies, and leaves it out under html_errors.
//! - Like `php_error_cb`, nothing is logged or displayed when `error_reporting` excludes the
//!   type, and `@` hides every type except the fatal ones (`E_ERROR`, `E_PARSE`,
//!   `E_CORE_ERROR`, `E_COMPILE_ERROR`, `E_USER_ERROR`, `E_RECOVERABLE_ERROR`). Recording for
//!   `error_get_last()` stays with the callers, which do it before these checks.
//! - The log line is `PHP <Category>:  <message> in <file> on line <n>`: on stderr while
//!   `error_log` is empty (the CLI and `--web` server log), appended to the named file with a
//!   `[dd-Mon-yyyy hh:mm:ss UTC] ` prefix otherwise. `error_log=syslog` is not implemented and
//!   falls back to stderr, as does a file that cannot be opened.
//! - The display line is `\n<Category>: <message>[ in <file> on line <n>]\n`, or php's
//!   `<br />\n<b>Category</b>:  ... in <b>file</b> on line <b>n</b><br />\n` with
//!   `html_errors`. `display_errors=stderr` writes the plain line to fd 2 without the leading
//!   newline (php's CLI `fprintf(stderr, ...)`); `1`, and every HTML line, go through
//!   `__rt_stdout_write` (output buffers, `--web` response body), so callers clear
//!   `_rt_fatal_route` first. Under `--emit phpext` only the message is forwarded to the host.
//! - Every line is built in one `malloc` block and written once, so a memory-exhausted heap
//!   does not stop a report. Clobbers the C-ABI caller-saved registers.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// `E_ERROR | E_PARSE`: php_error_cb HTML-escapes these messages itself.
const E_ERROR_OR_PARSE: i64 = 1 | 4;

/// The `_rt_error_emit_flags` bit that escapes the message for HTML.
pub(crate) const EMIT_ESCAPE_HTML: i64 = 1;
/// The `_rt_error_emit_flags` bit for a message that already names its category.
pub(crate) const EMIT_RAW_MESSAGE: i64 = 2;

/// The live words the emitter reads: html_errors, log_errors, the error_log path (pointer,
/// length, owned flag), the per-call flags, the fatal-report capture buffer, and the per-call
/// `Stack trace:` block.
pub(crate) const ERROR_EMIT_WORDS: [&str; 11] = [
    "_rt_html_errors",
    "_rt_log_errors",
    "_rt_error_log_ptr",
    "_rt_error_log_len",
    "_rt_error_log_owned",
    "_rt_error_emit_flags",
    "_rt_error_capture_ptr",
    "_rt_error_capture_len",
    "_rt_error_capture_cap",
    "_rt_error_emit_trace_ptr",
    "_rt_error_emit_trace_len",
];

/// The fatal types `@` does not hide: E_ERROR | E_PARSE | E_CORE_ERROR | E_COMPILE_ERROR |
/// E_USER_ERROR | E_RECOVERABLE_ERROR.
const FATAL_TYPES: i64 = 1 | 4 | 16 | 64 | 256 | 4096;

/// Category names by type mask, in php-src's `php_error_cb` order.
const CATEGORIES: [(i64, &str, &str); 7] = [
    (1 | 16 | 64 | 256, "_rt_emit_cat_fatal", "Fatal error"),
    (4096, "_rt_emit_cat_recoverable", "Recoverable fatal error"),
    (2 | 32 | 128 | 512, "_rt_emit_cat_warning", "Warning"),
    (4, "_rt_emit_cat_parse", "Parse error"),
    (8 | 1024, "_rt_emit_cat_notice", "Notice"),
    (2048, "_rt_emit_cat_strict", "Strict Standards"),
    (8192 | 16384, "_rt_emit_cat_deprecated", "Deprecated"),
];

/// The constant texts the lines are assembled from.
const TEXTS: [(&str, &str); 18] = [
    ("_rt_emit_cat_unknown", "Unknown error"),
    ("_rt_emit_php", "PHP "),
    ("_rt_emit_log_sep", ":  "),
    ("_rt_emit_sep", ": "),
    ("_rt_emit_in", " in "),
    ("_rt_emit_on_line", " on line "),
    ("_rt_emit_nl", "\\n"),
    ("_rt_emit_html_open", "<br />\\n<b>"),
    ("_rt_emit_html_sep", "</b>:  "),
    ("_rt_emit_html_in", " in <b>"),
    ("_rt_emit_html_on_line", "</b> on line <b>"),
    ("_rt_emit_html_line_close", "</b>"),
    ("_rt_emit_html_close", "<br />\\n"),
    ("_rt_emit_utc", " UTC] "),
    ("_rt_emit_months", "JanFebMarAprMayJunJulAugSepOctNovDec"),
    ("_rt_emit_syslog", "syslog"),
    ("_rt_emit_html_br", "<br />\\n"),
    ("_rt_emit_on_off", "OnOff"),
];

const S_TYPE: usize = 8;
const S_MSG: usize = 16;
const S_MLEN: usize = 24;
const S_FILE: usize = 32;
const S_FLEN: usize = 40;
const S_LINE: usize = 48;
const S_FLAGS: usize = 56;
const S_BUF: usize = 64;
const S_LEN: usize = 72;
const S_LABEL: usize = 80;
const S_LABEL_LEN: usize = 88;
const S_FD: usize = 96;
const S_TIME: usize = 104;
const S_TM: usize = 176;
const S_TRACE: usize = 184;
const S_TRACE_LEN: usize = 192;
const FRAME: usize = 208;

/// Appends the runtime data `__rt_php_error_emit` reads to the fixed data section.
pub(crate) fn emit_error_emit_data(out: &mut String) {
    out.push_str(".p2align 3\n");
    for symbol in ERROR_EMIT_WORDS {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .quad 0\n"));
    }
    for (_, symbol, text) in CATEGORIES {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{text}\"\n"));
    }
    for (symbol, text) in TEXTS {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{text}\"\n"));
    }
}

/// Returns the byte length of a `TEXTS` entry, unescaping its `\n` spelling.
fn text_len(symbol: &str) -> usize {
    let (_, text) = TEXTS.iter().find(|(name, _)| *name == symbol).expect("error emit text");
    text.replace("\\n", "\n").len()
}

/// Emits `__rt_php_error_emit`, `__rt_set_error_ini` and `__rt_error_capture_append`.
pub fn emit_error_emit(emitter: &mut Emitter) {
    emit_emit(emitter);
    emit_set_ini(emitter);
    emit_capture_append(emitter);
    emit_html_errors_label(emitter);
    emit_error_log_release(emitter);
}

/// Emits `__rt_error_log_release`: frees the runtime-owned `error_log` copy an earlier
/// `ini_set('error_log', ...)` made and clears the destination (pointer, length, owned flag).
/// `__rt_set_error_ini` calls it before installing a new copy, and every `--web` request start
/// calls it before installing the compiled value, so a request's copy does not leak. A
/// compile-time path lives in the data section and is never freed.
fn emit_error_log_release(emitter: &mut Emitter) {
    let free = emitter.target.extern_symbol("free");
    emitter.blank();
    emitter.comment("--- runtime: error_log_release (free the ini_set error_log copy) ---");
    emitter.label_global("__rt_error_log_release");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_error_log_release");
    let [t0, ..] = a.t;
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_error_log_owned", 0);
    a.bri(Cond::Eq, t0, 0, "cleared");
    let first = a.arg(0);
    abi::emit_load_symbol_to_reg(a.e, first, "_rt_error_log_ptr", 0);
    a.call(&free);
    a.label("cleared");
    abi::emit_store_zero_to_symbol(a.e, "_rt_error_log_owned", 0);
    abi::emit_store_zero_to_symbol(a.e, "_rt_error_log_ptr", 0);
    abi::emit_store_zero_to_symbol(a.e, "_rt_error_log_len", 0);
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_html_errors_label`: the live `html_errors` as phpinfo()'s `On`/`Off`, a
/// borrowed static string in the target's string result registers.
fn emit_html_errors_label(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: html_errors_label (phpinfo's live On/Off) ---");
    emitter.label_global("__rt_html_errors_label");
    let mut a = Asm::new(emitter, "__rt_html_errors_label");
    let [ptr, len] = a.text;
    let [t0, ..] = a.t;
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_html_errors", 0);
    a.symbol(ptr, "_rt_emit_on_off");
    a.li(len, 2);
    a.bri(Cond::Ne, t0, 0, "done");
    a.addi(ptr, 2);
    a.li(len, 3);
    a.label("done");
    abi::emit_return(a.e);
}

/// Emits `and dst, dst, src` for the active target.
fn and(a: &mut Asm<'_>, dst: &str, src: &str) {
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction(&format!("and {dst}, {src}"));                          // keep the bits both operands share
    } else {
        a.e.instruction(&format!("and {dst}, {dst}, {src}"));                   // keep the bits both operands share
    }
}

/// Appends the constant text `symbol` to the line in `t0` (buffer) / `t1` (length).
fn text(a: &mut Asm<'_>, symbol: &str) {
    let [t0, t1, t2, t3, t4, _] = a.t;
    let len = text_len(symbol);
    a.append_symbol(t0, t1, symbol, len, [t2, t3, t4]);
}

/// Appends `count` bytes whose pointer and length sit in the frame slots `ptr` and `len`.
fn slot_bytes(a: &mut Asm<'_>, ptr: usize, len: usize) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.load(t2, ptr);
    a.load(t3, len);
    a.append_bytes(t0, t1, t2, t3, [t4, t5]);
}

/// Appends the two decimal digits of `value` (below 100), consuming it; `digit` is scratch.
fn two_digits(a: &mut Asm<'_>, value: &str, digit: &str) {
    let [t0, t1, ..] = a.t;
    a.divmod10(value, digit);
    a.addi(value, 48);
    a.strb(value, t0, t1);
    a.addi(t1, 1);
    a.addi(digit, 48);
    a.strb(digit, t0, t1);
    a.addi(t1, 1);
}

/// Resolves a line-only site before any line is sized: a null file with a nonzero line names
/// the entry file, as `publish_allocation_site` publishes the line alone in a single-file
/// program. A null file with line 0 stays null, meaning no site.
fn entry_file_site(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let done = a.fresh("site_known");
    a.load(t0, S_FILE);
    a.branch_const(Cond::Ne, t0, 0, &done);
    a.load(t0, S_LINE);
    a.branch_const(Cond::Eq, t0, 0, &done);
    a.note("-- a line-only site (an allocation in the entry file) names the entry file --");
    abi::emit_symbol_address(a.e, t0, "_script_source_file");
    a.store(t0, S_FILE);
    abi::emit_load_symbol_to_reg(a.e, t0, "_script_source_file_len", 0);
    a.store(t0, S_FLEN);
    a.bind(&done);
}

/// Appends the ` in <file> on line <n>` suffix (plain or HTML) whenever a site is known, which
/// a non-null file pointer marks (see `entry_file_site` for line-only sites): php prints
/// `in Unknown on line 0` and an empty file name as given.
fn location(a: &mut Asm<'_>, html: bool) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let skip = a.fresh("no_location");
    a.load(t2, S_FILE);
    a.branch_const(Cond::Eq, t2, 0, &skip);
    text(a, if html { "_rt_emit_html_in" } else { "_rt_emit_in" });
    slot_bytes(a, S_FILE, S_FLEN);
    text(a, if html { "_rt_emit_html_on_line" } else { "_rt_emit_on_line" });
    a.load(t2, S_LINE);
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    if html {
        text(a, "_rt_emit_html_line_close");
    }
    a.bind(&skip);
}

/// Writes `t1` bytes of the line buffer to the file descriptor held in `S_FD`.
fn write_fd(a: &mut Asm<'_>) {
    let [_, t1, ..] = a.t;
    a.store(t1, S_LEN);
    if a.e.target.arch == Arch::X86_64 {
        a.load("rdi", S_FD);
        a.load("rsi", S_BUF);
        a.load("rdx", S_LEN);
        a.e.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
        a.e.instruction("syscall");                                             // write the diagnostic line in one call
    } else {
        a.load("x0", S_FD);
        a.load("x1", S_BUF);
        a.load("x2", S_LEN);
        a.e.syscall(4);
    }
}

/// Writes one piece whose pointer is in `t0` and length in `t1` straight to `S_FD`.
fn write_piece(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    a.store(t0, S_BUF);
    write_fd(a);
}

/// The display copy when the line buffer cannot be allocated (a fatal report under memory
/// exhaustion must still be seen): `\n<Category>: <message>\n` written piece by piece with
/// raw `write` calls to stdout, or stderr for `display_errors=stderr`, then `done`. Nothing
/// is logged or recorded here, and `S_BUF` no longer names a block to free.
fn unbuffered_display(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    a.note("-- no line buffer: write the display copy unbuffered, piece by piece --");
    abi::emit_load_symbol_to_reg(a.e, t2, "_rt_display_errors", 0);
    a.bri(Cond::Eq, t2, 0, "done");
    a.li(t1, 1);
    a.bri(Cond::Ne, t2, 2, "unbuffered_fd");
    a.li(t1, 2);
    a.label("unbuffered_fd");
    a.store(t1, S_FD);
    a.symbol(t0, "_rt_emit_nl");
    a.li(t1, 1);
    write_piece(a);
    a.load(t2, S_FLAGS);
    a.li(t3, EMIT_RAW_MESSAGE);
    and(a, t2, t3);
    a.bri(Cond::Ne, t2, 0, "unbuffered_message");
    a.load(t0, S_LABEL);
    a.load(t1, S_LABEL_LEN);
    write_piece(a);
    a.symbol(t0, "_rt_emit_sep");
    a.li(t1, text_len("_rt_emit_sep") as i64);
    write_piece(a);
    a.label("unbuffered_message");
    a.load(t0, S_MSG);
    a.load(t1, S_MLEN);
    write_piece(a);
    a.symbol(t0, "_rt_emit_nl");
    a.li(t1, 1);
    write_piece(a);
    a.jmp("done");
}

/// Emits `__rt_php_error_emit(type, message, message_len, file, file_len, line)`.
fn emit_emit(emitter: &mut Emitter) {
    let malloc = emitter.target.extern_symbol("malloc");
    let free = emitter.target.extern_symbol("free");
    let time = emitter.target.extern_symbol("time");
    let gmtime = emitter.target.extern_symbol("gmtime_r");
    let x86 = emitter.target.arch == Arch::X86_64;
    emitter.blank();
    emitter.comment("--- runtime: php_error_emit (php_error_cb log and display copies) ---");
    emitter.label_global("__rt_php_error_emit");
    abi::emit_frame_prologue(emitter, FRAME);
    let phpext = emitter.phpext_output;
    let mut a = Asm::new(emitter, "__rt_php_error_emit");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    for (index, slot) in [S_TYPE, S_MSG, S_MLEN, S_FILE, S_FLEN, S_LINE].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_error_emit_flags", 0);
    a.store(t0, S_FLAGS);
    abi::emit_store_zero_to_symbol(a.e, "_rt_error_emit_flags", 0);
    for (symbol, slot) in [("_rt_error_emit_trace_ptr", S_TRACE), ("_rt_error_emit_trace_len", S_TRACE_LEN)] {
        abi::emit_load_symbol_to_reg(a.e, t0, symbol, 0);
        a.store(t0, slot);
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    entry_file_site(&mut a);

    a.note("-- php_error_cb: error_reporting gates both copies, @ hides the non-fatal types --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_error_reporting", 0);
    a.load(t1, S_TYPE);
    and(&mut a, t0, t1);
    a.bri(Cond::Eq, t0, 0, "done");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_diag_suppression", 0);
    a.bri(Cond::Eq, t0, 0, "reported");
    a.li(t0, FATAL_TYPES);
    and(&mut a, t0, t1);
    a.bri(Cond::Eq, t0, 0, "done");
    a.label("reported");

    a.note("-- the category text php-src derives from the type --");
    a.symbol(t2, "_rt_emit_cat_unknown");
    a.li(t3, text_len("_rt_emit_cat_unknown") as i64);
    for (mask, symbol, label) in CATEGORIES {
        let next = a.fresh("category");
        a.li(t0, mask);
        and(&mut a, t0, t1);
        a.branch_const(Cond::Eq, t0, 0, &next);
        a.symbol(t2, symbol);
        a.li(t3, label.len() as i64);
        a.jmp("category_ready");
        a.bind(&next);
    }
    a.label("category_ready");
    a.store(t2, S_LABEL);
    a.store(t3, S_LABEL_LEN);

    a.note("-- one block holds either line: an escaped message grows at most sixfold --");
    let arg0 = a.arg(0);
    a.load(arg0, S_MLEN);
    a.li(t0, 6);
    if x86 {
        a.e.instruction("imul rdi, r8");                                        // room for every message byte escaped as &quot;
    } else {
        a.e.instruction("mul x0, x0, x9");                                      // room for every message byte escaped as &quot;
    }
    a.load(t0, S_FLEN);
    a.add(arg0, t0);
    a.load(t0, S_TRACE_LEN);
    a.add(arg0, t0);
    a.addi(arg0, 256);
    a.call(&malloc);
    a.store(a.ret, S_BUF);
    let ret = a.ret;
    a.bri(Cond::Ne, ret, 0, "buffered");
    unbuffered_display(&mut a);
    a.label("buffered");

    a.note("-- log_errors: the `PHP <Category>:  ...` line for error_log --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_log_errors", 0);
    a.bri(Cond::Eq, t0, 0, "display");
    a.li(t0, 2);
    a.store(t0, S_FD);
    abi::emit_load_symbol_to_reg(a.e, t2, "_rt_error_log_len", 0);
    a.load(t0, S_BUF);
    a.li(t1, 0);
    a.bri(Cond::Eq, t2, 0, "log_line");
    a.bri(Cond::Ne, t2, 6, "log_file");
    a.note("-- error_log=syslog is not implemented: keep the stderr log --");
    abi::emit_load_symbol_to_reg(a.e, t2, "_rt_error_log_ptr", 0);
    a.symbol(t3, "_rt_emit_syslog");
    a.li(t4, 0);
    a.label("syslog_compare");
    a.ldrb(t5, t2, t4);
    a.ldrb(t0, t3, t4);
    a.br(Cond::Ne, t5, t0, "log_file");
    a.addi(t4, 1);
    a.bri(Cond::Lo, t4, 6, "syslog_compare");
    a.load(t0, S_BUF);
    a.jmp("log_line");

    a.label("log_file");
    let append = a.e.platform.o_wronly_creat_append();
    if x86 {
        abi::emit_load_symbol_to_reg(a.e, "rdi", "_rt_error_log_ptr", 0);
        a.e.instruction(&format!("mov esi, 0x{append:X}"));                     // append to the log, creating it when missing
        a.e.instruction("mov edx, 0x1A4");                                      // mode 0644 for a new log file
        a.e.instruction("xor eax, eax");                                        // no vector registers carry variadic arguments
        let open = a.e.target.extern_symbol("open");
        a.call(&open);
        a.e.instruction("movsxd rax, eax");                                     // libc returns a signed 32-bit descriptor
        a.e.instruction("test rax, rax");                                       // a negative descriptor is a failed open
        a.e.instruction("js __rt_php_error_emit_log_stamp_done");               // keep the stderr log when the file cannot be opened
    } else {
        abi::emit_load_symbol_to_reg(a.e, "x0", "_rt_error_log_ptr", 0);
        a.e.instruction(&format!("mov x1, #0x{append:X}"));                     // append to the log, creating it when missing
        a.e.instruction("mov x2, #0x1A4");                                      // mode 0644 for a new log file
        a.e.syscall(5);
        if a.e.platform.needs_cmp_before_error_branch() {
            a.e.instruction("cmp x0, #0");                                      // Linux: a negative result is -errno
        }
        let opened = a.e.platform.branch_on_syscall_success("__rt_php_error_emit_log_opened");
        a.e.instruction(&opened);                                               // continue with the file only when open succeeded
        a.jmp("log_stamp_done");
        a.label("log_opened");
    }
    a.store(ret, S_FD);
    a.note("-- php_log_err prefixes a file log line with its UTC timestamp --");
    a.li(arg0, 0);
    a.call(&time);
    a.store(ret, S_TIME);
    let (first, second) = (a.arg(0), a.arg(1));
    a.area(first, S_TIME);
    a.area(second, S_TM);
    a.call(&gmtime);
    a.load(t0, S_BUF);
    a.li(t1, 0);
    a.li(t2, i64::from(b'['));
    a.strb(t2, t0, t1);
    a.addi(t1, 1);
    for (offset, separator) in [(12, Some(b'-')), (16, Some(b'-')), (20, Some(b' ')), (8, Some(b':')), (4, Some(b':')), (0, None)] {
        a.area(t2, S_TM);
        a.li(t3, offset);
        a.load_le(t4, t2, t3, 4);
        match offset {
            16 => {
                a.note("-- tm_mon picks three bytes of the month table --");
                a.mov(t5, t4);
                a.shl(t5, 1);
                a.add(t5, t4);
                a.symbol(t2, "_rt_emit_months");
                a.add(t2, t5);
                a.li(t3, 3);
                a.append_bytes(t0, t1, t2, t3, [t4, t5]);
            }
            20 => {
                a.addi(t4, 1900);
                a.append_decimal(t0, t1, t4, [t3, t5, t2]);
            }
            _ => two_digits(&mut a, t4, t5),
        }
        if let Some(byte) = separator {
            a.li(t2, i64::from(byte));
            a.strb(t2, t0, t1);
            a.addi(t1, 1);
        }
    }
    text(&mut a, "_rt_emit_utc");
    a.jmp("log_body");
    a.label("log_stamp_done");
    a.load(t0, S_BUF);
    a.li(t1, 0);
    a.label("log_line");
    a.label("log_body");
    text(&mut a, "_rt_emit_php");
    a.load(t2, S_FLAGS);
    a.li(t3, EMIT_RAW_MESSAGE);
    and(&mut a, t2, t3);
    a.bri(Cond::Ne, t2, 0, "log_message");
    slot_bytes(&mut a, S_LABEL, S_LABEL_LEN);
    text(&mut a, "_rt_emit_log_sep");
    a.label("log_message");
    slot_bytes(&mut a, S_MSG, S_MLEN);
    location(&mut a, false);
    slot_bytes(&mut a, S_TRACE, S_TRACE_LEN);
    text(&mut a, "_rt_emit_nl");
    write_fd(&mut a);
    a.load(t0, S_FD);
    a.bri(Cond::Eq, t0, 2, "display");
    if x86 {
        a.load("rdi", S_FD);
        a.e.instruction("mov eax, 3");                                          // Linux x86_64 syscall 3 = close
        a.e.instruction("syscall");                                             // close the error_log file
    } else {
        a.load("x0", S_FD);
        a.e.syscall(6);
    }

    a.label("display");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_display_errors", 0);
    a.bri(Cond::Eq, t0, 0, "release");
    if phpext {
        a.note("-- a PHP host renders the location itself: forward the message alone --");
        let [ptr, len] = a.message;
        a.load(ptr, S_MSG);
        a.load(len, S_MLEN);
        a.call("__rt_diag_write");
        a.jmp("release");
    }
    abi::emit_load_symbol_to_reg(a.e, t2, "_rt_html_errors", 0);
    a.load(t0, S_BUF);
    a.li(t1, 0);
    a.bri(Cond::Ne, t2, 0, "html");

    a.note("-- the plain display copy: \\n<Category>: <message> in <file> on line <n>\\n --");
    a.note("-- php's CLI writes the stderr copy without the leading newline --");
    abi::emit_load_symbol_to_reg(a.e, t2, "_rt_display_errors", 0);
    a.load(t0, S_BUF);
    a.bri(Cond::Eq, t2, 2, "plain_category");
    text(&mut a, "_rt_emit_nl");
    a.label("plain_category");
    a.load(t2, S_FLAGS);
    a.li(t3, EMIT_RAW_MESSAGE);
    and(&mut a, t2, t3);
    a.bri(Cond::Ne, t2, 0, "plain_message");
    slot_bytes(&mut a, S_LABEL, S_LABEL_LEN);
    text(&mut a, "_rt_emit_sep");
    a.label("plain_message");
    slot_bytes(&mut a, S_MSG, S_MLEN);
    location(&mut a, false);
    slot_bytes(&mut a, S_TRACE, S_TRACE_LEN);
    text(&mut a, "_rt_emit_nl");
    a.jmp("write_display");

    a.label("html");
    a.note("-- the html_errors display copy --");
    a.load(t2, S_FLAGS);
    a.li(t3, EMIT_RAW_MESSAGE);
    and(&mut a, t2, t3);
    a.bri(Cond::Eq, t2, 0, "html_category");
    text(&mut a, "_rt_emit_html_br");
    a.jmp("html_message");
    a.label("html_category");
    text(&mut a, "_rt_emit_html_open");
    slot_bytes(&mut a, S_LABEL, S_LABEL_LEN);
    text(&mut a, "_rt_emit_html_sep");
    a.label("html_message");
    a.note("-- php_error_cb escapes E_ERROR and E_PARSE messages; producers pre-escape docrefs --");
    a.load(t2, S_TYPE);
    a.li(t3, E_ERROR_OR_PARSE);
    and(&mut a, t2, t3);
    a.bri(Cond::Ne, t2, 0, "html_escape");
    a.load(t2, S_FLAGS);
    a.li(t3, EMIT_ESCAPE_HTML);
    and(&mut a, t2, t3);
    a.bri(Cond::Ne, t2, 0, "html_escape");
    a.label("html_plain");
    slot_bytes(&mut a, S_MSG, S_MLEN);
    a.jmp("html_location");
    a.label("html_escape");
    a.load(t2, S_MSG);
    a.li(t3, 0);
    a.load(t4, S_MLEN);
    super::error_docref::html_escape(&mut a, "html_location");
    a.label("html_location");
    location(&mut a, true);
    text(&mut a, "_rt_emit_html_close");
    a.note("-- php_error_cb renders html_errors through the output layer even for stderr --");
    a.store(t1, S_LEN);
    a.jmp("display_output");

    a.label("write_display");
    a.store(t1, S_LEN);
    abi::emit_load_symbol_to_reg(a.e, t2, "_rt_display_errors", 0);
    a.bri(Cond::Ne, t2, 2, "display_output");
    a.li(t2, 2);
    a.store(t2, S_FD);
    a.load(t1, S_LEN);
    write_fd(&mut a);
    a.jmp("release");
    a.label("display_output");
    let (first, second) = (a.arg(0), a.arg(1));
    a.load(first, S_BUF);
    a.load(second, S_LEN);
    a.call("__rt_stdout_write");

    a.label("release");
    a.load(arg0, S_BUF);
    a.call(&free);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_set_error_ini(which, flag, text, text_len)`: `which` 0 installs html_errors,
/// 1 log_errors (both from `flag`), 2 the error_log path, kept as an owned NUL-terminated copy.
fn emit_set_ini(emitter: &mut Emitter) {
    let malloc = emitter.target.extern_symbol("malloc");
    let memcpy = emitter.target.extern_symbol("memcpy");
    emitter.blank();
    emitter.comment("--- runtime: set_error_ini (html_errors, log_errors, error_log) ---");
    emitter.label_global("__rt_set_error_ini");
    abi::emit_frame_prologue(emitter, 48);
    let mut a = Asm::new(emitter, "__rt_set_error_ini");
    let (which, flag, text, text_len) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.bri(Cond::Ne, which, 0, "not_html");
    abi::emit_store_reg_to_symbol(a.e, flag, "_rt_html_errors", 0);
    a.jmp("done");
    a.label("not_html");
    a.bri(Cond::Ne, which, 1, "path");
    abi::emit_store_reg_to_symbol(a.e, flag, "_rt_log_errors", 0);
    a.jmp("done");
    a.label("path");
    a.store(text, 8);
    a.store(text_len, 16);
    a.call("__rt_error_log_release");
    let first = a.arg(0);
    a.load(first, 16);
    a.addi(first, 1);
    a.call(&malloc);
    let ret = a.ret;
    a.bri(Cond::Eq, ret, 0, "done");
    a.store(ret, 24);
    let (destination, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(destination, ret);
    a.load(source, 8);
    a.load(count, 16);
    a.call(&memcpy);
    let [_, _, t2, t3, t4, _] = a.t;
    a.note("-- x9/x10 address symbols on AArch64: keep the copy in the later temporaries --");
    a.load(t2, 24);
    a.load(t3, 16);
    a.li(t4, 0);
    a.strb(t4, t2, t3);
    abi::emit_store_reg_to_symbol(a.e, t2, "_rt_error_log_ptr", 0);
    abi::emit_store_reg_to_symbol(a.e, t3, "_rt_error_log_len", 0);
    a.li(t4, 1);
    abi::emit_store_reg_to_symbol(a.e, t4, "_rt_error_log_owned", 0);
    a.label("done");
    abi::emit_frame_restore(a.e, 48);
    abi::emit_return(a.e);
}

/// Emits `__rt_error_capture_append(ptr, len)`, which grows `_rt_error_capture_*` with
/// `realloc` and appends the bytes; an allocation failure drops them.
fn emit_capture_append(emitter: &mut Emitter) {
    let realloc = emitter.target.extern_symbol("realloc");
    let memcpy = emitter.target.extern_symbol("memcpy");
    emitter.blank();
    emitter.comment("--- runtime: error_capture_append (fatal report message capture) ---");
    emitter.label_global("__rt_error_capture_append");
    abi::emit_frame_prologue(emitter, 48);
    let mut a = Asm::new(emitter, "__rt_error_capture_append");
    let [t0, t1, ..] = a.t;
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.store(pointer, 8);
    a.store(length, 16);
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_error_capture_cap", 0);
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_error_capture_len", 0);
    a.add(t0, length);
    a.br(Cond::Ls, t0, t1, "room");
    a.note("-- double the block (at least the needed size, at least 256 bytes) --");
    a.add(t1, t1);
    a.br(Cond::Hs, t1, t0, "sized");
    a.mov(t1, t0);
    a.label("sized");
    a.bri(Cond::Hs, t1, 256, "grow");
    a.li(t1, 256);
    a.label("grow");
    a.store(t1, 24);
    let (block, size) = (a.arg(0), a.arg(1));
    abi::emit_load_symbol_to_reg(a.e, block, "_rt_error_capture_ptr", 0);
    a.load(size, 24);
    a.call(&realloc);
    let ret = a.ret;
    a.bri(Cond::Eq, ret, 0, "done");
    abi::emit_store_reg_to_symbol(a.e, ret, "_rt_error_capture_ptr", 0);
    let [t0, ..] = a.t;
    a.load(t0, 24);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_error_capture_cap", 0);
    a.label("room");
    let (destination, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    abi::emit_load_symbol_to_reg(a.e, destination, "_rt_error_capture_ptr", 0);
    let [t0, ..] = a.t;
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_error_capture_len", 0);
    a.add(destination, t0);
    a.load(source, 8);
    a.load(count, 16);
    a.call(&memcpy);
    let [t0, t1, ..] = a.t;
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_error_capture_len", 0);
    a.load(t1, 16);
    a.add(t0, t1);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_error_capture_len", 0);
    a.label("done");
    abi::emit_frame_restore(a.e, 48);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Every supported target exports the three helpers and reaches libc through its spelling.
    #[test]
    fn error_emit_helpers_emit_for_every_supported_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_error_emit(&mut emitter);
            let asm = emitter.output();
            for symbol in ["__rt_php_error_emit:", "__rt_set_error_ini:", "__rt_error_capture_append:", "__rt_error_log_release:"] {
                assert!(asm.contains(symbol), "{target:?}: {symbol}");
            }
            for function in ["malloc", "free", "gmtime_r", "realloc"] {
                assert!(asm.contains(&target.extern_symbol(function)), "{target:?}: {function}");
            }
            assert!(asm.contains("_rt_html_errors") && asm.contains("_rt_log_errors"), "{target:?}");
        }
    }

    /// A failed line-buffer malloc does not drop the report: on every target the emitter
    /// branches to the unbuffered path, which issues raw writes and skips the free.
    #[test]
    fn display_survives_a_failed_line_buffer_allocation() {
        for target in [Target::new(Platform::MacOS, Arch::AArch64), Target::new(Platform::Linux, Arch::X86_64)] {
            let mut emitter = Emitter::new(target);
            emit_error_emit(&mut emitter);
            let asm = emitter.output();
            let malloc = asm.find(&target.extern_symbol("malloc")).expect("malloc call");
            let after = &asm[malloc..];
            let buffered = after.find("__rt_php_error_emit_buffered:").expect("buffered label");
            let fallback = &after[..buffered];
            assert!(fallback.contains("__rt_php_error_emit_buffered"), "{target:?}: the null test skips the fallback");
            let writes = fallback.matches("syscall").count() + fallback.matches("svc #").count();
            assert!(writes >= 5, "{target:?}: {writes} raw writes");
            assert!(fallback.contains("_rt_display_errors") && fallback.contains("__rt_php_error_emit_done"), "{target:?}");
            assert!(!fallback.contains(&target.extern_symbol("free")), "{target:?}");
        }
    }

    /// Every location suffix is guarded by a null test of the file pointer (slot 32) alone, so
    /// line 0 and an empty file name still print; a line-only site (null file, nonzero line)
    /// is resolved to the entry file once, before any line buffer is sized, on every target.
    #[test]
    fn location_suffix_requires_a_file_resolved_before_sizing() {
        for target in [Target::new(Platform::MacOS, Arch::AArch64), Target::new(Platform::Linux, Arch::X86_64)] {
            let mut emitter = Emitter::new(target);
            emit_error_emit(&mut emitter);
            let asm = emitter.output();
            let body = &asm[asm.find("__rt_php_error_emit:").unwrap()..];
            let resolved = body.find("_script_source_file_len").expect("line-only sites name the entry file");
            let malloc = body.find(&target.extern_symbol("malloc")).expect("the line buffer is allocated");
            assert!(resolved < malloc, "{target:?}: the site is resolved before a buffer is sized");
            let lines: Vec<&str> = asm.lines().collect();
            let mut suffixes = 0;
            for (index, line) in lines.iter().enumerate() {
                if !(line.contains("_rt_emit_in") || line.contains("_rt_emit_html_in")) || line.contains("@PAGEOFF") || line.contains(":lo12:") {
                    continue;
                }
                suffixes += 1;
                let window = &lines[index.saturating_sub(6)..index];
                assert!(window.iter().any(|line| line.contains("32]")), "{target:?}: {window:?}");
                assert!(!window.iter().any(|line| line.contains("40]") || line.contains("48]")), "{target:?}: {window:?}");
            }
            assert!(suffixes >= 2, "{target:?}: plain and HTML suffixes");
        }
    }

    /// The text table's lengths count the newline escape as one byte.
    #[test]
    fn text_lengths_unescape_newlines() {
        assert_eq!(text_len("_rt_emit_nl"), 1);
        assert_eq!(text_len("_rt_emit_html_open"), 10);
        assert_eq!(text_len("_rt_emit_months"), 36);
    }
}
