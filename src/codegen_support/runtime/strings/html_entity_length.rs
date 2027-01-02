//! Purpose:
//! Emits the `__rt_html_entity_length` runtime helper, which decides whether the text after an
//! `&` is an entity that `htmlspecialchars()` keeps when `$double_encode` is false.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//! - The emitted `__rt_htmlspecialchars`.
//!
//! Key details:
//! - A port of php-src `html.c` `process_numeric_entity`, `numeric_entity_is_allowed`,
//!   `process_named_entity_html` and `resolve_named_entity_html`, written once for both
//!   architectures on `crate::codegen_support::runtime::portable`.
//! - C arguments: the byte after the `&`, the bytes left from there, and the `ENT_*` flags.
//!   The result register holds the entity's length with its `;` and without its `&`, or zero.
//! - A numeric entity has digits up to U+10FFFF. php-src reads hexadecimal digits with C's
//!   `strtol`, so a second `0x` is accepted (`&#x0x5;`). Under `ENT_DISALLOWED` the character
//!   must also be one the document type allows.
//! - A name is looked up among the special characters first, which are the common case, then
//!   in the tables of the document type.

use super::html_translation_data::{encode_names, ENTITY_HEADER_BYTES};
use super::html_translation_table::{T_HTML401, T_HTML5, T_SPECIAL_APOS, T_SPECIAL_HTML401};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};
use elephc_builtin_contract::html_entities::HTML5_ALIAS_NAMES;

/// The HTML 5 names `_html_entities_html5` does not hold, as `length, name` records.
const T_HTML5_ALIASES: &str = "_html_entity_aliases_html5";

/// Returns the data symbol and bytes only `__rt_html_entity_length` reads.
pub fn html_entity_alias_table() -> (&'static str, Vec<u8>) {
    (T_HTML5_ALIASES, encode_names(HTML5_ALIAS_NAMES))
}

const SOURCE: usize = 8;
const SOURCE_LEN: usize = 16;
const FLAGS: usize = 24;
const DOCTYPE: usize = 32;
/// Index of the `;`, which for a name is also the name's length.
const END: usize = 40;
/// Index of the first digit of a numeric entity.
const DIGITS: usize = 48;
/// How many tables the lookup went through.
const STAGE: usize = 56;
/// Bytes between the start of a table record and its name.
const HEADER: usize = 64;
const FRAME: usize = 80;

const DOCTYPE_SHIFT: u32 = 4;
const DOCTYPE_HTML401: i64 = 0;
const DOCTYPE_XML1: i64 = 1;
const DOCTYPE_HTML5: i64 = 3;
/// `ENT_DISALLOWED` is bit 7 of the flags.
const DISALLOWED_SHIFT: u32 = 7;
const LAST_CODE_POINT: i64 = 0x10FFFF;

/// Emits `__rt_html_entity_length` for the active target.
pub fn emit_html_entity_length(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: html_entity_length ---");
    emitter.label_global("__rt_html_entity_length");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_html_entity_length");
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [SOURCE, SOURCE_LEN, FLAGS].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.load(t3, FLAGS);
    a.shr(t3, DOCTYPE_SHIFT);
    a.keep_low(t3, 2);
    a.store(t3, DOCTYPE);
    a.load(t0, SOURCE);
    a.load(t3, SOURCE_LEN);
    a.li(t1, 0);
    a.br(Cond::Hs, t1, t3, "none");
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Eq, t2, i64::from(b'#'), "numeric");
    emit_named(&mut a);
    emit_numeric(&mut a);

    a.label("found");
    a.load(ret, END);
    a.addi(ret, 1);
    a.jmp("done");
    a.label("none");
    a.li(ret, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits the named form: letters and digits up to a `;`, found in the document type's tables.
fn emit_named(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.note("-- a name: ASCII letters and digits up to the ';' --");
    a.load(t5, SOURCE_LEN);
    a.label("scan");
    a.br(Cond::Hs, t1, t5, "none");
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Eq, t2, i64::from(b';'), "named");
    a.subi(t2, u32::from(b'0'));
    a.bri(Cond::Ls, t2, 9, "scan_next");
    a.subi(t2, u32::from(b'A' - b'0'));
    a.bri(Cond::Ls, t2, 25, "scan_next");
    a.subi(t2, u32::from(b'a' - b'A'));
    a.bri(Cond::Hi, t2, 25, "none");
    a.label("scan_next");
    a.addi(t1, 1);
    a.jmp("scan");
    a.label("named");
    a.bri(Cond::Eq, t1, 0, "none");
    a.store(t1, END);

    a.note("-- the special characters first, then the tables of the document type --");
    a.li(t4, 0);
    a.store(t4, STAGE);
    a.li(t4, ENTITY_HEADER_BYTES as i64);
    a.store(t4, HEADER);
    a.load(t3, DOCTYPE);
    a.symbol(t2, T_SPECIAL_HTML401);
    a.bri(Cond::Eq, t3, DOCTYPE_HTML401, "walk");
    a.symbol(t2, T_SPECIAL_APOS);
    a.label("walk");
    a.li(t4, 0);
    a.ldrb(t3, t2, t4);
    a.bri(Cond::Eq, t3, 0, "table_end");
    a.load(t1, END);
    a.br(Cond::Ne, t3, t1, "walk_next");
    a.load(t5, HEADER);
    a.add(t5, t2);
    a.label("name_byte");
    a.br(Cond::Hs, t4, t3, "found");
    a.ldrb(t1, t0, t4);
    a.ldrb(ret, t5, t4);
    a.br(Cond::Ne, t1, ret, "walk_next");
    a.addi(t4, 1);
    a.jmp("name_byte");
    a.label("walk_next");
    a.load(t5, HEADER);
    a.add(t2, t3);
    a.add(t2, t5);
    a.jmp("walk");

    a.label("table_end");
    a.load(t3, DOCTYPE);
    a.load(t4, STAGE);
    a.addi(t4, 1);
    a.store(t4, STAGE);
    a.bri(Cond::Eq, t4, 1, "document_table");
    a.bri(Cond::Ne, t4, 2, "none");
    a.bri(Cond::Ne, t3, DOCTYPE_HTML5, "none");
    a.li(t4, 1);
    a.store(t4, HEADER);
    a.symbol(t2, T_HTML5_ALIASES);
    a.jmp("walk");
    a.label("document_table");
    a.bri(Cond::Eq, t3, DOCTYPE_XML1, "none");
    a.symbol(t2, T_HTML401);
    a.bri(Cond::Ne, t3, DOCTYPE_HTML5, "walk");
    a.symbol(t2, T_HTML5);
    a.jmp("walk");
}

/// Emits the numeric form: `#`, an optional `x`, digits and a `;`.
fn emit_numeric(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.label("numeric");
    a.note("-- a number: the base, then the digits up to the ';' --");
    a.load(t5, SOURCE_LEN);
    a.li(t3, 0);
    a.li(t4, 10);
    a.li(t1, 1);
    a.br(Cond::Hs, t1, t5, "none");
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Eq, t2, i64::from(b'x'), "hex");
    a.bri(Cond::Ne, t2, i64::from(b'X'), "digits");
    a.label("hex");
    a.li(t4, 16);
    a.li(t1, 2);
    a.li(t2, 3);
    a.br(Cond::Hs, t2, t5, "none");
    a.ldrb(ret, t0, t1);
    a.bri(Cond::Ne, ret, i64::from(b'0'), "digits");
    a.ldrb(ret, t0, t2);
    a.bri(Cond::Eq, ret, i64::from(b'x'), "second_prefix");
    a.bri(Cond::Ne, ret, i64::from(b'X'), "digits");
    a.label("second_prefix");
    a.li(t1, 4);
    a.label("digits");
    a.store(t1, DIGITS);
    a.label("digit");
    a.br(Cond::Hs, t1, t5, "none");
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Eq, t2, i64::from(b';'), "number");
    a.subi(t2, u32::from(b'0'));
    a.bri(Cond::Ls, t2, 9, "digit_value");
    a.bri(Cond::Eq, t4, 10, "none");
    a.subi(t2, u32::from(b'A' - b'0'));
    a.bri(Cond::Ls, t2, 5, "digit_letter");
    a.subi(t2, u32::from(b'a' - b'A'));
    a.bri(Cond::Hi, t2, 5, "none");
    a.label("digit_letter");
    a.addi(t2, 10);
    a.label("digit_value");
    a.bri(Cond::Eq, t4, 16, "shift_hex");
    a.mov(ret, t3);
    a.shl(t3, 2);
    a.add(t3, ret);
    a.shl(t3, 1);
    a.jmp("digit_add");
    a.label("shift_hex");
    a.shl(t3, 4);
    a.label("digit_add");
    a.add(t3, t2);
    a.li(ret, LAST_CODE_POINT);
    a.br(Cond::Hi, t3, ret, "none");
    a.addi(t1, 1);
    a.jmp("digit");
    a.label("number");
    a.load(t2, DIGITS);
    a.br(Cond::Eq, t1, t2, "none");
    a.store(t1, END);
    emit_allowed(a);
}

/// Emits the `ENT_DISALLOWED` check of the code point in the fourth temporary: branches to
/// `found` or `none`, and falls through for a character every remaining test accepted.
fn emit_allowed(a: &mut Asm<'_>) {
    let [_, _, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    a.note("-- under ENT_DISALLOWED, only a character of the document type --");
    a.load(t2, FLAGS);
    a.shr(t2, DISALLOWED_SHIFT);
    a.keep_low(t2, 1);
    a.bri(Cond::Eq, t2, 0, "found");
    a.load(t4, DOCTYPE);
    a.bri(Cond::Eq, t4, DOCTYPE_HTML401, "found");
    a.bri(Cond::Eq, t3, 0x09, "found");
    a.bri(Cond::Eq, t3, 0x0A, "found");
    a.bri(Cond::Eq, t4, DOCTYPE_HTML5, "allowed_html5");
    a.bri(Cond::Eq, t3, 0x0D, "found");
    a.bri(Cond::Lo, t3, 0x20, "none");
    a.li(ret, 0xD800);
    a.br(Cond::Lo, t3, ret, "found");
    a.li(ret, 0xE000);
    a.br(Cond::Lo, t3, ret, "none");
    a.li(ret, 0xFFFE);
    a.br(Cond::Lo, t3, ret, "found");
    a.li(ret, 0x10000);
    a.br(Cond::Lo, t3, ret, "none");
    a.jmp("found");
    a.label("allowed_html5");
    a.bri(Cond::Eq, t3, 0x0C, "found");
    a.bri(Cond::Lo, t3, 0x20, "none");
    a.bri(Cond::Ls, t3, 0x7E, "found");
    a.bri(Cond::Lo, t3, 0xA0, "none");
    a.mov(t2, t3);
    a.keep_low(t2, 16);
    a.li(ret, 0xFFFE);
    a.br(Cond::Hs, t2, ret, "none");
    a.li(ret, 0xFDD0);
    a.br(Cond::Lo, t3, ret, "found");
    a.li(ret, 0xFDEF);
    a.br(Cond::Ls, t3, ret, "none");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit both forms and read every table.
    #[test]
    fn html_entity_length_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_html_entity_length(&mut emitter);
            let assembly = emitter.output();
            for label in ["numeric:", "walk:", "allowed_html5:", "found:", "none:"] {
                assert!(assembly.contains(&format!("__rt_html_entity_length_{label}")), "{name}: {label}");
            }
            for table in [T_HTML401, T_HTML5, T_SPECIAL_HTML401, T_SPECIAL_APOS, T_HTML5_ALIASES] {
                assert!(assembly.contains(table), "{name}: {table}");
            }
        }
    }

    /// Verifies the slots fit the frame.
    #[test]
    fn slots_fit_the_frame() {
        assert!(HEADER <= FRAME - 16);
    }
}
