//! Purpose:
//! Emits the strip section of `__rt_highlight`: php-src's `zend_strip()` loop over the scan,
//! behind `php_strip_whitespace()`.
//!
//! Called from:
//! - `super::entry` once the scan is in the frame, for `php_strip_whitespace()`.
//!
//! Key details:
//! - A whitespace token writes one space unless the previous write was one; comments are
//!   dropped without resetting that; a heredoc's end writes the token after it too unless that
//!   one is whitespace, then a newline, and counts as a space; every other token is written
//!   as it is, one write per token.
//! - A token's scanner warnings are raised before it is written, as for the render.
//! - The section ends by jumping to the entry's `rendered` label.

use super::{
    raise_warnings, store_token_end, token_address, write_symbol, write_token, END, KIND_COMMENT,
    KIND_END_HEREDOC, KIND_WHITESPACE, PREV_SPACE, TOKEN, TOKENS,
};
use crate::codegen_support::runtime::portable::{Asm, Cond};

/// Emits the section, from the entry's `strip` label.
pub(super) fn emit(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    a.label("strip");
    a.li(t0, 0);
    a.store(t0, PREV_SPACE);

    a.label("strip_next");
    a.load(t0, TOKEN);
    a.load(t1, TOKENS);
    a.br(Cond::Hs, t0, t1, "strip_done");
    token_address(a, t0, t1);
    store_token_end(a, t0, t1, t2);
    raise_warnings(a);
    token_address(a, t0, t1);
    a.load_word(t1, t0, 24);
    a.bri(Cond::Eq, t1, KIND_COMMENT, "strip_skip");
    a.bri(Cond::Eq, t1, KIND_END_HEREDOC, "strip_heredoc");
    a.bri(Cond::Ne, t1, KIND_WHITESPACE, "strip_token");
    a.note("-- whitespace: one space, unless the last write was one --");
    a.load(t0, PREV_SPACE);
    a.bri(Cond::Ne, t0, 0, "strip_skip");
    write_symbol(a, "_highlight_space");
    a.li(t0, 1);
    a.store(t0, PREV_SPACE);
    a.jmp("strip_skip");

    a.label("strip_heredoc");
    a.note("-- the heredoc's end, the byte after it unless whitespace, then a newline --");
    write_token(a);
    a.load(t0, TOKEN);
    a.addi(t0, 1);
    a.store(t0, TOKEN);
    a.load(t1, TOKENS);
    a.br(Cond::Hs, t0, t1, "strip_heredoc_end");
    token_address(a, t0, t1);
    store_token_end(a, t0, t1, t2);
    raise_warnings(a);
    token_address(a, t0, t1);
    a.load_word(t1, t0, 24);
    a.bri(Cond::Eq, t1, KIND_WHITESPACE, "strip_heredoc_end");
    write_token(a);
    a.label("strip_heredoc_end");
    write_symbol(a, "_highlight_newline");
    a.li(t0, 1);
    a.store(t0, PREV_SPACE);
    a.jmp("strip_skip");

    a.label("strip_token");
    write_token(a);
    a.li(t0, 0);
    a.store(t0, PREV_SPACE);
    a.label("strip_skip");
    a.load(t0, TOKEN);
    a.addi(t0, 1);
    a.store(t0, TOKEN);
    a.jmp("strip_next");

    a.label("strip_done");
    a.li(t0, -1);
    a.store(t0, END);
    raise_warnings(a);
    a.jmp("rendered");
}
