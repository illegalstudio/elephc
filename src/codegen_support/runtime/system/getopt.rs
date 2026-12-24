//! Purpose:
//! Emits `__rt_getopt`, the runtime behind PHP's `getopt()`: it parses the process arguments
//! against the short and long option specifications and returns PHP's array of options.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The `getopt()` lowering (`crate::codegen::lower_inst::builtins::getopt`), which takes
//!   `GETOPT_DEFERRED_THROW` and `GETOPT_LONG_OPTIONS` and reads `GETOPT_REST_INDEX` right
//!   after the call, then calls `__rt_getopt_settle` once `$rest_index` holds the final index.
//!
//! Key details:
//! - A port of php-src `PHP_FUNCTION(getopt)` (`ext/standard/basic_functions.c`) and of
//!   `php_getopt()` (`main/getopt.c`), written once for both architectures on
//!   `crate::codegen_support::runtime::portable`. Its quirks are kept: the short
//!   specification stops at its first byte that is not a letter or a digit, an optional
//!   value is only taken attached (`-v1`, `-v=1`, `--name=1`), a required value takes the
//!   next argument whatever it looks like, an unknown option is skipped, a `--name=` whose
//!   `=` is the last byte matches no option, and parsing stops at the first argument that is
//!   not an option, at `-` and after `--`.
//! - The arguments are the ones the process received (`_global_argc` / `_global_argv`). In
//!   the PHP CLI `getopt()` reads the array the SAPI built at startup, which a script that
//!   rewrites `$_SERVER['argv']` or `$argv` does not change.
//! - Arguments: the short specification's pointer and length, and the address of a borrowed
//!   tag/payload cell holding `$long_options` (null when the call passed none). Each long
//!   option goes through `__rt_implode_cast_string`, PHP's string conversion of a boxed value:
//!   the `Array to string conversion` warning, an object's `__toString()`, and the `Error` an
//!   object without one throws. The name is cut at its first NUL byte as php-src's `estrdup()`
//!   copy is.
//! - That conversion runs PHP code that can reassign the variable the borrowed cell came
//!   from, which would free its array: the walk holds its own reference to the long options
//!   (an indexed array's projection, or the hash retained), as php-src's by-value parameter
//!   does. Like that parameter, the reference outlives the call: `__rt_getopt` hands it to its
//!   caller through `GETOPT_LONG_OPTIONS`, and the settle releases it after the `$rest_index`
//!   store, so a destructor it runs sees the final index and runs no earlier than in php.
//! - The conversion can also throw. php-src goes on with the exception pending: the later
//!   conversions run no PHP code, the arguments are parsed to the end, `$rest_index` takes the
//!   final index, and only then does the exception leave. So the conversion runs below its own
//!   exception boundary (`__rt_getopt_cast`) and the first throwable waits in
//!   `GETOPT_DEFERRED_THROW`. The caller takes it out of the word right after the call, so a
//!   `getopt()` that a destructor runs during the `$rest_index` store finds the word clear, and
//!   hands it to `__rt_getopt_settle` after that store. The settle releases the long options
//!   below an exception boundary (`__rt_getopt_release`): a destructor that throws there
//!   throws in place of the waiting throwable, which becomes its previous one, as php-src's
//!   destructor call chains a pending exception. Then the settle releases the result and
//!   throws. Nothing unwinds through `__rt_getopt` itself, which runs no PHP code once a
//!   conversion threw.
//! - The table of options lives in one heap block of 32-byte entries: the option byte (0 for
//!   a long option), how much value it takes (0 none, 1 required, 2 optional), and the
//!   long name's heap copy and length. The block and the copies are freed before returning.
//! - The result is a fresh `Mixed` cell boxing a hash. An option name that is an integer
//!   numeric string (`is_numeric_string()` answers `IS_LONG`) is an integer key unless it has
//!   more than one byte and starts with `0`. A value is a string copy, or `false` when the
//!   option took none. A repeated option turns its entry into a list of every value, in place.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// The data word the lowering reads `$rest_index` from: the index of the first argument
/// `getopt()` did not parse.
pub(crate) const GETOPT_REST_INDEX: &str = "_rt_getopt_optind";

// Runtime value tags.
const TAG_STRING: i64 = 1;
const TAG_BOOL: i64 = 3;
const TAG_ARRAY: i64 = 4;
const TAG_HASH: i64 = 5;
const TAG_MIXED: i64 = 7;
/// The hash value type of an array of boxed or mixed values.
const HASH_VALUE_MIXED: i64 = 7;
/// The key length `__rt_hash_get` and `__rt_hash_set` read as "the key is an integer".
const INT_KEY: i64 = -1;

// Bytes of the argument syntax.
const DASH: i64 = b'-' as i64;
const COLON: i64 = b':' as i64;
const EQUALS: i64 = b'=' as i64;

// One entry of the option table.
const ENTRY_SHIFT: u32 = 5;
const E_CHAR: usize = 0;
const E_NEED: usize = 8;
const E_NAME: usize = 16;
const E_NAME_LEN: usize = 24;

// Frame slots.
const SHORT: usize = 8;
const SHORT_LEN: usize = 16;
const LONG_CELL: usize = 24;
const LONG_HASH: usize = 32;
const LONG_OWNED: usize = 40;
const OPTS: usize = 48;
const COUNT: usize = 56;
const ARGC: usize = 64;
const ARGV: usize = 72;
const OPTIND: usize = 80;
const OPTCHR: usize = 88;
const DASH_SEEN: usize = 96;
const ARG: usize = 104;
const ARG_START: usize = 112;
const ARG_END: usize = 120;
const ENTRY: usize = 128;
const OPTARG: usize = 136;
const RESULT: usize = 144;
const KEY: usize = 152;
const KEY_LEN: usize = 160;
const VALUE: usize = 168;
const VALUE_HIGH: usize = 176;
const TAG: usize = 184;
const CURSOR: usize = 192;
const INDEX: usize = 200;
const TEXT: usize = 208;
const TEXT_LEN: usize = 216;
const OWNED_TEXT: usize = 224;
const BOX: usize = 232;
/// One byte: the name of a short option, borrowed as its key.
const CHAR: usize = 240;
const FRAME: usize = 256;

// Slots of the argument parser that the long option pass borrows before it runs, and slots
// of the long option pass that recording a repeated option borrows after it.
const NEED: usize = ARG_END;
const NAME: usize = ENTRY;
const INNER: usize = CURSOR;
const OLD: usize = TEXT;
const OLD_HIGH: usize = TEXT_LEN;
const OLD_TAG: usize = OWNED_TEXT;

/// The data word where the throwable of a long option conversion waits, from the first
/// conversion that threw until the caller takes it, right after `__rt_getopt` returns. The
/// word is clear whenever `__rt_getopt` is entered.
pub(crate) const GETOPT_DEFERRED_THROW: &str = "_rt_getopt_deferred_throw";
/// The data word where `__rt_getopt` leaves its own reference to the long options (a hash,
/// or 0 without any) for its caller to take right after the call and release in the settle.
pub(crate) const GETOPT_LONG_OPTIONS: &str = "_rt_getopt_long_options";
/// php-src's string form of an array (`ZSTR_KNOWN(ZEND_STR_ARRAY_CAPITALIZED)`).
pub(crate) const GETOPT_ARRAY_TEXT: &str = "_rt_getopt_array_text";
/// The conversion of one long option below its own exception boundary.
const CAST: &str = "__rt_getopt_cast";
/// The release of the long options below its own exception boundary.
const RELEASE: &str = "__rt_getopt_release";
/// The settle the caller runs after its `$rest_index` store.
const SETTLE: &str = "__rt_getopt_settle";
// Frame slots of the settle, below its frame pointer: the call's result, the throwable to
// throw, and one a destructor threw while the long options were released.
const SETTLE_FRAME: usize = 48;
const SETTLE_RESULT: usize = 8;
const SETTLE_THROWN: usize = 16;
const SETTLE_RAISED: usize = 24;

// The box being converted and its runtime tag: the parser's key slots, which only the
// parser uses, after the long option pass.
const CAST_BOX: usize = KEY;
const CAST_TAG: usize = KEY_LEN;
// Runtime tags a conversion with a throwable waiting treats apart.
const TAG_OBJECT: i64 = 6;
const TAG_CALLABLE: i64 = 10;
/// php's `E_WARNING`, the level of `Array to string conversion`.
const E_WARNING: i64 = 2;

/// Emits `__rt_getopt` for the active target.
pub fn emit_getopt(emitter: &mut Emitter) {
    // The frame's top sixteen bytes hold the saved frame pointer and return address.
    assert!(FRAME - 16 >= CHAR && FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: getopt ---");
    emitter.label_global("__rt_getopt");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_getopt");
    for (index, slot) in [SHORT, SHORT_LEN, LONG_CELL].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    let [t0, ..] = a.t;
    a.li(t0, 0);
    for slot in [LONG_HASH, LONG_OWNED, OPTS, COUNT, OWNED_TEXT, BOX] {
        a.store(t0, slot);
    }
    load_long_options(&mut a);
    allocate_table(&mut a);
    parse_short_options(&mut a);
    parse_long_options(&mut a);
    parse_arguments(&mut a);
    finish(&mut a);
    emit_cast(emitter);
    emit_release(emitter);
    emit_settle(emitter);
}

/// Emits `__rt_getopt_cast(cell, out)`: `__rt_implode_cast_string` of the borrowed box `cell`
/// below an exception boundary. It answers 0 with the string form's length in `out[0]` and
/// its pointer in `out[1]` (the `TEXT_LEN` and `TEXT` slots of the caller), or 2 with the
/// throwable left in `_exc_value`.
fn emit_cast(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: getopt long option conversion ---");
    crate::codegen_support::runtime::exceptions::emit_protected(emitter, CAST, cast_body);
}

/// Converts the box the boundary kept and writes the string form through the output words.
fn cast_body(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, result, 224);
    abi::emit_call_label(emitter, "__rt_implode_cast_string");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x10, [sp, #232]");                         // the caller's output words
            emitter.instruction("str x2, [x10]");                               // the string form's length, in the TEXT_LEN slot
            emitter.instruction("str x1, [x10, #8]");                           // its pointer, in the TEXT slot above it
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10, QWORD PTR [rsp + 232]");              // the caller's output words
            emitter.instruction("mov QWORD PTR [r10], rdx");                    // the string form's length, in the TEXT_LEN slot
            emitter.instruction("mov QWORD PTR [r10 + 8], rax");                // its pointer, in the TEXT slot above it
        }
    }
}

/// The registers `__rt_getopt_settle` takes the taken throwable and long options in, besides
/// the result register. The register allocator never hands them out, so the caller can load
/// the three operands one after another without one load overwriting another operand's home.
pub(crate) fn getopt_settle_input_regs(arch: Arch) -> [&'static str; 2] {
    match arch {
        Arch::AArch64 => ["x1", "x2"],
        Arch::X86_64 => ["rdx", "rcx"],
    }
}

/// Emits `__rt_getopt_release(hash)`: `__rt_decref_hash` of the long options below an
/// exception boundary. It answers 0, or 2 with what a destructor threw left in `_exc_value`.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: getopt long options release ---");
    crate::codegen_support::runtime::exceptions::emit_protected(emitter, RELEASE, release_body);
}

/// Releases the hash the boundary kept.
fn release_body(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, result, 224);
    abi::emit_call_label(emitter, "__rt_decref_hash");
}

/// Emits `__rt_getopt_settle(result, thrown, long)`, which the caller runs once `$rest_index`
/// holds the final index, with the call's result (the box in the result register), and in
/// `getopt_settle_input_regs` the throwable and the long options it took right after the call
/// (0 for none). The long options go first, below their own boundary: what a destructor
/// throws there takes the place of the throwable, with it as its previous. With nothing to
/// throw it returns, else it releases the result and throws.
fn emit_settle(emitter: &mut Emitter) {
    // The frame's top sixteen bytes hold the saved frame pointer and return address.
    assert!(SETTLE_FRAME - 16 >= SETTLE_RAISED && SETTLE_FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: getopt settle ---");
    emitter.label_global(SETTLE);
    abi::emit_frame_prologue(emitter, SETTLE_FRAME);
    let [thrown, long] = getopt_settle_input_regs(emitter.target.arch);
    let older = match emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    };
    let mut a = Asm::new(emitter, SETTLE);
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.store(ret, SETTLE_RESULT);
    a.store(thrown, SETTLE_THROWN);
    a.bri(Cond::Eq, long, 0, "released");
    a.note("-- the long options go now, as php frees a by-value argument after the call --");
    let hash = a.arg(0);
    a.mov(hash, long);
    a.call(RELEASE);
    a.bri(Cond::Eq, ret, 0, "released");
    a.note("-- a destructor threw: it leaves instead, with the waiting throwable as previous --");
    a.symbol(t1, "_exc_value");
    a.load_word(ret, t1, 0);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.store(ret, SETTLE_RAISED);
    a.load(older, SETTLE_THROWN);
    a.bri(Cond::Eq, older, 0, "chained");
    a.load(ret, SETTLE_RAISED);
    a.call("__rt_exception_chain");
    a.label("chained");
    a.load(t0, SETTLE_RAISED);
    a.store(t0, SETTLE_THROWN);
    a.label("released");
    a.load(t0, SETTLE_THROWN);
    a.bri(Cond::Eq, t0, 0, "none");
    a.note("-- $rest_index holds the final index: the result goes and the throwable leaves --");
    a.load(ret, SETTLE_RESULT);
    a.call("__rt_decref_mixed");
    a.load(t0, SETTLE_THROWN);
    a.symbol(t1, "_exc_value");
    a.store_word(t0, t1, 0);
    abi::emit_frame_restore(a.e, SETTLE_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("none");
    abi::emit_frame_restore(a.e, SETTLE_FRAME);
    abi::emit_return(a.e);
}

/// Turns the `$long_options` cell into a hash this frame owns, and counts its entries into
/// `CURSOR`. The cell is borrowed, and converting an entry runs PHP code that can reassign the
/// variable it came from, so the walk keeps its own reference: an indexed array's projection,
/// or a retained hash. `LONG_OWNED` holds it until the pass hands it to the caller.
fn load_long_options(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.li(t0, 0);
    a.store(t0, CURSOR);
    a.note("-- the long options are walked as a hash: an indexed array through a projection --");
    a.load(ret, LONG_CELL);
    a.bri(Cond::Eq, ret, 0, "long_loaded");
    a.call("__rt_mixed_unbox");
    let [tag, low, _] = a.unboxed;
    a.bri(Cond::Eq, tag, TAG_HASH, "long_hash");
    a.bri(Cond::Ne, tag, TAG_ARRAY, "long_loaded");
    let array = a.arg(0);
    a.mov(array, low);
    a.call("__rt_array_to_hash");
    a.store(ret, LONG_OWNED);
    a.store(ret, LONG_HASH);
    a.jmp("long_count");
    a.label("long_hash");
    a.note("-- a hash is retained: the conversions run PHP code that can drop the caller's --");
    a.store(low, LONG_HASH);
    a.load(ret, LONG_HASH);
    a.call("__rt_incref");
    a.load(ret, LONG_HASH);
    a.store(ret, LONG_OWNED);
    a.label("long_count");
    let table = a.arg(0);
    a.load(table, LONG_HASH);
    a.call("__rt_hash_count");
    a.store(ret, CURSOR);
    a.label("long_loaded");
}

/// Allocates the option table: one entry per byte of the short specification and per long
/// option, which bounds both.
fn allocate_table(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.load(ret, SHORT_LEN);
    a.load(t0, CURSOR);
    a.add(ret, t0);
    a.addi(ret, 1);
    a.shl(ret, ENTRY_SHIFT);
    a.call("__rt_heap_alloc");
    a.store(ret, OPTS);
}

/// Loads the address of the table entry whose index is in `index` into `entry`.
fn entry_address(a: &mut Asm<'_>, entry: &str, index: &str) {
    a.load(entry, OPTS);
    a.shl(index, ENTRY_SHIFT);
    a.add(entry, index);
}

/// Fills one entry per leading letter or digit of the short specification, as php-src's
/// `parse_opts()`: a `:` after the byte makes its value required, `::` optional.
fn parse_short_options(a: &mut Asm<'_>) {
    let [i, len, text, byte, entry, need] = a.t;
    a.note("-- the short options: letters and digits, each followed by an optional : or :: --");
    a.li(i, 0);
    a.label("short_next");
    a.load(len, SHORT_LEN);
    a.br(Cond::Ge, i, len, "short_done");
    a.load(text, SHORT);
    a.ldrb(byte, text, i);
    a.bri(Cond::Lo, byte, b'0' as i64, "short_done");
    a.bri(Cond::Ls, byte, b'9' as i64, "short_alnum");
    a.bri(Cond::Lo, byte, b'A' as i64, "short_done");
    a.bri(Cond::Ls, byte, b'Z' as i64, "short_alnum");
    a.bri(Cond::Lo, byte, b'a' as i64, "short_done");
    a.bri(Cond::Hi, byte, b'z' as i64, "short_done");
    a.label("short_alnum");
    a.load(entry, COUNT);
    a.load(need, OPTS);
    a.shl(entry, ENTRY_SHIFT);
    a.add(entry, need);
    a.store_word(byte, entry, E_CHAR);
    a.li(need, 0);
    a.addi(i, 1);
    a.br(Cond::Ge, i, len, "short_store");
    a.ldrb(byte, text, i);
    a.bri(Cond::Ne, byte, COLON, "short_store");
    a.li(need, 1);
    a.addi(i, 1);
    a.br(Cond::Ge, i, len, "short_store");
    a.ldrb(byte, text, i);
    a.bri(Cond::Ne, byte, COLON, "short_store");
    a.li(need, 2);
    a.addi(i, 1);
    a.label("short_store");
    a.store_word(need, entry, E_NEED);
    a.li(byte, 0);
    a.store_word(byte, entry, E_NAME);
    a.store_word(byte, entry, E_NAME_LEN);
    a.load(byte, COUNT);
    a.addi(byte, 1);
    a.store(byte, COUNT);
    a.jmp("short_next");
    a.label("short_done");
}

/// Fills one entry per long option: its string form, cut at the first NUL byte, with one or
/// two trailing `:` turned into a required or optional value.
fn parse_long_options(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.note("-- the long options, each in its PHP string form --");
    a.li(t0, 0);
    a.store(t0, CURSOR);
    a.load(t0, LONG_HASH);
    a.bri(Cond::Eq, t0, 0, "long_done");
    a.label("long_next");
    let (table, cursor) = (a.arg(0), a.arg(1));
    a.load(table, LONG_HASH);
    a.load(cursor, CURSOR);
    a.call("__rt_hash_iter_next_value");
    let entry = a.entry;
    a.bri(Cond::Eq, entry[0], -1, "long_done");
    a.store(entry[0], CURSOR);
    a.store(entry[3], VALUE);
    a.store(entry[4], VALUE_HIGH);
    a.store(entry[5], TAG);
    a.li(t0, 0);
    a.store(t0, OWNED_TEXT);
    a.store(t0, BOX);
    a.load(t0, TAG);
    a.bri(Cond::Eq, t0, TAG_STRING, "long_string");
    a.bri(Cond::Eq, t0, TAG_MIXED, "long_mixed");
    let [tag, low, high] = a.boxed;
    a.load(low, VALUE);
    a.load(high, VALUE_HIGH);
    a.load(tag, TAG);
    a.call("__rt_mixed_from_value");
    a.store(ret, BOX);
    a.jmp("long_cast");
    a.label("long_mixed");
    a.load(ret, VALUE);
    a.label("long_cast");
    convert_long_option(a);
    a.label("long_string");
    a.load(t0, VALUE);
    a.store(t0, TEXT);
    a.load(t0, VALUE_HIGH);
    a.store(t0, TEXT_LEN);

    a.label("long_text");
    a.note("-- php-src copies the name as a C string: it ends at the first NUL byte --");
    a.li(t0, 0);
    a.load(t1, TEXT_LEN);
    a.load(t2, TEXT);
    a.label("long_nul");
    a.br(Cond::Ge, t0, t1, "long_nul_done");
    a.ldrb(t3, t2, t0);
    a.bri(Cond::Eq, t3, 0, "long_nul_done");
    a.addi(t0, 1);
    a.jmp("long_nul");
    a.label("long_nul_done");
    a.note("-- a trailing : makes the value required, a trailing :: optional --");
    a.li(t4, 0);
    a.bri(Cond::Eq, t0, 0, "long_colons");
    a.mov(t5, t0);
    a.subi(t5, 1);
    a.ldrb(t3, t2, t5);
    a.bri(Cond::Ne, t3, COLON, "long_colons");
    a.li(t4, 1);
    a.mov(t0, t5);
    a.bri(Cond::Eq, t0, 0, "long_colons");
    a.mov(t5, t0);
    a.subi(t5, 1);
    a.ldrb(t3, t2, t5);
    a.bri(Cond::Ne, t3, COLON, "long_colons");
    a.li(t4, 2);
    a.mov(t0, t5);
    a.label("long_colons");
    a.store(t0, TEXT_LEN);
    a.store(t4, NEED);

    a.note("-- keep a copy of the name in a new entry: the string form may be scratch --");
    a.mov(ret, t0);
    a.addi(ret, 1);
    a.call("__rt_heap_alloc");
    a.store(ret, NAME);
    a.load(t0, COUNT);
    entry_address(a, t1, t0);
    a.li(t2, 0);
    a.store_word(t2, t1, E_CHAR);
    a.load(t2, NEED);
    a.store_word(t2, t1, E_NEED);
    a.store_word(ret, t1, E_NAME);
    a.load(t2, TEXT_LEN);
    a.store_word(t2, t1, E_NAME_LEN);
    a.load(t0, COUNT);
    a.addi(t0, 1);
    a.store(t0, COUNT);
    let memcpy = a.e.target.extern_symbol("memcpy");
    let (destination, from, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(destination, NAME);
    a.load(from, TEXT);
    a.load(count, TEXT_LEN);
    a.call(&memcpy);
    a.note("-- release the string form and the box it was cast from --");
    a.note("-- a cast result is a heap block or scratch; the safe free skips scratch --");
    take_owner(a, ret, OWNED_TEXT);
    a.call("__rt_heap_free_safe");
    take_owner(a, ret, BOX);
    a.bri(Cond::Eq, ret, 0, "long_next");
    a.call("__rt_decref_mixed");
    a.jmp("long_next");

    a.label("long_done");
    a.note("-- the caller releases the long options after its $rest_index store, as php --");
    a.note("-- frees a by-value argument once the call returned --");
    take_owner(a, ret, LONG_OWNED);
    a.symbol(t1, GETOPT_LONG_OPTIONS);
    a.store_word(ret, t1, 0);
}

/// Turns the box in the result register into the long option's string form in `TEXT` /
/// `TEXT_LEN`, with `OWNED_TEXT` set when that form must be freed, then goes to `long_text`.
///
/// php-src's `zval_get_tmp_string()` goes on after a throw with the exception pending, and
/// `zend_call_function()` then returns at once, so the later conversions run no PHP code: an
/// object becomes `""` without its `__toString()` or a new `Error`, and an array `"Array"`,
/// warning only where no user handler would take the warning. The first conversion runs
/// below its own exception boundary, `__rt_getopt_cast`, and what it throws waits in
/// `GETOPT_DEFERRED_THROW`, which is also what tells the later conversions apart.
fn convert_long_option(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.store(ret, CAST_BOX);
    a.call("__rt_mixed_unbox");
    let tag = a.unboxed[0];
    a.store(tag, CAST_TAG);
    a.symbol(t1, GETOPT_DEFERRED_THROW);
    a.load_word(t0, t1, 0);
    a.bri(Cond::Ne, t0, 0, "cast_quiet");
    a.note("-- the conversion can run PHP code: a throw comes back as status 2 --");
    let (cell, out) = (a.arg(0), a.arg(1));
    a.load(cell, CAST_BOX);
    a.area(out, TEXT_LEN);
    a.call(CAST);
    a.bri(Cond::Eq, ret, 0, "cast_owned");
    a.note("-- the throwable waits while the parse goes on, as EG(exception) does --");
    a.symbol(t1, "_exc_value");
    a.load_word(t0, t1, 0);
    a.li(t2, 0);
    a.store_word(t2, t1, 0);
    a.symbol(t1, GETOPT_DEFERRED_THROW);
    a.store_word(t0, t1, 0);
    a.jmp("cast_fixed");

    a.label("cast_quiet");
    a.note("-- a throwable waits: no __toString(), no Error, no user handler --");
    a.load(t0, CAST_TAG);
    a.bri(Cond::Eq, t0, TAG_OBJECT, "cast_fixed");
    a.bri(Cond::Eq, t0, TAG_CALLABLE, "cast_fixed");
    a.bri(Cond::Eq, t0, TAG_ARRAY, "cast_array");
    a.bri(Cond::Ne, t0, TAG_HASH, "cast_plain");
    a.label("cast_array");
    a.note("-- a user handler that would take the warning is skipped, with the warning --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_error_handler_callable", 0);
    a.bri(Cond::Eq, t0, 0, "cast_plain");
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_error_handler_mask", 0);
    a.mov(t1, t0);
    a.shr(t1, E_WARNING.trailing_zeros());
    a.keep_low(t1, 1);
    a.bri(Cond::Ne, t1, 0, "cast_fixed");
    a.label("cast_plain");
    a.note("-- a scalar, or an array warning by the default path, runs no PHP code --");
    a.load(ret, CAST_BOX);
    a.call("__rt_implode_cast_string");
    let [text, text_len] = a.text;
    a.store(text, TEXT);
    a.store(text_len, TEXT_LEN);
    a.label("cast_owned");
    a.load(t0, TEXT);
    a.store(t0, OWNED_TEXT);
    a.jmp("long_text");

    a.label("cast_fixed");
    a.note("-- what threw, or was skipped: an array's form is Array, an object's is empty --");
    a.symbol(t0, GETOPT_ARRAY_TEXT);
    a.store(t0, TEXT);
    a.li(t1, 0);
    a.load(t2, CAST_TAG);
    a.bri(Cond::Eq, t2, TAG_ARRAY, "cast_array_text");
    a.bri(Cond::Ne, t2, TAG_HASH, "cast_text");
    a.label("cast_array_text");
    a.li(t1, 5);
    a.label("cast_text");
    a.store(t1, TEXT_LEN);
    a.jmp("long_text");
}

/// Moves the owner in frame slot `slot` into `dst` and clears the slot, so a later pass of
/// the loop cannot release it a second time.
fn take_owner(a: &mut Asm<'_>, dst: &str, slot: usize) {
    let [t0, ..] = a.t;
    a.load(dst, slot);
    a.li(t0, 0);
    a.store(t0, slot);
}

/// Runs php-src's `php_getopt()` over the process arguments and records every option.
fn parse_arguments(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.note("-- the result, and php_getopt()'s state --");
    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 8);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, RESULT);
    a.li(t0, 1);
    a.store(t0, OPTIND);
    a.li(t0, 0);
    a.store(t0, OPTCHR);
    a.store(t0, DASH_SEEN);
    abi::emit_load_symbol_to_reg(a.e, t0, "_global_argc", 0);
    a.store(t0, ARGC);
    abi::emit_load_symbol_to_reg(a.e, t0, "_global_argv", 0);
    a.store(t0, ARGV);

    a.label("next");
    a.li(t0, 0);
    a.store(t0, OPTARG);
    a.load(t0, OPTIND);
    a.load(t1, ARGC);
    a.br(Cond::Ge, t0, t1, "finish");
    a.load(t2, ARGV);
    a.shl(t0, 3);
    a.add(t2, t0);
    a.load_word(t2, t2, 0);
    a.store(t2, ARG);
    a.note("-- outside a group of short options, a non-option or a lone - ends the parsing --");
    a.load(t3, DASH_SEEN);
    a.bri(Cond::Ne, t3, 0, "option");
    a.li(t4, 0);
    a.ldrb(t5, t2, t4);
    a.bri(Cond::Ne, t5, DASH, "finish");
    a.li(t4, 1);
    a.ldrb(t5, t2, t4);
    a.bri(Cond::Eq, t5, 0, "finish");
    a.label("option");
    a.li(t4, 0);
    a.ldrb(t5, t2, t4);
    a.bri(Cond::Ne, t5, DASH, "short");
    a.li(t4, 1);
    a.ldrb(t5, t2, t4);
    a.bri(Cond::Ne, t5, DASH, "short");
    a.li(t4, 2);
    a.ldrb(t5, t2, t4);
    a.bri(Cond::Ne, t5, 0, "long");
    a.note("-- -- ends the options and is consumed --");
    advance_optind(a);
    a.jmp("finish");

    parse_long_argument(a);
    parse_short_argument(a);
    take_value(a);
    record_option(a);
}

/// Adds one to the argument index.
fn advance_optind(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    a.load(t0, OPTIND);
    a.addi(t0, 1);
    a.store(t0, OPTIND);
}

/// Matches `--name` or `--name=value` against the long options; `t2` holds the argument.
fn parse_long_argument(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("long");
    a.note("-- php-src looks for = before the last byte only, so --name= matches no option --");
    a.li(t0, 0);
    a.label("long_length");
    a.ldrb(t5, t2, t0);
    a.bri(Cond::Eq, t5, 0, "long_measured");
    a.addi(t0, 1);
    a.jmp("long_length");
    a.label("long_measured");
    a.mov(t1, t0);
    a.subi(t1, 1);
    a.li(t3, 2);
    a.label("long_equals");
    a.br(Cond::Ge, t3, t1, "long_plain");
    a.ldrb(t5, t2, t3);
    a.bri(Cond::Eq, t5, EQUALS, "long_assigned");
    a.addi(t3, 1);
    a.jmp("long_equals");
    a.label("long_assigned");
    a.mov(t4, t3);
    a.subi(t4, 2);
    a.li(t5, 3);
    a.jmp("long_search");
    a.label("long_plain");
    a.mov(t4, t0);
    a.subi(t4, 2);
    a.li(t5, 2);
    a.label("long_search");
    a.store(t5, ARG_START);
    a.store(t4, ARG_END);

    a.note("-- the first long option whose name is exactly the bytes after -- --");
    a.li(t0, 0);
    a.label("long_candidate");
    a.load(t1, COUNT);
    a.br(Cond::Ge, t0, t1, "long_unknown");
    a.store(t0, INDEX);
    entry_address(a, t3, t0);
    a.load(t0, INDEX);
    a.load_word(t5, t3, E_CHAR);
    a.bri(Cond::Ne, t5, 0, "long_skip");
    a.load_word(t5, t3, E_NAME_LEN);
    a.load(t4, ARG_END);
    a.br(Cond::Ne, t5, t4, "long_skip");
    a.store(t3, ENTRY);
    a.li(t0, 0);
    a.label("long_compare");
    a.load(t4, ARG_END);
    a.br(Cond::Ge, t0, t4, "long_found");
    a.load(t1, ENTRY);
    a.load_word(t1, t1, E_NAME);
    a.ldrb(t5, t1, t0);
    a.mov(t4, t0);
    a.addi(t4, 2);
    a.ldrb(t3, t2, t4);
    a.br(Cond::Ne, t3, t5, "long_mismatch");
    a.addi(t0, 1);
    a.jmp("long_compare");
    a.label("long_mismatch");
    a.load(t0, INDEX);
    a.label("long_skip");
    a.addi(t0, 1);
    a.jmp("long_candidate");

    a.label("long_unknown");
    a.note("-- an unknown long option is skipped with its argument --");
    advance_optind(a);
    a.jmp("next");

    a.label("long_found");
    a.li(t0, 0);
    a.store(t0, OPTCHR);
    a.store(t0, DASH_SEEN);
    a.load(t0, ARG_START);
    a.load(t1, ENTRY);
    a.load_word(t1, t1, E_NAME_LEN);
    a.add(t0, t1);
    a.store(t0, ARG_START);
    a.jmp("found");
}

/// Matches the short option at `OPTCHR` of the argument in `t2`, inside a group of them.
fn parse_short_argument(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("short");
    a.load(t3, DASH_SEEN);
    a.bri(Cond::Ne, t3, 0, "short_grouped");
    a.li(t3, 1);
    a.store(t3, DASH_SEEN);
    a.store(t3, OPTCHR);
    a.label("short_grouped");
    a.load(t0, OPTCHR);
    a.ldrb(t5, t2, t0);
    a.bri(Cond::Ne, t5, COLON, "short_byte");
    a.note("-- a : where an option byte belongs skips the rest of the argument --");
    a.li(t3, 0);
    a.store(t3, DASH_SEEN);
    advance_optind(a);
    a.jmp("next");
    a.label("short_byte");
    a.mov(t1, t0);
    a.addi(t1, 1);
    a.store(t1, ARG_START);
    a.li(t1, 0);
    a.label("short_candidate");
    a.load(t3, COUNT);
    a.br(Cond::Ge, t1, t3, "short_unknown");
    a.load(t3, OPTS);
    a.mov(t4, t1);
    a.shl(t4, ENTRY_SHIFT);
    a.add(t3, t4);
    a.load_word(t4, t3, E_CHAR);
    a.br(Cond::Eq, t4, t5, "short_found");
    a.addi(t1, 1);
    a.jmp("short_candidate");
    a.label("short_found");
    a.store(t3, ENTRY);
    a.jmp("found");
    a.label("short_unknown");
    a.note("-- an unknown short option is skipped; the rest of its group still counts --");
    a.load(t0, OPTCHR);
    a.addi(t0, 1);
    a.ldrb(t5, t2, t0);
    a.bri(Cond::Ne, t5, 0, "short_more");
    a.li(t3, 0);
    a.store(t3, DASH_SEEN);
    advance_optind(a);
    a.jmp("next");
    a.label("short_more");
    a.store(t0, OPTCHR);
    a.jmp("next");
}

/// Takes the matched option's value, as `php_getopt()` does, and moves past it.
fn take_value(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("found");
    a.load(t3, ENTRY);
    a.load_word(t4, t3, E_NEED);
    a.bri(Cond::Eq, t4, 0, "no_value");
    a.li(t0, 0);
    a.store(t0, DASH_SEEN);
    a.load(t2, ARG);
    a.load(t0, ARG_START);
    a.ldrb(t5, t2, t0);
    a.bri(Cond::Ne, t5, 0, "attached");
    a.note("-- nothing attached: a required value is the next argument, an optional one is none --");
    advance_optind(a);
    a.load(t0, OPTIND);
    a.load(t1, ARGC);
    a.br(Cond::Ne, t0, t1, "value_next");
    a.bri(Cond::Eq, t4, 1, "next");
    a.jmp("record");
    a.label("value_next");
    a.bri(Cond::Ne, t4, 1, "record");
    a.load(t2, ARGV);
    a.mov(t5, t0);
    a.shl(t5, 3);
    a.add(t2, t5);
    a.load_word(t2, t2, 0);
    a.store(t2, OPTARG);
    a.addi(t0, 1);
    a.store(t0, OPTIND);
    a.jmp("record");
    a.label("attached");
    a.bri(Cond::Ne, t5, EQUALS, "attached_value");
    a.addi(t0, 1);
    a.label("attached_value");
    a.add(t2, t0);
    a.store(t2, OPTARG);
    advance_optind(a);
    a.jmp("record");

    a.label("no_value");
    a.note("-- without a value: the next byte of a group, or the next argument --");
    a.load(t2, ARG);
    a.li(t3, 0);
    a.ldrb(t5, t2, t3);
    a.bri(Cond::Ne, t5, DASH, "no_value_group");
    a.li(t3, 1);
    a.ldrb(t5, t2, t3);
    a.bri(Cond::Eq, t5, DASH, "no_value_long");
    a.label("no_value_group");
    a.load(t0, OPTCHR);
    a.addi(t0, 1);
    a.ldrb(t5, t2, t0);
    a.bri(Cond::Ne, t5, 0, "no_value_more");
    a.li(t3, 0);
    a.store(t3, DASH_SEEN);
    advance_optind(a);
    a.jmp("record");
    a.label("no_value_more");
    a.store(t0, OPTCHR);
    a.jmp("record");
    a.label("no_value_long");
    advance_optind(a);
}

/// Adds the matched option to the result: a new entry, or one more value of a repeated one.
fn record_option(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let x86 = a.e.target.arch == Arch::X86_64;
    a.label("record");
    a.load(t3, ENTRY);
    a.load_word(t4, t3, E_CHAR);
    a.bri(Cond::Eq, t4, 0, "record_long");
    a.note("-- a short option's name is its byte; a digit is an integer key --");
    a.bri(Cond::Lo, t4, b'0' as i64, "record_char");
    a.bri(Cond::Hi, t4, b'9' as i64, "record_char");
    a.mov(t5, t4);
    a.subi(t5, b'0' as u32);
    a.store(t5, KEY);
    a.li(t0, INT_KEY);
    a.store(t0, KEY_LEN);
    a.jmp("record_value");
    a.label("record_char");
    a.area(t0, CHAR);
    a.li(t5, 0);
    a.strb(t4, t0, t5);
    a.store(t0, KEY);
    a.li(t0, 1);
    a.store(t0, KEY_LEN);
    a.jmp("record_value");

    a.label("record_long");
    a.load_word(t0, t3, E_NAME);
    a.store(t0, KEY);
    a.load_word(t0, t3, E_NAME_LEN);
    a.store(t0, KEY_LEN);
    a.note("-- an integer numeric name is an integer key, unless it starts with 0 and goes on --");
    a.bri(Cond::Eq, t0, 0, "record_value");
    a.bri(Cond::Eq, t0, 1, "record_numeric");
    a.load(t1, KEY);
    a.li(t2, 0);
    a.ldrb(t5, t1, t2);
    a.bri(Cond::Eq, t5, b'0' as i64, "record_value");
    a.label("record_numeric");
    let [text, text_len] = a.text;
    a.load(text, KEY);
    a.load(text_len, KEY_LEN);
    a.call("__rt_str_numeric_ex");
    let (numeric, kind, value) = if x86 { ("rax", "rdx", "r8") } else { ("x0", "x1", "x3") };
    a.bri(Cond::Eq, numeric, 0, "record_value");
    a.bri(Cond::Ne, kind, 1, "record_value");
    a.store(value, KEY);
    a.li(t0, INT_KEY);
    a.store(t0, KEY_LEN);

    a.label("record_value");
    a.note("-- the value: a copy of the argument text, or false when the option took none --");
    a.load(t0, OPTARG);
    a.bri(Cond::Eq, t0, 0, "record_false");
    a.li(t1, 0);
    a.label("record_length");
    a.ldrb(t5, t0, t1);
    a.bri(Cond::Eq, t5, 0, "record_measured");
    a.addi(t1, 1);
    a.jmp("record_length");
    a.label("record_measured");
    a.mov(text, t0);
    a.mov(text_len, t1);
    a.call("__rt_str_persist");
    a.store(text, VALUE);
    a.store(text_len, VALUE_HIGH);
    a.li(t0, TAG_STRING);
    a.store(t0, TAG);
    a.jmp("record_insert");
    a.label("record_false");
    a.store(t0, VALUE);
    a.store(t0, VALUE_HIGH);
    a.li(t0, TAG_BOOL);
    a.store(t0, TAG);

    a.label("record_insert");
    let (table, key, key_len) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(table, RESULT);
    a.load(key, KEY);
    a.load(key_len, KEY_LEN);
    a.call("__rt_hash_get");
    let (found, old, old_high, old_tag) =
        if x86 { ("rax", "rdi", "rsi", "rcx") } else { ("x0", "x1", "x2", "x3") };
    a.bri(Cond::Ne, found, 0, "record_repeated");
    store_entry(a, VALUE, TAG);
    a.jmp("next");

    a.label("record_repeated");
    a.bri(Cond::Eq, old_tag, TAG_HASH, "record_append");
    a.store(old, OLD);
    a.store(old_high, OLD_HIGH);
    a.store(old_tag, OLD_TAG);
    a.note("-- a second value turns the entry into a list of both, where the entry stands --");
    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 4);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, INNER);
    a.load(t0, OLD_TAG);
    a.bri(Cond::Ne, t0, TAG_STRING, "record_first");
    a.note("-- the entry releases its own string when it is replaced, so the list keeps a copy --");
    a.load(text, OLD);
    a.load(text_len, OLD_HIGH);
    a.call("__rt_str_persist");
    a.store(text, OLD);
    a.label("record_first");
    append(a, INNER, OLD, OLD_HIGH, OLD_TAG);
    append(a, INNER, VALUE, VALUE_HIGH, TAG);
    a.load(t0, INNER);
    a.store(t0, VALUE);
    a.li(t0, 0);
    a.store(t0, VALUE_HIGH);
    a.li(t0, TAG_HASH);
    a.store(t0, TAG);
    store_entry(a, VALUE, TAG);
    a.jmp("next");

    a.label("record_append");
    a.note("-- a list already: the value joins it; a hash header never moves --");
    a.store(old, INNER);
    append(a, INNER, VALUE, VALUE_HIGH, TAG);
    a.jmp("next");
}

/// Stores `KEY` => the value in `value_slot` (and the next slot) tagged by `tag_slot` into the
/// result, which takes the value's ownership.
fn store_entry(a: &mut Asm<'_>, value_slot: usize, tag_slot: usize) {
    let ret = a.ret;
    let (table, key, key_len, low, high, tag) =
        (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    a.load(table, RESULT);
    a.load(key, KEY);
    a.load(key_len, KEY_LEN);
    a.load(low, value_slot);
    a.load(high, value_slot + 8);
    a.load(tag, tag_slot);
    a.call("__rt_hash_set");
    a.store(ret, RESULT);
}

/// Appends the value in `low_slot`/`high_slot` tagged by `tag_slot` to the list in `list_slot`,
/// which takes the value's ownership.
fn append(a: &mut Asm<'_>, list_slot: usize, low_slot: usize, high_slot: usize, tag_slot: usize) {
    let ret = a.ret;
    let (list, low, high, tag) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.load(list, list_slot);
    a.load(low, low_slot);
    a.load(high, high_slot);
    a.load(tag, tag_slot);
    a.call("__rt_hash_append");
    a.store(ret, list_slot);
}

/// Publishes the index of the first argument left unparsed, frees the option table and boxes
/// the result.
fn finish(a: &mut Asm<'_>) {
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.label("finish");
    a.load(t0, OPTIND);
    abi::emit_store_reg_to_symbol(a.e, t0, GETOPT_REST_INDEX, 0);
    a.note("-- free the copies of the long names, then the table --");
    a.li(t0, 0);
    a.store(t0, INDEX);
    a.label("free_next");
    a.load(t0, INDEX);
    a.load(t1, COUNT);
    a.br(Cond::Ge, t0, t1, "free_table");
    entry_address(a, t2, t0);
    a.load_word(t1, t2, E_CHAR);
    a.bri(Cond::Ne, t1, 0, "free_skip");
    a.load_word(ret, t2, E_NAME);
    a.call("__rt_heap_free");
    a.label("free_skip");
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, INDEX);
    a.jmp("free_next");
    a.label("free_table");
    a.load(ret, OPTS);
    a.call("__rt_heap_free");
    a.note("-- box the result; the box takes its own reference --");
    let [tag, low, high] = a.boxed;
    a.load(low, RESULT);
    a.li(high, 0);
    a.li(tag, TAG_HASH);
    a.call("__rt_mixed_from_value");
    a.store(ret, BOX);
    a.load(ret, RESULT);
    a.call("__rt_decref_hash");
    a.load(ret, BOX);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target emits the routine with the helpers its contract relies on: the
    /// long option conversion behind its own exception boundary, the deferred throwable and
    /// long options handed to the caller, the quiet conversion's handler check, and the settle
    /// that releases the long options behind their own boundary, chains what a destructor threw
    /// there, and throws what its caller took, so no entry finds a waiting throwable.
    #[test]
    fn getopt_is_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_getopt(&mut emitter);
            let assembly = emitter.output();
            assert!(!assembly.contains("__rt_getopt_unwind"), "{name}: nothing unwinds through it");
            let entry = assembly.find("__rt_getopt:").expect("routine");
            let cast = assembly.find("__rt_getopt_cast:").expect("protected conversion");
            let release = assembly.find("__rt_getopt_release:").expect("protected release");
            let settle = assembly.find("__rt_getopt_settle:").expect("settle");
            assert!(entry < cast && cast < release && release < settle, "{name}");
            let released = &assembly[release..settle];
            assert!(released.contains("_exc_handler_top"), "{name}: the release is protected");
            assert!(released.contains("__rt_decref_hash"), "{name}: it releases the hash");
            let boundary = &assembly[cast..release];
            assert!(boundary.contains("_exc_handler_top"), "{name}: the boundary is published");
            assert!(boundary.contains("__rt_implode_cast_string"), "{name}: it converts");
            let settled = &assembly[settle..];
            for helper in [
                RELEASE,
                "__rt_exception_chain",
                "__rt_decref_mixed",
                "_exc_value",
                "__rt_throw_current",
            ] {
                assert!(settled.contains(helper), "{name}: settle {helper}");
            }
            for word in [GETOPT_DEFERRED_THROW, GETOPT_LONG_OPTIONS] {
                assert!(!settled.contains(word), "{name}: the caller took {word}");
            }
            assert!(
                !assembly[entry..cast].contains("__rt_decref_object"),
                "{name}: an entry never finds a throwable waiting"
            );
            for helper in [
                "_global_argc",
                "_global_argv",
                "__rt_hash_iter_next_value",
                "__rt_str_numeric_ex",
                "__rt_hash_get",
                "__rt_hash_set",
                "__rt_hash_append",
                "__rt_mixed_from_value",
                "_php_error_handler_callable",
                "_php_error_handler_mask",
                GETOPT_ARRAY_TEXT,
                GETOPT_DEFERRED_THROW,
                GETOPT_LONG_OPTIONS,
                GETOPT_REST_INDEX,
            ] {
                assert!(assembly[entry..cast].contains(helper), "{name}: {helper}");
            }
        }
    }
}
