//! Purpose:
//! Emits php_verror's html_errors escaping of an internal function's message, applied once
//! where the message is produced so `error_get_last()`, a user error handler, the log line
//! and the display copy all see the same escaped text, as in php-src.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//! - The `diagnostics.error_docref_escape` EIR runtime call (prelude warnings and notices)
//!   reaches `__rt_error_docref_escape`; `__rt_diag_warning` calls
//!   `__rt_warning_docref_escape` once a runtime diagnostic is complete.
//! - `__rt_php_error_emit` shares the escape loop for its `E_ERROR`/`E_PARSE` display copy.
//!
//! Key details:
//! - Only messages with php_error_docref's `name(` shape (identifier characters, `:` and `\`
//!   before the first `(`) are escaped; engine warnings and trigger_error() text stay raw.
//! - php's `escape_html`: `&`, `"`, `<` and `>` become entities (never `'`), and an ill-formed
//!   UTF-8 sequence becomes one U+FFFD (the ENT_SUBSTITUTE retry): like `php_next_utf8_char`'s
//!   MB_FAILURE it covers the lead byte and the non-lead bytes after it, up to the sequence
//!   length, and a stray byte alone. The result is at most six times the input.
//! - `__rt_error_docref_escape` always answers a copy in `__rt_concat_reserve` storage, like
//!   the unary string builtins, so the EIR result is releasable (scratch is skipped, a heap
//!   spill is freed); the warning variant rebuilds the dispatcher's own malloc buffer.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::warning_dispatch::{
    WARNING_BUFFER_SLOT, WARNING_LENGTH_SLOT, WARNING_PREFIX_SLOT,
};
use crate::codegen_support::{abi, emit::Emitter};

/// Well-formed UTF-8 lead bytes: `(lead low, lead high, sequence length, second-byte low,
/// second-byte high)`, the table php's `get_next_char` enforces (no overlongs, no surrogates,
/// nothing past U+10FFFF). Every continuation byte after the second is `80..BF`.
const UTF8_CLASSES: [(u8, u8, u32, u8, u8); 8] = [
    (0xC2, 0xDF, 2, 0x80, 0xBF),
    (0xE0, 0xE0, 3, 0xA0, 0xBF),
    (0xE1, 0xEC, 3, 0x80, 0xBF),
    (0xED, 0xED, 3, 0x80, 0x9F),
    (0xEE, 0xEF, 3, 0x80, 0xBF),
    (0xF0, 0xF0, 4, 0x90, 0xBF),
    (0xF1, 0xF3, 4, 0x80, 0xBF),
    (0xF4, 0xF4, 4, 0x80, 0x8F),
];

/// Emits both docref escaping helpers.
pub(crate) fn emit_error_docref(emitter: &mut Emitter) {
    emit_string_escape(emitter);
    emit_warning_escape(emitter);
}

/// Branches to the helper-local label `yes` when the `t4` bytes at `t2` start like
/// php_error_docref's `name(` and to `no` otherwise. Clobbers `t3` and `t5`.
pub(super) fn docref_shape(a: &mut Asm<'_>, yes: &str, no: &str) {
    let [_, _, t2, t3, t4, t5] = a.t;
    a.note("-- php_verror escapes an internal function's message: it starts `name(` --");
    a.li(t3, 0);
    a.label("docref_scan");
    a.br(Cond::Hs, t3, t4, no);
    a.ldrb(t5, t2, t3);
    a.addi(t3, 1);
    a.bri(Cond::Ne, t5, i64::from(b'('), "docref_ident");
    a.bri(Cond::Ne, t3, 1, yes);
    a.jmp(no);
    a.label("docref_ident");
    for (low, high) in [(b'a', b'z'), (b'A', b'Z'), (b'0', b'9')] {
        let next = a.fresh("docref_range");
        a.branch_const(Cond::Lo, t5, i64::from(low), &next);
        a.bri(Cond::Ls, t5, i64::from(high), "docref_scan");
        a.bind(&next);
    }
    for byte in [b'_', b':', b'\\'] {
        a.bri(Cond::Eq, t5, i64::from(byte), "docref_scan");
    }
    a.jmp(no);
}

/// Escapes source bytes `t2[t3..t4]` into `t0` at offset `t1` like php's `escape_html` (one
/// U+FFFD per ill-formed sequence, as `php_next_utf8_char` consumes it), then
/// jumps to the helper-local label `done` with `t1` past the last written byte. The
/// destination needs six bytes per source byte. Clobbers `t3` and `t5`.
pub(super) fn html_escape(a: &mut Asm<'_>, done: &str) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.note("-- php's escape_html: & \" < > become entities (never '), and each byte that does --");
    a.note("-- not start a valid UTF-8 sequence becomes U+FFFD (the ENT_SUBSTITUTE retry) --");
    a.label("escape_loop");
    a.br(Cond::Hs, t3, t4, done);
    a.ldrb(t5, t2, t3);
    a.bri(Cond::Hs, t5, 0x80, "escape_multibyte");
    a.addi(t3, 1);
    for (byte, entity) in [(b'&', "&amp;"), (b'"', "&quot;"), (b'<', "&lt;"), (b'>', "&gt;")] {
        let next = a.fresh("not_entity");
        a.branch_const(Cond::Ne, t5, i64::from(byte), &next);
        for character in entity.bytes() {
            a.li(t5, i64::from(character));
            a.strb(t5, t0, t1);
            a.addi(t1, 1);
        }
        a.jmp("escape_loop");
        a.bind(&next);
    }
    a.strb(t5, t0, t1);
    a.addi(t1, 1);
    a.jmp("escape_loop");
    a.label("escape_multibyte");
    a.note("-- classify the lead byte: sequence length and the allowed second-byte range --");
    let mut classes = Vec::new();
    for (lead_low, lead_high, length, second_low, second_high) in UTF8_CLASSES {
        let next = a.fresh("utf8_class");
        let class = a.fresh("utf8_sequence");
        a.branch_const(Cond::Lo, t5, i64::from(lead_low), &next);
        a.branch_const(Cond::Ls, t5, i64::from(lead_high), &class);
        a.bind(&next);
        classes.push((class, length, second_low, second_high));
    }
    a.jmp("utf8_invalid");
    for (class, length, second_low, second_high) in classes {
        a.bind(&class);
        let short = a.fresh("utf8_short");
        let bad = a.fresh("utf8_bad");
        a.addi(t3, length - 1);
        a.branch(Cond::Hs, t3, t4, &short);
        a.subi(t3, length - 1);
        for offset in 1..length {
            let (low, high) = if offset == 1 { (second_low, second_high) } else { (0x80, 0xBF) };
            a.addi(t3, offset);
            a.ldrb(t5, t2, t3);
            a.subi(t3, offset);
            a.branch_const(Cond::Lo, t5, i64::from(low), &bad);
            a.branch_const(Cond::Hi, t5, i64::from(high), &bad);
        }
        for _ in 0..length {
            a.ldrb(t5, t2, t3);
            a.strb(t5, t0, t1);
            a.addi(t1, 1);
            a.addi(t3, 1);
        }
        a.jmp("escape_loop");
        a.bind(&short);
        a.subi(t3, length - 1);
        a.bind(&bad);
        a.note("-- php's MB_FAILURE: one U+FFFD for the lead and the non-lead bytes after it --");
        replacement(a);
        a.addi(t3, 1);
        for _ in 1..length {
            let next = a.fresh("utf8_not_lead");
            a.br(Cond::Hs, t3, t4, "escape_loop");
            a.ldrb(t5, t2, t3);
            a.bri(Cond::Lo, t5, 0x80, "escape_loop");
            a.branch_const(Cond::Lo, t5, 0xC2, &next);
            a.bri(Cond::Ls, t5, 0xF4, "escape_loop");
            a.bind(&next);
            a.addi(t3, 1);
        }
        a.jmp("escape_loop");
    }
    a.label("utf8_invalid");
    replacement(a);
    a.addi(t3, 1);
    a.jmp("escape_loop");
}

/// Appends U+FFFD (`EF BF BD`) at `t0 + t1`, advancing `t1`. Clobbers `t5`.
fn replacement(a: &mut Asm<'_>) {
    let [t0, t1, _, _, _, t5] = a.t;
    for byte in [0xEF_i64, 0xBF, 0xBD] {
        a.li(t5, byte);
        a.strb(t5, t0, t1);
        a.addi(t1, 1);
    }
}

/// Emits `__rt_error_docref_escape(string) -> string`: under html_errors, an internal
/// function's message comes back escaped; any other message comes back as a copy. Either way
/// the result is fresh `__rt_concat_reserve` storage, concat scratch or, when that is full, an
/// owned heap block the caller releases, never the input itself (which stays its owner's).
fn emit_string_escape(emitter: &mut Emitter) {
    let memcpy = emitter.target.extern_symbol("memcpy");
    emitter.blank();
    emitter.comment("--- runtime: error_docref_escape (php_verror's html_errors escaping) ---");
    emitter.label_global("__rt_error_docref_escape");
    abi::emit_frame_prologue(emitter, 48);
    let mut a = Asm::new(emitter, "__rt_error_docref_escape");
    let [t0, t1, t2, t3, t4, _] = a.t;
    let [pointer, length] = a.text;
    let ret = a.ret;
    a.store(pointer, 8);
    a.store(length, 16);
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_html_errors", 0);
    a.bri(Cond::Eq, t0, 0, "unchanged");
    a.load(t2, 8);
    a.load(t4, 16);
    docref_shape(&mut a, "escape", "unchanged");
    a.label("escape");
    a.note("-- reserve the worst case: six bytes per message byte --");
    a.load(ret, 16);
    a.mov(t0, ret);
    a.shl(t0, 1);
    a.shl(ret, 2);
    a.add(ret, t0);
    a.call("__rt_concat_reserve");
    a.store(ret, 24);
    a.mov(t0, ret);
    a.li(t1, 0);
    a.load(t2, 8);
    a.li(t3, 0);
    a.load(t4, 16);
    html_escape(&mut a, "escaped");
    a.label("escaped");
    a.load(pointer, 24);
    a.mov(length, t1);
    a.call("__rt_concat_publish");
    a.jmp("done");
    a.label("unchanged");
    a.note("-- an unchanged message is copied too, so every result has one ownership shape --");
    a.load(ret, 16);
    a.call("__rt_concat_reserve");
    a.store(ret, 24);
    let (destination, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(destination, ret);
    a.load(source, 8);
    a.load(count, 16);
    a.call(&memcpy);
    a.load(pointer, 24);
    a.load(length, 16);
    a.call("__rt_concat_publish");
    a.label("done");
    abi::emit_frame_restore(a.e, 48);
    abi::emit_return(a.e);
}

/// Emits `__rt_warning_docref_escape(frame)`: under html_errors, rebuilds the completed
/// `__rt_diag_warning` buffer (whose frame base is `frame`) with the message escaped between
/// the level prefix and the recorded message end, keeping both ends raw, and moves
/// `_rt_diag_warning_message_len` along. An allocation failure leaves the message raw.
fn emit_warning_escape(emitter: &mut Emitter) {
    let malloc = emitter.target.extern_symbol("malloc");
    let free = emitter.target.extern_symbol("free");
    let memcpy = emitter.target.extern_symbol("memcpy");
    const S_FRAME: usize = 8;
    const S_END: usize = 16;
    const S_NEW: usize = 24;
    const S_NEW_END: usize = 32;
    const S_BUF: usize = 40;
    const S_LEN: usize = 48;
    const S_PREFIX: usize = 56;
    emitter.blank();
    emitter.comment("--- runtime: warning_docref_escape (escape a buffered runtime warning) ---");
    emitter.label_global("__rt_warning_docref_escape");
    abi::emit_frame_prologue(emitter, 80);
    let mut a = Asm::new(emitter, "__rt_warning_docref_escape");
    let [t0, t1, t2, t3, t4, _] = a.t;
    let (first, second, third) = (a.arg(0), a.arg(1), a.arg(2));
    a.store(first, S_FRAME);
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_html_errors", 0);
    a.bri(Cond::Eq, t0, 0, "done");
    a.load(t0, S_FRAME);
    a.load_word(t2, t0, WARNING_BUFFER_SLOT);
    a.store(t2, S_BUF);
    a.load_word(t4, t0, WARNING_LENGTH_SLOT);
    a.store(t4, S_LEN);
    a.load_word(t3, t0, WARNING_PREFIX_SLOT);
    a.store(t3, S_PREFIX);
    a.note("-- the message ends where a producer recorded it, before any location suffix --");
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_diag_warning_message_len", 0);
    a.bri(Cond::Eq, t1, 0, "end_ready");
    a.mov(t4, t1);
    a.label("end_ready");
    a.br(Cond::Lo, t4, t3, "done");
    a.store(t4, S_END);
    a.add(t2, t3);
    a.sub(t4, t3);
    docref_shape(&mut a, "escape", "done");
    a.label("escape");
    a.note("-- the new buffer: the raw ends plus at most six bytes per message byte --");
    a.load(t4, S_END);
    a.load(t3, S_PREFIX);
    a.sub(t4, t3);
    a.mov(t0, t4);
    a.shl(t0, 2);
    a.add(t4, t0);
    a.load(t0, S_LEN);
    a.add(t4, t0);
    a.mov(first, t4);
    a.call(&malloc);
    let ret = a.ret;
    a.bri(Cond::Eq, ret, 0, "done");
    a.store(ret, S_NEW);
    a.mov(first, ret);
    a.load(second, S_BUF);
    a.load(third, S_PREFIX);
    a.call(&memcpy);
    a.load(t0, S_NEW);
    a.load(t1, S_PREFIX);
    a.load(t2, S_BUF);
    a.load(t3, S_PREFIX);
    a.load(t4, S_END);
    html_escape(&mut a, "escaped");
    a.label("escaped");
    a.store(t1, S_NEW_END);
    a.note("-- copy the raw tail after the message, then retire the old buffer --");
    a.load(first, S_NEW);
    a.add(first, t1);
    a.load(second, S_BUF);
    a.load(t2, S_END);
    a.add(second, t2);
    a.load(third, S_LEN);
    a.sub(third, t2);
    a.call(&memcpy);
    a.load(first, S_BUF);
    a.call(&free);
    a.load(t0, S_FRAME);
    a.load(t1, S_NEW);
    a.store_word(t1, t0, WARNING_BUFFER_SLOT);
    a.load(t2, S_NEW_END);
    a.load(t3, S_LEN);
    a.load(t4, S_END);
    a.sub(t3, t4);
    a.add(t3, t2);
    a.store_word(t3, t0, WARNING_LENGTH_SLOT);
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_diag_warning_message_len", 0);
    a.bri(Cond::Eq, t1, 0, "done");
    abi::emit_store_reg_to_symbol(a.e, t2, "_rt_diag_warning_message_len", 0);
    a.label("done");
    abi::emit_frame_restore(a.e, 80);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Arch, Platform, Target};

    /// Both helpers are emitted as global routines on every supported target, and only the
    /// string variant goes through concat scratch.
    #[test]
    fn docref_escape_helpers_emit_for_every_supported_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_error_docref(&mut emitter);
            let asm = emitter.output();
            for symbol in ["__rt_error_docref_escape:", "__rt_warning_docref_escape:"] {
                assert!(asm.contains(symbol), "{target:?} lacks {symbol}");
            }
            let warning = &asm[asm.find("__rt_warning_docref_escape:").unwrap()..];
            assert!(!warning.contains("__rt_concat_reserve"), "{target:?}");
            assert!(asm.contains("__rt_concat_publish"), "{target:?}");
        }
    }
}
