//! Purpose:
//! Emits `__rt_exec`, `__rt_exec_output` and `__rt_exec_release`: the command runner behind
//! `exec()`, `system()` and `passthru()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//! - The lowering in `crate::codegen::lower_inst::builtins::exec`.
//!
//! Key details:
//! - A port of php-src's `php_exec()` (`ext/standard/exec.c`, PHP 8.5), written once for both
//!   architectures on `crate::codegen_support::runtime::portable`.
//! - The pipe is read with `read()`, so `system()` and `passthru()` print what the command
//!   wrote as it arrives, through the output layer: `ob_start()` captures it.
//! - One buffer serves the whole call: first the NUL-terminated command, then the output. It
//!   keeps the last complete line and the partial one after it, and drops what came before.
//! - `_exec_output` and `_exec_status` carry `$output` and `$result_code` to the lowering. They
//!   are written last, because an output handler may run a command of its own.
//! - Printing and the warning run user code, which may throw. The array, the pipe and the
//!   buffer sit in one block that a cleanup record releases with `__rt_exec_release`.

use crate::codegen_support::runtime::io::include_open::{finish, load_errno, send_slots, send_symbol};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::strings::strbuf::{STRBUF_OFF0, STRBUF_SIZE};
use crate::codegen_support::{abi, emit::Emitter, NULL_SENTINEL};

/// `exec($command)`: the last line is returned.
pub(crate) const EXEC_LAST_LINE: i64 = 0;
/// `system()`: every line is printed and the last one returned.
pub(crate) const EXEC_PRINT_LINES: i64 = 1;
/// `exec($command, $output)`: every line is appended to the array and the last one returned.
pub(crate) const EXEC_COLLECT_LINES: i64 = 2;
/// `passthru()`: the output is printed as it is and nothing is returned.
pub(crate) const EXEC_RAW: i64 = 3;

/// The boxed array of the last call that collected lines, owned until the lowering takes it.
pub(crate) const EXEC_OUTPUT: &str = "_exec_output";
/// The exit status of the last call.
pub(crate) const EXEC_STATUS: &str = "_exec_status";

/// Bytes read from the pipe at once, php's `EXEC_INPUT_BUF`.
const CHUNK: i64 = 4096;
/// `EINTR`, on every supported target.
const EINTR: i64 = 4;

const MODE_READ: (&str, &str) = ("_exec_mode", "r\0");
const NUL: (&str, &str) = ("_exec_nul", "\0");
const WARN_EXEC: (&str, &str) = ("_exec_w_exec", "Warning: exec(): Unable to fork [");
const WARN_SYSTEM: (&str, &str) = ("_exec_w_system", "Warning: system(): Unable to fork [");
const WARN_PASSTHRU: (&str, &str) = ("_exec_w_passthru", "Warning: passthru(): Unable to fork [");
const WARN_END: (&str, &str) = ("_exec_w_end", "]");

/// Emits the texts and the two result words.
pub(crate) fn emit_exec_data(out: &mut String) {
    for (symbol, text) in [MODE_READ, NUL, WARN_EXEC, WARN_SYSTEM, WARN_PASSTHRU, WARN_END] {
        let text = text.replace('\0', "\\000");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{text}\"\n"));
    }
    out.push_str(".p2align 3\n");
    for symbol in [EXEC_OUTPUT, EXEC_STATUS] {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .quad 0\n"));
    }
}

// Frame slots of `__rt_exec`, as distances below the frame pointer.
const COMMAND: usize = 8;
const COMMAND_LEN: usize = 16;
const MODE: usize = 24;
/// The caller's `$output`, a borrowed `Mixed` cell or 0.
const EXISTING: usize = 32;
const FD: usize = 40;
/// Offset and length of the last line in the buffer.
const LAST: usize = 48;
const LAST_LEN: usize = 56;
/// Offset of the line being read, and of the first byte not yet searched for its end.
const LINE: usize = 64;
const SCAN: usize = 72;
/// Set once the command has closed its output.
const ENDED: usize = 80;
const STATUS: usize = 88;
/// The block `__rt_exec_release` frees: the array, the pipe, and the buffer's descriptor.
const ARRAY: usize = ENDED_BLOCK;
const PIPE: usize = ARRAY - 8;
const BUFFER: usize = PIPE - 8;
const START: usize = BUFFER;
const WRITE: usize = BUFFER - 8;
/// The scratch offset the buffer was opened at, which the call leaves behind.
const OPENED_AT: usize = BUFFER - STRBUF_OFF0;
const ENDED_BLOCK: usize = STATUS + 16 + STRBUF_SIZE;
/// The cleanup record takes the bottom of the frame, where the stack pointer is.
const RECORD: usize = ENDED_BLOCK + abi::CALL_OPERAND_OWNER_RECORD_BYTES;
const FRAME: usize = (RECORD + 16).next_multiple_of(16);

/// Emits the three helpers; `web` selects the bridge's `popen()` and flushes the response.
pub fn emit_exec(emitter: &mut Emitter, web: bool) {
    emit_release(emitter);
    emit_output_array(emitter);
    emit_runner(emitter, web);
}

/// Emits `__rt_exec_release(block)`, which frees and clears what a call owns: at its end, or as
/// the cleanup callback when printed output or a warning handler throws.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: exec_release ---");
    emitter.label_global("__rt_exec_release");
    abi::emit_frame_prologue(emitter, 32);
    let mut a = Asm::new(emitter, "__rt_exec_release");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let argument = a.arg(0);
    a.store(argument, 8);
    a.load(t0, 8);
    a.load_word(ret, t0, 0);
    a.li(t1, 0);
    a.store_word(t1, t0, 0);
    a.call("__rt_decref_mixed");
    a.load(t0, 8);
    a.load_word(t1, t0, 8);
    a.bri(Cond::Eq, t1, 0, "closed");
    a.mov(argument, t1);
    a.li(t1, 0);
    a.store_word(t1, t0, 8);
    a.e.bl_c("pclose");
    a.label("closed");
    a.load(argument, 8);
    a.addi(argument, 16);
    a.call("__rt_strbuf_release");
    abi::emit_frame_restore(a.e, 32);
    abi::emit_return(a.e);
}

/// Boxes a tag and its payload words, which are already loaded, into an owned cell in `ret`.
fn box_value(a: &mut Asm<'_>, tag: i64) {
    let kind = a.boxed[0];
    a.li(kind, tag);
    a.call("__rt_mixed_from_value");
}

/// Boxes a constant with zero payload words.
fn box_constant(a: &mut Asm<'_>, tag: i64) {
    let [_, low, high] = a.boxed;
    a.li(low, 0);
    a.li(high, 0);
    box_value(a, tag);
}

/// Loads the address and the length of the last line into two registers.
fn load_last(a: &mut Asm<'_>, pointer: &str, length: &str, scratch: &str) {
    a.load(pointer, START);
    a.load(scratch, LAST);
    a.add(pointer, scratch);
    a.load(length, LAST_LEN);
}

/// Prints the bytes the first two C argument registers name. The scratch offset moves past the
/// buffer first, because an output handler formats there.
fn print(a: &mut Asm<'_>, load: impl Fn(&mut Asm<'_>, &str, &str)) {
    let descriptor = a.arg(0);
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_sync");
    let (pointer, length) = (a.arg(0), a.arg(1));
    load(a, pointer, length);
    a.call("__rt_stdout_write");
}

/// Emits `__rt_exec(command, length, mode, output)`, which answers an owned `Mixed`: the last
/// line, null for `passthru()`, or false after a warning when no process could be started.
/// `output` is the borrowed cell of `$output`, read only when lines are collected.
fn emit_runner(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: exec ---");
    emitter.label_global("__rt_exec");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_exec");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [COMMAND, COMMAND_LEN, MODE, EXISTING].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.li(t0, 0);
    for slot in [ARRAY, PIPE, LAST, LAST_LEN, LINE, SCAN, ENDED] {
        a.store(t0, slot);
    }
    let descriptor = a.arg(0);
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_init");
    let owner = abi::tertiary_scratch_reg(a.e);
    a.area(owner, ARRAY);
    abi::emit_link_call_operand_custom_cleanup_at_stack(
        a.e,
        owner,
        "__rt_exec_release",
        "__rt_gc_operand_frame_owners",
        0,
    );

    a.note("-- the command as a C string --");
    let (source, count, room) = (a.arg(1), a.arg(2), a.arg(3));
    a.area(descriptor, BUFFER);
    a.load(source, COMMAND);
    a.load(count, COMMAND_LEN);
    a.li(room, 1);
    a.call("__rt_strbuf_append");
    a.area(descriptor, BUFFER);
    a.symbol(source, NUL.0);
    a.li(count, 1);
    a.li(room, 0);
    a.call("__rt_strbuf_append");
    a.load(descriptor, START);
    a.symbol(source, MODE_READ.0);
    a.e.bl_c(if web { "elephc_web_application_popen" } else { "popen" });
    a.store(ret, PIPE);
    a.load(t0, START);
    a.store(t0, WRITE);
    a.load(t0, MODE);
    a.bri(Cond::Ne, t0, EXEC_COLLECT_LINES, "array_ready");
    a.load(descriptor, EXISTING);
    a.call("__rt_exec_output");
    a.store(ret, ARRAY);
    a.label("array_ready");
    a.load(descriptor, PIPE);
    a.bri(Cond::Eq, descriptor, 0, "refused");
    a.e.bl_c("fileno");
    a.sign_extend(ret, 4);
    a.store(ret, FD);

    a.label("read");
    a.note("-- bytes before the last line are not needed again --");
    a.load(t0, LAST);
    a.bri(Cond::Eq, t0, 0, "room");
    a.load(descriptor, START);
    a.mov(source, descriptor);
    a.add(source, t0);
    a.load(count, WRITE);
    a.sub(count, source);
    a.e.bl_c("memmove");
    a.load(t0, LAST);
    for slot in [WRITE, LINE, SCAN] {
        a.load(t1, slot);
        a.sub(t1, t0);
        a.store(t1, slot);
    }
    a.li(t0, 0);
    a.store(t0, LAST);
    a.label("room");
    a.area(descriptor, BUFFER);
    a.li(source, CHUNK);
    a.call("__rt_strbuf_ensure");
    a.load(descriptor, FD);
    a.load(source, WRITE);
    a.li(count, CHUNK);
    a.e.bl_c("read");
    a.bri(Cond::Gt, ret, 0, "received");
    a.bri(Cond::Eq, ret, 0, "ended");
    load_errno(&mut a, t1);
    a.bri(Cond::Eq, t1, EINTR, "room");
    a.label("ended");
    a.li(t0, 1);
    a.store(t0, ENDED);
    a.note("-- text after the last newline is a line too --");
    a.load(t0, WRITE);
    a.load(t1, START);
    a.sub(t0, t1);
    a.load(t1, LINE);
    a.br(Cond::Eq, t0, t1, "close");
    a.jmp("line");

    a.label("received");
    a.load(t0, WRITE);
    a.add(t0, ret);
    a.store(t0, WRITE);
    a.load(t0, MODE);
    a.bri(Cond::Ne, t0, EXEC_RAW, "lines");
    print(&mut a, |a, pointer, length| {
        a.load(pointer, START);
        a.load(length, WRITE);
        a.sub(length, pointer);
    });
    a.load(t0, START);
    a.store(t0, WRITE);
    a.jmp("room");

    a.label("lines");
    a.load(descriptor, START);
    a.load(t0, SCAN);
    a.add(descriptor, t0);
    a.load(count, WRITE);
    a.sub(count, descriptor);
    a.bri(Cond::Eq, count, 0, "read");
    a.li(source, b'\n' as i64);
    a.e.bl_c("memchr");
    a.bri(Cond::Ne, ret, 0, "newline");
    a.load(t0, WRITE);
    a.load(t1, START);
    a.sub(t0, t1);
    a.store(t0, SCAN);
    a.jmp("read");
    a.label("newline");
    a.mov(t0, ret);
    a.addi(t0, 1);
    a.load(t1, START);
    a.sub(t0, t1);

    a.label("line");
    a.note("-- the line ends at this offset, its newline included --");
    a.load(t1, LINE);
    a.store(t1, LAST);
    a.store(t0, LINE);
    a.store(t0, SCAN);
    a.sub(t0, t1);
    a.store(t0, LAST_LEN);
    a.load(t0, MODE);
    a.bri(Cond::Eq, t0, EXEC_PRINT_LINES, "print");
    a.bri(Cond::Ne, t0, EXEC_COLLECT_LINES, "line_done");
    emit_strip(&mut a, "collect");
    emit_collect(&mut a);
    a.jmp("line_done");
    a.label("print");
    print(&mut a, |a, pointer, length| load_last(a, pointer, length, t2));
    if web {
        a.note("-- php flushes each line when nothing buffers it --");
        a.call("__rt_ob_level");
        a.bri(Cond::Ne, ret, 0, "line_done");
        a.call("__rt_flush");
    }
    a.label("line_done");
    a.load(t0, ENDED);
    a.bri(Cond::Eq, t0, 0, "lines");

    a.label("close");
    a.load(descriptor, PIPE);
    a.li(t0, 0);
    a.store(t0, PIPE);
    a.e.bl_c("pclose");
    a.sign_extend(ret, 4);
    a.note("-- WIFEXITED() gives the exit code; any other wait status stays as it is --");
    a.store(ret, STATUS);
    a.mov(t0, ret);
    a.keep_low(t0, 7);
    a.bri(Cond::Ne, t0, 0, "status");
    a.load(t0, STATUS);
    a.shr(t0, 8);
    a.keep_low(t0, 8);
    a.store(t0, STATUS);
    a.label("status");
    a.load(t0, MODE);
    a.bri(Cond::Eq, t0, EXEC_RAW, "nothing");
    emit_strip(&mut a, "answer");
    let [_, low, high] = a.boxed;
    load_last(&mut a, low, high, t2);
    box_value(&mut a, 1);
    a.jmp("publish");
    a.label("nothing");
    box_constant(&mut a, 8);
    a.jmp("publish");

    a.label("refused");
    a.li(t0, -1);
    a.store(t0, STATUS);
    a.load(t0, MODE);
    a.bri(Cond::Eq, t0, EXEC_PRINT_LINES, "refused_system");
    a.bri(Cond::Eq, t0, EXEC_RAW, "refused_passthru");
    send_symbol(&mut a, WARN_EXEC.0, WARN_EXEC.1.len());
    a.jmp("refused_command");
    a.label("refused_system");
    send_symbol(&mut a, WARN_SYSTEM.0, WARN_SYSTEM.1.len());
    a.jmp("refused_command");
    a.label("refused_passthru");
    send_symbol(&mut a, WARN_PASSTHRU.0, WARN_PASSTHRU.1.len());
    a.label("refused_command");
    send_slots(&mut a, COMMAND, COMMAND_LEN);
    send_symbol(&mut a, WARN_END.0, WARN_END.1.len());
    finish(&mut a);
    box_constant(&mut a, 3);

    a.label("publish");
    a.note("-- nothing below runs user code: hand the results over --");
    a.store(ret, EXISTING);
    a.load(t0, STATUS);
    abi::emit_store_reg_to_symbol(a.e, t0, EXEC_STATUS, 0);
    a.load(t0, ARRAY);
    abi::emit_store_reg_to_symbol(a.e, t0, EXEC_OUTPUT, 0);
    a.li(t0, 0);
    a.store(t0, ARRAY);
    a.load(t0, OPENED_AT);
    abi::emit_store_reg_to_symbol(a.e, t0, "_concat_off", 0);
    abi::emit_unlink_call_operand_owner_at_stack(a.e, 0);
    a.area(descriptor, ARRAY);
    a.call("__rt_exec_release");
    a.load(ret, EXISTING);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_exec_output(output)`, which answers the owned cell `$output` starts from: one that
/// shares the array the borrowed cell holds, which the first append separates, or one with an
/// empty array for any other value.
fn emit_output_array(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: exec_output ---");
    emitter.label_global("__rt_exec_output");
    abi::emit_frame_prologue(emitter, 32);
    let mut a = Asm::new(emitter, "__rt_exec_output");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let argument = a.arg(0);
    a.mov(ret, argument);
    a.bri(Cond::Eq, ret, 0, "new");
    a.call("__rt_mixed_unbox");
    let [tag, payload, _] = a.unboxed;
    a.mov(t0, tag);
    a.mov(t1, payload);
    a.bri(Cond::Eq, t0, 4, "payload");
    a.bri(Cond::Ne, t0, 5, "new");
    a.label("payload");
    a.bri(Cond::Eq, t1, 0, "new");
    a.li(t2, NULL_SENTINEL);
    a.br(Cond::Eq, t1, t2, "new");
    let [kind, low, high] = a.boxed;
    a.mov(low, t1);
    a.li(high, 0);
    a.mov(kind, t0);
    a.call("__rt_mixed_from_value");
    a.jmp("done");
    a.label("new");
    box_constant(&mut a, 8);
    a.store(ret, 8);
    a.load(argument, 8);
    a.call("__rt_mixed_cell_autovivify_array");
    a.load(ret, 8);
    a.label("done");
    abi::emit_frame_restore(a.e, 32);
    abi::emit_return(a.e);
}

/// Drops the white space `isspace()` knows from the end of the last line: a space and the
/// controls 9 to 13. `name` tells the emitted loops apart.
fn emit_strip(a: &mut Asm<'_>, name: &str) {
    let [t0, t1, t2, t3, ..] = a.t;
    let (next, drop, done) = (format!("{name}_strip"), format!("{name}_drop"), format!("{name}_stripped"));
    load_last(a, t0, t1, t2);
    a.label(&next);
    a.bri(Cond::Eq, t1, 0, &done);
    a.mov(t2, t1);
    a.subi(t2, 1);
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Eq, t3, b' ' as i64, &drop);
    a.bri(Cond::Lo, t3, 9, &done);
    a.bri(Cond::Hi, t3, 13, &done);
    a.label(&drop);
    a.mov(t1, t2);
    a.jmp(&next);
    a.label(&done);
    a.store(t1, LAST_LEN);
}

/// Appends the last line to `$output`. An array whose next key is taken keeps its elements:
/// php ignores that `add_next_index_stringl()` failed.
fn emit_collect(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.load(t0, ARRAY);
    a.load_word(t1, t0, 0);
    a.bri(Cond::Ne, t1, 5, "append");
    let table = a.arg(0);
    a.load_word(table, t0, 8);
    a.call("__rt_hash_try_next_index");
    let available = if a.e.target.arch == crate::codegen_support::platform::Arch::X86_64 { "rdx" } else { "x1" };
    a.bri(Cond::Eq, available, 0, "line_done");
    a.label("append");
    let [_, low, high] = a.boxed;
    load_last(a, low, high, t2);
    box_value(a, 1);
    let (cell, value) = (a.arg(0), a.arg(1));
    a.mov(value, ret);
    a.load(cell, ARRAY);
    a.call("__rt_mixed_array_append");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target emits the helpers, and the web build starts the command through the
    /// bridge's wrapper and flushes the response.
    #[test]
    fn exec_helpers_are_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for web in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emit_exec(&mut emitter, web);
                let assembly = emitter.output();
                for label in ["__rt_exec:", "__rt_exec_output:", "__rt_exec_release:"] {
                    assert!(assembly.contains(label), "{name}: {label}");
                }
                assert_eq!(assembly.contains("elephc_web_application_popen"), web, "{name}");
                assert_eq!(assembly.contains("__rt_flush"), web, "{name}");
            }
        }
    }

    /// The owned block lies between the scalar slots and the cleanup record, and the record
    /// starts at the stack pointer.
    #[test]
    fn frame_areas_do_not_overlap() {
        assert_eq!(BUFFER - STRBUF_SIZE, STATUS);
        assert_eq!(ARRAY - PIPE, 8);
        assert!(FRAME - 16 - abi::CALL_OPERAND_OWNER_RECORD_BYTES >= ARRAY);
        assert_eq!(FRAME % 16, 0);
    }
}
