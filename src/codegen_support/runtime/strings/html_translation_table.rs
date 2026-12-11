//! Purpose:
//! Emits the `__rt_get_html_translation_table` runtime helper for the PHP
//! `get_html_translation_table` builtin, and names the data tables it reads.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//! - `crate::codegen_support::runtime::data::fixed`, which emits `html_translation_tables()`.
//!
//! Key details:
//! - A port of php-src `html.c` `PHP_FUNCTION(get_html_translation_table)`, written once for
//!   both architectures on `crate::codegen_support::runtime::portable`.
//! - C arguments: `$table`, `$flags`, and the `$encoding` pointer and length. The result
//!   register holds an owned hash whose keys are the characters and whose values are owned
//!   entity strings. An unsupported charset raises PHP's warning here and falls back to
//!   UTF-8; the backend publishes the call site before the call.
//! - `HTML_SPECIALCHARS`, the XML document type and a multi-byte charset list only the
//!   special characters. They are an entity table too, so every case is one walk over a
//!   table: `ENT_COMPAT` and `ENT_QUOTES` decide whether the two quotes are kept.
//! - Under UTF-8 the entities come in table order. Under a single-byte charset PHP lists
//!   them by byte value, in table order within one byte, and drops an entity whose code
//!   points the charset cannot write; ISO-8859-1 writes the second code point of a pair
//!   truncated to a byte, as php-src does.
//! - The data layouts are documented in `html_translation_data`.

use super::html_translation_data::{
    encode_charset_maps, encode_charset_names, encode_entities, CHARSET_LATIN1, CHARSET_MAP_BYTES,
    CHARSET_MULTIBYTE, CHARSET_UTF8, ENTITIES_HTML401, ENTITIES_HTML5, ENTITY_HEADER_BYTES,
    SPECIAL_APOS, SPECIAL_HTML401, UNMAPPED,
};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};
use elephc_memoir::buffers::owned_bytes;

const T_HTML401: &str = "_html_entities_html401";
const T_HTML5: &str = "_html_entities_html5";
const T_SPECIAL_HTML401: &str = "_html_special_html401";
const T_SPECIAL_APOS: &str = "_html_special_apos";
const T_CHARSET_NAMES: &str = "_html_charset_names";
const T_CHARSET_MAPS: &str = "_html_charset_maps";
const W_CHARSET: (&str, &str) = ("_html_w_charset", "Warning: get_html_translation_table(): Charset \"");
const W_ASSUMING: (&str, &str) = ("_html_w_assuming", "\" is not supported, assuming UTF-8\n");
const WARNING_CLEANUP: &str = "__rt_get_html_translation_table_release_warning";

/// Returns the data symbols and bytes `__rt_get_html_translation_table` reads.
pub fn html_translation_tables() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (T_HTML401, encode_entities(ENTITIES_HTML401)),
        (T_HTML5, encode_entities(ENTITIES_HTML5)),
        (T_SPECIAL_HTML401, encode_entities(SPECIAL_HTML401)),
        (T_SPECIAL_APOS, encode_entities(SPECIAL_APOS)),
        (T_CHARSET_NAMES, encode_charset_names()),
        (T_CHARSET_MAPS, encode_charset_maps()),
        (W_CHARSET.0, W_CHARSET.1.as_bytes().to_vec()),
        (W_ASSUMING.0, W_ASSUMING.1.as_bytes().to_vec()),
    ]
}

const TABLE: usize = 8;
const FLAGS: usize = 16;
const ENCODING: usize = 24;
const ENCODING_LEN: usize = 32;
const RESULT: usize = 40;
const CHARSET: usize = 48;
const DOCTYPE: usize = 56;
const ENTITIES: usize = 64;
const RECORD: usize = 72;
const FIRST: usize = 80;
const SECOND: usize = 88;
const NAME_LEN: usize = 96;
const BYTE: usize = 104;
const MAP: usize = 112;
const CODE_POINT: usize = 120;
const KEY_LEN: usize = 128;
const KEY_LOW: usize = 136;
const KEY_HIGH: usize = 144;
const VALUE: usize = 152;
const VALUE_LEN: usize = 160;
const RESUME: usize = 168;
const MESSAGE: usize = 176;
/// Start of the eight bytes a key is written in: two code points of at most four bytes.
const KEY: usize = 184;
/// Start of the bytes an entity (`&`, its name, `;`) is written in.
const TEXT: usize = 448;
const FRAME: usize = 464;

/// Bits of `$flags` that select the document type, shifted down to 0..=3.
const DOCTYPE_SHIFT: u32 = 4;
const DOCTYPE_HTML401: i64 = 0;
const DOCTYPE_XML1: i64 = 1;
const DOCTYPE_HTML5: i64 = 3;

/// Where the walk continues after an entry is stored.
const RESUME_UTF8: i64 = 0;
const RESUME_BYTE: i64 = 1;

/// Emits `__rt_get_html_translation_table` for the active target.
pub fn emit_get_html_translation_table(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: get_html_translation_table ---");
    emitter.label_global("__rt_get_html_translation_table");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_html_table");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let [text, text_len] = a.text;
    for (index, slot) in [TABLE, FLAGS, ENCODING, ENCODING_LEN].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }

    a.note("-- the charset: a name of php-src's map, compared without regard to ASCII case --");
    a.li(t1, i64::from(CHARSET_UTF8));
    a.load(t0, ENCODING_LEN);
    a.bri(Cond::Eq, t0, 0, "charset");
    a.symbol(t2, T_CHARSET_NAMES);
    a.label("name");
    a.li(t4, 0);
    a.ldrb(t3, t2, t4);
    a.bri(Cond::Eq, t3, 0, "unsupported");
    a.load(t0, ENCODING_LEN);
    a.br(Cond::Ne, t3, t0, "name_next");
    a.load(t5, ENCODING);
    a.mov(ret, t2);
    a.addi(ret, 2);
    a.label("name_byte");
    a.br(Cond::Hs, t4, t3, "name_found");
    a.ldrb(t1, t5, t4);
    a.subi(t1, 65);
    a.bri(Cond::Hi, t1, 25, "name_folded");
    a.addi(t1, 32);
    a.label("name_folded");
    a.addi(t1, 65);
    a.ldrb(t0, ret, t4);
    a.br(Cond::Ne, t0, t1, "name_next");
    a.addi(t4, 1);
    a.jmp("name_byte");
    a.label("name_next");
    a.add(t2, t3);
    a.addi(t2, 2);
    a.jmp("name");
    a.label("name_found");
    a.li(t4, 1);
    a.ldrb(t1, t2, t4);
    a.jmp("charset");

    a.label("unsupported");
    a.load(ret, ENCODING_LEN);
    a.addi(ret, (W_CHARSET.1.len() + W_ASSUMING.1.len()) as u32);
    owned_bytes::emit_allocate(a.e);
    a.store(ret, MESSAGE);
    a.load(t0, MESSAGE);
    a.li(t1, 0);
    a.append_symbol(t0, t1, W_CHARSET.0, W_CHARSET.1.len(), [t2, t3, t4]);
    a.load(t2, ENCODING);
    a.load(t3, ENCODING_LEN);
    a.append_bytes(t0, t1, t2, t3, [t4, t5]);
    a.append_symbol(t0, t1, W_ASSUMING.0, W_ASSUMING.1.len(), [t2, t3, t4]);
    a.store(t1, NAME_LEN);
    a.load(ret, MESSAGE);
    owned_bytes::emit_guard(a.e, WARNING_CLEANUP);
    let [message, message_len] = a.message;
    a.load(message_len, NAME_LEN);
    a.load(message, MESSAGE);
    a.call("__rt_diag_warning");
    owned_bytes::emit_guarded_release(a.e);
    a.li(t1, i64::from(CHARSET_UTF8));
    a.label("charset");
    a.store(t1, CHARSET);

    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 16);
    a.li(value_type, 1);
    a.call("__rt_hash_new");
    a.store(ret, RESULT);

    a.note("-- which table: only the special characters, or a document type's entities --");
    a.load(t0, FLAGS);
    a.shr(t0, DOCTYPE_SHIFT);
    a.keep_low(t0, 2);
    a.store(t0, DOCTYPE);
    a.load(t1, TABLE);
    a.bri(Cond::Eq, t1, 0, "special");
    a.bri(Cond::Eq, t0, DOCTYPE_XML1, "special");
    a.load(t2, CHARSET);
    a.bri(Cond::Eq, t2, i64::from(CHARSET_MULTIBYTE), "special");
    a.symbol(t3, T_HTML401);
    a.bri(Cond::Ne, t0, DOCTYPE_HTML5, "entities");
    a.symbol(t3, T_HTML5);
    a.jmp("entities");
    a.label("special");
    a.li(t2, i64::from(CHARSET_UTF8));
    a.store(t2, CHARSET);
    a.symbol(t3, T_SPECIAL_HTML401);
    a.bri(Cond::Eq, t0, DOCTYPE_HTML401, "entities");
    a.symbol(t3, T_SPECIAL_APOS);
    a.label("entities");
    a.store(t3, ENTITIES);
    a.store(t3, RECORD);
    a.load(t2, CHARSET);
    a.bri(Cond::Ne, t2, i64::from(CHARSET_UTF8), "bytes");

    a.note("-- UTF-8: every entity, in table order --");
    a.label("utf8");
    read_entity(&mut a, "done");
    skip_unwanted_quote(&mut a, "utf8_next");
    a.area(t0, KEY);
    a.li(t1, 0);
    a.load(t2, FIRST);
    append_utf8(&mut a, t0, t1, t2, t3);
    a.load(t2, SECOND);
    a.bri(Cond::Eq, t2, 0, "utf8_key");
    append_utf8(&mut a, t0, t1, t2, t3);
    a.label("utf8_key");
    a.store(t1, KEY_LEN);
    a.li(t0, RESUME_UTF8);
    a.store(t0, RESUME);
    a.jmp("put");
    a.label("utf8_next");
    next_entity(&mut a);
    a.jmp("utf8");

    a.note("-- a single-byte charset: by byte value, the entities of that byte's code point --");
    a.label("bytes");
    a.symbol(t3, T_CHARSET_MAPS);
    a.subi(t2, u32::from(CHARSET_LATIN1));
    a.shl(t2, CHARSET_MAP_BYTES.trailing_zeros());
    a.add(t3, t2);
    a.store(t3, MAP);
    a.li(t0, 0);
    a.store(t0, BYTE);
    a.label("byte");
    a.load(t0, BYTE);
    a.bri(Cond::Hs, t0, 256, "done");
    a.load(t1, MAP);
    a.shl(t0, 1);
    a.load_le(t3, t1, t0, 2);
    a.li(t4, i64::from(UNMAPPED));
    a.br(Cond::Eq, t3, t4, "byte_next");
    a.store(t3, CODE_POINT);
    a.load(t0, ENTITIES);
    a.store(t0, RECORD);
    a.label("byte_entity");
    read_entity(&mut a, "byte_next");
    a.load(t0, CODE_POINT);
    a.br(Cond::Ne, t3, t0, "byte_entity_next");
    skip_unwanted_quote(&mut a, "byte_entity_next");
    a.area(t0, KEY);
    a.li(t1, 0);
    a.load(t2, BYTE);
    a.strb(t2, t0, t1);
    a.li(t1, 1);
    a.store(t1, KEY_LEN);
    a.load(t2, SECOND);
    a.bri(Cond::Eq, t2, 0, "byte_key");
    a.load(t3, CHARSET);
    a.bri(Cond::Eq, t3, i64::from(CHARSET_LATIN1), "byte_second");
    a.note("-- the byte of the second code point, or the entity is dropped --");
    a.load(t3, MAP);
    a.li(t4, 0);
    a.label("byte_search");
    a.bri(Cond::Hs, t4, 256, "byte_entity_next");
    a.mov(t5, t4);
    a.shl(t5, 1);
    a.load_le(t5, t3, t5, 2);
    a.br(Cond::Eq, t5, t2, "byte_found");
    a.addi(t4, 1);
    a.jmp("byte_search");
    a.label("byte_found");
    a.mov(t2, t4);
    a.label("byte_second");
    a.strb(t2, t0, t1);
    a.li(t1, 2);
    a.store(t1, KEY_LEN);
    a.label("byte_key");
    a.li(t0, RESUME_BYTE);
    a.store(t0, RESUME);
    a.jmp("put");
    a.label("byte_entity_next");
    next_entity(&mut a);
    a.jmp("byte_entity");
    a.label("byte_next");
    a.load(t0, BYTE);
    a.addi(t0, 1);
    a.store(t0, BYTE);
    a.jmp("byte");

    a.note("-- store key => &name; and return to the walk --");
    a.label("put");
    a.area(t0, TEXT);
    a.li(t1, 0);
    a.li(t2, i64::from(b'&'));
    a.strb(t2, t0, t1);
    a.addi(t1, 1);
    a.load(t2, RECORD);
    a.addi(t2, ENTITY_HEADER_BYTES as u32);
    a.load(t3, NAME_LEN);
    a.append_bytes(t0, t1, t2, t3, [t4, t5]);
    a.li(t2, i64::from(b';'));
    a.strb(t2, t0, t1);
    a.addi(t1, 1);
    a.mov(text_len, t1);
    a.area(text, TEXT);
    a.call("__rt_str_persist");
    a.store(text, VALUE);
    a.store(text_len, VALUE_LEN);
    a.load(text_len, KEY_LEN);
    a.area(text, KEY);
    a.call("__rt_hash_normalize_key");
    a.store(text, KEY_LOW);
    a.store(text_len, KEY_HIGH);
    for (index, slot) in [RESULT, KEY_LOW, KEY_HIGH, VALUE, VALUE_LEN].into_iter().enumerate() {
        let argument = a.arg(index);
        a.load(argument, slot);
    }
    let tag = a.arg(5);
    a.li(tag, 1);
    a.call("__rt_hash_set");
    a.store(ret, RESULT);
    a.load(t0, RESUME);
    a.bri(Cond::Eq, t0, RESUME_UTF8, "utf8_next");
    a.jmp("byte_entity_next");

    a.label("done");
    a.load(ret, RESULT);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
    owned_bytes::emit_unwind_release(a.e, WARNING_CLEANUP);
}

/// Reads the entity at the record slot into the name length, first and second code point
/// slots, leaving the first code point in the fourth temporary; branches to `end` at the
/// table's end marker.
fn read_entity(a: &mut Asm<'_>, end: &str) {
    let [t0, t1, t2, t3, t4, _] = a.t;
    a.load(t0, RECORD);
    a.li(t1, 0);
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Eq, t2, 0, end);
    a.store(t2, NAME_LEN);
    a.li(t1, 4);
    a.load_le(t4, t0, t1, 2);
    a.store(t4, SECOND);
    a.li(t1, 1);
    a.load_le(t3, t0, t1, 4);
    a.keep_low(t3, 24);
    a.store(t3, FIRST);
}

/// Moves the record slot to the next entity.
fn next_entity(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    a.load(t0, RECORD);
    a.load(t1, NAME_LEN);
    a.add(t0, t1);
    a.addi(t0, ENTITY_HEADER_BYTES as u32);
    a.store(t0, RECORD);
}

/// Branches to `skip` for the double quote without `ENT_COMPAT` (bit 2) and for the single
/// quote on its own without `ENT_QUOTES`' other bit (1). Expects the first code point in the
/// fourth temporary and preserves it.
fn skip_unwanted_quote(a: &mut Asm<'_>, skip: &str) {
    let [t0, _, _, t3, t4, _] = a.t;
    let single = a.fresh("single");
    let kept = a.fresh("kept");
    let skip = a.local(skip);
    a.branch_const(Cond::Ne, t3, i64::from(b'"'), &single);
    a.load(t0, FLAGS);
    a.shr(t0, 1);
    a.keep_low(t0, 1);
    a.branch_const(Cond::Eq, t0, 0, &skip);
    abi::emit_jump(a.e, &kept);
    a.bind(&single);
    a.branch_const(Cond::Ne, t3, i64::from(b'\''), &kept);
    a.load(t4, SECOND);
    a.branch_const(Cond::Ne, t4, 0, &kept);
    a.load(t0, FLAGS);
    a.keep_low(t0, 1);
    a.branch_const(Cond::Eq, t0, 0, &skip);
    a.bind(&kept);
}

/// Appends the UTF-8 form of `code_point` at `dest + len` and advances `len`. `byte` is
/// scratch; `code_point` is preserved.
fn append_utf8(a: &mut Asm<'_>, dest: &str, len: &str, code_point: &str, byte: &str) {
    let done = a.fresh("utf8_done");
    let lead = |a: &mut Asm<'_>, shift: u32, marker: u32| {
        a.mov(byte, code_point);
        a.shr(byte, shift);
        a.addi(byte, marker);
        a.strb(byte, dest, len);
        a.addi(len, 1);
    };
    let continuation = |a: &mut Asm<'_>, shift: u32| {
        a.mov(byte, code_point);
        if shift > 0 {
            a.shr(byte, shift);
        }
        a.keep_low(byte, 6);
        a.addi(byte, 0x80);
        a.strb(byte, dest, len);
        a.addi(len, 1);
    };
    let two = a.fresh("utf8_two");
    let three = a.fresh("utf8_three");
    let four = a.fresh("utf8_four");
    a.branch_const(Cond::Hs, code_point, 0x80, &two);
    a.strb(code_point, dest, len);
    a.addi(len, 1);
    abi::emit_jump(a.e, &done);
    a.bind(&two);
    a.branch_const(Cond::Hs, code_point, 0x800, &three);
    lead(a, 6, 0xC0);
    continuation(a, 0);
    abi::emit_jump(a.e, &done);
    a.bind(&three);
    a.li(byte, 0x10000);
    a.branch(Cond::Hs, code_point, byte, &four);
    lead(a, 12, 0xE0);
    continuation(a, 6);
    continuation(a, 0);
    abi::emit_jump(a.e, &done);
    a.bind(&four);
    lead(a, 18, 0xF0);
    continuation(a, 12);
    continuation(a, 6);
    continuation(a, 0);
    a.bind(&done);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit both walks, the charset lookup and the shared store.
    #[test]
    fn get_html_translation_table_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_get_html_translation_table(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_get_html_translation_table:", "__rt_html_table_utf8:", "__rt_html_table_byte:",
                "__rt_html_table_put:", "__rt_html_table_unsupported:", "__rt_html_table_done:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in [
                "__rt_hash_new", "__rt_hash_set", "__rt_hash_normalize_key", "__rt_str_persist",
                "__rt_diag_warning",
            ] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
        }
    }

    /// Verifies the frame holds the key and entity workspaces above the stack pointer.
    #[test]
    fn workspaces_fit_the_frame() {
        let longest = ENTITIES_HTML5
            .split(',')
            .map(|entry| entry.split_once(':').expect("an entity is codes:name").1.len())
            .max()
            .expect("entities");
        assert!(TEXT - KEY >= longest + 2);
        assert!(KEY - MESSAGE >= 8);
        assert!(TEXT <= FRAME - 16);
        assert_eq!(CHARSET_MAP_BYTES, 512);
    }
}
