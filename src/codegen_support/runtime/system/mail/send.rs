//! Purpose:
//! Emits `__rt_mail_clean`, `__rt_mail_log`, `__rt_mail_send` and `__rt_mail_release`: the
//! header-injection cleanup of `mail()`'s recipient and subject, its `mail.log` line, the
//! delivery to sendmail, and the release of the strings the call owns.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::mail::emit_mail()`.
//! - The lowering in `crate::codegen::lower_inst::builtins::mail`, in that order.
//!
//! Key details:
//! - A port of php-src's `PHP_FUNCTION(mail)` and `php_mail()` (`ext/standard/mail.c`, PHP 8.5),
//!   written once for both architectures on `crate::codegen_support::runtime::portable`.
//! - `__rt_mail_log` and `__rt_mail_send` read a request block the lowering owns: pointer and
//!   length of the recipient, the subject, the message, the headers and the escaped extra
//!   parameters. They free what they allocated before they raise a warning, so an error handler
//!   that throws leaves nothing behind; the lowering guards the block's own strings.
//! - The settings are the `_mail_*` words of the program's data
//!   (`crate::codegen_support::mail_config`), because `ini_set()` cannot change them.
//! - The command runs through `popen()`, so `/bin/sh` parses it as in php; under `--web` the
//!   bridge's wrapper opens it with the application's signal mask.
//! - Exit status 0 and `EX_TEMPFAIL` (75) are a delivery. Any other end of the command warns
//!   and answers false. Before php 8.5, `php_mail()` compares the raw wait status: only 0 is a
//!   delivery, and any other end answers false without a warning.

use crate::codegen_support::platform::{Arch, Platform};
use crate::codegen_support::runtime::io::include_open::{errno_accessor, finish, load_errno, send, send_symbol};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::strings::strbuf::STRBUF_SIZE;
use crate::codegen_support::runtime::system::process_info::{IDENTITY, SCRIPT_UID};
use crate::codegen_support::{abi, compile_php_version, emit::Emitter};
use crate::php_version::PhpVersion;

/// Byte offsets of the request block: a pointer and a length per string.
pub const MAIL_TO: usize = 0;
/// The cleaned subject.
pub const MAIL_SUBJECT: usize = 16;
/// The message, as the program passed it.
pub const MAIL_MESSAGE: usize = 32;
/// The header text; a zero length means no headers.
pub const MAIL_HEADERS: usize = 48;
/// The escaped extra parameters; a zero length means none.
pub const MAIL_EXTRA: usize = 64;
/// Size of the request block.
pub const MAIL_REQUEST_BYTES: usize = 80;

/// Words of the lowering's block of owned strings, which `__rt_mail_release` frees.
pub const MAIL_OWNED_STRINGS: usize = 9;

/// The program's settings, one word each: pointers and lengths, then switches.
pub(crate) const CONFIG_COMMAND: &str = "_mail_sendmail_path";
/// Length of the `sendmail_path` text.
pub(crate) const CONFIG_COMMAND_LEN: &str = "_mail_sendmail_path_len";
/// The `mail.log` text, NUL-terminated.
pub(crate) const CONFIG_LOG: &str = "_mail_log_path";
/// Length of the `mail.log` text, 0 when nothing is logged.
pub(crate) const CONFIG_LOG_LEN: &str = "_mail_log_path_len";
/// Bit set of the `FLAG_*` switches.
pub(crate) const CONFIG_FLAGS: &str = "_mail_flags";
/// `mail.log=syslog`.
pub(crate) const FLAG_SYSLOG: i64 = 1;
/// `mail.add_x_header`.
pub(crate) const FLAG_X_HEADER: i64 = 2;
/// Lines end in `\r\n`.
pub(crate) const FLAG_CRLF: i64 = 4;
/// `mail.cr_lf_mode=lf`: the message's `\r\n` become `\n`.
pub(crate) const FLAG_CONVERT: i64 = 8;
/// php 8.6 with an empty `sendmail_path`: `mail()` runs nothing and answers `false`.
pub(crate) const FLAG_NO_COMMAND: i64 = 16;
/// php 8.6: a message prints a header name past its first NUL byte.
pub(crate) const FLAG_WHOLE_NAMES: i64 = 32;

/// `LOG_NOTICE`, on every supported target.
const LOG_NOTICE: i64 = 5;
/// `EX_TEMPFAIL`: sendmail queued the message for later.
const EX_TEMPFAIL: i64 = 75;
/// `EACCES`, on every supported target.
const EACCES: i64 = 13;

const L_OPEN: (&str, &str) = ("_mail_l_open", "mail() on [");
const L_COLON: (&str, &str) = ("_mail_l_colon", ":");
const L_TO: (&str, &str) = ("_mail_l_to", "]: To: ");
const L_HEADERS: (&str, &str) = ("_mail_l_headers", " -- Headers: ");
const L_SUBJECT: (&str, &str) = ("_mail_l_subject", " -- Subject: ");
const L_DATE: (&str, &str) = ("_mail_l_date", "d-M-Y H:i:s e");
const L_BRACKET: (&str, &str) = ("_mail_l_bracket", "[");
const L_BRACKET_END: (&str, &str) = ("_mail_l_bracket_end", "] ");
const L_NEWLINE: (&str, &str) = ("_mail_l_newline", "\n");
const S_TO: (&str, &str) = ("_mail_s_to", "To: ");
const S_SUBJECT: (&str, &str) = ("_mail_s_subject", "Subject: ");
const S_SCRIPT: (&str, &str) = ("_mail_s_script", "X-PHP-Originating-Script: ");
const S_SPACE: (&str, &str) = ("_mail_s_space", " ");
const S_CRLF: (&str, &str) = ("_mail_s_crlf", "\r\n");
const S_MODE: (&str, &str) = ("_mail_s_mode", "w\0");
const S_NUL: (&str, &str) = ("_mail_s_nul", "\0");
const W_LOG: (&str, &str) = ("_mail_w_log", "Warning: mail(");
const W_LOG_OPEN: (&str, &str) = ("_mail_w_log_open", "): Failed to open stream: ");
const W_NEWLINES: (&str, &str) = (
    "_mail_w_newlines",
    "Warning: mail(): Multiple or malformed newlines found in additional_header",
);
const W_EXECUTE: (&str, &str) = ("_mail_w_execute", "Warning: mail(): Could not execute mail delivery program '");
const W_DENIED: (&str, &str) = (
    "_mail_w_denied",
    "Warning: mail(): Permission denied: unable to execute shell to run mail delivery binary '",
);
const W_QUOTE: (&str, &str) = ("_mail_w_quote", "'");
const W_EXIT: (&str, &str) = ("_mail_w_exit", "Warning: mail(): Sendmail exited with non-zero exit code ");
const W_SIGNAL: (&str, &str) = ("_mail_w_signal", "Warning: mail(): Sendmail killed by signal ");
const W_NO_EXIT: (&str, &str) = ("_mail_w_no_exit", "Warning: mail(): Sendmail did not exit");
const W_PCLOSE: (&str, &str) = ("_mail_w_pclose", "Warning: mail(): Sendmail pclose failed ");
const W_PAREN: (&str, &str) = ("_mail_w_paren", " (");
const W_PAREN_END: (&str, &str) = ("_mail_w_paren_end", ")");

/// Returns the data symbols and texts the helpers read.
pub(super) fn texts() -> Vec<(&'static str, &'static str)> {
    vec![
        L_OPEN, L_COLON, L_TO, L_HEADERS, L_SUBJECT, L_DATE, L_BRACKET, L_BRACKET_END, L_NEWLINE, S_TO, S_SUBJECT,
        S_SCRIPT, S_SPACE, S_CRLF, S_MODE, S_NUL, W_LOG, W_LOG_OPEN, W_NEWLINES, W_EXECUTE, W_DENIED, W_QUOTE,
        W_EXIT, W_SIGNAL, W_NO_EXIT, W_PCLOSE, W_PAREN, W_PAREN_END,
    ]
}

/// Emits the three helpers; `web` selects the bridge's `popen()`.
pub(super) fn emit_send(emitter: &mut Emitter, web: bool) {
    emit_clean(emitter);
    emit_log(emitter);
    emit_delivery(emitter, web);
    emit_release(emitter);
}

/// Emits `__rt_mail_release(owners)`, which frees and clears the call's block of owned strings:
/// after the message is sent, or as the cleanup callback when the call throws.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mail_release ---");
    emitter.label_global("__rt_mail_release");
    abi::emit_frame_prologue(emitter, 32);
    let mut a = Asm::new(emitter, "__rt_mail_release");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let owners = a.arg(0);
    a.store(owners, 8);
    for word in 0..MAIL_OWNED_STRINGS {
        a.load(t0, 8);
        a.load_word(ret, t0, word * 8);
        a.li(t1, 0);
        a.store_word(t1, t0, word * 8);
        a.call("__rt_heap_free_safe");
    }
    abi::emit_frame_restore(a.e, 32);
    abi::emit_return(a.e);
}

// `__rt_mail_clean`: the text and its length, then those of the copy, and the buffer.
const C_TEXT: usize = 8;
const C_LENGTH: usize = 16;
const C_BUFFER: usize = 16 + STRBUF_SIZE;
const CLEAN_FRAME: usize = 64;

/// Jumps to `target` when the byte in `byte` is a space or a tab.
fn branch_if_blank(a: &mut Asm<'_>, byte: &str, target: &str) {
    a.branch_const(Cond::Eq, byte, b' ' as i64, target);
    a.branch_const(Cond::Eq, byte, b'\t' as i64, target);
}

/// Emits `__rt_mail_clean(text, length)`, which returns an owned copy as the string pair:
/// trailing white space is dropped and every other control character becomes a space, except a
/// fold (`\r\n` and the blanks after it), php-src's `SKIP_LONG_HEADER_SEP`.
fn emit_clean(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mail_clean ---");
    emitter.label_global("__rt_mail_clean");
    abi::emit_frame_prologue(emitter, CLEAN_FRAME);
    let mut a = Asm::new(emitter, "__rt_mail_clean");
    let [t0, t1, t2, t3, t4, _] = a.t;
    let [text, text_len] = a.text;
    let (source, length) = (a.arg(0), a.arg(1));
    a.store(source, C_TEXT);
    a.store(length, C_LENGTH);
    a.note("-- isspace(): a space or the controls 9 to 13 at the end are dropped --");
    a.load(t0, C_TEXT);
    a.load(t1, C_LENGTH);
    a.label("trim");
    a.bri(Cond::Eq, t1, 0, "trimmed");
    a.mov(t2, t1);
    a.subi(t2, 1);
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Eq, t3, b' ' as i64, "drop");
    a.bri(Cond::Lo, t3, 9, "trimmed");
    a.bri(Cond::Hi, t3, 13, "trimmed");
    a.label("drop");
    a.mov(t1, t2);
    a.jmp("trim");
    a.label("trimmed");
    a.store(t1, C_LENGTH);
    a.note("-- an owned copy, which the scan rewrites in place --");
    open(&mut a, C_BUFFER);
    let (from, count) = (a.arg(1), a.arg(2));
    a.load(from, C_TEXT);
    a.load(count, C_LENGTH);
    append(&mut a, C_BUFFER);
    close(&mut a, C_BUFFER, C_TEXT, C_LENGTH);
    a.load(t0, C_TEXT);
    a.load(t3, C_LENGTH);
    a.li(t1, 0);
    a.label("scan");
    a.br(Cond::Hs, t1, t3, "done");
    a.ldrb(t4, t0, t1);
    a.bri(Cond::Eq, t4, 127, "control");
    a.bri(Cond::Hs, t4, 32, "keep");
    a.bri(Cond::Ne, t4, b'\r' as i64, "control");
    a.note("-- \\r\\n and a blank fold a long header: the fold and its blanks stay --");
    a.mov(t2, t1);
    a.addi(t2, 2);
    a.br(Cond::Hs, t2, t3, "control");
    a.subi(t2, 1);
    a.ldrb(t4, t0, t2);
    a.bri(Cond::Ne, t4, b'\n' as i64, "control");
    a.addi(t2, 1);
    a.ldrb(t4, t0, t2);
    let fold = a.local("fold");
    branch_if_blank(&mut a, t4, &fold);
    a.label("control");
    a.li(t4, b' ' as i64);
    a.strb(t4, t0, t1);
    a.label("keep");
    a.addi(t1, 1);
    a.jmp("scan");
    a.label("fold");
    a.mov(t1, t2);
    a.addi(t1, 1);
    a.label("blanks");
    a.br(Cond::Hs, t1, t3, "done");
    a.ldrb(t4, t0, t1);
    a.mov(t2, t1);
    let blank = a.local("fold");
    branch_if_blank(&mut a, t4, &blank);
    a.jmp("scan");
    a.label("done");
    a.load(text, C_TEXT);
    a.load(text_len, C_LENGTH);
    abi::emit_frame_restore(a.e, CLEAN_FRAME);
    abi::emit_return(a.e);
}

/// Appends the text in the second and third C argument registers to the buffer at `buffer`.
fn append(a: &mut Asm<'_>, buffer: usize) {
    let (descriptor, extra) = (a.arg(0), a.arg(3));
    a.area(descriptor, buffer);
    a.li(extra, 0);
    a.call("__rt_strbuf_append");
}

/// Appends a static text to the buffer.
fn append_text(a: &mut Asm<'_>, buffer: usize, (symbol, text): (&str, &str)) {
    let (source, count) = (a.arg(1), a.arg(2));
    a.symbol(source, symbol);
    a.li(count, text.len() as i64);
    append(a, buffer);
}

/// Appends one string of the request block to the buffer.
fn append_field(a: &mut Asm<'_>, buffer: usize, request: usize, field: usize) {
    let (descriptor, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(descriptor, request);
    a.load_word(source, descriptor, field);
    a.load_word(count, descriptor, field + 8);
    append(a, buffer);
}

/// Appends the text whose pointer and length two data symbols hold to the buffer.
fn append_words(a: &mut Asm<'_>, buffer: usize, pointer: &str, length: &str) {
    let (source, count) = (a.arg(1), a.arg(2));
    abi::emit_load_symbol_to_reg(a.e, count, length, 0);
    abi::emit_load_symbol_to_reg(a.e, source, pointer, 0);
    append(a, buffer);
}

/// Appends the decimal text of the integer in the result register to the buffer. The digits
/// are formatted past the buffer, which is synced first.
fn append_integer(a: &mut Asm<'_>, buffer: usize, keep: usize) {
    let ret = a.ret;
    let [text, text_len] = a.text;
    a.store(ret, keep);
    let descriptor = a.arg(0);
    a.area(descriptor, buffer);
    a.call("__rt_strbuf_sync");
    a.load(ret, keep);
    a.call("__rt_itoa");
    let (source, count) = (a.arg(1), a.arg(2));
    a.store(text_len, keep);
    a.mov(source, text);
    a.load(count, keep);
    append(a, buffer);
}

/// Opens an empty buffer.
fn open(a: &mut Asm<'_>, buffer: usize) {
    let descriptor = a.arg(0);
    a.area(descriptor, buffer);
    a.call("__rt_strbuf_init");
}

/// Finishes the buffer into an owned string and stores its pointer and length.
fn close(a: &mut Asm<'_>, buffer: usize, pointer: usize, length: usize) {
    let [text, text_len] = a.text;
    let descriptor = a.arg(0);
    a.area(descriptor, buffer);
    a.call("__rt_strbuf_finish");
    a.call("__rt_str_persist");
    a.store(text, pointer);
    a.store(text_len, length);
}

/// Frees the owned string in a frame slot and clears the slot.
fn free_slot(a: &mut Asm<'_>, slot: usize) {
    let ret = a.ret;
    let t0 = a.t[0];
    a.load(ret, slot);
    a.li(t0, 0);
    a.store(t0, slot);
    a.call("__rt_heap_free_safe");
}

/// Jumps to `target` when the program's switch `flag` is clear.
pub(super) fn branch_unless(a: &mut Asm<'_>, flag: i64, target: &str) {
    let t1 = a.t[1];
    abi::emit_load_symbol_to_reg(a.e, t1, CONFIG_FLAGS, 0);
    a.shr(t1, flag.trailing_zeros());
    a.keep_low(t1, 1);
    a.bri(Cond::Eq, t1, 0, target);
}

// `__rt_mail_log`: the request, the line, the dated line, the descriptor and `errno`.
const G_REQUEST: usize = 8;
const G_LINE: usize = 16;
const G_LINE_LEN: usize = 24;
const G_DATE: usize = 32;
const G_DATE_LEN: usize = 40;
const G_FD: usize = 48;
const G_ERRNO: usize = 56;
const G_KEEP: usize = 64;
const G_BUFFER: usize = 64 + STRBUF_SIZE;
/// Apple's AArch64 ABI reads `open()`'s mode from the stack, at `[sp]`.
const G_VARARG: usize = 112;
const LOG_FRAME: usize = G_VARARG + 16;

/// Emits `__rt_mail_log(request)`, the `mail.log` line of the call. The log file opens in
/// append mode; when it cannot, php warns and still sends the message.
fn emit_log(emitter: &mut Emitter) {
    assert!(LOG_FRAME % 16 == 0 && G_BUFFER < G_VARARG);
    emitter.blank();
    emitter.comment("--- runtime: mail_log ---");
    emitter.label_global("__rt_mail_log");
    abi::emit_frame_prologue(emitter, LOG_FRAME);
    let mut a = Asm::new(emitter, "__rt_mail_log");
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    let [text, text_len] = a.text;
    let request = a.arg(0);
    a.store(request, G_REQUEST);
    abi::emit_load_symbol_to_reg(a.e, t1, CONFIG_LOG_LEN, 0);
    a.bri(Cond::Eq, t1, 0, "done");
    a.li(t0, 0);
    a.store(t0, G_DATE);

    open(&mut a, G_BUFFER);
    append_text(&mut a, G_BUFFER, L_OPEN);
    append_words(&mut a, G_BUFFER, "_php_diagnostic_file", "_php_diagnostic_file_len");
    append_text(&mut a, G_BUFFER, L_COLON);
    abi::emit_load_symbol_to_reg(a.e, ret, "_php_diagnostic_line", 0);
    append_integer(&mut a, G_BUFFER, G_KEEP);
    append_text(&mut a, G_BUFFER, L_TO);
    append_field(&mut a, G_BUFFER, G_REQUEST, MAIL_TO);
    append_text(&mut a, G_BUFFER, L_HEADERS);
    append_field(&mut a, G_BUFFER, G_REQUEST, MAIL_HEADERS);
    append_text(&mut a, G_BUFFER, L_SUBJECT);
    append_field(&mut a, G_BUFFER, G_REQUEST, MAIL_SUBJECT);
    close(&mut a, G_BUFFER, G_LINE, G_LINE_LEN);

    a.note("-- with headers, php keeps the entry on one line --");
    a.load(t0, G_REQUEST);
    a.load_word(t1, t0, MAIL_HEADERS + 8);
    a.bri(Cond::Eq, t1, 0, "one_line");
    a.load(t0, G_LINE);
    a.load(t1, G_LINE_LEN);
    a.li(t2, 0);
    a.label("break");
    a.br(Cond::Hs, t2, t1, "one_line");
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Eq, t3, b'\r' as i64, "space");
    a.bri(Cond::Ne, t3, b'\n' as i64, "after");
    a.label("space");
    a.li(t3, b' ' as i64);
    a.strb(t3, t0, t2);
    a.label("after");
    a.addi(t2, 1);
    a.jmp("break");
    a.label("one_line");

    branch_unless(&mut a, FLAG_SYSLOG, "file");
    a.call("__rt_syslog_ensure_open");
    let (priority, message, length) = (a.arg(0), a.arg(1), a.arg(2));
    a.li(priority, LOG_NOTICE);
    a.load(message, G_LINE);
    a.load(length, G_LINE_LEN);
    a.call("__rt_syslog");
    free_slot(&mut a, G_LINE);
    a.jmp("done");

    a.label("file");
    a.note("-- a file entry starts with the local date --");
    let clock = a.arg(0);
    a.li(clock, 0);
    a.e.bl_c("time");
    // `__rt_date` takes the timestamp in the result register and the format as a message.
    let [format, format_len] = a.message;
    a.symbol(format, L_DATE.0);
    a.li(format_len, L_DATE.1.len() as i64);
    a.call("__rt_date");
    a.call("__rt_str_persist");
    a.store(text, G_DATE);
    a.store(text_len, G_DATE_LEN);
    open(&mut a, G_BUFFER);
    append_text(&mut a, G_BUFFER, L_BRACKET);
    let (source, count) = (a.arg(1), a.arg(2));
    a.load(source, G_DATE);
    a.load(count, G_DATE_LEN);
    append(&mut a, G_BUFFER);
    append_text(&mut a, G_BUFFER, L_BRACKET_END);
    a.load(source, G_LINE);
    a.load(count, G_LINE_LEN);
    append(&mut a, G_BUFFER);
    append_text(&mut a, G_BUFFER, L_NEWLINE);
    free_slot(&mut a, G_DATE);
    free_slot(&mut a, G_LINE);
    close(&mut a, G_BUFFER, G_LINE, G_LINE_LEN);

    a.note("-- open(path, O_WRONLY | O_CREAT | O_APPEND, 0666) --");
    let flags = if a.e.platform == Platform::MacOS { 0x209 } else { 0x441 };
    let (path, mode, rights) = (a.arg(0), a.arg(1), a.arg(2));
    a.li(rights, 0o666);
    if a.e.target.arch == Arch::AArch64 {
        a.store(rights, G_VARARG);
    }
    a.li(mode, flags);
    abi::emit_load_symbol_to_reg(a.e, path, CONFIG_LOG, 0);
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction("xor eax, eax");                                        // a variadic call names the vector registers it uses: none
    }
    a.e.bl_c("open");
    a.sign_extend(ret, 4);
    a.bri(Cond::Lt, ret, 0, "refused");
    a.store(ret, G_FD);
    let (descriptor, bytes, size) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(descriptor, G_FD);
    a.load(bytes, G_LINE);
    a.load(size, G_LINE_LEN);
    a.e.bl_c("write");
    a.load(descriptor, G_FD);
    a.e.bl_c("close");
    free_slot(&mut a, G_LINE);
    a.jmp("done");

    a.label("refused");
    load_errno(&mut a, t1);
    a.store(t1, G_ERRNO);
    free_slot(&mut a, G_LINE);
    send_symbol(&mut a, W_LOG.0, W_LOG.1.len());
    // From php 8.6 the warning leaves the path out.
    if compile_php_version() < PhpVersion::Php86 {
        let [name, name_len] = a.message;
        abi::emit_load_symbol_to_reg(a.e, name_len, CONFIG_LOG_LEN, 0);
        abi::emit_load_symbol_to_reg(a.e, name, CONFIG_LOG, 0);
        a.call("__rt_diag_warning_fragment");
    }
    send_symbol(&mut a, W_LOG_OPEN.0, W_LOG_OPEN.1.len());
    send_c_text(&mut a, "strerror", G_ERRNO, G_KEEP);
    finish(&mut a);
    a.label("done");
    abi::emit_frame_restore(a.e, LOG_FRAME);
    abi::emit_return(a.e);
}

/// Sends the C string `function(value in slot)` returns as a warning fragment.
fn send_c_text(a: &mut Asm<'_>, function: &str, slot: usize, keep: usize) {
    let ret = a.ret;
    let argument = a.arg(0);
    a.load(argument, slot);
    a.e.bl_c(function);
    a.store(ret, keep);
    a.mov(argument, ret);
    a.e.bl_c("strlen");
    let [pointer, length] = a.message;
    a.mov(length, ret);
    a.load(pointer, keep);
    a.call("__rt_diag_warning_fragment");
}

/// Sends the decimal text of the integer in `slot` as a warning fragment.
fn send_integer(a: &mut Asm<'_>, slot: usize) {
    let ret = a.ret;
    let [text, text_len] = a.text;
    a.load(ret, slot);
    a.call("__rt_itoa");
    if text == a.message[0] {
        a.call("__rt_diag_warning_fragment");
    } else {
        send(a, text, text_len);
    }
}

// `__rt_mail_send`: the request, the headers with the X-header, the command, the pipe, the
// status of the command, and `errno`.
const D_REQUEST: usize = 8;
const D_HEADERS: usize = 16;
const D_HEADERS_LEN: usize = 24;
/// The header text this helper built, or 0 when the request's own is used.
const D_OWNED: usize = 32;
const D_COMMAND: usize = 40;
const D_COMMAND_LEN: usize = 48;
const D_PIPE: usize = 56;
const D_STATUS: usize = 64;
const D_ERRNO: usize = 72;
const D_KEEP: usize = 80;
const D_INDEX: usize = 88;
const D_BUFFER: usize = 88 + STRBUF_SIZE;
const SEND_FRAME: usize = 144;

/// Writes `count` bytes at `source` to the pipe; both registers are C argument registers 0
/// and 2, already loaded.
fn write_pipe(a: &mut Asm<'_>) {
    let (size, stream) = (a.arg(1), a.arg(3));
    a.li(size, 1);
    a.load(stream, D_PIPE);
    a.e.bl_c("fwrite");
}

/// Writes a static text to the pipe.
fn write_text(a: &mut Asm<'_>, (symbol, text): (&str, &str)) {
    let (source, count) = (a.arg(0), a.arg(2));
    a.symbol(source, symbol);
    a.li(count, text.len() as i64);
    write_pipe(a);
}

/// Writes the line separator to the pipe: `\r\n`, or its second byte alone.
fn write_separator(a: &mut Asm<'_>) {
    let (source, count) = (a.arg(0), a.arg(2));
    let t1 = a.t[1];
    let short = a.fresh("lf");
    let ready = a.fresh("separator");
    abi::emit_load_symbol_to_reg(a.e, t1, CONFIG_FLAGS, 0);
    a.shr(t1, FLAG_CRLF.trailing_zeros());
    a.keep_low(t1, 1);
    a.branch_const(Cond::Eq, t1, 0, &short);
    a.symbol(source, S_CRLF.0);
    a.li(count, 2);
    abi::emit_jump(a.e, &ready);
    a.bind(&short);
    a.symbol(source, L_NEWLINE.0);
    a.li(count, 1);
    a.bind(&ready);
    write_pipe(a);
}

/// Writes one string of the request block to the pipe.
fn write_field(a: &mut Asm<'_>, field: usize) {
    let (source, count) = (a.arg(0), a.arg(2));
    let t0 = a.t[0];
    a.load(t0, D_REQUEST);
    a.load_word(count, t0, field + 8);
    a.load_word(source, t0, field);
    write_pipe(a);
}

/// Emits `__rt_mail_send(request)`, which answers 1 when the command took the message and 0
/// after a warning.
fn emit_delivery(emitter: &mut Emitter, web: bool) {
    assert!(SEND_FRAME % 16 == 0 && D_BUFFER <= SEND_FRAME - 16);
    emitter.blank();
    emitter.comment("--- runtime: mail_send ---");
    emitter.label_global("__rt_mail_send");
    abi::emit_frame_prologue(emitter, SEND_FRAME);
    let mut a = Asm::new(emitter, "__rt_mail_send");
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    let request = a.arg(0);
    a.store(request, D_REQUEST);
    a.load(t0, D_REQUEST);
    a.load_word(t1, t0, MAIL_HEADERS);
    a.store(t1, D_HEADERS);
    a.load_word(t1, t0, MAIL_HEADERS + 8);
    a.store(t1, D_HEADERS_LEN);
    a.li(t1, 0);
    a.store(t1, D_OWNED);

    branch_unless(&mut a, FLAG_X_HEADER, "headers");
    a.note("-- mail.add_x_header: the script's owner and file name come first --");
    open(&mut a, D_BUFFER);
    append_text(&mut a, D_BUFFER, S_SCRIPT);
    a.call("__rt_script_stat");
    abi::emit_load_symbol_to_reg(a.e, ret, IDENTITY, SCRIPT_UID as usize * 8);
    append_integer(&mut a, D_BUFFER, D_KEEP);
    append_text(&mut a, D_BUFFER, L_COLON);
    a.note("-- the base name of the executing file --");
    abi::emit_load_symbol_to_reg(a.e, t1, "_php_diagnostic_file_len", 0);
    a.store(t1, D_KEEP);
    abi::emit_load_symbol_to_reg(a.e, t2, "_php_diagnostic_file", 0);
    a.load(t1, D_KEEP);
    a.mov(t0, t1);
    a.label("base");
    a.bri(Cond::Eq, t0, 0, "base_done");
    a.subi(t0, 1);
    a.ldrb(t3, t2, t0);
    a.bri(Cond::Ne, t3, b'/' as i64, "base");
    a.addi(t0, 1);
    a.label("base_done");
    a.sub(t1, t0);
    a.add(t2, t0);
    a.store(t2, D_COMMAND);
    a.store(t1, D_KEEP);
    let (source, count) = (a.arg(1), a.arg(2));
    a.load(source, D_COMMAND);
    a.load(count, D_KEEP);
    append(&mut a, D_BUFFER);
    a.load(t1, D_HEADERS_LEN);
    a.bri(Cond::Eq, t1, 0, "script_only");
    branch_unless(&mut a, FLAG_CRLF, "script_lf");
    append_text(&mut a, D_BUFFER, S_CRLF);
    a.jmp("script_headers");
    a.label("script_lf");
    append_text(&mut a, D_BUFFER, L_NEWLINE);
    a.label("script_headers");
    append_field(&mut a, D_BUFFER, D_REQUEST, MAIL_HEADERS);
    a.label("script_only");
    close(&mut a, D_BUFFER, D_HEADERS, D_HEADERS_LEN);
    a.load(t0, D_HEADERS);
    a.store(t0, D_OWNED);

    a.label("headers");
    emit_newline_check(&mut a);
    branch_unless(&mut a, FLAG_NO_COMMAND, "transport");
    free_slot(&mut a, D_OWNED);
    a.jmp("not_sent");
    a.label("transport");

    a.note("-- the command: sendmail_path, then the escaped extra parameters --");
    open(&mut a, D_BUFFER);
    append_words(&mut a, D_BUFFER, CONFIG_COMMAND, CONFIG_COMMAND_LEN);
    a.load(t0, D_REQUEST);
    a.load_word(t1, t0, MAIL_EXTRA + 8);
    a.bri(Cond::Eq, t1, 0, "command");
    append_text(&mut a, D_BUFFER, S_SPACE);
    append_field(&mut a, D_BUFFER, D_REQUEST, MAIL_EXTRA);
    a.label("command");
    append_text(&mut a, D_BUFFER, S_NUL);
    close(&mut a, D_BUFFER, D_COMMAND, D_COMMAND_LEN);
    a.note("-- errno is cleared first, so a refusal it names is popen()'s --");
    let accessor = errno_accessor(&a);
    a.e.bl_c(accessor);
    a.li(t0, 0);
    a.li(t1, 0);
    a.store32(t0, ret, t1);
    let (command, mode) = (a.arg(0), a.arg(1));
    a.load(command, D_COMMAND);
    a.symbol(mode, S_MODE.0);
    a.e.bl_c(if web { "elephc_web_application_popen" } else { "popen" });
    a.store(ret, D_PIPE);
    load_errno(&mut a, t1);
    a.store(t1, D_ERRNO);
    free_slot(&mut a, D_COMMAND);
    a.load(t0, D_PIPE);
    a.bri(Cond::Eq, t0, 0, "no_pipe");
    a.load(t0, D_ERRNO);
    a.bri(Cond::Eq, t0, EACCES, "denied");

    write_text(&mut a, S_TO);
    write_field(&mut a, MAIL_TO);
    write_separator(&mut a);
    write_text(&mut a, S_SUBJECT);
    write_field(&mut a, MAIL_SUBJECT);
    write_separator(&mut a);
    a.load(t0, D_HEADERS_LEN);
    a.bri(Cond::Eq, t0, 0, "headers_written");
    let (source, count) = (a.arg(0), a.arg(2));
    a.load(source, D_HEADERS);
    a.load(count, D_HEADERS_LEN);
    write_pipe(&mut a);
    write_separator(&mut a);
    a.label("headers_written");
    write_separator(&mut a);
    emit_message(&mut a);
    write_separator(&mut a);
    free_slot(&mut a, D_OWNED);

    a.note("-- pclose() waits for the command and returns its wait status --");
    let stream = a.arg(0);
    a.load(stream, D_PIPE);
    a.e.bl_c("pclose");
    a.sign_extend(ret, 4);
    a.store(ret, D_STATUS);
    if compile_php_version() < PhpVersion::Php85 {
        a.bri(Cond::Eq, ret, 0, "sent");
        a.jmp("not_sent");
    }
    a.bri(Cond::Eq, ret, -1, "pclose_failed");
    a.load(t0, D_STATUS);
    a.mov(t1, t0);
    a.keep_low(t1, 7);
    a.bri(Cond::Eq, t1, 0, "exited");
    a.bri(Cond::Eq, t1, 0x7f, "no_exit");
    a.store(t1, D_STATUS);
    send_symbol(&mut a, W_SIGNAL.0, W_SIGNAL.1.len());
    send_integer(&mut a, D_STATUS);
    send_symbol(&mut a, W_PAREN.0, W_PAREN.1.len());
    send_c_text(&mut a, "strsignal", D_STATUS, D_KEEP);
    send_symbol(&mut a, W_PAREN_END.0, W_PAREN_END.1.len());
    a.jmp("warned");
    a.label("exited");
    a.shr(t0, 8);
    a.keep_low(t0, 8);
    a.bri(Cond::Eq, t0, 0, "sent");
    a.bri(Cond::Eq, t0, EX_TEMPFAIL, "sent");
    a.store(t0, D_STATUS);
    send_symbol(&mut a, W_EXIT.0, W_EXIT.1.len());
    send_integer(&mut a, D_STATUS);
    a.jmp("warned");
    a.label("no_exit");
    send_symbol(&mut a, W_NO_EXIT.0, W_NO_EXIT.1.len());
    a.jmp("warned");
    a.label("pclose_failed");
    load_errno(&mut a, t1);
    a.store(t1, D_ERRNO);
    send_symbol(&mut a, W_PCLOSE.0, W_PCLOSE.1.len());
    send_integer(&mut a, D_ERRNO);
    send_symbol(&mut a, W_PAREN.0, W_PAREN.1.len());
    send_c_text(&mut a, "strerror", D_ERRNO, D_KEEP);
    send_symbol(&mut a, W_PAREN_END.0, W_PAREN_END.1.len());
    a.jmp("warned");

    a.label("malformed");
    free_slot(&mut a, D_OWNED);
    send_symbol(&mut a, W_NEWLINES.0, W_NEWLINES.1.len());
    a.jmp("warned");
    a.label("denied");
    a.load(stream, D_PIPE);
    a.e.bl_c("pclose");
    free_slot(&mut a, D_OWNED);
    send_symbol(&mut a, W_DENIED.0, W_DENIED.1.len());
    a.jmp("program");
    a.label("no_pipe");
    free_slot(&mut a, D_OWNED);
    send_symbol(&mut a, W_EXECUTE.0, W_EXECUTE.1.len());
    a.label("program");
    let [name, name_len] = a.message;
    abi::emit_load_symbol_to_reg(a.e, name_len, CONFIG_COMMAND_LEN, 0);
    abi::emit_load_symbol_to_reg(a.e, name, CONFIG_COMMAND, 0);
    a.call("__rt_diag_warning_fragment");
    send_symbol(&mut a, W_QUOTE.0, W_QUOTE.1.len());
    a.label("warned");
    finish(&mut a);
    a.label("not_sent");
    a.li(ret, 0);
    a.jmp("return");
    a.label("sent");
    a.li(ret, 1);
    a.label("return");
    abi::emit_frame_restore(a.e, SEND_FRAME);
    abi::emit_return(a.e);
}

/// Emits php-src's `php_mail_detect_multiple_crlf()`: headers that start with anything but a
/// field name, or hold an empty line, go to `malformed`. A byte past the end reads as the NUL
/// php finds there.
fn emit_newline_check(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, _, _] = a.t;
    a.load(t0, D_HEADERS);
    a.load(t1, D_HEADERS_LEN);
    a.bri(Cond::Eq, t1, 0, "headers_ok");
    a.li(t2, 0);
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Lo, t3, 33, "malformed");
    a.bri(Cond::Hi, t3, 126, "malformed");
    a.bri(Cond::Eq, t3, b':' as i64, "malformed");
    a.label("line");
    a.br(Cond::Hs, t2, t1, "headers_ok");
    a.ldrb(t3, t0, t2);
    a.addi(t2, 1);
    a.bri(Cond::Eq, t3, b'\r' as i64, "carriage");
    a.bri(Cond::Ne, t3, b'\n' as i64, "line");
    a.br(Cond::Hs, t2, t1, "malformed");
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Eq, t3, b'\r' as i64, "malformed");
    a.bri(Cond::Eq, t3, b'\n' as i64, "malformed");
    a.addi(t2, 1);
    a.jmp("line");
    a.label("carriage");
    a.br(Cond::Hs, t2, t1, "malformed");
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Eq, t3, b'\r' as i64, "malformed");
    a.addi(t2, 1);
    a.bri(Cond::Ne, t3, b'\n' as i64, "line");
    a.br(Cond::Hs, t2, t1, "malformed");
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Eq, t3, b'\n' as i64, "malformed");
    a.bri(Cond::Eq, t3, b'\r' as i64, "malformed");
    a.jmp("line");
    a.label("headers_ok");
}

/// Writes the message to the pipe: as it is, or without the `\r` of each `\r\n` in `lf` mode.
fn emit_message(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    let (source, count) = (a.arg(0), a.arg(2));
    branch_unless(a, FLAG_CONVERT, "whole_message");
    a.li(t0, 0);
    a.store(t0, D_INDEX);
    a.note("-- each run up to a \\r\\n is written, then the \\r is skipped --");
    a.label("run");
    a.load(t0, D_REQUEST);
    a.load_word(t1, t0, MAIL_MESSAGE + 8);
    a.load_word(t0, t0, MAIL_MESSAGE);
    a.load(t2, D_INDEX);
    a.label("run_byte");
    a.br(Cond::Hs, t2, t1, "run_end");
    a.ldrb(t3, t0, t2);
    a.addi(t2, 1);
    a.bri(Cond::Ne, t3, b'\r' as i64, "run_byte");
    a.br(Cond::Hs, t2, t1, "run_end");
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Ne, t3, b'\n' as i64, "run_byte");
    a.note("-- the run stops before the \\r; the next one starts at the \\n --");
    a.load(t3, D_INDEX);
    a.store(t2, D_INDEX);
    a.subi(t2, 1);
    a.sub(t2, t3);
    a.add(t0, t3);
    a.store(t0, D_COMMAND);
    a.store(t2, D_COMMAND_LEN);
    a.load(source, D_COMMAND);
    a.load(count, D_COMMAND_LEN);
    write_pipe(a);
    a.jmp("run");
    a.label("run_end");
    a.load(t3, D_INDEX);
    a.sub(t2, t3);
    a.add(t0, t3);
    a.store(t0, D_COMMAND);
    a.store(t2, D_COMMAND_LEN);
    a.load(source, D_COMMAND);
    a.load(count, D_COMMAND_LEN);
    write_pipe(a);
    a.jmp("message_written");
    a.label("whole_message");
    write_field(a, MAIL_MESSAGE);
    a.label("message_written");
}
