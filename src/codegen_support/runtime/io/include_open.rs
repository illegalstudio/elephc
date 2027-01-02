//! Purpose:
//! Emits `__rt_stream_include_open`, php-src's open of a name as an include opens it
//! (`php_stream_open_wrapper()` with `USE_PATH | STREAM_OPEN_FOR_INCLUDE`), up to the point
//! where a wrapper with an opener of its own takes over, and the portable-assembler pieces
//! its callers share: the scheme scan, the folded comparisons and the diagnostic fragments.
//!
//! Called from:
//! - `__rt_parse_ini_file` (`crate::codegen_support::runtime::system`), with `REPORT_ERRORS`.
//! - `__rt_stream_inner_read`, quietly, for the inner resource of a `compress.*://` or
//!   `php://filter/` URL a `parse_ini_file()` opens: php hands an include's options on to it.
//! - `crate::codegen_support::runtime::emitters` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - Arguments: the name, the calling function's name (its diagnostics read
//!   `fn(): ...` and `fn(PATH): Failed to open stream: ...`), the flags (`INCLUDE_REPORT`) and a
//!   three-word out record. The answer: `0` when nothing opened, `INCLUDE_OPENED` with the
//!   descriptor and its `st_size` in the record's first two words, or `INCLUDE_WRAPPER` with
//!   the wrapper in its third word.
//! - `php_resolve_path()` runs first: a `scheme://` name resolves only through the plain-files
//!   wrapper; `./`, `../` and absolute names, or an empty `include_path`, resolve by
//!   `realpath()` alone; any other name is tried under each `include_path` entry, then beside
//!   the executing file (`_php_diagnostic_file`). Of the wrappers an entry can name, `file://`
//!   resolves by `realpath()` and `phar://` by php's phar `url_stat` (`__rt_phar_url_stat`):
//!   a candidate it does not find moves on to the next entry, and one it finds (a file or a
//!   directory) is opened through `__rt_phar_read_entry`, which answers as an opened file or
//!   fails with `operation failed` where php's phar wrapper names the cause (#2942). The open
//!   checks the name where `url_stat` does not, so `phar://a.tar//a.ini` (an entry `phar://a.tar/`)
//!   moves on although it would read, as in php. URL wrappers
//!   are skipped quietly, and the others have no `url_stat`. A resolved name
//!   opens as is and the warnings name it; otherwise the wrapper the name selects opens it, and the plain-files opener first
//!   folds it onto the working directory with `expand_filepath()`'s lexical `.`/`..` rules.
//! - The live `include_path` wins over the startup value a program publishes in
//!   `_include_path_startup_ptr`/`_len` before an include-style open; it is copied first, as an
//!   error handler a warning runs can change it.
//! - The wrapper lookup compares schemes without regard to ASCII case, php's exact lookup and
//!   its lowercase retry at once (php's names are lowercase), then the wrappers a program
//!   registered, as `__rt_path_is_wrapper` matches them. It warns about an unknown scheme on
//!   every lookup, so twice for one name that falls back to a plain path, with or without
//!   `REPORT_ERRORS`; refuses a remote `file://` host and, for an include, every URL wrapper
//!   (`allow_url_include=0`), and the `glob://` wrapper cannot open streams. php's `php://`
//!   opener refuses `input`, `stdin` and `fd/` for an include.
//! - The plain-files opener refuses anything but a regular file after `fstat()`, with whatever
//!   `errno` holds then, as php does; glibc's `realpath()` leaves `EINVAL` behind even when it
//!   succeeds, so a success puts back the `errno` from before it, as php's `lstat()`-based
//!   resolution does.
//! - The heap blocks and the descriptor sit in frame slots that a cleanup record in the
//!   exception activation chain points `__rt_stream_include_open_unwind` at, so an error
//!   handler that throws from one of the warnings leaks nothing.

use crate::codegen_support::platform::{Arch, Platform};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The entry point's symbol.
pub(crate) const INCLUDE_OPEN: &str = "__rt_stream_include_open";
/// The cleanup callback's symbol.
const UNWIND: &str = "__rt_stream_include_open_unwind";

/// Flag bit: report open failures (`REPORT_ERRORS`).
pub(crate) const INCLUDE_REPORT: i64 = 1;
/// Answer: a plain file opened.
pub(crate) const INCLUDE_OPENED: i64 = 1;
/// Answer: a wrapper with an opener of its own takes over.
pub(crate) const INCLUDE_WRAPPER: i64 = 2;

/// The wrappers the lookup tells apart.
const W_UNKNOWN: i64 = 0;
const W_FILE: i64 = 1;
const W_GLOB: i64 = 2;
/// The URL wrappers, which an include refuses (`allow_url_include=0`).
const W_URL_FIRST: i64 = 3;
const W_URL_LAST: i64 = 7;
/// The wrappers with an opener of their own, as the out record names them.
pub(crate) const W_PHP: i64 = 8;
pub(crate) const W_ZLIB: i64 = 9;
pub(crate) const W_BZIP2: i64 = 10;
pub(crate) const W_PHAR: i64 = 11;
pub(crate) const W_USER: i64 = 12;
pub(crate) const W_FILTER: i64 = 13;
const WRAPPERS: [(i64, &str); 11] = [
    (W_FILE, "file"),
    (W_GLOB, "glob"),
    (3, "data"),
    (4, "http"),
    (5, "https"),
    (6, "ftp"),
    (7, "ftps"),
    (W_PHP, "php"),
    (W_ZLIB, "compress.zlib"),
    (W_BZIP2, "compress.bzip2"),
    (W_PHAR, "phar"),
];

/// The `_user_wrappers` table: 64 rows of `[protocol, protocol length, class, class length]`.
const USER_WRAPPER_ROWS: i64 = 64;

// Frame slots.
const NAME: usize = 8;
const NAME_LEN: usize = 16;
const FN: usize = 24;
const FN_LEN: usize = 32;
const FLAGS: usize = 40;
const OUT: usize = 48;
/// The `include_path` in force, then its copy in the work buffer.
const INC: usize = 56;
const INC_LEN: usize = 64;
/// The heap work buffer: the name as a C string, the `include_path` copy, then the area
/// every candidate path is built in (`TRY`).
const WORK: usize = 72;
const TRY: usize = 80;
/// The heap buffer `realpath()` writes into.
const REAL: usize = 88;
/// The C path the plain-files opener opens.
const OPEN: usize = 96;
/// The path the warnings name.
const SHOWN: usize = 104;
const SHOWN_LEN: usize = 112;
/// The open descriptor, or -1.
const FD: usize = 120;
/// The scheme length of the path the lookup looks at, and that path.
const SCHEME: usize = 128;
const URL: usize = 136;
/// The offset of the next `include_path` entry, or -1 after the last one.
const CURSOR: usize = 144;
/// The `errno` a warning reports, and the one from before a `realpath()` that succeeded.
const ERRNO: usize = 152;
const KEPT_ERRNO: usize = 160;
/// The length of the `include_path` candidate in `TRY`.
const TRY_LEN: usize = 168;
/// The cleanup record: the previous activation, the callback, its data (this frame's
/// pointer), two unused words and the GC owner visitor.
const GUARD: usize = 216;
const GUARD_BYTES: usize = 48;
/// The `struct stat` of the open file (macOS's 144 bytes is the largest layout).
const STAT: usize = 384;
const STAT_BYTES: usize = 160;
const FRAME: usize = 400;

/// The cleanup callback's frame.
const UNWIND_FRAME: usize = 32;

/// The fixed texts of the diagnostics.
const TEXTS: [(&str, &str); 10] = [
    ("_include_open_call", "(): "),
    ("_include_open_failed", "): Failed to open stream: "),
    ("_include_open_no_wrapper", "no suitable wrapper could be found"),
    ("_include_open_no_open", "wrapper does not support stream open"),
    ("_include_open_operation_failed", "operation failed"),
    ("_include_open_unknown", "Unable to find the wrapper \""),
    ("_include_open_unknown_end", "\" - did you forget to enable it when you configured PHP?"),
    ("_include_open_remote", "Remote host file access not supported, "),
    ("_include_open_url_disabled", ":// wrapper is disabled in the server configuration by allow_url_include=0"),
    ("_include_open_paren", "("),
];

/// The symbol of the one-byte newline that completes a diagnostic.
pub(crate) const NEWLINE: &str = "_include_open_newline";

/// Returns the length of one of the fixed texts.
pub(crate) fn text_len(symbol: &str) -> usize {
    match symbol {
        "_rt_warning_prefix" => "Warning: ".len(),
        "_rt_notice_prefix" => "Notice: ".len(),
        _ => TEXTS
            .iter()
            .find(|(name, _)| *name == symbol)
            .map(|(_, text)| text.len())
            .unwrap_or_else(|| panic!("unknown include-open text {symbol}")),
    }
}

/// Appends the data directives: the fixed texts, the newline, the startup `include_path`
/// words a program publishes and the phar-open word.
pub(crate) fn emit_include_open_data(out: &mut String, target: crate::codegen_support::platform::Target) {
    for (symbol, text) in TEXTS {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
    out.push_str(&format!(".globl {NEWLINE}\n{NEWLINE}:\n    .byte 10\n"));
    for symbol in STARTUP_INCLUDE_PATH_WORDS.iter().chain([&INCLUDE_PHAR_WORD]) {
        out.push_str(&crate::codegen_support::data_section::comm_directive(symbol, 8, target));
    }
}

/// The startup `include_path` a program publishes before an include-style open.
pub(crate) const STARTUP_INCLUDE_PATH_WORDS: [&str; 2] = ["_include_path_startup_ptr", "_include_path_startup_len"];

/// Set to 1 when an open resolved through a `phar://` `include_path` entry, so the stream
/// layer, which clears it before opening a compress wrapper's inner stream, refuses to cast
/// what php would hold as a phar stream. Every other include-style open that ends in a plain
/// file or a wrapper writes 0, so a nested open run by a warning of this one (through the
/// error handler) cannot leave its own answer behind.
pub(crate) const INCLUDE_PHAR_WORD: &str = "_include_open_phar";

/// Returns php's `MAXPATHLEN` on the target: Linux's `PATH_MAX`, or Darwin's.
pub(crate) fn max_path(a: &Asm<'_>) -> i64 {
    if a.e.platform == Platform::MacOS { 1024 } else { 4096 }
}

/// Calls the C library function `name`.
pub(crate) fn libc(a: &mut Asm<'_>, name: &str) {
    a.e.bl_c(name);
}

/// `dst |= src`.
pub(crate) fn or(a: &mut Asm<'_>, dst: &str, src: &str) {
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction(&format!("or {dst}, {src}"));                           // set the bits of the source
    } else {
        a.e.instruction(&format!("orr {dst}, {dst}, {src}"));                   // set the bits of the source
    }
}

/// `dst ^= src`.
fn xor(a: &mut Asm<'_>, dst: &str, src: &str) {
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction(&format!("xor {dst}, {src}"));                          // the bits that differ
    } else {
        a.e.instruction(&format!("eor {dst}, {dst}, {src}"));                   // the bits that differ
    }
}

/// `dst &= src`.
pub(crate) fn and(a: &mut Asm<'_>, dst: &str, src: &str) {
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction(&format!("and {dst}, {src}"));                          // keep the common bits
    } else {
        a.e.instruction(&format!("and {dst}, {dst}, {src}"));                   // keep the common bits
    }
}

/// Returns the C library's accessor of the thread's `errno`.
pub(crate) fn errno_accessor(a: &Asm<'_>) -> &'static str {
    if a.e.platform == Platform::MacOS { "__error" } else { "__errno_location" }
}

/// Loads the thread's `errno` into `dst`. Clobbers the caller-saved registers.
pub(crate) fn load_errno(a: &mut Asm<'_>, dst: &str) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    let accessor = errno_accessor(a);
    libc(a, accessor);
    a.li(t0, 0);
    a.load_le(dst, ret, t0, 4);
}

/// Calls `fstat(arg0, arg1)`, leaving zero in `ret` on success: the C library on x86_64, and
/// the system call on AArch64, where older glibc releases export no `fstat` symbol.
pub(crate) fn fstat(a: &mut Asm<'_>) {
    let ret = a.ret;
    if a.e.target.arch == Arch::X86_64 {
        libc(a, "fstat");
        a.sign_extend(ret, 4);
    } else {
        a.e.syscall(339);
    }
}

/// Returns the offset and width of `st_mode` in the target's `struct stat`.
pub(crate) fn stat_mode_field(a: &Asm<'_>) -> (i64, u8) {
    match (a.e.platform, a.e.target.arch) {
        (Platform::MacOS, _) => (4, 2),
        (_, Arch::X86_64) => (24, 4),
        _ => (16, 4),
    }
}

/// Sends `count` bytes at `pointer` as a warning fragment.
pub(crate) fn send(a: &mut Asm<'_>, pointer: &str, count: &str) {
    let [message, length] = a.message;
    assert!(pointer != length && count != message, "send() operands overlap its registers");
    a.mov(message, pointer);
    a.mov(length, count);
    a.call("__rt_diag_warning_fragment");
}

/// Sends the data symbol `symbol` of `count` bytes as a fragment.
pub(crate) fn send_symbol(a: &mut Asm<'_>, symbol: &str, count: usize) {
    let [pointer, length] = a.message;
    a.symbol(pointer, symbol);
    a.li(length, count as i64);
    a.call("__rt_diag_warning_fragment");
}

/// Sends the stream URL of `count` bytes at `pointer` as a fragment, its password stripped as
/// `php_strip_url_passwd()` strips it.
pub(crate) fn send_url(a: &mut Asm<'_>, pointer: &str, count: &str) {
    let [message, length] = a.message;
    assert!(pointer != length && count != message, "send_url() operands overlap its registers");
    a.mov(message, pointer);
    a.mov(length, count);
    a.call(super::url_password::URL_FRAGMENT);
}

/// Sends the stream URL held in two frame slots as a fragment, its password stripped.
pub(crate) fn send_url_slots(a: &mut Asm<'_>, pointer_slot: usize, length_slot: usize) {
    let [pointer, length] = a.message;
    a.load(pointer, pointer_slot);
    a.load(length, length_slot);
    a.call(super::url_password::URL_FRAGMENT);
}

/// Sends one of the fixed texts, or the shared `Warning: `/`Notice: ` prefix, as a fragment.
fn send_text(a: &mut Asm<'_>, symbol: &str) {
    send_symbol(a, symbol, text_len(symbol));
}

/// Sends the pointer and length held in two frame slots as a fragment.
pub(crate) fn send_slots(a: &mut Asm<'_>, pointer_slot: usize, length_slot: usize) {
    let [pointer, length] = a.message;
    a.load(pointer, pointer_slot);
    a.load(length, length_slot);
    a.call("__rt_diag_warning_fragment");
}

/// Completes the diagnostic with its newline.
pub(crate) fn finish(a: &mut Asm<'_>) {
    let [pointer, length] = a.message;
    a.symbol(pointer, NEWLINE);
    a.li(length, 1);
    a.call("__rt_diag_warning");
}

/// Sends `strerror(errno)` for the `errno` in `slot` as a fragment; `scratch` is a frame slot
/// the text pointer waits in.
pub(crate) fn send_strerror(a: &mut Asm<'_>, slot: usize, scratch: usize) {
    let ret = a.ret;
    let argument = a.arg(0);
    a.load(argument, slot);
    libc(a, "strerror");
    a.store(ret, scratch);
    let argument = a.arg(0);
    a.mov(argument, ret);
    libc(a, "strlen");
    let [pointer, length] = a.message;
    a.mov(length, ret);
    a.load(pointer, scratch);
    a.call("__rt_diag_warning_fragment");
}

/// Branches to `miss` unless the C string at `base` starts with `pattern`, letters compared
/// without regard to ASCII case as `strncasecmp()` does. Clobbers `index`, `byte` and `fold`.
pub(crate) fn ci_prefix(a: &mut Asm<'_>, base: &str, pattern: &str, miss: &str, [index, byte, fold]: [&str; 3]) {
    for (offset, expected) in pattern.bytes().enumerate() {
        a.li(index, offset as i64);
        a.ldrb(byte, base, index);
        if expected.is_ascii_alphabetic() {
            a.li(fold, 0x20);
            or(a, byte, fold);
        }
        a.branch_const(Cond::Ne, byte, expected.to_ascii_lowercase() as i64, miss);
    }
}

/// Branches to `miss` unless the C string at `base` is `name`, compared as `strcasecmp()`
/// does. Clobbers `index`, `byte` and `fold`.
pub(crate) fn ci_equal(a: &mut Asm<'_>, base: &str, name: &str, miss: &str, scratch: [&str; 3]) {
    ci_prefix(a, base, name, miss, scratch);
    let [index, byte, _] = scratch;
    a.li(index, name.len() as i64);
    a.ldrb(byte, base, index);
    a.branch_const(Cond::Ne, byte, 0, miss);
}

/// Counts the scheme characters (`[A-Za-z0-9+.-]`) at the start of the C string in `base`
/// into `count`, as php's wrapper lookup scans them. Clobbers `byte` and `folded`.
fn scan_scheme(a: &mut Asm<'_>, base: &str, count: &str, [byte, folded]: [&str; 2]) {
    let scan = a.fresh("scheme_scan");
    let next = a.fresh("scheme_next");
    let done = a.fresh("scheme_done");
    a.li(count, 0);
    a.bind(&scan);
    a.ldrb(byte, base, count);
    a.li(folded, 0x20);
    or(a, folded, byte);
    a.subi(folded, b'a' as u32);
    a.branch_const(Cond::Ls, folded, 25, &next);
    a.mov(folded, byte);
    a.subi(folded, b'0' as u32);
    a.branch_const(Cond::Ls, folded, 9, &next);
    for symbol in [b'+', b'-', b'.'] {
        a.branch_const(Cond::Eq, byte, symbol as i64, &next);
    }
    abi::emit_jump(a.e, &done);
    a.bind(&next);
    a.addi(count, 1);
    abi::emit_jump(a.e, &scan);
    a.bind(&done);
}

/// Branches to `not_url` unless the C string in `base` with `count` scheme characters reads
/// `scheme://` with a scheme of two characters or more. Clobbers `index` and `byte`.
fn require_url(a: &mut Asm<'_>, base: &str, count: &str, not_url: &str, [index, byte]: [&str; 2]) {
    a.branch_const(Cond::Ls, count, 1, not_url);
    a.mov(index, count);
    for expected in [b':', b'/', b'/'] {
        a.ldrb(byte, base, index);
        a.branch_const(Cond::Ne, byte, expected as i64, not_url);
        a.addi(index, 1);
    }
}

/// Sets `id` to the wrapper whose name is the `count` scheme characters at `base`, compared
/// without regard to ASCII case: php's wrappers, then the ones the program registered
/// (`W_USER`). Clobbers `index`, `byte`, `scratch` and `row`.
fn match_wrapper(a: &mut Asm<'_>, base: &str, count: &str, id: &str, [index, byte, scratch, row]: [&str; 4]) {
    let done = a.fresh("wrapper_found");
    for (wrapper, name) in WRAPPERS {
        let next = a.fresh("wrapper_next");
        a.branch_const(Cond::Ne, count, name.len() as i64, &next);
        for (offset, expected) in name.bytes().enumerate() {
            a.li(index, offset as i64);
            a.ldrb(byte, base, index);
            a.li(scratch, 0x20);
            or(a, byte, scratch);
            a.branch_const(Cond::Ne, byte, expected as i64, &next);
        }
        a.li(id, wrapper);
        abi::emit_jump(a.e, &done);
        a.bind(&next);
    }
    a.note("-- the wrappers a program registered, compared as __rt_path_is_wrapper does --");
    let rows = a.fresh("user_rows");
    let row_next = a.fresh("user_row_next");
    let bytes = a.fresh("user_bytes");
    let unknown = a.fresh("wrapper_unknown");
    a.li(id, 0);
    a.bind(&rows);
    a.branch_const(Cond::Hs, id, USER_WRAPPER_ROWS, &unknown);
    a.symbol(row, "_user_wrappers");
    a.mov(scratch, id);
    a.shl(scratch, 5);
    a.add(row, scratch);
    a.load_word(scratch, row, 8);
    a.branch(Cond::Ne, scratch, count, &row_next);
    a.load_word(row, row, 0);
    a.branch_const(Cond::Eq, row, 0, &row_next);
    a.li(index, 0);
    a.bind(&bytes);
    let matched = a.fresh("user_matched");
    let same = a.fresh("user_same");
    a.branch(Cond::Hs, index, count, &matched);
    a.ldrb(byte, row, index);
    a.ldrb(scratch, base, index);
    a.note("-- equal once both have bit 5 set: they differ in no other bit --");
    xor(a, byte, scratch);
    a.branch_const(Cond::Eq, byte, 0, &same);
    a.branch_const(Cond::Ne, byte, 0x20, &row_next);
    a.bind(&same);
    a.addi(index, 1);
    abi::emit_jump(a.e, &bytes);
    a.bind(&matched);
    a.li(id, W_USER);
    abi::emit_jump(a.e, &done);
    a.bind(&row_next);
    a.addi(id, 1);
    abi::emit_jump(a.e, &rows);
    a.bind(&unknown);
    a.li(id, W_UNKNOWN);
    a.bind(&done);
}

/// Emits `__rt_stream_include_open` and its cleanup callback.
pub(crate) fn emit_include_open(emitter: &mut Emitter) {
    emit_open(emitter);
    emit_unwind(emitter);
}

/// Emits `__rt_stream_include_open(name, name_len, fn, fn_len, flags, out)`.
fn emit_open(emitter: &mut Emitter) {
    assert!(GUARD - GUARD_BYTES >= KEPT_ERRNO && STAT - STAT_BYTES >= GUARD);
    assert!(FRAME - 16 >= STAT && FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: stream_include_open ---");
    emitter.label_global(INCLUDE_OPEN);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, INCLUDE_OPEN);
    setup(&mut a);
    resolve(&mut a);
    locate_for_open(&mut a);
    plain_open(&mut a);
    answer(&mut a);
}

/// Stores the arguments, links the cleanup record before anything is allocated, and copies
/// the name and the `include_path` into the work buffer.
fn setup(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    for (index, slot) in [NAME, NAME_LEN, FN, FN_LEN, FLAGS, OUT].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.li(t0, 0);
    for slot in [WORK, REAL] {
        a.store(t0, slot);
    }
    a.li(t0, -1);
    a.store(t0, FD);

    a.note("-- an allocation (in a hosted build) or a warning's error handler can throw: --");
    a.note("-- the record, linked before the first allocation, releases the buffers then --");
    let frame = if a.e.target.arch == Arch::X86_64 { "rbp" } else { "x29" };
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

    a.note("-- the directive a program changed wins over the startup value it published --");
    abi::emit_load_symbol_to_reg(a.e, t1, "_include_path_ptr", 0);
    abi::emit_load_symbol_to_reg(a.e, t2, "_include_path_len", 0);
    a.bri(Cond::Ne, t1, 0, "path_chosen");
    abi::emit_load_symbol_to_reg(a.e, t1, STARTUP_INCLUDE_PATH_WORDS[0], 0);
    abi::emit_load_symbol_to_reg(a.e, t2, STARTUP_INCLUDE_PATH_WORDS[1], 0);
    a.label("path_chosen");
    a.store(t1, INC);
    a.store(t2, INC_LEN);

    a.note("-- the work buffer: the name, the include_path, then room for every candidate --");
    a.load(ret, NAME_LEN);
    a.load(t0, INC_LEN);
    a.add(ret, t0);
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_diagnostic_file_len", 0);
    a.add(ret, t0);
    a.add(ret, ret);
    a.li(t0, max_path(a) + 64);
    a.add(ret, t0);
    a.call("__rt_heap_alloc");
    a.store(ret, WORK);
    a.li(t1, 0);
    a.load(t3, NAME);
    a.load(t2, NAME_LEN);
    a.append_bytes(ret, t1, t3, t2, [t4, t5]);
    a.li(t2, 0);
    a.strb(t2, ret, t1);
    a.addi(t1, 1);
    a.mov(t0, ret);
    a.add(t0, t1);
    a.li(t1, 0);
    a.load(t3, INC);
    a.load(t2, INC_LEN);
    a.append_bytes(t0, t1, t3, t2, [t4, t5]);
    a.li(t2, 0);
    a.strb(t2, t0, t1);
    a.store(t0, INC);
    a.addi(t1, 1);
    a.add(t0, t1);
    a.store(t0, TRY);
    a.li(ret, max_path(a));
    a.call("__rt_heap_alloc");
    a.store(ret, REAL);

}

/// Branches to the helper-local `name` when the flags do not ask for reports.
fn unless_reporting(a: &mut Asm<'_>, name: &str) {
    let [t0, t1, ..] = a.t;
    a.load(t0, FLAGS);
    a.li(t1, INCLUDE_REPORT);
    and(a, t0, t1);
    a.bri(Cond::Eq, t0, 0, name);
}

/// Sends `Warning: fn(): ` as the start of a diagnostic.
fn send_call_prefix(a: &mut Asm<'_>) {
    send_text(a, "_rt_warning_prefix");
    send_slots(a, FN, FN_LEN);
    send_text(a, "_include_open_call");
}

/// Warns `Unable to find the wrapper "<scheme>"` for the `SCHEME` characters at `URL`, which
/// php copies into a 32-byte buffer, so at most 31 of them. php warns whatever the flags.
fn warn_unknown_wrapper(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    send_call_prefix(a);
    send_text(a, "_include_open_unknown");
    let fits = a.fresh("unknown_name_fits");
    a.load(t1, SCHEME);
    a.branch_const(Cond::Ls, t1, 31, &fits);
    a.li(t1, 31);
    a.bind(&fits);
    a.load(t0, URL);
    send(a, t0, t1);
    send_text(a, "_include_open_unknown_end");
    finish(a);
}

/// Calls `realpath(arg0, REAL)` and jumps to the helper-local `resolved` when it succeeds.
/// php's `tsrm_realpath()` only `lstat()`s the components, which leaves `errno` alone when
/// they exist, while glibc's `realpath()` also `readlink()`s each one and keeps `EINVAL`
/// from the ones that are no link: a success puts back the `errno` from before the call, the
/// one php reports when the file it resolved is no regular file.
fn try_realpath(a: &mut Asm<'_>, resolved: &str) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let path = a.arg(0);
    a.store(path, OPEN);
    load_errno(a, t1);
    a.store(t1, KEPT_ERRNO);
    let (path, buffer) = (a.arg(0), a.arg(1));
    a.load(path, OPEN);
    a.load(buffer, REAL);
    libc(a, "realpath");
    let failed = a.fresh("realpath_failed");
    a.branch_const(Cond::Eq, ret, 0, &failed);
    let accessor = errno_accessor(a);
    libc(a, accessor);
    a.li(t0, 0);
    a.load(t1, KEPT_ERRNO);
    a.store32(t1, ret, t0);
    a.jmp(resolved);
    a.bind(&failed);
}

/// Strips the `file://` scheme of the URL at `URL` (`SCHEME` characters long) into `arg0`,
/// as php's lookup does: `file://localhost/` drops the host, any other host is remote and
/// jumps to the helper-local `remote` (warning first under `REPORT_ERRORS` when `report`
/// holds), and the run of slashes that follows keeps its last one.
fn strip_file_url(a: &mut Asm<'_>, remote: &str, report: bool) {
    let [t0, t1, t2, t3, t4, _] = a.t;
    a.load(t0, URL);
    a.load(t1, SCHEME);
    let local = a.fresh("file_local");
    let host = a.fresh("file_host");
    let slashes = a.fresh("file_slashes");
    let stripped = a.fresh("file_stripped");
    a.note("-- file://localhost/ in any case: the host is skipped --");
    a.li(t2, 0);
    for expected in "file://localhost/".bytes() {
        a.ldrb(t3, t0, t2);
        if expected.is_ascii_alphabetic() {
            a.li(t4, 0x20);
            or(a, t3, t4);
        }
        a.branch_const(Cond::Ne, t3, expected as i64, &host);
        a.addi(t2, 1);
    }
    a.mov(t2, t1);
    a.addi(t2, 13);
    abi::emit_jump(a.e, &slashes);
    a.bind(&host);
    a.note("-- any other host is remote --");
    a.mov(t2, t1);
    a.addi(t2, 3);
    a.ldrb(t3, t0, t2);
    a.branch_const(Cond::Eq, t3, 0, &local);
    a.branch_const(Cond::Eq, t3, b'/' as i64, &local);
    if report {
        unless_reporting(a, remote);
        send_call_prefix(a);
        send_text(a, "_include_open_remote");
        send_slots(a, NAME, NAME_LEN);
        finish(a);
    }
    a.jmp(remote);
    a.bind(&local);
    a.mov(t2, t1);
    a.addi(t2, 2);
    a.bind(&slashes);
    a.note("-- step over the slashes, then back onto the last one --");
    a.ldrb(t3, t0, t2);
    a.branch_const(Cond::Ne, t3, b'/' as i64, &stripped);
    a.addi(t2, 1);
    abi::emit_jump(a.e, &slashes);
    a.bind(&stripped);
    a.subi(t2, 1);
    a.add(t0, t2);
    let argument = a.arg(0);
    a.mov(argument, t0);
}

/// Resolves the name as `php_resolve_path()` does, into `REAL`: jumps to `resolved` when a
/// candidate resolves, and to `unresolved` when none does.
fn resolve(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.note("-- php_resolve_path(): a scheme:// name resolves through the plain wrapper only --");
    a.load(t0, WORK);
    scan_scheme(a, t0, t1, [t2, t3]);
    let not_url = a.local("name_not_url");
    require_url(a, t0, t1, &not_url, [t2, t3]);
    a.store(t1, SCHEME);
    a.store(t0, URL);
    match_wrapper(a, t0, t1, t2, [t3, t4, t5, a.ret]);
    a.bri(Cond::Eq, t2, W_FILE, "name_file_url");
    a.bri(Cond::Ne, t2, W_UNKNOWN, "unresolved");
    warn_unknown_wrapper(a);
    let argument = a.arg(0);
    a.load(argument, WORK);
    try_realpath(a, "resolved");
    a.jmp("unresolved");
    a.label("name_file_url");
    strip_file_url(a, "unresolved", false);
    try_realpath(a, "resolved");
    a.jmp("unresolved");

    a.label("name_not_url");
    a.note("-- ./, ../ and absolute names, or an empty include_path: realpath() alone --");
    a.load(t0, WORK);
    a.li(t3, 0);
    a.ldrb(t1, t0, t3);
    a.bri(Cond::Eq, t1, b'/' as i64, "realpath_only");
    a.bri(Cond::Ne, t1, b'.' as i64, "include_path");
    a.li(t3, 1);
    a.ldrb(t1, t0, t3);
    a.bri(Cond::Eq, t1, b'/' as i64, "realpath_only");
    a.bri(Cond::Ne, t1, b'.' as i64, "include_path");
    a.li(t3, 2);
    a.ldrb(t1, t0, t3);
    a.bri(Cond::Eq, t1, b'/' as i64, "realpath_only");
    a.label("include_path");
    a.load(t1, INC_LEN);
    a.bri(Cond::Ne, t1, 0, "entries");
    a.label("realpath_only");
    let argument = a.arg(0);
    a.load(argument, WORK);
    try_realpath(a, "resolved");
    a.jmp("unresolved");

    include_path_entries(a);
    executing_directory(a);
}

/// Tries the name under each `include_path` entry, split on `:` (an empty entry is the root),
/// as `php_resolve_path()` does; a `scheme://` entry goes through the wrapper lookup, and a
/// `phar://` candidate php's `url_stat` finds is opened, its failed open ending the search,
/// while one it does not find moves on to the next entry.
fn include_path_entries(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("entries");
    a.li(t0, 0);
    a.store(t0, CURSOR);
    a.label("entry");
    a.load(t0, CURSOR);
    a.bri(Cond::Lt, t0, 0, "executing_directory");
    a.load(t1, INC);
    a.add(t1, t0);
    a.li(t3, 0);
    a.ldrb(t2, t1, t3);
    a.bri(Cond::Eq, t2, 0, "executing_directory");
    a.store(t1, URL);
    a.note("-- a scheme:// entry, but not ..://, keeps its own colon --");
    scan_scheme(a, t1, t2, [t3, t4]);
    a.store(t2, SCHEME);
    a.mov(t5, t2);
    let plain_entry = a.local("entry_plain");
    require_url(a, t1, t2, &plain_entry, [t3, t4]);
    a.bri(Cond::Ne, t2, 2, "entry_wrapper");
    a.li(t4, 0);
    a.ldrb(t3, t1, t4);
    a.bri(Cond::Ne, t3, b'.' as i64, "entry_wrapper");
    a.li(t4, 1);
    a.ldrb(t3, t1, t4);
    a.bri(Cond::Eq, t3, b'.' as i64, "entry_plain");
    a.label("entry_wrapper");
    a.addi(t5, 3);
    a.jmp("entry_end");
    a.label("entry_plain");
    a.li(t5, 0);
    a.li(t2, 0);
    a.store(t2, SCHEME);
    a.label("entry_end");
    a.note("-- the entry ends at the next colon --");
    a.ldrb(t3, t1, t5);
    a.bri(Cond::Eq, t3, 0, "entry_last");
    a.bri(Cond::Eq, t3, b':' as i64, "entry_colon");
    a.addi(t5, 1);
    a.jmp("entry_end");
    a.label("entry_last");
    a.li(t3, -1);
    a.store(t3, CURSOR);
    a.jmp("entry_bounded");
    a.label("entry_colon");
    a.load(t3, CURSOR);
    a.add(t3, t5);
    a.addi(t3, 1);
    a.store(t3, CURSOR);
    a.label("entry_bounded");
    a.note("-- php skips an entry whose candidate would not fit MAXPATHLEN --");
    a.mov(t3, t5);
    a.load(t4, NAME_LEN);
    a.add(t3, t4);
    a.addi(t3, 2);
    a.li(t4, max_path(a));
    a.br(Cond::Hs, t3, t4, "entry");
    a.load(t0, TRY);
    a.li(t2, 0);
    a.append_bytes(t0, t2, t1, t5, [t3, t4]);
    a.li(t3, b'/' as i64);
    a.strb(t3, t0, t2);
    a.addi(t2, 1);
    a.load(t1, WORK);
    a.load(t5, NAME_LEN);
    a.append_bytes(t0, t2, t1, t5, [t3, t4]);
    a.li(t3, 0);
    a.strb(t3, t0, t2);
    a.store(t0, URL);
    a.store(t2, TRY_LEN);
    a.load(t1, SCHEME);
    a.bri(Cond::Eq, t1, 0, "entry_realpath");
    a.note("-- a wrapper entry: unknown schemes warn and fall back to a plain path; of the --");
    a.note("-- other wrappers an include can reach, only phar has a url_stat that php asks --");
    match_wrapper(a, t0, t1, t2, [t3, t4, t5, a.ret]);
    a.bri(Cond::Eq, t2, W_FILE, "entry_file_url");
    a.bri(Cond::Eq, t2, W_PHAR, "entry_phar");
    a.bri(Cond::Ne, t2, W_UNKNOWN, "entry");
    warn_unknown_wrapper(a);
    a.label("entry_realpath");
    let argument = a.arg(0);
    a.load(argument, URL);
    try_realpath(a, "resolved");
    a.jmp("entry");
    a.label("entry_file_url");
    strip_file_url(a, "entry", false);
    try_realpath(a, "resolved");
    a.jmp("entry");
    a.label("entry_phar");
    a.note("-- php keeps the first phar candidate its url_stat finds and opens it: one it --");
    a.note("-- does not find moves on, and a failed open (a directory, say) ends the search --");
    let (url, url_len) = (a.arg(0), a.arg(1));
    a.load(url, URL);
    a.load(url_len, TRY_LEN);
    a.call("__rt_phar_url_stat");
    a.bri(Cond::Eq, a.ret, 0, "entry");
    let (url, url_len) = (a.arg(0), a.arg(1));
    a.load(url, URL);
    a.load(url_len, TRY_LEN);
    a.call("__rt_phar_read_entry");
    a.bri(Cond::Ge, a.ret, 0, "entry_phar_read");
    a.note("-- php settled on the candidate and its open failed: the warning names it --");
    a.load(t0, URL);
    a.store(t0, SHOWN);
    a.load(t0, TRY_LEN);
    a.store(t0, SHOWN_LEN);
    fail_open_with(a, "_include_open_operation_failed");
    a.label("entry_phar_read");
    a.symbol(t0, INCLUDE_PHAR_WORD);
    a.li(t1, 1);
    a.store_word(t1, t0, 0);
    a.jmp("opened");
}

/// Tries the name beside the executing file, `php_resolve_path()`'s last candidate.
fn executing_directory(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("executing_directory");
    a.symbol(t0, "_php_diagnostic_file_len");
    a.load_word(t1, t0, 0);
    a.symbol(t0, "_php_diagnostic_file");
    a.load_word(t0, t0, 0);
    a.label("directory_scan");
    a.bri(Cond::Eq, t1, 0, "unresolved");
    a.subi(t1, 1);
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Ne, t2, b'/' as i64, "directory_scan");
    a.bri(Cond::Eq, t1, 0, "unresolved");
    a.mov(t3, t1);
    a.load(t4, NAME_LEN);
    a.add(t3, t4);
    a.addi(t3, 2);
    a.li(t4, max_path(a));
    a.br(Cond::Hs, t3, t4, "unresolved");
    a.load(t5, TRY);
    a.li(t2, 0);
    a.append_bytes(t5, t2, t0, t1, [t3, t4]);
    a.li(t3, b'/' as i64);
    a.strb(t3, t5, t2);
    a.addi(t2, 1);
    a.load(t0, WORK);
    a.load(t1, NAME_LEN);
    a.append_bytes(t5, t2, t0, t1, [t3, t4]);
    a.li(t3, 0);
    a.strb(t3, t5, t2);
    let argument = a.arg(0);
    a.mov(argument, t5);
    try_realpath(a, "resolved");
    a.jmp("unresolved");
}

/// The open of a name `php_resolve_path()` left unresolved: the wrapper lookup, then the
/// plain-files opener, or the wrapper that opens the name itself.
fn locate_for_open(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.label("resolved");
    a.note("-- resolved: the real path opens as is, and the warnings name it --");
    a.load(t0, REAL);
    a.store(t0, OPEN);
    a.store(t0, SHOWN);
    let argument = a.arg(0);
    a.mov(argument, t0);
    libc(a, "strlen");
    a.store(ret, SHOWN_LEN);
    a.jmp("open");

    a.label("unresolved");
    a.load(t0, NAME);
    a.load(t1, NAME_LEN);
    a.store(t0, SHOWN);
    a.store(t1, SHOWN_LEN);
    a.load(t0, WORK);
    a.store(t0, URL);
    scan_scheme(a, t0, t1, [t2, t3]);
    a.store(t1, SCHEME);
    a.note("-- a protocol is scheme:// with two characters or more, or data: --");
    let not_url = a.local("open_data");
    require_url(a, t0, t1, &not_url, [t2, t3]);
    a.jmp("open_protocol");
    a.label("open_data");
    a.bri(Cond::Ne, t1, 4, "expand");
    for (offset, expected) in "data:".bytes().enumerate() {
        a.li(t2, offset as i64);
        a.ldrb(t3, t0, t2);
        a.bri(Cond::Ne, t3, expected as i64, "expand");
    }
    a.label("open_protocol");
    match_wrapper(a, t0, t1, t2, [t3, t4, t5, ret]);
    a.bri(Cond::Eq, t2, W_FILE, "open_file_url");
    a.bri(Cond::Eq, t2, W_GLOB, "open_glob");
    a.bri(Cond::Eq, t2, W_UNKNOWN, "open_unknown");
    a.bri(Cond::Lt, t2, W_URL_FIRST, "open_other");
    a.bri(Cond::Gt, t2, W_URL_LAST, "open_other");
    a.note("-- an include refuses every URL wrapper --");
    unless_reporting(a, "failed");
    send_call_prefix(a);
    a.load(t0, URL);
    a.load(t1, SCHEME);
    send(a, t0, t1);
    send_text(a, "_include_open_url_disabled");
    finish(a);
    a.label("open_no_wrapper");
    fail_open_with(a, "_include_open_no_wrapper");
    a.label("open_glob");
    fail_open_with(a, "_include_open_no_open");
    a.label("open_unknown");
    warn_unknown_wrapper(a);
    a.jmp("expand");
    a.label("open_file_url");
    strip_file_url(a, "open_no_wrapper", true);
    a.jmp("expand_from");

    a.label("open_other");
    a.note("-- php's php:// opener refuses input, stdin and fd/ for an include --");
    a.bri(Cond::Ne, t2, W_PHP, "wrapper");
    a.load(t0, URL);
    a.addi(t0, 6);
    for name in ["input", "stdin"] {
        let next = a.fresh("php_allowed");
        ci_equal(a, t0, name, &next, [t1, t3, t4]);
        a.jmp("php_refused");
        a.bind(&next);
    }
    let not_fd = a.local("php_not_fd");
    ci_prefix(a, t0, "fd/", &not_fd, [t1, t3, t4]);
    a.label("php_refused");
    fail_open_with(a, "_include_open_operation_failed");
    a.label("php_not_fd");
    let not_filter = a.local("wrapper");
    ci_prefix(a, t0, "filter/", &not_filter, [t1, t3, t4]);
    a.li(t2, W_FILTER);
    a.label("wrapper");
    not_a_phar_stream(a);
    a.load(t0, OUT);
    a.store_word(t2, t0, 16);
    a.li(t0, INCLUDE_WRAPPER);
    a.store(t0, URL);
    a.jmp("answer");

    expand(a);
}

/// `expand_filepath()` with `CWD_EXPAND`: a relative path goes under the working directory,
/// then `.`, `..` and repeated slashes fold lexically, without looking at the file system.
/// Enters at `expand` with the path in the name copy, or at `expand_from` with its pointer in
/// `arg0`; the folded path lands in `TRY` and becomes `OPEN`.
fn expand(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.label("expand");
    let argument = a.arg(0);
    a.load(argument, WORK);
    a.label("expand_from");
    let argument = a.arg(0);
    a.store(argument, URL);
    a.mov(t0, argument);
    a.li(t2, 0);
    a.ldrb(t1, t0, t2);
    a.load(t3, TRY);
    a.li(t2, 0);
    a.bri(Cond::Eq, t1, b'/' as i64, "expand_copy");
    a.note("-- a relative path: the working directory first --");
    let (buffer, size) = (a.arg(0), a.arg(1));
    a.load(buffer, TRY);
    a.li(size, max_path(a));
    libc(a, "getcwd");
    a.load(t3, TRY);
    a.li(t2, 0);
    a.bri(Cond::Eq, ret, 0, "expand_copy");
    a.label("expand_cwd_end");
    a.ldrb(t1, t3, t2);
    a.bri(Cond::Eq, t1, 0, "expand_cwd_done");
    a.addi(t2, 1);
    a.jmp("expand_cwd_end");
    a.label("expand_cwd_done");
    a.li(t1, b'/' as i64);
    a.strb(t1, t3, t2);
    a.addi(t2, 1);
    a.label("expand_copy");
    a.load(t0, URL);
    a.li(t4, 0);
    a.label("expand_copy_byte");
    a.ldrb(t1, t0, t4);
    a.strb(t1, t3, t2);
    a.bri(Cond::Eq, t1, 0, "expand_fold");
    a.addi(t2, 1);
    a.addi(t4, 1);
    a.jmp("expand_copy_byte");

    a.label("expand_fold");
    a.li(t0, 0);
    a.ldrb(t1, t3, t0);
    a.bri(Cond::Ne, t1, b'/' as i64, "expand_done");
    a.note("-- t2 reads the next component, t4 writes the folded path after its first slash --");
    a.li(t2, 1);
    a.li(t4, 1);
    a.label("fold_component");
    a.ldrb(t1, t3, t2);
    a.bri(Cond::Ne, t1, b'/' as i64, "fold_start");
    a.addi(t2, 1);
    a.jmp("fold_component");
    a.label("fold_start");
    a.bri(Cond::Eq, t1, 0, "fold_end");
    a.mov(t0, t2);
    a.label("fold_scan");
    a.ldrb(t1, t3, t2);
    a.bri(Cond::Eq, t1, 0, "fold_scanned");
    a.bri(Cond::Eq, t1, b'/' as i64, "fold_scanned");
    a.addi(t2, 1);
    a.jmp("fold_scan");
    a.label("fold_scanned");
    a.mov(t5, t2);
    a.sub(t5, t0);
    a.ldrb(t1, t3, t0);
    a.bri(Cond::Ne, t1, b'.' as i64, "fold_keep");
    a.bri(Cond::Eq, t5, 1, "fold_component");
    a.bri(Cond::Ne, t5, 2, "fold_keep");
    a.mov(t1, t0);
    a.addi(t1, 1);
    a.ldrb(t1, t3, t1);
    a.bri(Cond::Ne, t1, b'.' as i64, "fold_keep");
    a.note("-- .. drops the last folded component, never the root --");
    a.label("fold_parent");
    a.bri(Cond::Ls, t4, 1, "fold_component");
    a.subi(t4, 1);
    a.ldrb(t1, t3, t4);
    a.bri(Cond::Ne, t1, b'/' as i64, "fold_parent");
    a.jmp("fold_component");
    a.label("fold_keep");
    a.bri(Cond::Eq, t4, 1, "fold_copy");
    a.li(t1, b'/' as i64);
    a.strb(t1, t3, t4);
    a.addi(t4, 1);
    a.label("fold_copy");
    a.br(Cond::Hs, t0, t2, "fold_component");
    a.ldrb(t1, t3, t0);
    a.strb(t1, t3, t4);
    a.addi(t0, 1);
    a.addi(t4, 1);
    a.jmp("fold_copy");
    a.label("fold_end");
    a.li(t1, 0);
    a.strb(t1, t3, t4);
    a.label("expand_done");
    a.store(t3, OPEN);
}

/// Records that this open did not read a `phar://` `include_path` entry. A warning earlier in
/// the same open (an unknown wrapper, say) runs the error handler, whose PHP code may have run
/// a nested include-style open that set `_include_open_phar`; only the open that ends here
/// decides what the caller's cast check reads. Clobbers `t0` and `t1`.
fn not_a_phar_stream(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    a.symbol(t0, INCLUDE_PHAR_WORD);
    a.li(t1, 0);
    a.store_word(t1, t0, 0);
}

/// Opens `OPEN` read-only and keeps it only when it is a regular file, as php's plain-files
/// opener does for an include, then answers with the descriptor and its size.
fn plain_open(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.label("open");
    not_a_phar_stream(a);
    let (path, flags) = (a.arg(0), a.arg(1));
    a.load(path, OPEN);
    a.li(flags, 0);
    libc(a, "open");
    a.sign_extend(ret, 4);
    a.bri(Cond::Ge, ret, 0, "opened");
    fail_open_with_errno(a);
    a.label("opened");
    a.store(ret, FD);
    a.note("-- fstat(): anything but a regular file is refused, with the errno php has then --");
    let (descriptor, buffer) = (a.arg(0), a.arg(1));
    a.mov(descriptor, ret);
    a.area(buffer, STAT);
    fstat(a);
    a.load(t0, OUT);
    a.li(t1, 0);
    a.store_word(t1, t0, 8);
    a.bri(Cond::Ne, ret, 0, "kept");
    a.area(t0, STAT);
    let (mode_offset, mode_width) = stat_mode_field(a);
    a.li(t1, mode_offset);
    a.load_le(t1, t0, t1, mode_width);
    a.li(ret, 0xf000);
    and(a, t1, ret);
    a.li(ret, 0x8000);
    a.br(Cond::Eq, t1, ret, "regular");
    a.load(ret, FD);
    let descriptor = a.arg(0);
    a.mov(descriptor, ret);
    libc(a, "close");
    a.li(t0, -1);
    a.store(t0, FD);
    fail_open_with_errno(a);
    a.label("regular");
    let size_offset = a.e.platform.stat_size_offset();
    a.load_word(t1, t0, size_offset);
    a.load(t0, OUT);
    a.store_word(t1, t0, 8);
    a.label("kept");
    a.load(t0, OUT);
    a.load(t1, FD);
    a.store_word(t1, t0, 0);
    a.li(t1, -1);
    a.store(t1, FD);
    a.li(t0, INCLUDE_OPENED);
    a.store(t0, URL);
    a.jmp("answer");
}

/// Warns, under `REPORT_ERRORS`, that the open of `SHOWN` failed with `reason`, then answers
/// that nothing opened.
fn fail_open_with(a: &mut Asm<'_>, reason: &str) {
    unless_reporting(a, "failed");
    send_open_prefix(a);
    send_text(a, reason);
    finish(a);
    a.jmp("failed");
}

/// Sends `Warning: fn(SHOWN): Failed to open stream: `, the path without its URL password as
/// `php_stream_display_wrapper_errors()` shows it.
fn send_open_prefix(a: &mut Asm<'_>) {
    send_text(a, "_rt_warning_prefix");
    send_slots(a, FN, FN_LEN);
    send_text(a, "_include_open_paren");
    send_url_slots(a, SHOWN, SHOWN_LEN);
    send_text(a, "_include_open_failed");
}

/// Warns, under `REPORT_ERRORS`, that the open of `SHOWN` failed with `strerror(errno)`, then
/// answers that nothing opened.
fn fail_open_with_errno(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    load_errno(a, t0);
    a.store(t0, ERRNO);
    unless_reporting(a, "failed");
    send_open_prefix(a);
    send_strerror(a, ERRNO, URL);
    finish(a);
    a.jmp("failed");
}

/// The answer: the record is unlinked and the buffers are freed; `URL` holds the status.
fn answer(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.label("failed");
    a.li(t0, 0);
    a.store(t0, URL);
    a.label("answer");
    let record = a.arg(0);
    a.area(record, GUARD);
    a.call("__rt_exception_unguard_owned");
    for slot in [WORK, REAL] {
        a.load(ret, slot);
        a.call("__rt_heap_free_safe");
    }
    a.load(ret, URL);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_stream_include_open_unwind(frame)`: frees the buffers and closes the
/// descriptor of an include-style open whose warning handler threw.
fn emit_unwind(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_include_open unwind cleanup ---");
    emitter.label_global(UNWIND);
    abi::emit_frame_prologue(emitter, UNWIND_FRAME);
    let mut a = Asm::new(emitter, UNWIND);
    let [t0, ..] = a.t;
    let ret = a.ret;
    let frame = a.arg(0);
    a.store(frame, 8);
    for slot in [WORK, REAL] {
        a.load(t0, 8);
        a.subi(t0, slot as u32);
        a.load_word(ret, t0, 0);
        a.call("__rt_heap_free_safe");
    }
    a.load(t0, 8);
    a.subi(t0, FD as u32);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Lt, t0, 0, "closed");
    let descriptor = a.arg(0);
    a.mov(descriptor, t0);
    libc(&mut a, "close");
    a.label("closed");
    abi::emit_frame_restore(a.e, UNWIND_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target emits the include-style open with its cleanup record linked
    /// before the first warning can run and unlinked before it answers.
    #[test]
    fn include_open_is_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_include_open(&mut emitter);
            let assembly = emitter.output();
            for symbol in [INCLUDE_OPEN, UNWIND] {
                assert!(assembly.contains(&format!("{symbol}:")), "{name}: {symbol}");
            }
            let linked = assembly.find("_exc_call_frame_top").expect("record linked");
            let warned = assembly.find("__rt_diag_warning").expect("warnings");
            let unlinked = assembly.find("__rt_exception_unguard_owned").expect("record unlinked");
            assert!(linked < warned && warned < unlinked, "{name}");
        }
    }
}
