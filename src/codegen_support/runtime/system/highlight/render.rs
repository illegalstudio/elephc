//! Purpose:
//! Emits the render section of `__rt_highlight`: php-src's `zend_highlight()` loop over the
//! scan, which wraps the source in `<pre><code>` and opens a coloured `<span>` whenever a
//! token's colour differs from the open one.
//!
//! Called from:
//! - `super::entry` once the scan is in the frame, for the three highlighting builtins.
//!
//! Key details:
//! - The colour of the open span starts as `highlight.html`, which needs no span; whitespace
//!   is written without a colour change, and a heredoc's end takes the keyword colour.
//! - A token's scanner warnings are raised before its colour change, after the previous token
//!   was written, as php's scanner raises them while it reads that token.
//! - The section ends by jumping to the entry's `rendered` label.

use super::output::{PUTS, SAME, TAG, TAG_PRE, TAG_SPAN};
use super::{
    raise_warnings, store_token_end, token_address, write_symbol, END, KIND_END_HEREDOC,
    KIND_HTML, KIND_KEYWORD, KIND_WHITESPACE, LAST, NEXT, SOURCE, TOKEN, TOKENS,
};
use crate::codegen_support::runtime::portable::{Asm, Cond};

/// Emits the section, from the entry's `render` label.
pub(super) fn emit(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.label("render");
    a.note("-- <pre><code style=\"color: <highlight.html>\">, one write --");
    tag(a, TAG_PRE, KIND_HTML);
    a.li(t0, KIND_HTML);
    a.store(t0, LAST);

    a.label("render_next");
    a.load(t0, TOKEN);
    a.load(t1, TOKENS);
    a.br(Cond::Hs, t0, t1, "render_done");
    token_address(a, t0, t1);
    store_token_end(a, t0, t1, t2);
    raise_warnings(a);
    token_address(a, t0, t1);
    a.load_word(t1, t0, 24);
    a.bri(Cond::Eq, t1, KIND_WHITESPACE, "render_text");
    a.bri(Cond::Ne, t1, KIND_END_HEREDOC, "render_coloured");
    a.li(t1, KIND_KEYWORD);
    a.label("render_coloured");
    a.store(t1, NEXT);
    same(a, LAST, Some(NEXT), None);
    a.bri(Cond::Ne, ret, 0, "render_text");
    a.note("-- a colour change closes the open span, then opens the new one --");
    same(a, LAST, None, Some(KIND_HTML));
    a.bri(Cond::Ne, ret, 0, "render_opened");
    write_symbol(a, "_highlight_span_close");
    a.label("render_opened");
    a.load(t0, NEXT);
    a.store(t0, LAST);
    same(a, LAST, None, Some(KIND_HTML));
    a.bri(Cond::Ne, ret, 0, "render_text");
    let (kind, colour) = (a.arg(0), a.arg(1));
    a.load(colour, LAST);
    a.li(kind, TAG_SPAN);
    a.call(TAG);

    a.label("render_text");
    token_address(a, t0, t1);
    a.load_word(t1, t0, 8);
    a.load(t2, SOURCE);
    a.add(t2, t1);
    a.load_word(t1, t0, 16);
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.mov(length, t1);
    a.mov(pointer, t2);
    a.call(PUTS);
    a.load(t0, TOKEN);
    a.addi(t0, 1);
    a.store(t0, TOKEN);
    a.jmp("render_next");

    a.label("render_done");
    a.note("-- the warnings of the last token's tail, then the closing tags --");
    a.li(t0, -1);
    a.store(t0, END);
    raise_warnings(a);
    same(a, LAST, None, Some(KIND_HTML));
    a.bri(Cond::Ne, ret, 0, "render_closed");
    write_symbol(a, "_highlight_span_close");
    a.label("render_closed");
    write_symbol(a, "_highlight_close");
    a.jmp("rendered");
}

/// Writes an opening tag with the colour of directive `colour` (`__rt_highlight_tag`).
fn tag(a: &mut Asm<'_>, tag: i64, colour: i64) {
    let (kind, index) = (a.arg(0), a.arg(1));
    a.li(kind, tag);
    a.li(index, colour);
    a.call(TAG);
}

/// Calls `__rt_highlight_same` with the colour in the `left` slot and either the colour in
/// the `right` slot or the constant `fixed`; the answer is in the integer result register.
fn same(a: &mut Asm<'_>, left: usize, right: Option<usize>, fixed: Option<i64>) {
    let (first, second) = (a.arg(0), a.arg(1));
    match (right, fixed) {
        (Some(slot), None) => a.load(second, slot),
        (None, Some(value)) => a.li(second, value),
        _ => unreachable!("one right operand"),
    }
    a.load(first, left);
    a.call(SAME);
}
