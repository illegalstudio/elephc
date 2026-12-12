//! Purpose:
//! Emits the diagnostic log sink behind php's `log_errors` and `error_log` ini settings: the
//! helpers that turn a warning, notice, deprecation or fatal report into php's log line
//! (`PHP Warning:  msg in FILE on line N`) and deliver it to stderr, an append-only file with
//! php's `[d-M-Y H:i:s zone] ` timestamp, or syslog.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` for the helper emission.
//! - `__rt_diag_write` (warnings, notices, deprecations) through `__rt_log_raw_piece`.
//! - `__rt_fatal_report_message`, `__rt_report_uncaught_exception` through the
//!   `__rt_log_pass_begin` / `__rt_log_pass_end` pair, and `__rt_fatal_raw_write` through
//!   `__rt_log_raw_piece`.
//! - The `__elephc_set_error_log` lowering and the main prologue through `__rt_error_log_set`.
//!
//! Key details:
//! - Reference PHP 8.5 (`php -n -d log_errors=1`): the line is `PHP <Label>:  <text>` (two spaces
//!   after the colon, no leading blank line), terminated by a newline, with the report's own
//!   `Stack trace:` lines inside. With `error_log=<path>` php appends `[12-Dec-2026 13:12:39 UTC] `
//!   in front of every message, naming the default timezone with the `e` format. The log is
//!   independent of `display_errors`, and with `display_errors=stderr` the log line precedes the
//!   display copy.
//! - A log message is assembled in the heap buffer `_rt_log_buf_ptr` (grown with `realloc`, so
//!   nothing is truncated: php 8 has no `log_errors_max_len`) and delivered by ONE write:
//!   `__rt_log_open` resets the buffer (and writes the timestamp for a file target),
//!   `__rt_log_append` adds text, `__rt_log_close` terminates and delivers it. Only a failing
//!   `realloc` drops text.
//! - Fatal reports render the log copy by running their own writer a first time with
//!   `_rt_fatal_route == 3`, which makes `__rt_stdout_write` append to the log buffer instead of
//!   the output layer; the display pass then runs unchanged. Warnings arrive as their finished
//!   display text and are rewritten by `__rt_log_diag_text`.
//! - The diagnostic writers emit a message as several pieces (`\n`, `Warning: `, text, ` in `,
//!   file, ...). `__rt_log_raw_piece` collects them in the heap accumulator `_rt_log_acc_ptr` and
//!   flushes at the message's real end (a newline INSIDE the message text never does): warnings
//!   defer their display copy to that flush so the log line comes first, and
//!   the frameless fatal writers (stack overflow, synthesised errors) only mirror theirs.
//! - Destinations: mode 0 stderr (`write(2, ...)`, the server error log under `--web`), mode 1 a
//!   file opened append-only per message (`fopen("a")`, falling back to stderr when it cannot be
//!   opened, like php), mode 2 `syslog(3)` with ident `php` (`openlog` + `syslog("%s")`; Apple
//!   arm64 passes the variadic message on the stack).
//! - Everything is written once with the portable assembler, so every target shares one source.

use crate::codegen_support::platform::{Arch, Platform};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// Spare bytes every growable append keeps after the text: the closing newline, the NUL, and the
/// 128-byte `strftime` scratch of the timestamp.
const GROWTH_SLACK: u32 = 256;
/// Frame size of the helpers that call libc: slots plus the `struct tm` scratch area plus linkage.
const FRAME: usize = 144;
/// Frame slot holding a pointer (the time value or the open file).
const SLOT_A: usize = 8;
/// Frame slot holding a length or a priority.
const SLOT_B: usize = 16;
/// Frame slot holding a second length or the severity.
const SLOT_C: usize = 24;
/// Frame slot holding the head length of a rewritten line.
const SLOT_D: usize = 32;
/// Offset below the frame pointer of the 64-byte `struct tm` scratch area.
const TM_AREA: usize = 120;
/// php's `LOG_ERR` syslog priority, used for fatals.
const PRIORITY_ERR: i64 = 3;
/// php's `LOG_WARNING` priority.
const PRIORITY_WARNING: i64 = 4;
/// php's `LOG_NOTICE` priority.
const PRIORITY_NOTICE: i64 = 5;
/// php's `LOG_INFO` priority, used for deprecations.
const PRIORITY_INFO: i64 = 6;

/// Loads the data word `symbol` into `dst`, touching no other register. (The generic symbol
/// loader borrows `x9` on AArch64, which is a live temporary in these helpers.)
fn load_sym(a: &mut Asm<'_>, dst: &str, symbol: &str) {
    a.symbol(dst, symbol);
    a.load_word(dst, dst, 0);
}

/// Stores `src` into the data word `symbol` through the scratch register `tmp`, touching no
/// other register. `tmp` must differ from `src`.
fn store_sym(a: &mut Asm<'_>, src: &str, tmp: &str, symbol: &str) {
    a.symbol(tmp, symbol);
    a.store_word(src, tmp, 0);
}

/// Emits the whole log sink for the active target.
pub fn emit_error_log(emitter: &mut Emitter) {
    emit_error_log_set(emitter);
    emit_append(emitter, "__rt_log_append", "_rt_log_buf_ptr", "_rt_log_len", "_rt_log_buf_cap");
    emit_open(emitter);
    emit_close(emitter);
    emit_diag_text(emitter);
    emit_pass(emitter);
    emit_raw_piece(emitter);
}

/// Emits `__rt_error_log_set`: copies the `error_log` text (pointer and length in the string
/// result registers) into `_rt_error_log_buf`, NUL-terminated, and classifies the destination in
/// `_rt_error_log_mode` (0 empty: stderr, 1 a path, 2 the literal `syslog`).
fn emit_error_log_set(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: error_log_set (log_errors/error_log destination) ---");
    emitter.label_global("__rt_error_log_set");
    let mut a = Asm::new(emitter, "__rt_error_log_set");
    let [pointer, length] = a.text;
    let [buffer, out, syslog, index, mode, byte] = a.t;
    a.note("-- clamp the path to the buffer, copy it and NUL-terminate --");
    a.bri(Cond::Ls, length, 4095, "length_ok");
    a.li(length, 4095);
    a.label("length_ok");
    a.symbol(buffer, "_rt_error_log_buf");
    a.li(out, 0);
    a.append_bytes(buffer, out, pointer, length, [index, byte]);
    a.li(byte, 0);
    a.strb(byte, buffer, out);
    store_sym(&mut a, length, mode, "_rt_error_log_len");
    a.note("-- mode: 0 empty (stderr), 2 exactly `syslog`, 1 any other path --");
    a.li(mode, 0);
    a.bri(Cond::Eq, length, 0, "store_mode");
    a.li(mode, 1);
    a.bri(Cond::Ne, length, 6, "store_mode");
    a.symbol(syslog, "_rt_log_syslog_name");
    a.li(index, 0);
    a.label("compare");
    a.ldrb(byte, buffer, index);
    a.ldrb(out, syslog, index);
    a.br(Cond::Ne, byte, out, "store_mode");
    a.addi(index, 1);
    a.bri(Cond::Lo, index, 6, "compare");
    a.li(mode, 2);
    a.label("store_mode");
    store_sym(&mut a, mode, byte, "_rt_error_log_mode");
    abi::emit_return(a.e);
}

/// Emits one growable append helper: `name(pointer, length)` copies the bytes to the end of the
/// heap buffer whose address, length and capacity live in the three words `buffer_symbol`,
/// `length_symbol` and `capacity_symbol` (all zero while empty), growing it with libc `realloc`
/// so a message is never cut short like php never cuts one. It always leaves `GROWTH_SLACK`
/// spare bytes after the text (room for the closing newline, the NUL and the timestamp
/// scratch). Only if `realloc` fails is the text dropped. Clobbers the caller-saved registers.
fn emit_append(
    emitter: &mut Emitter,
    name: &str,
    buffer_symbol: &str,
    length_symbol: &str,
    capacity_symbol: &str,
) {
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} (growable append to {}) ---", &name[5..], buffer_symbol));
    emitter.label_global(name);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, name);
    let [pointer, count] = [a.arg(0), a.arg(1)];
    let [used, capacity, need, base, _, scratch] = a.t;
    let ret = a.ret;
    a.store(pointer, SLOT_A);
    a.store(count, SLOT_B);
    load_sym(&mut a, used, length_symbol);
    load_sym(&mut a, capacity, capacity_symbol);
    a.mov(need, used);
    a.add(need, count);
    a.addi(need, GROWTH_SLACK);
    a.br(Cond::Ls, need, capacity, "copy");
    a.note("-- not enough room: double the requirement (at least 4 KiB) and realloc --");
    a.add(need, need);
    a.li(scratch, 4096);
    a.br(Cond::Hs, need, scratch, "sized");
    a.mov(need, scratch);
    a.label("sized");
    a.store(need, SLOT_C);
    load_sym(&mut a, pointer, buffer_symbol);
    a.mov(count, need);
    a.e.bl_c("realloc");
    a.bri(Cond::Eq, ret, 0, "done");
    store_sym(&mut a, ret, base, buffer_symbol);
    a.load(need, SLOT_C);
    store_sym(&mut a, need, base, capacity_symbol);
    a.label("copy");
    load_sym(&mut a, base, buffer_symbol);
    a.bri(Cond::Eq, base, 0, "done");
    load_sym(&mut a, used, length_symbol);
    a.load(pointer, SLOT_A);
    a.load(count, SLOT_B);
    // On x86_64 `byte` (`t[4]`) is `rsi`, the register `count` lives in: the copy loop must use
    // scratch registers that are neither the source pointer nor the byte count.
    a.append_bytes(base, used, pointer, count, [capacity, need]);
    store_sym(&mut a, used, scratch, length_symbol);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Appends `count` bytes of the data symbol to the log buffer through `__rt_log_append`.
fn append_symbol(a: &mut Asm<'_>, symbol: &str, count: usize) {
    let [arg0, arg1] = [a.arg(0), a.arg(1)];
    a.symbol(arg0, symbol);
    a.li(arg1, count as i64);
    a.call("__rt_log_append");
}

/// Emits `__rt_log_open`: empties the log buffer and, for a file destination, writes php's
/// `[d-M-Y H:i:s zone] ` timestamp (libc `time`/`localtime_r`/`strftime`, the zone from the
/// default-timezone helper) so the whole message is later delivered by one write.
fn emit_open(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: log_open (start a log message) ---");
    emitter.label_global("__rt_log_open");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_log_open");
    let [t0, t1, ..] = a.t;
    let [arg0, arg1, arg2, arg3, ..] = [0, 1, 2, 3, 4, 5].map(|index| a.arg(index));
    let ret = a.ret;
    a.li(t0, 0);
    store_sym(&mut a, t0, t1, "_rt_log_len");
    load_sym(&mut a, t0, "_rt_error_log_mode");
    a.bri(Cond::Ne, t0, 1, "done");
    a.note("-- file destination: reserve the slack with an empty append, then `[d-M-Y H:i:s ` --");
    append_symbol(&mut a, "_rt_log_space", 0);
    load_sym(&mut a, t0, "_rt_log_buf_ptr");
    a.bri(Cond::Eq, t0, 0, "done");
    a.call("__rt_tz_init_utc");
    a.li(arg0, 0);
    a.e.bl_c("time");
    a.store(ret, SLOT_A);
    a.area(arg0, SLOT_A);
    a.area(arg1, TM_AREA);
    a.e.bl_c("localtime_r");
    load_sym(&mut a, arg0, "_rt_log_buf_ptr");
    a.li(arg1, 128);
    a.symbol(arg2, "_rt_log_time_format");
    a.area(arg3, TM_AREA);
    a.e.bl_c("strftime");
    store_sym(&mut a, ret, t1, "_rt_log_len");
    a.call("__rt_date_default_timezone_get");
    let [text_ptr, text_len] = a.text;
    a.mov(arg0, text_ptr);
    a.mov(arg1, text_len);
    a.call("__rt_log_append");
    append_symbol(&mut a, "_rt_log_ts_end", 2);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_log_close`: terminates the buffered message (newline, except for syslog) and
/// delivers it with one write, then empties the buffer. The syslog priority arrives in the first
/// C argument register.
fn emit_close(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: log_close (deliver a log message) ---");
    emitter.label_global("__rt_log_close");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_log_close");
    let [t0, t1, t2, t3, ..] = a.t;
    let [arg0, arg1, arg2, arg3, ..] = [0, 1, 2, 3, 4, 5].map(|index| a.arg(index));
    let ret = a.ret;
    a.store(arg0, SLOT_B);
    load_sym(&mut a, t0, "_rt_error_log_mode");
    a.bri(Cond::Eq, t0, 2, "terminated");
    append_symbol(&mut a, "_uncaught_exc_nl", 1);
    a.label("terminated");
    load_sym(&mut a, t1, "_rt_log_len");
    load_sym(&mut a, t2, "_rt_log_buf_ptr");
    a.bri(Cond::Eq, t2, 0, "done");
    a.li(t3, 0);
    a.strb(t3, t2, t1);
    load_sym(&mut a, t0, "_rt_error_log_mode");
    a.bri(Cond::Eq, t0, 0, "to_stderr");
    a.bri(Cond::Eq, t0, 2, "to_syslog");
    a.note("-- file: append-only open per message, like php; stderr when it cannot be opened --");
    a.symbol(arg0, "_rt_error_log_buf");
    a.symbol(arg1, "_rt_log_fopen_mode");
    a.e.bl_c("fopen");
    a.store(ret, SLOT_A);
    a.bri(Cond::Eq, ret, 0, "to_stderr");
    load_sym(&mut a, arg0, "_rt_log_buf_ptr");
    a.li(arg1, 1);
    load_sym(&mut a, arg2, "_rt_log_len");
    a.load(arg3, SLOT_A);
    a.e.bl_c("fwrite");
    a.load(arg0, SLOT_A);
    a.e.bl_c("fclose");
    a.jmp("done");
    a.label("to_stderr");
    a.li(arg0, 2);
    load_sym(&mut a, arg1, "_rt_log_buf_ptr");
    load_sym(&mut a, arg2, "_rt_log_len");
    a.e.bl_c("write");
    a.jmp("done");
    a.label("to_syslog");
    a.symbol(arg0, "_rt_log_ident");
    a.li(arg1, 1);
    a.li(arg2, 8);
    a.e.bl_c("openlog");
    a.load(arg0, SLOT_B);
    a.symbol(arg1, "_rt_log_percent_s");
    load_sym(&mut a, arg2, "_rt_log_buf_ptr");
    emit_variadic_syslog(&mut a);
    a.label("done");
    a.li(t0, 0);
    store_sym(&mut a, t0, t1, "_rt_log_len");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Calls `syslog(priority, "%s", message)` with the message as its single variadic argument:
/// Apple arm64 passes variadic arguments on the stack, the other targets in the next register
/// (x86_64 also reports zero vector registers in `al`).
fn emit_variadic_syslog(a: &mut Asm<'_>) {
    let apple = a.e.target.arch == Arch::AArch64 && a.e.platform == Platform::MacOS;
    if apple {
        a.e.instruction("sub sp, sp, #16");                                     // reserve the variadic argument slot Apple arm64 reads the message from
        a.e.instruction("str x2, [sp]");                                        // pass the message as the first variadic argument on the stack
    } else if a.e.target.arch == Arch::X86_64 {
        a.e.instruction("xor eax, eax");                                        // no vector registers carry variadic arguments
    }
    a.e.bl_c("syslog");
    if apple {
        a.e.instruction("add sp, sp, #16");                                     // release the variadic argument slot
    }
}

/// Emits `__rt_log_diag_text`: logs one finished display text (`"\nWarning: msg in F on line N\n"`
/// in the producers' string registers) as php's log line `PHP Warning:  msg in F on line N`.
fn emit_diag_text(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: log_diag_text (log a warning/notice/deprecation display text) ---");
    emitter.label_global("__rt_log_diag_text");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_log_diag_text");
    let [t0, t1, t2, t3, t4, _] = a.t;
    let [arg0, arg1] = [a.arg(0), a.arg(1)];
    let [message_ptr, message_len] = a.message;
    a.store(message_ptr, SLOT_A);
    a.store(message_len, SLOT_B);
    a.call("__rt_log_open");
    append_symbol(&mut a, "_rt_log_php_prefix", 4);
    a.li(t4, PRIORITY_ERR);
    a.store(t4, SLOT_C);
    a.load(t0, SLOT_A);
    a.load(t1, SLOT_B);
    a.note("-- drop the display copy's leading and trailing newline --");
    a.bri(Cond::Eq, t1, 0, "deliver");
    a.li(t3, 0);
    a.ldrb(t2, t0, t3);
    a.bri(Cond::Ne, t2, 10, "no_leading");
    a.addi(t0, 1);
    a.subi(t1, 1);
    a.label("no_leading");
    a.bri(Cond::Eq, t1, 0, "deliver");
    a.mov(t3, t1);
    a.subi(t3, 1);
    a.ldrb(t2, t0, t3);
    a.bri(Cond::Ne, t2, 10, "no_trailing");
    a.subi(t1, 1);
    a.label("no_trailing");
    a.store(t0, SLOT_A);
    a.store(t1, SLOT_B);
    a.note("-- syslog priority from the label: Warning 4, Notice 5, Deprecated 6, otherwise 3 --");
    a.li(t4, PRIORITY_ERR);
    a.li(t3, 0);
    a.ldrb(t2, t0, t3);
    a.bri(Cond::Ne, t2, 87, "not_warning");
    a.li(t4, PRIORITY_WARNING);
    a.label("not_warning");
    a.bri(Cond::Ne, t2, 78, "not_notice");
    a.li(t4, PRIORITY_NOTICE);
    a.label("not_notice");
    a.bri(Cond::Ne, t2, 68, "priority_set");
    a.li(t4, PRIORITY_INFO);
    a.label("priority_set");
    a.store(t4, SLOT_C);
    a.note("-- the label ends at the first colon; php logs it with two spaces after it --");
    a.li(t3, 0);
    a.label("scan");
    a.br(Cond::Hs, t3, t1, "no_colon");
    a.ldrb(t2, t0, t3);
    a.addi(t3, 1);
    a.bri(Cond::Ne, t2, 58, "scan");
    a.jmp("have_head");
    a.label("no_colon");
    a.li(t3, 0);
    a.label("have_head");
    a.store(t3, SLOT_D);
    a.mov(arg0, t0);
    a.mov(arg1, t3);
    a.call("__rt_log_append");
    a.load(t0, SLOT_D);
    a.bri(Cond::Eq, t0, 0, "tail");
    append_symbol(&mut a, "_rt_log_space", 1);
    a.label("tail");
    a.load(t0, SLOT_A);
    a.load(t1, SLOT_B);
    a.load(t2, SLOT_D);
    a.add(t0, t2);
    a.sub(t1, t2);
    a.mov(arg0, t0);
    a.mov(arg1, t1);
    a.call("__rt_log_append");
    a.label("deliver");
    a.load(arg0, SLOT_C);
    a.call("__rt_log_close");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_log_pass_begin` / `__rt_log_pass_end`, the bracket a fatal report runs its writer
/// inside to produce the log copy: the begin opens the message and routes `__rt_stdout_write`
/// into the log buffer (`_rt_fatal_route == 3`); the end delivers it as a `LOG_ERR` message and
/// restores the display route.
fn emit_pass(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: log_pass (log copy of a fatal report) ---");
    emitter.label_global("__rt_log_pass_begin");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_log_pass_begin");
    let [t0, t1, ..] = a.t;
    a.call("__rt_log_open");
    a.li(t0, 1);
    store_sym(&mut a, t0, t1, "_rt_log_pass");
    a.li(t0, 3);
    store_sym(&mut a, t0, t1, "_rt_fatal_route");
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);

    emitter.label_global("__rt_log_pass_end");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_log_pass_end");
    let [t0, t1, ..] = a.t;
    let arg0 = a.arg(0);
    a.li(arg0, PRIORITY_ERR);
    a.call("__rt_log_close");
    a.li(t0, 0);
    store_sym(&mut a, t0, t1, "_rt_log_pass");
    a.call("__rt_fatal_route_enable");
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_log_raw_piece(pointer, length, display)`: mirrors one piece of a diagnostic's
/// display text into the growable accumulator. A displayed diagnostic (`display != 0`) is ended
/// EXPLICITLY by `__rt_log_flush`, which its emitters call once at their single exit (the
/// warning dispatcher's release label, the `trigger_error` default output, the eval bridge's
/// raw writer), so a newline inside a message (`trigger_error("a\nb")`) never ends it early. A
/// frameless fatal writer (`display == 0`, stack overflow and synthesised errors) has no such
/// point: it ends at any piece ending in a newline past the leading one.
///
/// `__rt_log_flush` (no arguments) logs the accumulated text through `__rt_log_diag_text`, then
/// writes the deferred display copy: php's log line precedes it when both go to stderr. It does
/// nothing while the accumulator is empty.
fn emit_raw_piece(emitter: &mut Emitter) {
    emit_append(emitter, "__rt_log_acc_append", "_rt_log_acc_ptr", "_rt_log_acc_len", "_rt_log_acc_cap");
    emitter.blank();
    emitter.comment("--- runtime: log_raw_piece (log a frameless fatal writer's text) ---");
    emitter.label_global("__rt_log_raw_piece");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_log_raw_piece");
    let [t0, t1, t2, ..] = a.t;
    let [arg0, arg1, arg2] = [a.arg(0), a.arg(1), a.arg(2)];
    a.store(arg0, SLOT_A);
    a.store(arg1, SLOT_B);
    a.store(arg2, SLOT_C);
    a.bri(Cond::Eq, arg2, 0, "append");
    a.note("-- a displayed diagnostic: its display copy is deferred to the explicit flush --");
    a.li(t0, 1);
    store_sym(&mut a, t0, t1, "_rt_log_acc_display");
    a.label("append");
    a.load(arg0, SLOT_A);
    a.load(arg1, SLOT_B);
    a.call("__rt_log_acc_append");
    a.load(t0, SLOT_C);
    a.bri(Cond::Ne, t0, 0, "done");
    a.note("-- a frameless fatal writer has no flush point: a piece ending in a newline after the");
    a.note("   leading one ends its message --");
    a.load(t0, SLOT_A);
    a.load(t1, SLOT_B);
    a.bri(Cond::Eq, t1, 0, "done");
    a.subi(t1, 1);
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Ne, t2, 10, "done");
    load_sym(&mut a, t0, "_rt_log_acc_len");
    a.bri(Cond::Ls, t0, 1, "done");
    a.call("__rt_log_flush");
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: log_flush (end of a collected diagnostic) ---");
    emitter.label_global("__rt_log_flush");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_log_flush");
    let [t0, t1, ..] = a.t;
    let [arg0, arg1, arg2] = [a.arg(0), a.arg(1), a.arg(2)];
    load_sym(&mut a, t0, "_rt_log_acc_len");
    a.bri(Cond::Eq, t0, 0, "done");
    a.note("-- the message is complete: log it first, then (when deferred) write its display copy --");
    let [message_ptr, message_len] = a.message;
    load_sym(&mut a, message_ptr, "_rt_log_acc_ptr");
    load_sym(&mut a, message_len, "_rt_log_acc_len");
    a.call("__rt_log_diag_text");
    load_sym(&mut a, t0, "_rt_log_acc_display");
    a.bri(Cond::Eq, t0, 0, "clear");
    load_sym(&mut a, t0, "_rt_display_errors");
    a.bri(Cond::Eq, t0, 0, "clear");
    a.bri(Cond::Eq, t0, 2, "display_stderr");
    load_sym(&mut a, arg0, "_rt_log_acc_ptr");
    load_sym(&mut a, arg1, "_rt_log_acc_len");
    a.call("__rt_stdout_write");
    a.jmp("clear");
    a.label("display_stderr");
    a.li(arg0, 2);
    load_sym(&mut a, arg1, "_rt_log_acc_ptr");
    load_sym(&mut a, arg2, "_rt_log_acc_len");
    a.e.bl_c("write");
    a.label("clear");
    a.li(t0, 0);
    store_sym(&mut a, t0, t1, "_rt_log_acc_len");
    store_sym(&mut a, t0, t1, "_rt_log_acc_display");
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Target};

    /// Every supported target exports the whole sink and reaches the libc delivery calls.
    #[test]
    fn exports_the_sink_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_error_log(&mut emitter);
            let asm = emitter.output();
            for label in [
                "__rt_error_log_set:", "__rt_log_append:", "__rt_log_open:", "__rt_log_close:",
                "__rt_log_diag_text:", "__rt_log_pass_begin:", "__rt_log_pass_end:",
                "__rt_log_raw_piece:",
            ] {
                assert!(asm.contains(label), "{target:?}: missing {label}");
            }
            for call in ["strftime", "fopen", "fwrite", "write", "openlog", "syslog"] {
                assert!(asm.contains(call), "{target:?}: missing the libc {call} call");
            }
        }
    }

    /// The x86_64 append loop must not use `rsi` (the byte count's register, also the portable
    /// assembler's fifth temporary) as its byte scratch: that clobbered the count and made the
    /// sink copy adjacent rodata.
    #[test]
    fn x86_64_append_keeps_the_byte_count_out_of_the_copy_scratch() {
        let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        emit_error_log(&mut emitter);
        let asm = emitter.output();
        let start = asm.find("__rt_log_append:").expect("append helper");
        let body = &asm[start..];
        let body = &body[..body.find("__rt_log_open:").expect("next helper")];
        assert!(!body.contains("movzx esi,"), "byte scratch aliases the count register:\n{body}");
        assert!(!body.contains("mov BYTE PTR [r11 + r8], sil"), "byte scratch aliases the count register:\n{body}");
    }

    /// Apple arm64 passes the syslog message on the stack; the other targets do not.
    #[test]
    fn apple_arm64_passes_the_variadic_message_on_the_stack() {
        let mut apple = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        emit_error_log(&mut apple);
        assert!(apple.output().contains("str x2, [sp]"));
        let mut linux = Emitter::new(Target::new(Platform::Linux, Arch::AArch64));
        emit_error_log(&mut linux);
        assert!(!linux.output().contains("str x2, [sp]"));
        let mut x86 = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        emit_error_log(&mut x86);
        assert!(x86.output().contains("xor eax, eax"));
    }
}
