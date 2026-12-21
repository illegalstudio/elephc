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
