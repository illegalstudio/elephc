//! Purpose: manage strings retained beyond a diagnostic or directive call.
//! Called from: last-error recording, time-limit updates and request teardown.
//! Key details: distinguish copied startup strings from transferred runtime pairs.

use crate::{abi, Emitter, portable::{Asm, Cond}};

pub const LAST_ERROR_WORDS: [&str; 6] = [
    "_rt_last_error_type",
    "_rt_last_error_message",
    "_rt_last_error_message_len",
    "_rt_last_error_file",
    "_rt_last_error_file_len",
    "_rt_last_error_line",
];

const CLEAR_FRAME: usize = 16;

/// Emits `__rt_error_clear_last`, which frees the copies and forgets the error.
pub fn emit_clear(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: error_clear_last ---");
    emitter.label_global("__rt_error_clear_last");
    abi::emit_frame_prologue(emitter, CLEAR_FRAME);
    let a = Asm::new(emitter, "__rt_error_clear_last");
    for symbol in ["_rt_last_error_message", "_rt_last_error_file"] {
        let block = a.ret;
        abi::emit_load_symbol_to_reg(a.e, block, symbol, 0);
        crate::buffers::owned_bytes::emit_release_safe(a.e, block);
    }
    for symbol in LAST_ERROR_WORDS {
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    abi::emit_frame_restore(a.e, CLEAR_FRAME);
    abi::emit_return(a.e);
}

/// Copies transient bytes into a persistent pointer and length pair.
pub fn copy_diagnostic(
    a: &mut Asm<'_, impl Emitter>, source: usize, length: usize, copy: usize, symbol: &str, symbol_len: &str,
) {
    let memcpy = a.e.extern_symbol("memcpy");
    let ret = a.ret;
    let [t0, ..] = a.t;
    a.note("-- keep an owned copy: the caller's bytes do not outlive the diagnostic --");
    a.load(ret, length);
    crate::frame_owners::emit_allocate_bytes_with_spare(
        a.e, crate::FrameOffset::new(copy),
    );
    let (destination, from, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(destination, ret);
    a.load(from, source);
    a.load(count, length);
    a.call(&memcpy);
    a.load(t0, copy);
    abi::emit_store_reg_to_symbol(a.e, t0, symbol, 0);
    a.load(t0, length);
    abi::emit_store_reg_to_symbol(a.e, t0, symbol_len, 0);
}

/// The runtime words of the time limit: the owned directive text and its length, the armed
/// seconds the fatal error reports, and the timer selection.
pub const TIME_LIMIT_WORDS: [&str; 4] =
    ["_time_limit_ptr", "_time_limit_len", "_time_limit_seconds", "_time_limit_mode"];

/// Process-wide hosted-extension callback, preserved across per-request timer resets.
pub const TIME_LIMIT_DEFER_HOOK: &str = "_time_limit_defer_hook";

/// Reserve all timer storage while keeping the callback outside request-reset words.
pub fn emit_time_limit_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for symbol in TIME_LIMIT_WORDS.into_iter().chain([TIME_LIMIT_DEFER_HOOK]) {
        out.push_str(&target.common(symbol, 8));
    }
}

pub const D_NEW: usize = 8;
pub const D_NEW_LEN: usize = 16;
pub const D_STARTUP: usize = 24;
pub const D_STARTUP_LEN: usize = 32;
pub const D_OLD: usize = 40;
pub const D_OLD_LEN: usize = 48;
pub const D_NEGATIVE: usize = 56;

/// Transfers the previous owned text to the caller, copying startup text on first use.
pub fn replace_time_limit(a: &mut Asm<'_, impl Emitter>) {
    let [pointer, length] = a.text;
    let t0 = a.t[0];
    a.note("-- the previous text: the owned copy changes hands, the startup text is copied --");
    abi::emit_load_symbol_to_reg(a.e, t0, TIME_LIMIT_WORDS[0], 0);
    a.bri(Cond::Eq, t0, 0, "startup");
    a.store(t0, D_OLD);
    abi::emit_load_symbol_to_reg(a.e, t0, TIME_LIMIT_WORDS[1], 0);
    a.store(t0, D_OLD_LEN);
    a.jmp("install");
    a.label("startup");
    a.load(pointer, D_STARTUP);
    a.load(length, D_STARTUP_LEN);
    a.call("__rt_str_persist");
    a.store(pointer, D_OLD);
    a.store(length, D_OLD_LEN);

    a.label("install");
    a.load(pointer, D_NEW);
    a.load(length, D_NEW_LEN);
    a.call("__rt_str_persist");
    abi::emit_store_reg_to_symbol(a.e, pointer, TIME_LIMIT_WORDS[0], 0);
    abi::emit_store_reg_to_symbol(a.e, length, TIME_LIMIT_WORDS[1], 0);
}

/// Frees the runtime directive text and clears both words.
pub fn clear_time_limit(a: &mut Asm<'_, impl Emitter>) {
    let block = a.ret;
    abi::emit_load_symbol_to_reg(a.e, block, TIME_LIMIT_WORDS[0], 0);
    crate::buffers::owned_bytes::emit_release_safe_result(a.e);
    abi::emit_store_zero_to_symbol(a.e, TIME_LIMIT_WORDS[0], 0);
    abi::emit_store_zero_to_symbol(a.e, TIME_LIMIT_WORDS[1], 0);
}

/// Writable highlight directives, stored as owned pointer and byte length.
pub const HIGHLIGHT_TEXTS: &str = "_highlight_texts";
const ROW_SHIFT: u32 = 4;

/// Returns storage for one pair per directive.
pub const fn highlight_bytes(count: usize) -> usize {
    count * (1 << ROW_SHIFT)
}

/// Borrows the active row, falling back to the startup table for an unset entry.
pub fn load_highlight(a: &mut Asm<'_, impl Emitter>, startup: &str) {
    let [t0, t1, ..] = a.t;
    let [pointer, length] = a.text;
    let index = a.arg(0);
    a.mov(t1, index);
    a.shl(t1, ROW_SHIFT);
    a.symbol(t0, HIGHLIGHT_TEXTS);
    a.add(t0, t1);
    a.load_word(pointer, t0, 0);
    a.bri(Cond::Ne, pointer, 0, "set");
    a.symbol(t0, startup);
    a.add(t0, t1);
    a.load_word(pointer, t0, 0);
    a.label("set");
    a.load_word(length, t0, 8);
}

/// Copies the replacement before releasing the old text, including for self-assignment.
pub fn replace_highlight(a: &mut Asm<'_, impl Emitter>, index: usize, value: usize, length: usize) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.note("-- an owned copy of the new text, one byte longer so its pointer is never zero --");
    a.load(ret, length);
    a.addi(ret, 1);
    crate::buffers::owned_bytes::emit_allocate(a.e);
    a.li(t1, 0);
    a.load(t2, value);
    a.load(t3, length);
    a.append_bytes(ret, t1, t2, t3, [t4, t5]);
    a.note("-- the row takes the copy; the text it held before is freed --");
    a.load(t0, index);
    a.shl(t0, ROW_SHIFT);
    a.symbol(t1, HIGHLIGHT_TEXTS);
    a.add(t1, t0);
    a.load_word(t2, t1, 0);
    a.store_word(ret, t1, 0);
    a.load(t3, length);
    a.store_word(t3, t1, 8);
    a.mov(ret, t2);
    crate::buffers::owned_bytes::emit_release_safe_result(a.e);
}

/// Clears each row before retiring its previous owner during request teardown.
pub fn clear_highlights(a: &mut Asm<'_, impl Emitter>, count: usize) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.li(t0, 0);
    a.store(t0, 8);
    a.label("next");
    a.load(t0, 8);
    a.bri(Cond::Hs, t0, count as i64, "done");
    a.shl(t0, ROW_SHIFT);
    a.symbol(t1, HIGHLIGHT_TEXTS);
    a.add(t1, t0);
    a.load_word(ret, t1, 0);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.store_word(t0, t1, 8);
    crate::buffers::owned_bytes::emit_release_safe_result(a.e);
    a.load(t0, 8);
    a.addi(t0, 1);
    a.store(t0, 8);
    a.jmp("next");
    a.label("done");
}
