//! Purpose:
//! Emits `__rt_match_error_message`, which builds the message of the `UnhandledMatchError` a
//! `match` without a matching arm throws.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//! - `CoreBuiltinOp::MatchErrorMessage`, which `crate::ir_lower::expr::match_expr` emits.
//!
//! Key details:
//! - Scalars are spelled like the arguments of a stack trace: a string is quoted, escaped and cut
//!   after 15 bytes, and an integral float keeps its `.0`. Every other value is named by its type.
//! - The value stays borrowed; the message is an owned string and uses no concat scratch.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const FRAME: usize = 176;
const LOW: usize = 8;
const HIGH: usize = 16;
const TEXT: usize = 24;
const LENGTH: usize = 32;
const PREFIX: usize = 40;
const PREFIX_LENGTH: usize = 48;
const CONCAT: usize = 56;
/// The formatted scalar: a quoted string needs at most 65 bytes, a float fewer.
const BUFFER: usize = 144;

/// The longest string PHP shows without cutting it (`zend.exception_string_param_max_len`).
const MAX_STRING_BYTES: i64 = 15;

/// What php-src writes before a scalar, and before the type of any other value.
pub(crate) const VALUE_PREFIX: &str = "Unhandled match case ";
pub(crate) const TYPE_PREFIX: &str = "Unhandled match case of type ";

/// Bytes with a named escape, and the letter that follows the backslash.
const NAMED_ESCAPES: [(i64, u8); 7] =
    [(92, b'\\'), (10, b'n'), (9, b't'), (13, b'r'), (11, b'v'), (12, b'f'), (27, b'e')];

/// Emits `__rt_match_error_message`.
///
/// Input: a borrowed boxed value in the integer result register. Output: the owned message in the
/// string result pair.
pub fn emit_match_error_message(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: match_error_message ---");
    emitter.label_global("__rt_match_error_message");
    abi::emit_frame_prologue(emitter, FRAME);
    let x86 = emitter.target.arch == Arch::X86_64;
    let mut a = Asm::new(emitter, "__rt_match_error_message");
    let [t0, t1, t2, t3, t4, ..] = a.t;
    let [tag, low, high] = a.unboxed;
    let [text, length] = a.text;
    a.call("__rt_mixed_unbox");
    a.store(low, LOW);
    a.store(high, HIGH);
    abi::emit_load_symbol_to_reg(a.e, t0, "_concat_off", 0);
    a.store(t0, CONCAT);
    for (kind, name) in [
        (0, "int"), (1, "string"), (2, "float"), (3, "bool"), (4, "array"), (5, "array"),
        (6, "object"), (8, "null"), (9, "resource"), (10, "closure"),
    ] {
        a.bri(Cond::Eq, tag, kind, name);
    }
    constant(&mut a, "_match_type_object", 6, "type");
    for (name, symbol, len, next) in [
        ("array", "_match_type_array", 5, "type"),
        ("resource", "_match_type_resource", 8, "type"),
        ("closure", "_match_type_closure", 7, "type"),
        ("null", "_bt_arg_null", 4, "value"),
    ] {
        a.label(name);
        constant(&mut a, symbol, len, next);
    }

    a.label("bool");
    a.load(t0, LOW);
    a.bri(Cond::Eq, t0, 0, "false");
    constant(&mut a, "_bt_arg_true", 4, "value");
    a.label("false");
    constant(&mut a, "_bt_arg_false", 5, "value");

    a.note("-- an object is named by its class --");
    a.label("object");
    a.load(t2, LOW);
    a.load_word(t2, t2, 0);
    abi::emit_load_symbol_to_reg(a.e, t1, "_class_name_count", 0);
    a.br(Cond::Hs, t2, t1, "unnamed");
    a.symbol(t0, "_class_name_entries");
    a.shl(t2, 4);
    a.add(t0, t2);
    a.load_word(t2, t0, 8);
    a.bri(Cond::Eq, t2, 0, "unnamed");
    a.load_word(t1, t0, 0);
    a.store(t1, TEXT);
    // The generated name of an anonymous class ends in `#` and a number PHP does not show.
    a.li(t3, 0);
    a.label("name_scan");
    a.br(Cond::Hs, t3, t2, "name_end");
    a.ldrb(t4, t1, t3);
    a.bri(Cond::Eq, t4, b'#' as i64, "name_end");
    a.addi(t3, 1);
    a.jmp("name_scan");
    a.label("name_end");
    a.store(t3, LENGTH);
    a.jmp("type");
    a.label("unnamed");
    constant(&mut a, "_match_type_object", 6, "type");

    a.label("int");
    let ret = a.ret;
    a.load(ret, LOW);
    a.call("__rt_itoa");
    a.store(text, TEXT);
    a.store(length, LENGTH);
    a.jmp("value");

    emit_float(&mut a);
    emit_string(&mut a);

    a.label("value");
    prefix(&mut a, "_match_value_prefix", VALUE_PREFIX.len());
    a.jmp("join");
    a.label("type");
    prefix(&mut a, "_match_type_prefix", TYPE_PREFIX.len());

    a.note("-- join the two parts into an owned string and give the scratch space back --");
    a.label("join");
    let [right, right_length] = if x86 { ["rdi", "rsi"] } else { ["x3", "x4"] };
    a.load(text, PREFIX);
    a.load(length, PREFIX_LENGTH);
    a.load(right, TEXT);
    a.load(right_length, LENGTH);
    a.call("__rt_concat");
    a.call("__rt_str_persist");
    a.load(t1, CONCAT);
    abi::emit_store_reg_to_symbol(a.e, t1, "_concat_off", 0);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Selects a constant spelling of the value and goes on to `next`.
fn constant(a: &mut Asm, symbol: &str, length: i64, next: &str) {
    let [pointer, count, ..] = a.t;
    a.symbol(pointer, symbol);
    a.store(pointer, TEXT);
    a.li(count, length);
    a.store(count, LENGTH);
    a.jmp(next);
}

/// Selects the sentence the value is appended to.
fn prefix(a: &mut Asm, symbol: &str, length: usize) {
    let [pointer, count, ..] = a.t;
    a.symbol(pointer, symbol);
    a.store(pointer, PREFIX);
    a.li(count, length as i64);
    a.store(count, PREFIX_LENGTH);
}

/// Formats a float like `echo`, and appends `.0` when that left only digits and a sign.
fn emit_float(a: &mut Asm) {
    let [buffer, len, source, count, index, byte] = a.t;
    let [text, length] = a.text;
    a.label("float");
    a.load(source, LOW);
    a.bits_to_float_arg(source);
    a.call("__rt_ftoa");
    a.store(text, TEXT);
    a.store(length, LENGTH);
    a.load(source, TEXT);
    a.load(count, LENGTH);
    a.li(index, 0);
    a.label("scan");
    a.br(Cond::Hs, index, count, "integral");
    a.ldrb(byte, source, index);
    for mark in [b'.', b'E', b'N', b'I'] {
        a.bri(Cond::Eq, byte, i64::from(mark), "value");
    }
    a.addi(index, 1);
    a.jmp("scan");
    a.label("integral");
    a.area(buffer, BUFFER);
    a.li(len, 0);
    a.append_bytes(buffer, len, source, count, [index, byte]);
    a.append_symbol(buffer, len, "_bt_arg_zero_frac", 2, [source, index, byte]);
    a.store(buffer, TEXT);
    a.store(len, LENGTH);
    a.jmp("value");
}

/// Writes the first bytes of a string between quotes, with php-src's escapes.
fn emit_string(a: &mut Asm) {
    let [buffer, len, source, left, byte, digit] = a.t;
    let append = |a: &mut Asm, value: i64| {
        a.li(digit, value);
        a.strb(digit, buffer, len);
        a.addi(len, 1);
    };
    a.label("string");
    a.load(source, LOW);
    a.load(left, HIGH);
    a.area(buffer, BUFFER);
    a.li(len, 0);
    append(a, 39);
    a.bri(Cond::Ls, left, MAX_STRING_BYTES, "next");
    a.li(left, MAX_STRING_BYTES);
    a.label("next");
    a.bri(Cond::Eq, left, 0, "end");
    a.li(digit, 0);
    a.ldrb(byte, source, digit);
    a.addi(source, 1);
    a.subi(left, 1);
    for (value, letter) in NAMED_ESCAPES {
        let other = a.fresh("other");
        a.branch_const(Cond::Ne, byte, value, &other);
        append(a, 92);
        append(a, i64::from(letter));
        a.jmp("next");
        a.bind(&other);
    }
    a.bri(Cond::Lo, byte, 32, "hex");
    a.bri(Cond::Hi, byte, 126, "hex");
    a.strb(byte, buffer, len);
    a.addi(len, 1);
    a.jmp("next");

    a.label("hex");
    append(a, 92);
    append(a, 120);
    for high in [true, false] {
        let write = a.fresh("digit");
        a.mov(digit, byte);
        if high { a.shr(digit, 4) } else { a.keep_low(digit, 4) }
        a.addi(digit, 48);
        a.branch_const(Cond::Ls, digit, 57, &write);
        a.addi(digit, 7);
        a.bind(&write);
        a.strb(digit, buffer, len);
        a.addi(len, 1);
    }
    a.jmp("next");

    a.label("end");
    a.load(left, HIGH);
    a.bri(Cond::Ls, left, MAX_STRING_BYTES, "close");
    for _ in 0..3 {
        append(a, 46);
    }
    a.label("close");
    append(a, 39);
    a.store(buffer, TEXT);
    a.store(len, LENGTH);
    a.jmp("value");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target gets the helper, and that it restores the concat scratch it used.
    #[test]
    fn match_error_message_is_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).expect("target"));
            emit_match_error_message(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_match_error_message:\n"), "{name}");
            assert_eq!(asm.matches("_match_value_prefix").count() > 0, asm.contains("_match_type_prefix"), "{name}");
            let (_, join) = asm.split_once("__rt_match_error_message_join:\n").expect("join");
            let persist = join.find("__rt_str_persist").expect("persist");
            assert!(join[persist..].contains("_concat_off"), "{name}");
        }
    }
}
