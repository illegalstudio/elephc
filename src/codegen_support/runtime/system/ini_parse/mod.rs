//! Purpose:
//! Emits `__rt_parse_ini_core`, the native ini parser behind `parse_ini_string()`: php-src's
//! `zend_ini_scanner.l` and `zend_ini_parser.y` with the callbacks of
//! `ext/standard/basic_functions.c`, hand-written for every target.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::system`.
//! - The lowering of `parse_ini_string()` (`crate::codegen::lower_inst::builtins::parse_ini`),
//!   and `__rt_parse_ini_file` (`file`), the reader behind `parse_ini_file()`.
//!
//! Key details:
//! - Arguments: the input's pointer and length, the scanner mode, a flags word, the program's
//!   lookup tables (`layout::ENV_*`) and the source name record (a pointer to
//!   `[pointer, length]`, null for php-src's `Unknown`). The answer is a boxed `Mixed`: the
//!   array, or `false`.
//! - Bit 0 of the flags word keeps sections; bit 1 hands the input over: it is a heap string the
//!   caller owns no more, freed as soon as it is copied, or before the "Invalid scanner mode"
//!   warning, so no warning handler that throws can leak it. Bit 2 marks a file's contents,
//!   which php's scanner reads to their end, NUL bytes included (`FLAG_FILE`). Bit 3 feeds
//!   `get_browser()`'s table (`FLAG_BROWSCAP`): the section and entry callbacks are browscap's,
//!   and a syntax error goes to stderr as php's startup `PHP:  <message>` line instead of a
//!   warning.
//! - The mode is cast to a C `int` as php-src does; anything but `INI_SCANNER_NORMAL`,
//!   `INI_SCANNER_RAW` and `INI_SCANNER_TYPED` warns "Invalid scanner mode" and answers false.
//!   A string input ends at its first NUL byte, as php-src's `strlen()` does.
//! - Everything a parse owns hangs off one context (`layout`), released in one place: heap
//!   memory, or `malloc` memory for a browscap parse (`memory::allocate`).
//!   An array constant's "Array to string conversion" warning can run an error handler that
//!   throws, so while the parser runs a cleanup record in the exception activation chain
//!   points `__rt_parse_ini_unwind` at this frame, which then releases the context.
//! - A syntax error or bison's "memory exhausted" releases the context and the partial result
//!   first, then warns with php-src's `ini_error()` text, which ends with its own newline:
//!   `syntax error, unexpected X, expecting Y in Unknown on line N`.

mod actions;
mod file;
mod layout;
mod memory;
mod ops;
mod parser;
mod scanner;
mod tables;

pub(crate) use file::FILE;
pub(crate) use layout::{K_ARRAY, K_BINARY, K_FLOAT, K_STRING};
pub(crate) use tables::emit_ini_parse_data;

use layout::*;
use ops::CTX;
use tables::{text_len, NAME_TABLE};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// The entry point's symbol.
pub(crate) const CORE: &str = "__rt_parse_ini_core";
/// The flags bit of an input read from a file: it is scanned to its end, NUL bytes included.
pub(crate) const FLAG_FILE: i64 = 4;
/// The flags bit of a browscap parse (`crate::codegen_support::runtime::system::browscap`).
pub(crate) const FLAG_BROWSCAP: i64 = 8;
/// The helper that writes a startup error fragment to stderr.
const STDERR_FRAGMENT: &str = "__rt_ini_stderr_fragment";
/// The cleanup callback's symbol.
const UNWIND: &str = "__rt_parse_ini_unwind";

// Frame slots; 8 is the context pointer (`ops::CTX`).
const INPUT: usize = 16;
const LEN: usize = 24;
const MODE: usize = 32;
const SECTIONS: usize = 40;
const ENV: usize = 48;
const FNAME: usize = 56;
const STATUS: usize = 64;
const RESULT: usize = 72;
const LINE: usize = 80;
const COUNT: usize = 88;
/// The symbols of the error: five words, the first at the lowest address.
const SYMS: usize = 128;
const INDEX: usize = 136;
/// The boxed result while the result's own reference is dropped.
const BOX: usize = 144;
/// The line number's digits and the closing newlines.
const DIGITS: usize = 176;
/// The cleanup record: the previous activation, the callback, its data (this frame's
/// pointer), two unused words and the GC owner visitor.
const GUARD: usize = 224;
const GUARD_BYTES: usize = 48;
/// Whether the input is the caller's heap string to free once copied.
const OWNED: usize = 232;
/// Whether the input is a file's contents, scanned past NUL bytes (`FLAG_FILE`).
const KEEP_NUL: usize = 240;
/// Whether this is a browscap parse (`FLAG_BROWSCAP`).
const BROWSCAP: usize = 248;
const FRAME: usize = 272;

/// The cleanup callback's frame.
const UNWIND_FRAME: usize = 32;

/// The most bytes the line suffix needs: 19 digits and two newlines.
const DIGITS_BYTES: usize = 32;

/// Emits the parser: the entry point, its cleanup callback, and the routines it calls.
pub(crate) fn emit_parse_ini(emitter: &mut Emitter) {
    emit_core(emitter);
    emit_unwind(emitter);
    emit_stderr_fragment(emitter);
    file::emit_parse_ini_file(emitter);
    scanner::emit_ini_lex(emitter);
    parser::emit_ini_parse(emitter);
    actions::emit_ini_actions(emitter);
    memory::emit_ini_memory(emitter);
}

/// Emits `__rt_parse_ini_core(input, len, mode, flags, env, fname)`.
fn emit_core(emitter: &mut Emitter) {
    assert!(FRAME - 16 >= BROWSCAP && BROWSCAP > KEEP_NUL && KEEP_NUL > OWNED && OWNED > GUARD);
    assert!(FRAME % 16 == 0);
    assert!(GUARD - GUARD_BYTES >= DIGITS && DIGITS - DIGITS_BYTES >= BOX);
    assert!(SYMS - 32 > COUNT);
    emitter.blank();
    emitter.comment("--- runtime: parse_ini_string ---");
    emitter.label_global(CORE);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, CORE);
    for (index, slot) in [INPUT, LEN, MODE, SECTIONS, ENV, FNAME].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    split_flags(&mut a);
    check_mode(&mut a);
    truncate_at_nul(&mut a);
    allocate_context(&mut a);
    run(&mut a);
    a.load(a.t[0], BROWSCAP);
    a.bri(Cond::Ne, a.t[0], 0, "startup_error");
    emit_error_message(&mut a, Sink::Warning);
    a.label("startup_error");
    emit_error_message(&mut a, Sink::Startup);

    a.label("false");
    let [tag, low, high] = a.boxed;
    a.li(low, 0);
    a.li(high, 0);
    a.li(tag, TAG_BOOL);
    a.call("__rt_mixed_from_value");
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Splits the flags word: bit 0 stays in `SECTIONS`, bits 1, 2 and 3 move to `OWNED`,
/// `KEEP_NUL` and `BROWSCAP`.
fn split_flags(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    a.load(t0, SECTIONS);
    for (bit, slot) in [(2, OWNED), (FLAG_FILE, KEEP_NUL), (FLAG_BROWSCAP, BROWSCAP)] {
        a.mov(t1, t0);
        a.li(t2, bit);
        ops::and(a, t1, t2);
        a.store(t1, slot);
    }
    a.li(t2, 1);
    ops::and(a, t0, t2);
    a.store(t0, SECTIONS);
}

/// Frees an input handed over by the caller (`OWNED`), once nothing reads it any more.
fn release_owned_input(a: &mut Asm<'_>, kept: &str) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.load(t0, OWNED);
    a.bri(Cond::Eq, t0, 0, kept);
    a.load(ret, INPUT);
    a.call("__rt_heap_free_safe");
    a.li(t0, 0);
    a.store(t0, OWNED);
    a.label(kept);
}

/// `init_ini_scanner()`: the `(int)` mode must name a scanner mode.
fn check_mode(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    a.load(t0, MODE);
    a.sign_extend(t0, 4);
    a.store(t0, MODE);
    a.bri(Cond::Lt, t0, 0, "invalid_mode");
    a.bri(Cond::Le, t0, MODE_TYPED, "mode_checked");
    a.label("invalid_mode");
    a.note("-- the warning's handler can throw: an input handed over is freed first --");
    release_owned_input(a, "invalid_mode_input_kept");
    send_text(a, Sink::Warning, "_rt_warning_prefix", "Warning: ".len());
    a.note("-- the closing newline completes the warning --");
    send_ini_text(a, Sink::Warning, "_ini_text_scanner_mode");
    a.area(t1, DIGITS);
    a.li(t2, 10);
    a.li(t0, 0);
    a.strb(t2, t1, t0);
    let [pointer, length] = a.message;
    a.li(length, 1);
    a.area(pointer, DIGITS);
    a.call("__rt_diag_warning");
    a.jmp("false");
    a.label("mode_checked");
}

/// Cuts a string input at its first NUL byte; a file's contents are scanned to their end.
fn truncate_at_nul(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    a.load(t0, KEEP_NUL);
    a.bri(Cond::Ne, t0, 0, "nul_scanned");
    a.load(t0, INPUT);
    a.load(t1, LEN);
    a.li(t2, 0);
    a.label("nul_scan");
    a.br(Cond::Hs, t2, t1, "nul_scanned");
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Eq, t3, 0, "nul_found");
    a.addi(t2, 1);
    a.jmp("nul_scan");
    a.label("nul_found");
    a.store(t2, LEN);
    a.label("nul_scanned");
}

/// Allocates `size` (in `ret`) bytes of working memory and stores the block at the context
/// word `word`.
fn allocate_into(a: &mut Asm<'_>, word: usize) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.load(t0, BROWSCAP);
    memory::allocate(a, t0);
    a.load(t0, CTX);
    a.store_word(ret, t0, word);
}

/// Allocates and fills the context: the input copy with its zero padding, the scanner's state
/// stack, the parser's stacks and the result.
fn allocate_context(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.li(ret, C_SIZE as i64);
    a.load(t0, BROWSCAP);
    memory::allocate(a, t0);
    a.store(ret, CTX);
    a.li(t0, 0);
    for word in (0..C_SIZE).step_by(8) {
        a.store_word(t0, ret, word);
    }
    a.note("-- the allocator the release must match, set before anything can release --");
    a.load(t0, BROWSCAP);
    a.store_word(t0, ret, C_BROWSCAP);

    a.note("-- the input, then zero bytes the scanner may look at past its end --");
    a.load(ret, LEN);
    a.addi(ret, PAD as u32);
    allocate_into(a, C_BUF);
    a.load(t0, CTX);
    a.load_word(t0, t0, C_BUF);
    a.li(t1, 0);
    a.load(t3, INPUT);
    a.load(t2, LEN);
    a.append_bytes(t0, t1, t3, t2, [t4, t5]);
    a.li(t2, 0);
    a.li(t3, 0);
    a.label("pad");
    a.strb(t2, t0, t1);
    a.addi(t1, 1);
    a.addi(t3, 1);
    a.bri(Cond::Lo, t3, PAD as i64, "pad");
    a.note("-- the copy is made: an input handed over is not needed any more --");
    release_owned_input(a, "copied_input_kept");

    a.note("-- the scanner's state stack: one byte per nested state --");
    a.load(ret, LEN);
    a.addi(ret, 16);
    allocate_into(a, C_SSTACK);

    a.note("-- the parser's stacks: min(YYMAXDEPTH, 4 * len + 16) entries --");
    a.load(t0, LEN);
    a.shl(t0, 2);
    a.addi(t0, 16);
    a.li(t1, tables::YYMAXDEPTH);
    a.br(Cond::Ls, t0, t1, "capacity");
    a.mov(t0, t1);
    a.label("capacity");
    a.store(t0, INDEX);
    a.mov(ret, t0);
    a.shl(ret, 3);
    allocate_into(a, C_SS);
    a.note("-- one more value entry: a reduction of an empty rule reads $1 past the top --");
    a.load(ret, INDEX);
    a.addi(ret, 1);
    a.shl(ret, VALUE_SHIFT);
    allocate_into(a, C_VS);

    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 8);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.load(t0, CTX);
    a.store_word(ret, t0, C_RESULT);

    a.load(t0, CTX);
    a.load(t1, LEN);
    a.store_word(t1, t0, C_LIMIT);
    a.li(t1, 1);
    a.store_word(t1, t0, C_LINENO);
    for (slot, word) in [(MODE, C_MODE), (SECTIONS, C_SECTIONS), (ENV, C_ENV), (BROWSCAP, C_BROWSCAP)] {
        a.load(t1, slot);
        a.store_word(t1, t0, word);
    }
    a.note("-- the source name: php-src's `Unknown` without one --");
    a.load(t1, FNAME);
    a.bri(Cond::Eq, t1, 0, "unknown_name");
    a.load_word(t2, t1, 8);
    a.load_word(t1, t1, 0);
    a.jmp("name_ready");
    a.label("unknown_name");
    a.symbol(t1, "_ini_text_unknown");
    a.li(t2, text_len("_ini_text_unknown") as i64);
    a.label("name_ready");
    a.store_word(t1, t0, C_FNAME);
    a.store_word(t2, t0, C_FNAME_LEN);
}

/// Runs the parser inside the cleanup record, then answers the array or takes the error path.
fn run(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let frame = if a.e.target.arch == Arch::X86_64 { "rbp" } else { "x29" };
    a.note("-- a warning's error handler can throw: the record releases the context then --");
    a.area(t0, GUARD);
    a.symbol(t2, "_exc_call_frame_top");
    a.load_word(t1, t2, 0);
    a.store_word(t1, t0, 0);
    a.symbol(t1, UNWIND);
    a.store_word(t1, t0, 8);
    a.store_word(frame, t0, 16);
    a.li(t1, 0);
    for offset in [24, 32, 40] {
        a.store_word(t1, t0, offset);
    }
    a.store_word(t0, t2, 0);
    let context = a.arg(0);
    a.load(context, CTX);
    a.call(parser::PARSE);
    a.store(ret, STATUS);
    let record = a.arg(0);
    a.area(record, GUARD);
    a.call("__rt_exception_unguard_owned");

    a.load(t0, STATUS);
    a.bri(Cond::Ne, t0, 0, "failed");
    a.note("-- the caller takes the result; the box holds its own reference --");
    a.load(t0, CTX);
    a.load_word(t1, t0, C_RESULT);
    a.store(t1, RESULT);
    a.li(t2, 0);
    a.store_word(t2, t0, C_RESULT);
    let context = a.arg(0);
    a.mov(context, t0);
    a.call(memory::RELEASE);
    let [tag, low, high] = a.boxed;
    a.load(low, RESULT);
    a.li(high, 0);
    a.li(tag, TAG_HASH);
    a.call("__rt_mixed_from_value");
    a.store(ret, BOX);
    a.load(ret, RESULT);
    a.call("__rt_decref_hash");
    a.load(ret, BOX);
    a.jmp("done");

    a.label("failed");
    a.note("-- keep what the warning needs, then release everything, the partial result too --");
    a.load(t0, CTX);
    a.load_word(t1, t0, C_LINENO);
    a.store(t1, LINE);
    a.load_word(t1, t0, C_ERR_COUNT);
    a.store(t1, COUNT);
    for index in 0..5 {
        a.load_word(t1, t0, C_ERR_SYMS + 8 * index);
        a.store(t1, SYMS - 8 * index);
    }
    a.load_word(t1, t0, C_FNAME);
    a.load_word(t2, t0, C_FNAME_LEN);
    a.store(t1, INPUT);
    a.store(t2, LEN);
    let context = a.arg(0);
    a.mov(context, t0);
    a.call(memory::RELEASE);
}

/// Where `ini_error()`'s message goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sink {
    /// A warning, as `parse_ini_string()` and `parse_ini_file()` report it.
    Warning,
    /// stderr, as php prints an error of the ini file it parses at startup: browscap's.
    Startup,
}

impl Sink {
    /// The helper that receives every fragment but the last.
    fn fragment(self) -> &'static str {
        match self {
            Sink::Warning => "__rt_diag_warning_fragment",
            Sink::Startup => STDERR_FRAGMENT,
        }
    }

    /// Prefixes this sink's local labels so both writers can live in one routine.
    fn label(self, name: &str) -> String {
        match self {
            Sink::Warning => name.to_string(),
            Sink::Startup => format!("startup_{name}"),
        }
    }
}

/// Sends the data symbol `symbol` of `count` bytes as a fragment of `sink`.
fn send_text(a: &mut Asm<'_>, sink: Sink, symbol: &str, count: usize) {
    let [pointer, length] = a.message;
    a.symbol(pointer, symbol);
    a.li(length, count as i64);
    a.call(sink.fragment());
}

/// Sends one of the parser's texts as a fragment of `sink`.
fn send_ini_text(a: &mut Asm<'_>, sink: Sink, symbol: &str) {
    send_text(a, sink, symbol, text_len(symbol));
}

/// Sends the name of the symbol in `symbol` as a fragment of `sink`.
fn send_symbol_name(a: &mut Asm<'_>, sink: Sink, symbol: &str) {
    let [pointer, length] = a.message;
    let [t0, ..] = a.t;
    a.mov(t0, symbol);
    a.shl(t0, 4);
    a.symbol(pointer, NAME_TABLE);
    a.add(t0, pointer);
    a.load_word(pointer, t0, 0);
    a.load_word(length, t0, 8);
    a.call(sink.fragment());
}

/// `ini_error()`: `<message> in <name> on line <n>\n`, sent to `sink`. A warning carries the
/// `Warning: ` prefix and its own terminator after the message's newline; a startup error is
/// php's `PHP:  ` line on stderr. Both answer false. The source name sits in `INPUT`/`LEN` once
/// the context is gone.
fn emit_error_message(a: &mut Asm<'_>, sink: Sink) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let (syntax, located, expected) = (sink.label("syntax"), sink.label("located"), sink.label("expected"));
    let (expected_or, expected_name) = (sink.label("expected_or"), sink.label("expected_name"));
    match sink {
        Sink::Warning => send_text(a, sink, "_rt_warning_prefix", "Warning: ".len()),
        Sink::Startup => send_ini_text(a, sink, "_ini_text_startup"),
    }
    a.load(t0, STATUS);
    a.bri(Cond::Eq, t0, 1, &syntax);
    send_ini_text(a, sink, "_ini_text_exhausted");
    a.jmp(&located);

    a.label(&syntax);
    send_ini_text(a, sink, "_ini_text_syntax");
    a.load(t0, COUNT);
    a.bri(Cond::Eq, t0, 0, &located);
    send_ini_text(a, sink, "_ini_text_unexpected");
    a.load(t0, SYMS);
    send_symbol_name(a, sink, t0);
    a.li(t0, 1);
    a.store(t0, INDEX);
    a.label(&expected);
    a.load(t0, INDEX);
    a.load(t1, COUNT);
    a.br(Cond::Hs, t0, t1, &located);
    a.bri(Cond::Ne, t0, 1, &expected_or);
    send_ini_text(a, sink, "_ini_text_expecting");
    a.jmp(&expected_name);
    a.label(&expected_or);
    send_ini_text(a, sink, "_ini_text_or");
    a.label(&expected_name);
    a.load(t0, INDEX);
    a.shl(t0, 3);
    a.area(t1, SYMS);
    a.add(t1, t0);
    a.load_word(t0, t1, 0);
    send_symbol_name(a, sink, t0);
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, INDEX);
    a.jmp(&expected);

    a.label(&located);
    send_ini_text(a, sink, "_ini_text_in");
    let [pointer, length] = a.message;
    a.load(length, LEN);
    a.load(pointer, INPUT);
    a.call(sink.fragment());
    send_ini_text(a, sink, "_ini_text_on_line");
    a.note("-- the line and ini_error()'s newline; a warning adds the terminator that completes it --");
    a.area(t0, DIGITS);
    a.li(t1, 0);
    a.load(t2, LINE);
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    a.li(t2, 10);
    let newlines = if sink == Sink::Warning { 2 } else { 1 };
    for _ in 0..newlines {
        a.strb(t2, t0, t1);
        a.addi(t1, 1);
    }
    let [pointer, length] = a.message;
    a.mov(length, t1);
    a.area(pointer, DIGITS);
    match sink {
        Sink::Warning => a.call("__rt_diag_warning"),
        Sink::Startup => a.call(STDERR_FRAGMENT),
    }
    a.jmp("false");
}

/// Emits `__rt_ini_stderr_fragment(pointer, length)`: writes one fragment of a startup error to
/// stderr. It takes the bytes in the registers `__rt_diag_warning_fragment` does.
fn emit_stderr_fragment(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ini parser startup error fragment ---");
    emitter.label_global(STDERR_FRAGMENT);
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, STDERR_FRAGMENT);
    let [pointer, length] = a.message;
    let [t0, t1, ..] = a.t;
    a.mov(t0, pointer);
    a.mov(t1, length);
    let (fd, buffer, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.li(fd, 2);
    a.mov(buffer, t0);
    a.mov(count, t1);
    a.call("__rt_fd_write");
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_parse_ini_unwind(frame)`: releases the context of a `__rt_parse_ini_core`
/// whose parse threw.
fn emit_unwind(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: parse_ini_string unwind cleanup ---");
    emitter.label_global(UNWIND);
    abi::emit_frame_prologue(emitter, UNWIND_FRAME);
    let mut a = Asm::new(emitter, UNWIND);
    let frame = a.arg(0);
    let context = a.arg(0);
    let [t0, ..] = a.t;
    a.mov(t0, frame);
    a.subi(t0, CTX as u32);
    a.load_word(context, t0, 0);
    a.call(memory::RELEASE);
    abi::emit_frame_restore(a.e, UNWIND_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target emits the parser with its cleanup record linked around the parse
    /// and unlinked before the result is boxed.
    #[test]
    fn parser_is_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_parse_ini(&mut emitter);
            let assembly = emitter.output();
            for symbol in [
                CORE,
                UNWIND,
                parser::PARSE,
                scanner::LEX,
                actions::ACTION,
                memory::ALLOC,
                memory::RELEASE,
            ] {
                assert!(assembly.contains(&format!("{symbol}:")), "{name}: {symbol}");
            }
            for helper in ["__rt_diag_warning_fragment", "__rt_mixed_from_value", "__rt_hash_new"] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
            let linked = assembly.find("_exc_call_frame_top").expect("record linked");
            let unlinked = assembly.find("__rt_exception_unguard_owned").expect("record unlinked");
            assert!(linked < unlinked, "{name}");
        }
    }
}
