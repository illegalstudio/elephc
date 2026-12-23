//! Purpose:
//! Emits `__rt_parse_ini_file`, the reader behind `parse_ini_file()`: the shared include-style
//! read of the named file (`__rt_stream_include_read`), ending in `__rt_parse_ini_core`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::ini_parse::emit_parse_ini()`.
//! - The lowering of `parse_ini_file()` (`crate::codegen::lower_inst::builtins::parse_ini`).
//!
//! Key details:
//! - Arguments: the name record (a pointer to the caller's `[pointer, length]` of the name as
//!   passed, which holds no NUL byte and is not empty), the scanner mode, the sections flag,
//!   the program's lookup tables and the startup `include_path`, which the shared reader
//!   publishes for `__rt_stream_include_open`. The answer is the core's boxed `Mixed`, or
//!   `false`.
//! - The shared reader sends php's open and read diagnostics under this function's name; a
//!   `php://temp/maxmemory:` below zero comes back as a status, and this reader throws php's
//!   `ValueError`, naming its second parameter.
//! - The core takes the read buffer over (flag bit 1) and frees it.

use super::layout::TAG_BOOL;
use super::ops;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::io::include_read::{READ, READ_DONE, READ_FAILED};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The entry point's symbol.
pub(crate) const FILE: &str = "__rt_parse_ini_file";

// Frame slots.
/// The caller's name record, which the core's diagnostics name.
const RECORD: usize = 8;
const MODE: usize = 16;
const SECTIONS: usize = 24;
const ENV: usize = 32;
/// The startup `include_path`: pointer and length.
const INC: usize = 40;
const INC_LEN: usize = 48;
/// The caller record the shared reader names in its diagnostics: this function's name.
const CALLER: usize = 64;
/// The shared reader's out record: the buffer and its byte count.
const OUT: usize = 80;
const FRAME: usize = 96;

/// The fixed texts of the diagnostics.
const TEXTS: [(&str, &str); 2] = [
    ("_ini_file_name", "parse_ini_file"),
    ("_ini_file_negative_memory", "parse_ini_file(): Argument #2 ($process_sections) must be greater than or equal to 0"),
];

/// Returns the length of one of the fixed texts.
fn text_len(symbol: &str) -> usize {
    TEXTS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, text)| text.len())
        .unwrap_or_else(|| panic!("unknown parse_ini_file text {symbol}"))
}

/// Returns the assembly of the fixed texts.
pub(super) fn emit_file_data() -> String {
    let mut out = String::new();
    for (symbol, text) in TEXTS {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
    out
}

/// Emits `__rt_parse_ini_file`.
pub(super) fn emit_parse_ini_file(emitter: &mut Emitter) {
    assert!(FRAME - 16 >= OUT && FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: parse_ini_file ---");
    emitter.label_global(FILE);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, FILE);
    read(&mut a);
    parse(&mut a);
    negative_memory(&mut a);
    fail(&mut a);
}

/// Stores the arguments and reads the file through the shared include-style reader.
fn read(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [RECORD, MODE, SECTIONS, ENV, INC, INC_LEN].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.note("-- the caller record: the name the open and read diagnostics carry --");
    a.area(t0, CALLER);
    a.symbol(t1, "_ini_file_name");
    a.store_word(t1, t0, 0);
    a.li(t1, text_len("_ini_file_name") as i64);
    a.store_word(t1, t0, 8);
    let (record, caller, out, include, include_len) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4));
    a.load(record, RECORD);
    a.area(caller, CALLER);
    a.area(out, OUT);
    a.load(include, INC);
    a.load(include_len, INC_LEN);
    a.call(READ);
    a.bri(Cond::Eq, ret, READ_FAILED, "false");
    a.bri(Cond::Ne, ret, READ_DONE, "negative_memory");
}

/// Hands the bytes over to the core, which frees them.
fn parse(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let (input, length, mode, flags, env, name) =
        (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    a.load(t0, SECTIONS);
    a.mov(flags, t0);
    a.li(t0, 2);
    ops::or(a, flags, t0);
    a.area(t0, OUT);
    a.load_word(input, t0, 0);
    a.load_word(length, t0, 8);
    a.load(mode, MODE);
    a.load(env, ENV);
    a.load(name, RECORD);
    a.call(super::CORE);
    a.jmp("done");
}

/// `php://temp/maxmemory:` below zero: php's `ValueError`, naming this function's second
/// parameter. The reader released everything it held before answering.
fn negative_memory(a: &mut Asm<'_>) {
    a.label("negative_memory");
    let message = "_ini_file_negative_memory";
    if a.e.target.arch == Arch::X86_64 {
        // The thrower opens a frame as a callee does, on a stack 8 bytes off a 16-byte boundary,
        // so its allocation call is aligned. The unwinder never returns here.
        a.e.instruction("sub rsp, 8");                                          // enter the thrower where a call leaves its callee
        crate::codegen_support::runtime::arrays::value_error::emit_throw_value_error_x86_64(a.e, message, text_len(message));
    } else {
        crate::codegen_support::runtime::arrays::value_error::emit_throw_value_error_aarch64(a.e, message, text_len(message));
    }
}

/// The failure path: the reader sent php's warnings and holds nothing; the answer is false.
fn fail(a: &mut Asm<'_>) {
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
