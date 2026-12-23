//! Purpose:
//! Emits the runtime half of `highlight_string()`, `highlight_file()`, `show_source()` and
//! `php_strip_whitespace()`: php-src's `zend_highlight()` and `zend_strip()` over the
//! tokenizer's flat scan, the include-style read of a named file, and the live `highlight.*`
//! directives behind `ini_get()` / `ini_set()` / `ini_get_all()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through `system`.
//! - The lowering of the four builtins and of the internal `__elephc_ini_highlight_*` builtins
//!   (`crate::codegen::lower_inst::builtins::highlight`).
//! - The request ends of the main, web and application lifecycles (`__rt_highlight_release`).
//!
//! Key details:
//! - This runtime object is shared between programs and links no bridge. A call site publishes
//!   the tokenizer bridge's `elephc_tokenizer_highlight_scan` / `_release` into `SCAN_FN` /
//!   `RELEASE_FN`; Magician installs its own scanner there for `eval()`. The scan's words are
//!   `[id, pos, len, kind]` per token, then `[pos, severity, message, length]` per warning
//!   (`elephc_chopper::syntax::php_tokenizer::highlight`). The scanner takes the source, its
//!   length and a word it fills with the byte count of a refused `memory_limit` charge; that
//!   refusal leaves through `__rt_heap_allocation_failed`, like a heap allocation over the limit.
//! - The directives are indexed as `HIGHLIGHT_DIRECTIVES` lists them, which is also the colour
//!   index a token kind names: `_highlight_texts` holds an owned copy of each text the program
//!   set (a zero pointer reads the startup text from the program's `_highlight_startup_texts`).
//!   php-src registers them without a handler, so `ini_restore()` keeps the set text and only
//!   the request end restores them.
//! - Colours are compared by content, where php compares the strings' addresses: two
//!   directives that hold equal text but different strings switch spans in php and not here.
//! - Output goes through `__rt_stdout_write` with php's write granularity: one write per
//!   source byte (or per escape), one per `<span ...>` tag, so a chunked output buffer sees
//!   php's flushes. Return mode, and the strip, write into an internal default output buffer
//!   started where php starts it, so the scanner's warnings land inside the returned text.

mod entry;
mod ini;
mod output;
mod render;
mod strip;

use crate::codegen_support::data_section::comm_directive;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::{Arch, Target};
use crate::codegen_support::runtime::portable::Asm;

pub(crate) use elephc_chopper::syntax::php_tokenizer::highlight::{
    KIND_COMMENT, KIND_END_HEREDOC, KIND_HTML, KIND_KEYWORD, KIND_WHITESPACE,
};

/// The entry point of the four builtins.
pub(crate) const HIGHLIGHT: &str = "__rt_highlight";
/// The slot a call site publishes the tokenizer bridge's scanner into.
pub(crate) const SCAN_FN: &str = "_elephc_highlight_scan_fn";
/// The slot a call site publishes the tokenizer bridge's scan release into.
pub(crate) const RELEASE_FN: &str = "_elephc_highlight_release_fn";
/// The texts the program set: an owned pointer (or zero) and a length per directive.
const TEXTS_STORE: &str = "_highlight_texts";
/// The startup texts, in the program's data: a pointer and a length per directive.
const STARTUP_TEXTS: &str = "_highlight_startup_texts";

/// `highlight_string()`.
pub(crate) const KIND_SOURCE: i64 = 0;
/// `highlight_file()`.
pub(crate) const KIND_FILE: i64 = 1;
/// `show_source()`.
pub(crate) const KIND_SHOW: i64 = 2;
/// `php_strip_whitespace()`.
pub(crate) const KIND_STRIP: i64 = 3;

/// The result is the text the call wrote (`$return`), not `true`.
pub(crate) const FLAG_RETURN: i64 = 1;
/// The result is a boxed `Mixed`.
pub(crate) const FLAG_BOX: i64 = 2;

// The frame of `__rt_highlight`, shared by its sections.
/// The builtin (`KIND_SOURCE` ...).
const KIND: usize = 8;
/// `highlight_string()`'s source pointer, or the name record of the file builtins.
const ARG_A: usize = 16;
/// `highlight_string()`'s source length.
const ARG_B: usize = 24;
const FLAGS: usize = 32;
/// The startup `include_path`: pointer and length.
const INC: usize = 40;
const INC_LEN: usize = 48;
/// The bytes the scanner reads: pointer and length.
const SOURCE: usize = 56;
const SOURCE_LEN: usize = 64;
/// The owned file bytes, or zero.
const BUFFER: usize = 72;
/// The scan, or zero, and its words and counts.
const SCAN: usize = 80;
const WORDS: usize = 88;
const TOKENS: usize = 96;
const WARNINGS: usize = 104;
/// The token being written and the next warning to raise.
const TOKEN: usize = 112;
const WARNING: usize = 120;
/// The colour of the open span (`KIND_HTML` when none is open).
const LAST: usize = 128;
/// The internal output level this call started, or zero.
const LEVEL: usize = 136;
/// The `error_reporting` mask `highlight_string()` set aside, and whether it did.
const REPORTING: usize = 144;
const SWAPPED: usize = 152;
/// The `ValueError` an open failure leaves pending (`PENDING_*`).
const PENDING: usize = 160;
/// The colour the current token needs.
const NEXT: usize = 168;
/// The end of the current token: warnings before it are raised first.
const END: usize = 176;
/// The warning being raised.
const WARN_AT: usize = 184;
/// The returned text, or bytes on their way to the parent output level.
const RESULT: usize = 192;
const RESULT_LEN: usize = 200;
/// Whether the strip's last write was a space.
const PREV_SPACE: usize = 208;
/// Whether this call's body counts in `_ob_hold`: an output callback's exception is held
/// then, and discarded when the body ends, as `zend_highlight()` and `zend_strip()` do.
const HOLD: usize = 216;
/// The caller record the include reader names in its diagnostics.
const CALLER: usize = 232;
/// The include reader's out record: the buffer and its byte count.
const OUT: usize = 248;
/// The cleanup record: the previous activation, the callback, its data (this frame's
/// pointer), two unused words and the GC owner visitor.
const GUARD: usize = 296;
/// The word the scanner fills with the byte count of a refused `memory_limit` charge; beyond
/// the single-instruction slot range, so it is reached through its address.
const REFUSED: usize = 304;
const FRAME: usize = 320;

/// No `ValueError` is pending.
const PENDING_NONE: i64 = 0;
/// A `php://temp/maxmemory:` below zero.
const PENDING_NEGATIVE: i64 = 1;
/// An empty name.
const PENDING_EMPTY: i64 = 2;

/// The bytes of one scan word group: four words per token and per warning.
const GROUP_SHIFT: u32 = 5;

/// The fixed texts of the output and the diagnostics.
const TEXTS: [(&str, &str); 20] = [
    ("_highlight_pre", "<pre><code style=\"color: "),
    ("_highlight_span", "<span style=\"color: "),
    ("_highlight_tag_end", "\">"),
    ("_highlight_span_close", "</span>"),
    ("_highlight_close", "</code></pre>"),
    ("_highlight_lt", "&lt;"),
    ("_highlight_gt", "&gt;"),
    ("_highlight_amp", "&amp;"),
    ("_highlight_tab", "    "),
    ("_highlight_space", " "),
    ("_highlight_newline", "\n"),
    ("_highlight_failed", "(): Failed opening '"),
    ("_highlight_failed_end", "' for highlighting"),
    ("_highlight_name_string", "highlight_string"),
    ("_highlight_name_file", "highlight_file"),
    ("_highlight_name_show", "show_source"),
    ("_highlight_name_strip", "php_strip_whitespace"),
    ("_highlight_empty_path", "Path must not be empty"),
    ("_highlight_no_buffer", "Unable to start output handler"),
    ("_highlight_negative_strip", "php_strip_whitespace(): Argument #2 must be greater than or equal to 0"),
];

/// The `ValueError` texts of a negative `php://temp/maxmemory:`, by builtin.
const NEGATIVE_TEXTS: [(&str, &str); 2] = [
    ("_highlight_negative_file", "highlight_file(): Argument #2 ($return) must be greater than or equal to 0"),
    ("_highlight_negative_show", "show_source(): Argument #2 ($return) must be greater than or equal to 0"),
];

/// Returns the length of one of the fixed texts, or of a shared diagnostic prefix.
fn text_len(symbol: &str) -> usize {
    match symbol {
        "_rt_warning_prefix" => "Warning: ".len(),
        _ => TEXTS
            .iter()
            .chain(NEGATIVE_TEXTS.iter())
            .find(|(name, _)| *name == symbol)
            .map(|(_, text)| text.len())
            .unwrap_or_else(|| panic!("unknown highlight text {symbol}")),
    }
}

/// Appends the data directives of this module.
pub(crate) fn emit_highlight_data(out: &mut String, target: Target) {
    out.push_str(&comm_directive(TEXTS_STORE, 16 * crate::codegen_support::HIGHLIGHT_DIRECTIVES.len(), target));
    out.push_str(&comm_directive(SCAN_FN, 8, target));
    out.push_str(&comm_directive(RELEASE_FN, 8, target));
    for (symbol, text) in TEXTS.iter().chain(NEGATIVE_TEXTS.iter()) {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
}

/// Emits the entry point, its helpers and the directive routines.
pub(crate) fn emit_highlight(emitter: &mut Emitter) {
    entry::emit(emitter);
    output::emit(emitter);
    ini::emit(emitter);
}

/// Links the cleanup record at `guard` into the exception activation chain, with `callback`
/// and this frame's pointer as its data.
fn link_guard(a: &mut Asm<'_>, guard: usize, callback: &str) {
    let [t0, t1, t2, ..] = a.t;
    let frame = if a.e.target.arch == Arch::X86_64 { "rbp" } else { "x29" };
    a.area(t0, guard);
    a.symbol(t2, "_exc_call_frame_top");
    a.load_word(t1, t2, 0);
    a.store_word(t1, t0, 0);
    a.symbol(t1, callback);
    a.store_word(t1, t0, 8);
    a.store_word(frame, t0, 16);
    a.li(t1, 0);
    for offset in [24, 32, 40] {
        a.store_word(t1, t0, offset);
    }
    a.store_word(t0, t2, 0);
}

/// Unlinks the cleanup record at `guard`.
fn unlink_guard(a: &mut Asm<'_>, guard: usize) {
    let record = a.arg(0);
    a.area(record, guard);
    a.call("__rt_exception_unguard_owned");
}

/// Writes `count` bytes of the data symbol `symbol` as one output write.
fn write_symbol(a: &mut Asm<'_>, symbol: &str) {
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.symbol(pointer, symbol);
    a.li(length, text_len(symbol) as i64);
    a.call("__rt_stdout_write");
}

/// Loads the address of the token whose index is in the `TOKEN` slot into `dst`; `scratch` is
/// clobbered.
fn token_address(a: &mut Asm<'_>, dst: &str, scratch: &str) {
    a.load(scratch, TOKEN);
    a.shl(scratch, GROUP_SHIFT);
    a.load(dst, WORDS);
    a.add(dst, scratch);
}

/// Stores the end of the token at `token` (its position plus its length) into `END`;
/// `scratch` is clobbered.
fn store_token_end(a: &mut Asm<'_>, token: &str, scratch: &str, other: &str) {
    a.load_word(scratch, token, 8);
    a.load_word(other, token, 16);
    a.add(scratch, other);
    a.store(scratch, END);
}

/// Writes the source bytes of the token at `TOKEN` as one output write.
fn write_token(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    token_address(a, t0, t1);
    a.load_word(t1, t0, 8);
    a.load(t2, SOURCE);
    a.add(t2, t1);
    a.load_word(t1, t0, 16);
    let (pointer, length) = (a.arg(0), a.arg(1));
    a.mov(length, t1);
    a.mov(pointer, t2);
    a.call("__rt_stdout_write");
}

/// Raises, as php's `E_COMPILE_WARNING`, every scan warning before `END`, the end of the
/// token about to be written: php's scanner raises them while it reads that token, after the
/// previous one was written. `END` of -1 raises them all.
fn raise_warnings(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    let again = a.fresh("warning");
    let done = a.fresh("warnings_done");
    a.bind(&again);
    a.load(t0, WARNING);
    a.load(t1, WARNINGS);
    a.branch(crate::codegen_support::runtime::portable::Cond::Hs, t0, t1, &done);
    a.load(t2, TOKENS);
    a.add(t2, t0);
    a.shl(t2, GROUP_SHIFT);
    a.load(t3, WORDS);
    a.add(t3, t2);
    a.load_word(t1, t3, 0);
    a.load(t2, END);
    a.branch(crate::codegen_support::runtime::portable::Cond::Hs, t1, t2, &done);
    a.addi(t0, 1);
    a.store(t0, WARNING);
    a.store(t3, WARN_AT);
    crate::codegen_support::runtime::io::include_open::send_symbol(a, "_rt_warning_prefix", text_len("_rt_warning_prefix"));
    a.load(t3, WARN_AT);
    a.load_word(t0, t3, 16);
    a.load_word(t1, t3, 24);
    crate::codegen_support::runtime::io::include_open::send(a, t0, t1);
    a.note("-- php raises it as E_COMPILE_WARNING: level 128, never a user handler --");
    a.symbol(t0, crate::codegen_support::runtime::COMPILE_WARNING_FLAG);
    a.li(t1, 1);
    a.store_word(t1, t0, 0);
    crate::codegen_support::runtime::io::include_open::finish(a);
    crate::codegen_support::abi::emit_jump(a.e, &again);
    a.bind(&done);
}
