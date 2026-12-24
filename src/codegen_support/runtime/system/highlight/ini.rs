//! Purpose:
//! Emits the live store of the `highlight.*` directives: `__rt_ini_highlight_get`,
//! `__rt_ini_highlight_set` and `__rt_highlight_release`.
//!
//! Called from:
//! - The lowering of the internal `__elephc_ini_highlight_get` / `_set` builtins, which the
//!   shared ini prelude's `ini_get()`, `ini_set()` and `ini_get_all()` wrappers call.
//! - The request ends of the main, web and application lifecycles (`__rt_highlight_release`).
//!
//! Key details:
//! - php-src registers the directives with no handler, so a set always succeeds and stores
//!   the text as it is, the empty text included. Each set text is an owned heap block of its
//!   length plus one byte, so its pointer is never zero; a zero pointer means "never set".
//! - Both routines answer a fresh copy (`__rt_str_persist`) in the string result pair: the
//!   current text, and for a set the text it replaced.

use elephc_memoir::persistent_text;
use super::output::COLOUR;
use crate::codegen_support::runtime::portable::Asm;
use crate::codegen_support::{abi, emit::Emitter};

/// `__rt_ini_highlight_get`'s symbol.
pub(crate) const GET: &str = "__rt_ini_highlight_get";
/// `__rt_ini_highlight_set`'s symbol.
pub(crate) const SET: &str = "__rt_ini_highlight_set";
/// `__rt_highlight_release`'s symbol.
pub(crate) const RELEASE: &str = "__rt_highlight_release";

// `__rt_ini_highlight_set` frame slots.
const INDEX: usize = 8;
const VALUE: usize = 16;
const VALUE_LEN: usize = 24;
const PREVIOUS: usize = 32;
const PREVIOUS_LEN: usize = 40;
const FRAME: usize = 64;

/// Emits the three routines.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_get(emitter);
    emit_set(emitter);
    emit_release(emitter);
}

/// Emits `__rt_ini_highlight_get(index)`: a fresh copy of the directive's live text.
fn emit_get(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ini_highlight_get ---");
    emitter.label_global(GET);
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, GET);
    a.call(COLOUR);
    a.call("__rt_str_persist");
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_ini_highlight_set(index, pointer, length)`: stores an owned copy of the text and
/// answers a fresh copy of the one it replaced.
fn emit_set(emitter: &mut Emitter) {
    assert!(FRAME - 16 >= PREVIOUS_LEN);
    emitter.blank();
    emitter.comment("--- runtime: ini_highlight_set ---");
    emitter.label_global(SET);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, SET);
    let t0 = a.t[0];
    for (index, slot) in [INDEX, VALUE, VALUE_LEN].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.note("-- the text it replaces, copied before the store changes --");
    let index = a.arg(0);
    a.load(index, INDEX);
    a.call(COLOUR);
    a.call("__rt_str_persist");
    let [pointer, length] = a.text;
    a.mov(t0, pointer);
    a.store(t0, PREVIOUS);
    a.store(length, PREVIOUS_LEN);
    persistent_text::replace_highlight(&mut a, INDEX, VALUE, VALUE_LEN);
    let [pointer, length] = a.text;
    a.load(length, PREVIOUS_LEN);
    a.load(pointer, PREVIOUS);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_highlight_release()`: frees every set text, so the directives read their
/// startup texts again, as php-src's `zend_ini_deactivate()` restores them at request end.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: highlight_release ---");
    emitter.label_global(RELEASE);
    abi::emit_frame_prologue(emitter, 32);
    let mut a = Asm::new(emitter, RELEASE);
    persistent_text::clear_highlights(&mut a, crate::codegen_support::HIGHLIGHT_DIRECTIVES.len());
    abi::emit_frame_restore(a.e, 32);
    abi::emit_return(a.e);
}
