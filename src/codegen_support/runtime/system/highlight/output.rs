//! Purpose:
//! Emits the output helpers of the highlighter: `zend_html_puts()`'s escaped byte writes, the
//! one-write `<pre><code ...>` and `<span ...>` tags, and the colour lookup and comparison.
//!
//! Called from:
//! - `__rt_highlight`'s render section (`super::render`) and the directive routines
//!   (`super::ini`).
//!
//! Key details:
//! - `__rt_highlight_puts(pointer, length)` writes each byte on its own, as `ZEND_PUTC` does,
//!   and `&lt;`, `&gt;`, `&amp;` and four spaces for a tab as one write each; every other byte,
//!   `\r` and control bytes included, passes through.
//! - `__rt_highlight_tag(tag, colour)` builds `<pre><code style="color: X">` (tag 0) or
//!   `<span style="color: X">` (tag 1) in a heap block and writes it once, as `zend_printf()`
//!   does; a cleanup record frees the block if an output callback throws.
//! - `__rt_highlight_colour(index)` borrows a directive's live text; `__rt_highlight_same(i, j)`
//!   answers 1 when two directives hold equal text.

use elephc_memoir::buffers::owned_bytes;
use super::{link_guard, text_len, unlink_guard, STARTUP_TEXTS, TEXTS_STORE};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// `__rt_highlight_puts`'s symbol.
pub(super) const PUTS: &str = "__rt_highlight_puts";
/// `__rt_highlight_tag`'s symbol.
pub(super) const TAG: &str = "__rt_highlight_tag";
/// `__rt_highlight_same`'s symbol.
pub(super) const SAME: &str = "__rt_highlight_same";
/// `__rt_highlight_colour`'s symbol.
pub(super) const COLOUR: &str = "__rt_highlight_colour";
/// The cleanup callback of `__rt_highlight_tag`.
const TAG_UNWIND: &str = "__rt_highlight_tag_unwind";

/// `__rt_highlight_tag`'s `<pre><code style="color: X">`.
pub(super) const TAG_PRE: i64 = 0;
/// `__rt_highlight_tag`'s `<span style="color: X">`.
pub(super) const TAG_SPAN: i64 = 1;

/// Emits the four helpers and the tag's cleanup callback.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_puts(emitter);
    emit_tag(emitter);
    emit_tag_unwind(emitter);
    emit_colour(emitter);
    emit_same(emitter);
}

// `__rt_highlight_puts` frame slots.
const PUTS_POINTER: usize = 8;
const PUTS_LENGTH: usize = 16;
const PUTS_INDEX: usize = 24;
const PUTS_BYTE: usize = 32;
const PUTS_FRAME: usize = 48;

/// Emits `__rt_highlight_puts(pointer, length)`: `zend_html_puts()`.
fn emit_puts(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: highlight_puts ---");
    emitter.label_global(PUTS);
    abi::emit_frame_prologue(emitter, PUTS_FRAME);
    let mut a = Asm::new(emitter, PUTS);
    let [t0, t1, t2, ..] = a.t;
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.store(pointer, PUTS_POINTER);
    a.store(length, PUTS_LENGTH);
    a.li(t0, 0);
    a.store(t0, PUTS_INDEX);
    a.label("next");
    a.load(t0, PUTS_INDEX);
    a.load(t1, PUTS_LENGTH);
    a.br(Cond::Hs, t0, t1, "done");
    a.load(t1, PUTS_POINTER);
    a.ldrb(t2, t1, t0);
    a.addi(t0, 1);
    a.store(t0, PUTS_INDEX);
    for (byte, symbol) in [
        (b'<', "_highlight_lt"),
        (b'>', "_highlight_gt"),
        (b'&', "_highlight_amp"),
        (b'\t', "_highlight_tab"),
    ] {
        let other = a.fresh("not_escaped");
        a.branch_const(Cond::Ne, t2, i64::from(byte), &other);
        super::write_symbol(&mut a, symbol);
        a.jmp("next");
        a.bind(&other);
    }
    a.note("-- any other byte is written on its own, as ZEND_PUTC writes it --");
    a.area(t0, PUTS_BYTE);
    a.li(t1, 0);
    a.strb(t2, t0, t1);
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.mov(pointer, t0);
    a.li(length, 1);
    a.call("__rt_stdout_write");
    a.jmp("next");
    a.label("done");
    abi::emit_frame_restore(a.e, PUTS_FRAME);
    abi::emit_return(a.e);
}

// `__rt_highlight_tag` frame slots.
const TAG_KIND: usize = 8;
const TAG_INDEX: usize = 16;
/// The heap block being written, or zero; the cleanup callback frees it.
const TAG_BLOCK: usize = 24;
const TAG_LENGTH: usize = 32;
const TAG_TEXT: usize = 40;
const TAG_TEXT_LEN: usize = 48;
const TAG_GUARD: usize = 112;
const TAG_FRAME: usize = 128;

/// Emits `__rt_highlight_tag(tag, colour)`: one `zend_printf()` of an opening tag.
fn emit_tag(emitter: &mut Emitter) {
    assert!(TAG_GUARD - 48 >= TAG_TEXT_LEN && TAG_FRAME - 16 >= TAG_GUARD);
    emitter.blank();
    emitter.comment("--- runtime: highlight_tag ---");
    emitter.label_global(TAG);
    abi::emit_frame_prologue(emitter, TAG_FRAME);
    let mut a = Asm::new(emitter, TAG);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let (kind, index) = (a.arg(0), a.arg(1));
    a.store(kind, TAG_KIND);
    a.store(index, TAG_INDEX);
    a.li(t0, 0);
    a.store(t0, TAG_BLOCK);
    link_guard(&mut a, TAG_GUARD, TAG_UNWIND);
    let argument = a.arg(0);
    a.load(argument, TAG_INDEX);
    a.call(COLOUR);
    let [text, text_len_reg] = a.text;
    a.store(text, TAG_TEXT);
    a.store(text_len_reg, TAG_TEXT_LEN);
    let (pre, span) = (text_len("_highlight_pre"), text_len("_highlight_span"));
    a.note("-- the block holds the opening, the colour and the closing quote and bracket --");
    a.load(t0, TAG_KIND);
    a.li(ret, pre as i64);
    a.bri(Cond::Eq, t0, TAG_PRE, "sized");
    a.li(ret, span as i64);
    a.label("sized");
    a.load(t0, TAG_TEXT_LEN);
    a.add(ret, t0);
    a.addi(ret, text_len("_highlight_tag_end") as u32);
    a.store(ret, TAG_LENGTH);
    owned_bytes::emit_allocate(a.e);
    a.store(ret, TAG_BLOCK);
    a.li(t1, 0);
    a.load(t0, TAG_KIND);
    a.bri(Cond::Ne, t0, TAG_PRE, "span");
    a.append_symbol(ret, t1, "_highlight_pre", pre, [t2, t3, t4]);
    a.jmp("colour");
    a.label("span");
    a.append_symbol(ret, t1, "_highlight_span", span, [t2, t3, t4]);
    a.label("colour");
    a.load(t2, TAG_TEXT);
    a.load(t3, TAG_TEXT_LEN);
    a.append_bytes(ret, t1, t2, t3, [t4, t5]);
    a.append_symbol(ret, t1, "_highlight_tag_end", text_len("_highlight_tag_end"), [t2, t3, t4]);
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.load(length, TAG_LENGTH);
    a.load(pointer, TAG_BLOCK);
    a.call("__rt_stdout_write");
    unlink_guard(&mut a, TAG_GUARD);
    a.load(ret, TAG_BLOCK);
    owned_bytes::emit_release(a.e, a.ret);
    abi::emit_frame_restore(a.e, TAG_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_highlight_tag_unwind(frame)`: frees the block of a tag whose write threw.
fn emit_tag_unwind(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: highlight_tag unwind cleanup ---");
    emitter.label_global(TAG_UNWIND);
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, TAG_UNWIND);
    let [t0, ..] = a.t;
    let ret = a.ret;
    let frame = a.arg(0);
    a.mov(t0, frame);
    a.subi(t0, TAG_BLOCK as u32);
    a.load_word(ret, t0, 0);
    owned_bytes::emit_release_safe_result(a.e);
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_highlight_colour(index)`: borrows a directive's live text into the string
/// result pair, the text the program set or else the startup one.
fn emit_colour(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: highlight_colour ---");
    emitter.label_global(COLOUR);
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, COLOUR);
    let [t0, t1, ..] = a.t;
    let [pointer, length] = a.text;
    let index = a.arg(0);
    a.mov(t1, index);
    a.shl(t1, 4);
    a.symbol(t0, TEXTS_STORE);
    a.add(t0, t1);
    a.load_word(pointer, t0, 0);
    a.bri(Cond::Ne, pointer, 0, "set");
    a.symbol(t0, STARTUP_TEXTS);
    a.add(t0, t1);
    a.load_word(pointer, t0, 0);
    a.label("set");
    a.load_word(length, t0, 8);
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

// `__rt_highlight_same` frame slots.
const SAME_RIGHT: usize = 8;
const SAME_TEXT: usize = 16;
const SAME_TEXT_LEN: usize = 24;
const SAME_FRAME: usize = 48;

/// Emits `__rt_highlight_same(left, right)`: 1 when the two directives hold equal text.
fn emit_same(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: highlight_same ---");
    emitter.label_global(SAME);
    abi::emit_frame_prologue(emitter, SAME_FRAME);
    let mut a = Asm::new(emitter, SAME);
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    let (left, right) = (a.arg(0), a.arg(1));
    a.br(Cond::Eq, left, right, "equal");
    a.store(right, SAME_RIGHT);
    a.call(COLOUR);
    let [text, length] = a.text;
    a.store(text, SAME_TEXT);
    a.store(length, SAME_TEXT_LEN);
    let argument = a.arg(0);
    a.load(argument, SAME_RIGHT);
    a.call(COLOUR);
    a.mov(t0, text);
    a.mov(t1, length);
    a.load(t2, SAME_TEXT_LEN);
    a.br(Cond::Ne, t1, t2, "different");
    a.load(t2, SAME_TEXT);
    a.li(t3, 0);
    a.label("byte");
    a.br(Cond::Hs, t3, t1, "equal");
    let [_, _, _, _, t4, t5] = a.t;
    a.ldrb(t4, t0, t3);
    a.ldrb(t5, t2, t3);
    a.br(Cond::Ne, t4, t5, "different");
    a.addi(t3, 1);
    a.jmp("byte");
    a.label("equal");
    a.li(ret, 1);
    a.jmp("return");
    a.label("different");
    a.li(ret, 0);
    a.label("return");
    abi::emit_frame_restore(a.e, SAME_FRAME);
    abi::emit_return(a.e);
}
