//! Purpose:
//! Emits the `__rt_nl2br` runtime helper for the PHP `nl2br` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - Written once for both architectures on `crate::codegen_support::runtime::portable`.
//! - Takes the subject in the string result registers and `$use_xhtml` in the register after
//!   them (`x3` / `rdi`), and returns the result in the string result registers.
//! - Like php-src, a break goes before each `\n`, `\r`, `\r\n` and `\n\r`: a pair of
//!   different newline bytes is one line end.
//! - The worst-case `7 * len` expansion (an all-newline input becomes `<br />\n` per byte) is
//!   reserved through `__rt_concat_reserve` before the first store, so long inputs fall back to
//!   heap storage instead of running off the end of the 64 KiB concat scratch buffer.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

const SOURCE: usize = 8;
const SOURCE_LEN: usize = 16;
const XHTML: usize = 24;
const OUT: usize = 32;
const FRAME: usize = 48;

/// The longest subject whose `7 * len` result size cannot wrap.
const LONGEST: i64 = 1 << 60;

/// Emits `__rt_nl2br` for the active target.
///
/// The result is concat scratch while it fits and owned heap storage otherwise;
/// `__rt_concat_publish` advances `_concat_off` only for the former. Clobbers every
/// caller-saved register, because the reservation can reach `__rt_heap_alloc`.
pub fn emit_nl2br(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: nl2br ---");
    emitter.label_global("__rt_nl2br");
    abi::emit_frame_prologue(emitter, FRAME);
    let xhtml = match emitter.target.arch {
        Arch::AArch64 => "x3",
        Arch::X86_64 => "rdi",
    };
    let mut a = Asm::new(emitter, "__rt_nl2br");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let [text, text_len] = a.text;
    a.store(text, SOURCE);
    a.store(text_len, SOURCE_LEN);
    a.store(xhtml, XHTML);

    a.note("-- reserve the worst-case seven bytes per input byte before writing anything --");
    a.load(t0, SOURCE_LEN);
    a.li(t1, LONGEST);
    a.br(Cond::Hi, t0, t1, "overflow");
    a.mov(ret, t0);
    a.shl(ret, 3);
    a.sub(ret, t0);
    a.call("__rt_concat_reserve");
    a.store(ret, OUT);
    a.load(t0, SOURCE);
    a.load(t3, OUT);
    a.li(t1, 0);
    a.li(t4, 0);

    a.label("loop");
    a.load(t5, SOURCE_LEN);
    a.br(Cond::Hs, t1, t5, "done");
    a.ldrb(t2, t0, t1);
    a.addi(t1, 1);
    a.bri(Cond::Eq, t2, i64::from(b'\n'), "break");
    a.bri(Cond::Ne, t2, i64::from(b'\r'), "copy");

    a.label("break");
    a.note("-- the tag, closed XHTML's way unless $use_xhtml is false --");
    put(&mut a, b"<br");
    a.load(t5, XHTML);
    a.bri(Cond::Eq, t5, 0, "close");
    put(&mut a, b" /");
    a.label("close");
    put(&mut a, b">");

    a.note("-- the newline, and the other half of a pair --");
    a.strb(t2, t3, t4);
    a.addi(t4, 1);
    a.load(t5, SOURCE_LEN);
    a.br(Cond::Hs, t1, t5, "done");
    a.ldrb(t5, t0, t1);
    a.add(t5, t2);
    a.bri(Cond::Ne, t5, i64::from(b'\n' + b'\r'), "loop");
    a.ldrb(t2, t0, t1);
    a.addi(t1, 1);
    a.label("copy");
    a.strb(t2, t3, t4);
    a.addi(t4, 1);
    a.jmp("loop");

    a.label("done");
    a.load(text, OUT);
    a.mov(text_len, t4);
    a.call("__rt_concat_publish");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);

    a.note("-- impossible result size: report the shared allocation-overflow fatal error --");
    a.label("overflow");
    abi::emit_jump(a.e, "__rt_alloc_overflow");
}

/// Appends literal bytes at the output cursor; the last temporary is scratch.
fn put(a: &mut Asm<'_>, bytes: &[u8]) {
    let [_, _, _, t3, t4, t5] = a.t;
    for byte in bytes {
        a.li(t5, i64::from(*byte));
        a.strb(t5, t3, t4);
        a.addi(t4, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets reserve, publish and keep the overflow trampoline.
    #[test]
    fn nl2br_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_nl2br(&mut emitter);
            let assembly = emitter.output();
            for symbol in ["__rt_nl2br:", "__rt_concat_reserve", "__rt_concat_publish", "__rt_alloc_overflow"] {
                assert!(assembly.contains(symbol), "{name}: {symbol}");
            }
        }
    }
}
