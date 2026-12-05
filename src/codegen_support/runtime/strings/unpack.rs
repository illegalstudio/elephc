//! Purpose:
//! Emits the `__rt_unpack` runtime helper for the PHP `unpack` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - A port of php-src `pack.c` `PHP_FUNCTION(unpack)`, written once for both architectures
//!   on `crate::codegen_support::runtime::portable`.
//! - C arguments: format pointer and length, data pointer and length, `$offset`, and a
//!   three-word status record. The result register holds the owned boxed array, or zero.
//! - The record's first word is `UNPACK_OK`, `UNPACK_FALSE` (a warning was raised and PHP
//!   returns `false`), `UNPACK_BAD_OFFSET` or `UNPACK_BAD_FORMAT`; for the last one the
//!   second and third words are the persisted `ValueError` message. The backend throws,
//!   because a runtime helper has no call site to throw from.
//! - Warnings are raised here, since the walk continues after most of them; the backend
//!   publishes the call site before the call.
//! - Machine-order codes are little-endian with a 4-byte `int`, which holds on every
//!   supported target. A single-precision float is widened with the FPU, as C does.
//! - A key is the element name, followed by the repetition number unless the code has a
//!   name and a single repetition. A numeric key becomes an integer key, as in PHP.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, value_boxing};
use crate::types::PhpType;

/// Status: the result register holds the unpacked array.
pub const UNPACK_OK: i64 = 0;
/// Status: a warning was raised and the call returns `false`.
pub const UNPACK_FALSE: i64 = 1;
/// Status: `$offset` is outside `$string`.
pub const UNPACK_BAD_OFFSET: i64 = 2;
/// Status: the format has an unknown code; the record carries the message.
pub const UNPACK_BAD_FORMAT: i64 = 3;

const W_PREFIX: (&str, &str) = ("_unpack_w_prefix", "Warning: unpack(): Type ");
const W_OVERFLOW: (&str, &str) = ("_unpack_w_overflow", ": integer overflow\n");
const W_STAR: (&str, &str) = ("_unpack_w_star", ": '*' ignored\n");
const W_OUTSIDE: (&str, &str) = ("_unpack_w_outside", ": outside of string\n");
const W_NEED: (&str, &str) = ("_unpack_w_need", ": not enough input values, need ");
const W_ONLY: (&str, &str) = ("_unpack_w_only", " values but only ");
const W_WAS: (&str, &str) = ("_unpack_w_was", " was provided\n");
const W_WERE: (&str, &str) = ("_unpack_w_were", " were provided\n");
const E_TYPE: (&str, &str) = ("_unpack_e_type", "Invalid format type ");
const E_ENDIAN_MODIFIER: (&str, &str) = ("_unpack_e_endian_modifier", "Endianness modifier '");
const E_ENDIAN_INHERENT: (&str, &str) = (
    "_unpack_e_endian_inherent",
    "' cannot be applied to format code '",
);
const E_ENDIAN_INHERENT_SUFFIX: (&str, &str) = (
    "_unpack_e_endian_inherent_suffix",
    "' which already has inherent endianness",
);
const E_ENDIAN_UNSUPPORTED: (&str, &str) = (
    "_unpack_e_endian_unsupported",
    "Endianness modifier is not supported for format code '",
);
const E_ENDIAN_QUOTE: (&str, &str) = ("_unpack_e_endian_quote", "'");

/// Returns the data symbols and texts of the diagnostics `__rt_unpack` composes.
pub fn unpack_messages() -> [(&'static str, &'static str); 14] {
    [
        W_PREFIX,
        W_OVERFLOW,
        W_STAR,
        W_OUTSIDE,
        W_NEED,
        W_ONLY,
        W_WAS,
        W_WERE,
        E_TYPE,
        E_ENDIAN_MODIFIER,
        E_ENDIAN_INHERENT,
        E_ENDIAN_INHERENT_SUFFIX,
        E_ENDIAN_UNSUPPORTED,
        E_ENDIAN_QUOTE,
    ]
}

const FORMAT: usize = 8;
const FORMAT_LEN: usize = 16;
const DATA: usize = 24;
const INPUT_LEN: usize = 32;
const OFFSET: usize = 40;
const OUT: usize = 48;
const AT: usize = 56;
const POSITION: usize = 64;
const RESULT: usize = 72;
const TYPE: usize = 80;
const REPS: usize = 88;
const GIVEN: usize = 96;
const SIZE: usize = 104;
const NAME: usize = 112;
const NAME_LEN: usize = 120;
const INDEX: usize = 128;
const KEY_LO: usize = 136;
const KEY_HI: usize = 144;
const VALUE: usize = 152;
const LENGTH: usize = 160;
const HEX: usize = 168;
const OVERFLOW: usize = 176;
const WARNING: usize = 184;
const RESUME: usize = 192;
const ENDIAN: usize = 200;
/// Start of the 256-byte workspace that holds a key or a diagnostic while it is built.
const BUFFER: usize = 464;
const FRAME: usize = 480;

/// php-src limits an element name to 200 bytes.
const NAME_LIMIT: i64 = 200;

const WARN_OVERFLOW: i64 = 0;
const WARN_STAR: i64 = 1;
const WARN_OUTSIDE: i64 = 2;
const WARN_NOT_ENOUGH: i64 = 3;

/// Where the walk continues after a warning.
const RESUME_FAIL: i64 = 0;
const RESUME_STAR: i64 = 1;
const RESUME_AT: i64 = 2;
const RESUME_STEP: i64 = 3;

/// One family of fixed-width codes.
struct Numeric {
    codes: &'static str,
    width: u8,
    big_endian: bool,
    signed: bool,
    float: bool,
}

/// Builds a `Numeric` row.
const fn numeric(codes: &'static str, width: u8, big_endian: bool, signed: bool, float: bool) -> Numeric {
    Numeric { codes, width, big_endian, signed, float }
}

/// The fixed-width codes: integers of 1 to 8 bytes in either byte order, and floats.
const NUMERICS: [Numeric; 14] = [
    numeric("c", 1, false, true, false),
    numeric("C", 1, false, false, false),
    numeric("s", 2, false, true, false),
    numeric("Sv", 2, false, false, false),
    numeric("n", 2, true, false, false),
    numeric("il", 4, false, true, false),
    numeric("ILV", 4, false, false, false),
    numeric("N", 4, true, false, false),
    numeric("qQP", 8, false, false, false),
    numeric("J", 8, true, false, false),
    numeric("de", 8, false, false, true),
    numeric("E", 8, true, false, true),
    numeric("fg", 4, false, false, true),
    numeric("G", 4, true, false, true),
];

/// Emits `__rt_unpack` for the active target.
pub fn emit_unpack(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unpack ---");
    emitter.label_global("__rt_unpack");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_unpack");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    for (index, slot) in [FORMAT, FORMAT_LEN, DATA, INPUT_LEN, OFFSET, OUT].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }

    a.note("-- $offset must lie inside $string; the rest of the walk is relative to it --");
    a.load(t0, OFFSET);
    a.load(t1, INPUT_LEN);
    a.bri(Cond::Lt, t0, 0, "bad_offset");
    a.br(Cond::Gt, t0, t1, "bad_offset");
    a.sub(t1, t0);
    a.store(t1, INPUT_LEN);
    a.load(t2, DATA);
    a.add(t2, t0);
    a.store(t2, DATA);
    a.li(t0, 0);
    a.store(t0, AT);
    a.store(t0, POSITION);
    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 4);
    a.li(value_type, 7);
    a.call("__rt_hash_new");
    value_boxing::emit_box_current_owned_value_as_mixed(
        a.e,
        &PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) },
    );
    a.store(ret, RESULT);

    a.note("-- one format element: code, repetition count or '*', name up to '/' --");
    a.label("element");
    a.load(t0, AT);
    a.load(t1, FORMAT_LEN);
    a.br(Cond::Hs, t0, t1, "done");
    a.load(t2, FORMAT);
    a.ldrb(t3, t2, t0);
    a.store(t3, TYPE);
    a.addi(t0, 1);
    a.store(t0, AT);
    a.li(t3, 0);
    a.store(t3, ENDIAN);
    if crate::codegen_support::compile_php_version()
        >= crate::php_version::PhpVersion::Php86
    {
        a.note("-- PHP 8.6: an optional '<'/'>' endianness modifier follows the code --");
        a.br(Cond::Hs, t0, t1, "endian_done");
        a.ldrb(t3, t2, t0);
        a.bri(Cond::Eq, t3, i64::from(b'<'), "endian_set");
        a.bri(Cond::Eq, t3, i64::from(b'>'), "endian_set");
        a.jmp("endian_done");
        a.label("endian_set");
        a.store(t3, ENDIAN);
        a.addi(t0, 1);
        a.store(t0, AT);
        a.label("endian_done");
    }
    a.li(t3, 1);
    a.store(t3, REPS);
    a.br(Cond::Hs, t0, t1, "name");
    a.ldrb(t3, t2, t0);
    a.bri(Cond::Eq, t3, i64::from(b'*'), "star");
    a.subi(t3, 48);
    a.bri(Cond::Hi, t3, 9, "name");
    a.li(t3, 0);
    a.store(t3, REPS);
    a.store(t3, OVERFLOW);
    a.label("digits");
    a.load(t0, AT);
    a.load(t1, FORMAT_LEN);
    a.br(Cond::Hs, t0, t1, "digits_done");
    a.load(t2, FORMAT);
    a.ldrb(t3, t2, t0);
    a.subi(t3, 48);
    a.bri(Cond::Hi, t3, 9, "digits_done");
    a.addi(t0, 1);
    a.store(t0, AT);
    a.load(t1, OVERFLOW);
    a.bri(Cond::Ne, t1, 0, "digits");
    a.load(t1, REPS);
    a.mov(t2, t1);
    a.shl(t1, 3);
    a.shl(t2, 1);
    a.add(t1, t2);
    a.add(t1, t3);
    a.store(t1, REPS);
    a.li(t2, i64::from(i32::MAX));
    a.br(Cond::Le, t1, t2, "digits");
    a.li(t2, 1);
    a.store(t2, OVERFLOW);
    a.jmp("digits");
    a.label("digits_done");
    a.load(t1, OVERFLOW);
    a.bri(Cond::Eq, t1, 0, "name");
    warn(&mut a, WARN_OVERFLOW, RESUME_FAIL);
    a.label("star");
    a.li(t3, -1);
    a.store(t3, REPS);
    a.addi(t0, 1);
    a.store(t0, AT);
    a.label("name");
    a.load(t0, AT);
    a.load(t1, FORMAT_LEN);
    a.load(t2, FORMAT);
    a.mov(t3, t2);
    a.add(t3, t0);
    a.store(t3, NAME);
    a.store(t0, NAME_LEN);
    a.label("name_scan");
    a.br(Cond::Hs, t0, t1, "name_end");
    a.ldrb(t3, t2, t0);
    a.bri(Cond::Eq, t3, i64::from(b'/'), "name_end");
    a.addi(t0, 1);
    a.jmp("name_scan");
    a.label("name_end");
    a.store(t0, AT);
    a.load(t1, NAME_LEN);
    a.sub(t0, t1);
    a.bri(Cond::Ls, t0, NAME_LIMIT, "name_fits");
    a.li(t0, NAME_LIMIT);
    a.label("name_fits");
    a.store(t0, NAME_LEN);
    if crate::codegen_support::compile_php_version()
        >= crate::php_version::PhpVersion::Php86
    {
        a.note("-- an endianness modifier only applies to integer and float codes --");
        a.load(t4, ENDIAN);
        a.bri(Cond::Eq, t4, 0, "endian_valid");
        a.load(t0, TYPE);
        for code in *b"nNvVJPGgeE" {
            a.bri(Cond::Eq, t0, i64::from(code), "endian_inherent");
        }
        for code in *b"sSlLqQfd" {
            a.bri(Cond::Eq, t0, i64::from(code), "endian_valid");
        }
        a.jmp("endian_unsupported");
        a.label("endian_valid");
    }
    a.load(t1, REPS);
    a.store(t1, GIVEN);

    a.note("-- the code decides how many bytes one repetition reads --");
    a.load(t0, TYPE);
    for width in [1u8, 2, 4, 8] {
        let fixed = NUMERICS.iter().filter(|row| row.width == width).flat_map(|row| row.codes.bytes());
        let padding = if width == 1 { "x" } else { "" };
        for code in fixed.chain(padding.bytes()) {
            a.bri(Cond::Eq, t0, i64::from(code), &format!("size_{width}"));
        }
    }
    a.bri(Cond::Eq, t0, i64::from(b'X'), "size_back");
    a.bri(Cond::Eq, t0, i64::from(b'@'), "size_at");
    for code in *b"aAZ" {
        a.bri(Cond::Eq, t0, i64::from(code), "size_string");
    }
    for code in *b"hH" {
        a.bri(Cond::Eq, t0, i64::from(code), "size_hex");
    }
    a.jmp("invalid");
    for width in [1u8, 2, 4, 8] {
        a.label(&format!("size_{width}"));
        a.li(t2, i64::from(width));
        a.store(t2, SIZE);
        a.jmp("repeat");
    }
    a.label("size_at");
    a.li(t2, 0);
    a.store(t2, SIZE);
    a.jmp("repeat");
    a.label("size_back");
    a.li(t2, -1);
    a.store(t2, SIZE);
    a.bri(Cond::Ge, t1, 0, "repeat");
    warn(&mut a, WARN_STAR, RESUME_STAR);
    a.label("star_resume");
    a.li(t1, 1);
    a.store(t1, REPS);
    a.jmp("repeat");
    a.label("size_string");
    a.store(t1, SIZE);
    a.li(t1, 1);
    a.store(t1, REPS);
    a.jmp("repeat");
    a.label("size_hex");
    a.mov(t2, t1);
    a.bri(Cond::Le, t1, 0, "size_hex_set");
    a.addi(t2, 1);
    a.shr(t2, 1);
    a.label("size_hex_set");
    a.store(t2, SIZE);
    a.li(t1, 1);
    a.store(t1, REPS);

    a.label("repeat");
    a.li(t0, 0);
    a.store(t0, INDEX);
    a.label("repetition");
    a.load(t0, INDEX);
    a.load(t1, REPS);
    a.br(Cond::Eq, t0, t1, "next_element");
    a.load(t0, POSITION);
    a.load(t1, SIZE);
    a.add(t0, t1);
    a.load(t2, INPUT_LEN);
    a.br(Cond::Gt, t0, t2, "short");
    a.load(t0, TYPE);
    for (index, row) in NUMERICS.iter().enumerate() {
        for code in row.codes.bytes() {
            a.bri(Cond::Eq, t0, i64::from(code), &format!("read_{index}"));
        }
    }
    for code in *b"xX" {
        a.bri(Cond::Eq, t0, i64::from(code), "advance");
    }
    a.bri(Cond::Eq, t0, i64::from(b'@'), "at");
    for code in *b"hH" {
        a.bri(Cond::Eq, t0, i64::from(code), "hex");
    }

    a.note("-- a, A, Z: a string of the requested or remaining length; A and Z trim it --");
    a.load(t0, INPUT_LEN);
    a.load(t1, POSITION);
    a.sub(t0, t1);
    a.load(t2, SIZE);
    a.bri(Cond::Lt, t2, 0, "string_sized");
    a.br(Cond::Le, t0, t2, "string_sized");
    a.mov(t0, t2);
    a.label("string_sized");
    a.store(t0, SIZE);
    a.load(t1, DATA);
    a.load(t2, POSITION);
    a.add(t1, t2);
    a.load(t2, TYPE);
    a.bri(Cond::Eq, t2, i64::from(b'A'), "string_trim");
    a.bri(Cond::Eq, t2, i64::from(b'Z'), "string_nul");
    a.jmp("string_box");
    a.label("string_trim");
    a.bri(Cond::Le, t0, 0, "string_box");
    a.mov(t2, t0);
    a.subi(t2, 1);
    a.ldrb(t3, t1, t2);
    for padding in [0i64, 32, 9, 13, 10] {
        a.bri(Cond::Eq, t3, padding, "string_trimmed");
    }
    a.jmp("string_box");
    a.label("string_trimmed");
    a.mov(t0, t2);
    a.jmp("string_trim");
    a.label("string_nul");
    a.li(t2, 0);
    a.label("string_nul_scan");
    a.br(Cond::Hs, t2, t0, "string_box");
    a.ldrb(t3, t1, t2);
    a.bri(Cond::Eq, t3, 0, "string_nul_found");
    a.addi(t2, 1);
    a.jmp("string_nul_scan");
    a.label("string_nul_found");
    a.mov(t0, t2);
    a.label("string_box");
    let [tag, low, high] = a.boxed;
    a.mov(low, t1);
    a.mov(high, t0);
    a.li(tag, 1);
    a.jmp("box");

    a.note("-- h, H: hex digits, low or high nibble first --");
    a.label("hex");
    a.load(t0, INPUT_LEN);
    a.load(t1, POSITION);
    a.sub(t0, t1);
    a.shl(t0, 1);
    a.load(t2, SIZE);
    a.bri(Cond::Lt, t2, 0, "hex_sized");
    a.shl(t2, 1);
    a.br(Cond::Le, t0, t2, "hex_sized");
    a.mov(t0, t2);
    a.label("hex_sized");
    a.bri(Cond::Le, t0, 0, "hex_alloc");
    a.load(t2, GIVEN);
    a.bri(Cond::Le, t2, 0, "hex_alloc");
    a.keep_low(t2, 1);
    a.sub(t0, t2);
    a.label("hex_alloc");
    a.store(t0, LENGTH);
    a.mov(ret, t0);
    a.addi(ret, 1);
    a.call("__rt_heap_alloc");
    a.store(ret, HEX);
    a.load(t0, LENGTH);
    a.load(t1, DATA);
    a.load(t2, POSITION);
    a.add(t1, t2);
    a.load(t2, HEX);
    a.li(t3, 0);
    a.load(t5, TYPE);
    a.shr(t5, 5);
    a.keep_low(t5, 1);
    a.label("hex_digit");
    a.br(Cond::Hs, t3, t0, "hex_box");
    a.mov(t4, t3);
    a.shr(t4, 1);
    a.ldrb(t4, t1, t4);
    a.mov(ret, t3);
    a.keep_low(ret, 1);
    a.br(Cond::Ne, ret, t5, "hex_low");
    a.shr(t4, 4);
    a.label("hex_low");
    a.keep_low(t4, 4);
    a.bri(Cond::Lo, t4, 10, "hex_decimal");
    a.addi(t4, 39);
    a.label("hex_decimal");
    a.addi(t4, 48);
    a.strb(t4, t2, t3);
    a.addi(t3, 1);
    a.jmp("hex_digit");
    a.label("hex_box");
    a.mov(low, t2);
    a.mov(high, t0);
    a.li(tag, 1);
    a.call("__rt_mixed_from_value");
    a.store(ret, VALUE);
    a.load(ret, HEX);
    a.call("__rt_heap_free");
    a.jmp("store");

    a.note("-- @: an absolute position, taken once --");
    a.label("at");
    a.load(t0, REPS);
    a.load(t1, INPUT_LEN);
    a.br(Cond::Gt, t0, t1, "at_outside");
    a.store(t0, POSITION);
    a.jmp("at_done");
    a.label("at_outside");
    warn(&mut a, WARN_OUTSIDE, RESUME_AT);
    a.label("at_done");
    a.load(t0, REPS);
    a.subi(t0, 1);
    a.store(t0, INDEX);
    a.jmp("advance");

    a.note("-- fixed-width integers and floats --");
    for (index, row) in NUMERICS.iter().enumerate() {
        a.label(&format!("read_{index}"));
        a.load(t1, DATA);
        a.load(t2, POSITION);
        if row.width == 1 {
            a.ldrb(t3, t1, t2);
        } else {
            a.load_le(t3, t1, t2, row.width);
        }
        let modifier_supported = row
            .codes
            .bytes()
            .any(|code| b"sSlLqQfd".contains(&code));
        if modifier_supported {
            // The format parser guarantees a modifier only survives on a supported code, so
            // `>` forces a swap and `<` forces native little order. No modifier keeps the
            // code's inherent order.
            let swap = format!("read_{index}_swap");
            let loaded = format!("read_{index}_loaded");
            a.load(t4, ENDIAN);
            a.bri(Cond::Eq, t4, i64::from(b'>'), &swap);
            if row.big_endian {
                a.bri(Cond::Eq, t4, 0, &swap);
            }
            a.jmp(&loaded);
            a.label(&swap);
            a.byte_swap(t3, row.width);
            a.label(&loaded);
        } else if row.big_endian {
            a.byte_swap(t3, row.width);
        }
        if row.float && row.width == 4 {
            a.f32_to_f64(t3);
        }
        if row.signed {
            a.sign_extend(t3, row.width);
        }
        a.jmp(if row.float { "box_float" } else { "box_int" });
    }
    a.label("box_float");
    a.mov(low, t3);
    a.li(tag, 2);
    a.li(high, 0);
    a.jmp("box");
    a.label("box_int");
    a.mov(low, t3);
    a.li(tag, 0);
    a.li(high, 0);
    a.label("box");
    a.call("__rt_mixed_from_value");
    a.store(ret, VALUE);

    a.note("-- the key: the name, numbered unless a named code repeats once --");
    a.label("store");
    a.load(t0, NAME_LEN);
    a.load(t1, NAME);
    a.area(t2, BUFFER);
    a.li(t3, 0);
    a.label("key_name");
    a.br(Cond::Hs, t3, t0, "key_named");
    a.ldrb(t4, t1, t3);
    a.strb(t4, t2, t3);
    a.addi(t3, 1);
    a.jmp("key_name");
    a.label("key_named");
    a.load(t4, REPS);
    a.bri(Cond::Ne, t4, 1, "key_number");
    a.bri(Cond::Ne, t0, 0, "key_ready");
    a.label("key_number");
    a.load(t5, INDEX);
    a.addi(t5, 1);
    a.append_decimal(t2, t0, t5, [t1, t3, t4]);
    a.label("key_ready");
    let [text, text_len] = a.text;
    a.mov(text_len, t0);
    a.area(text, BUFFER);
    a.call("__rt_hash_normalize_key");
    a.store(text, KEY_LO);
    a.store(text_len, KEY_HI);
    for (index, slot) in [RESULT, KEY_LO, KEY_HI, VALUE].into_iter().enumerate() {
        let argument = a.arg(index);
        a.load(argument, slot);
    }
    a.call("__rt_mixed_array_set");

    a.note("-- move past the element; X may step back, never before the start --");
    a.label("advance");
    a.load(t0, POSITION);
    a.load(t1, SIZE);
    a.add(t0, t1);
    a.store(t0, POSITION);
    a.bri(Cond::Ge, t0, 0, "step");
    a.li(t0, 0);
    a.store(t0, POSITION);
    a.bri(Cond::Eq, t1, -1, "step");
    warn(&mut a, WARN_OUTSIDE, RESUME_STEP);
    a.label("step");
    a.load(t0, INDEX);
    a.addi(t0, 1);
    a.store(t0, INDEX);
    a.jmp("repetition");

    a.note("-- the input ran out: '*' stops quietly, a counted repetition is an error --");
    a.label("short");
    a.load(t0, REPS);
    a.bri(Cond::Lt, t0, 0, "next_element");
    warn(&mut a, WARN_NOT_ENOUGH, RESUME_FAIL);
    a.label("next_element");
    a.load(t0, AT);
    a.load(t1, FORMAT_LEN);
    a.br(Cond::Hs, t0, t1, "element");
    a.addi(t0, 1);
    a.store(t0, AT);
    a.jmp("element");

    emit_warning(&mut a);

    a.note("-- exits: the status goes to the caller's record --");
    if crate::codegen_support::compile_php_version()
        >= crate::php_version::PhpVersion::Php86
    {
        a.label("endian_inherent");
        emit_endian_error(&mut a, true);
        a.label("endian_unsupported");
        emit_endian_error(&mut a, false);
    }
    a.label("invalid");
    a.load(ret, RESULT);
    a.call("__rt_decref_mixed");
    a.area(t0, BUFFER);
    a.li(t1, 0);
    a.append_symbol(t0, t1, E_TYPE.0, E_TYPE.1.len(), [t2, t3, t4]);
    a.load(t2, TYPE);
    a.strb(t2, t0, t1);
    a.addi(t1, 1);
    a.mov(text_len, t1);
    a.area(text, BUFFER);
    a.call("__rt_str_persist");
    a.load(t0, OUT);
    a.store_word(text, t0, 8);
    a.store_word(text_len, t0, 16);
    a.li(t1, UNPACK_BAD_FORMAT);
    a.jmp("failed");
    a.label("fail");
    a.load(ret, RESULT);
    a.call("__rt_decref_mixed");
    a.li(t1, UNPACK_FALSE);
    a.jmp("failed");
    a.label("bad_offset");
    a.li(t1, UNPACK_BAD_OFFSET);
    a.label("failed");
    a.load(t0, OUT);
    a.store_word(t1, t0, 0);
    a.li(ret, 0);
    a.jmp("return");
    a.label("done");
    a.load(t0, OUT);
    a.li(t1, UNPACK_OK);
    a.store_word(t1, t0, 0);
    a.load(ret, RESULT);
    a.label("return");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Records which warning to raise and where the walk continues, then enters the shared
/// warning block.
fn warn(a: &mut Asm<'_>, warning: i64, resume: i64) {
    let scratch = a.t[0];
    a.li(scratch, warning);
    a.store(scratch, WARNING);
    a.li(scratch, resume);
    a.store(scratch, RESUME);
    a.jmp("warn");
}

/// Emits the shared warning block: it composes `Warning: unpack(): Type <code>: ...` in the
/// workspace, raises it and returns to the recorded continuation.
fn emit_warning(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let scratch = [t2, t3, t4];
    a.note("-- compose and raise a warning, then resume --");
    a.label("warn");
    a.area(t0, BUFFER);
    a.li(t1, 0);
    a.append_symbol(t0, t1, W_PREFIX.0, W_PREFIX.1.len(), scratch);
    a.load(t2, TYPE);
    a.strb(t2, t0, t1);
    a.addi(t1, 1);
    a.load(t5, WARNING);
    a.bri(Cond::Eq, t5, WARN_OVERFLOW, "warn_overflow");
    a.bri(Cond::Eq, t5, WARN_STAR, "warn_star");
    a.bri(Cond::Eq, t5, WARN_OUTSIDE, "warn_outside");
    a.append_symbol(t0, t1, W_NEED.0, W_NEED.1.len(), scratch);
    a.load(t5, SIZE);
    a.append_decimal(t0, t1, t5, scratch);
    a.append_symbol(t0, t1, W_ONLY.0, W_ONLY.1.len(), scratch);
    a.load(t5, INPUT_LEN);
    a.load(t2, POSITION);
    a.sub(t5, t2);
    a.store(t5, LENGTH);
    a.append_decimal(t0, t1, t5, scratch);
    a.load(t5, LENGTH);
    a.bri(Cond::Eq, t5, 1, "warn_was");
    a.append_symbol(t0, t1, W_WERE.0, W_WERE.1.len(), scratch);
    a.jmp("warn_raise");
    a.label("warn_was");
    a.append_symbol(t0, t1, W_WAS.0, W_WAS.1.len(), scratch);
    a.jmp("warn_raise");
    a.label("warn_overflow");
    a.append_symbol(t0, t1, W_OVERFLOW.0, W_OVERFLOW.1.len(), scratch);
    a.jmp("warn_raise");
    a.label("warn_star");
    a.append_symbol(t0, t1, W_STAR.0, W_STAR.1.len(), scratch);
    a.jmp("warn_raise");
    a.label("warn_outside");
    a.append_symbol(t0, t1, W_OUTSIDE.0, W_OUTSIDE.1.len(), scratch);
    a.label("warn_raise");
    let [message, message_len] = a.message;
    a.mov(message_len, t1);
    a.area(message, BUFFER);
    a.call("__rt_diag_warning");
    a.load(t0, RESUME);
    a.bri(Cond::Eq, t0, RESUME_FAIL, "fail");
    a.bri(Cond::Eq, t0, RESUME_STAR, "star_resume");
    a.bri(Cond::Eq, t0, RESUME_AT, "at_done");
    a.jmp("step");
}

/// Composes and reports the PHP 8.6 endianness `ValueError` for the current element.
///
/// `inherent` selects the "already has inherent endianness" wording; otherwise the modifier
/// is refused as unsupported for the code. The message is persisted in the caller's status
/// record and the shared failure exit sets `UNPACK_BAD_FORMAT`.
fn emit_endian_error(a: &mut Asm<'_>, inherent: bool) {
    let [t0, t1, t2, t3, t4, _t5] = a.t;
    let scratch = [t2, t3, t4];
    a.load(a.ret, RESULT);
    a.call("__rt_decref_mixed");
    a.area(t0, BUFFER);
    a.li(t1, 0);
    if inherent {
        a.append_symbol(
            t0,
            t1,
            E_ENDIAN_MODIFIER.0,
            E_ENDIAN_MODIFIER.1.len(),
            scratch,
        );
        a.load(t2, ENDIAN);
        a.strb(t2, t0, t1);
        a.addi(t1, 1);
        a.append_symbol(
            t0,
            t1,
            E_ENDIAN_INHERENT.0,
            E_ENDIAN_INHERENT.1.len(),
            scratch,
        );
        a.load(t2, TYPE);
        a.strb(t2, t0, t1);
        a.addi(t1, 1);
        a.append_symbol(
            t0,
            t1,
            E_ENDIAN_INHERENT_SUFFIX.0,
            E_ENDIAN_INHERENT_SUFFIX.1.len(),
            scratch,
        );
    } else {
        a.append_symbol(
            t0,
            t1,
            E_ENDIAN_UNSUPPORTED.0,
            E_ENDIAN_UNSUPPORTED.1.len(),
            scratch,
        );
        a.load(t2, TYPE);
        a.strb(t2, t0, t1);
        a.addi(t1, 1);
        a.append_symbol(
            t0,
            t1,
            E_ENDIAN_QUOTE.0,
            E_ENDIAN_QUOTE.1.len(),
            scratch,
        );
    }
    let [text, text_len] = a.text;
    a.mov(text_len, t1);
    a.area(text, BUFFER);
    a.call("__rt_str_persist");
    a.load(t0, OUT);
    a.store_word(text, t0, 8);
    a.store_word(text_len, t0, 16);
    a.li(t1, UNPACK_BAD_FORMAT);
    a.jmp("failed");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit every decoder arm, the warning block and the status exits.
    #[test]
    fn unpack_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_unpack(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_unpack_read_13:", "__rt_unpack_hex:", "__rt_unpack_at:", "__rt_unpack_warn:",
                "__rt_unpack_invalid:", "__rt_unpack_bad_offset:", "__rt_unpack_done:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in [
                "__rt_hash_new", "__rt_mixed_from_value", "__rt_hash_normalize_key",
                "__rt_mixed_array_set", "__rt_diag_warning", "__rt_str_persist", "__rt_decref_mixed",
            ] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
        }
    }

    /// Verifies every fixed-width code belongs to exactly one family.
    #[test]
    fn numeric_codes_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for row in &NUMERICS {
            for code in row.codes.bytes() {
                assert!(seen.insert(code), "{}", code as char);
            }
        }
        assert_eq!(seen.len(), 22);
    }
}
