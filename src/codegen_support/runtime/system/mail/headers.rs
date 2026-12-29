//! Purpose:
//! Emits `__rt_mail_headers`, which checks the `$additional_headers` array of `mail()` and
//! builds the header text from it.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::mail::emit_mail()`.
//! - The lowering in `crate::codegen::lower_inst::builtins::mail`, for an array argument.
//!
//! Key details:
//! - A port of php-src's `php_mail_build_headers()` (`ext/standard/mail.c`, PHP 8.5), written
//!   once for both architectures on `crate::codegen_support::runtime::portable`.
//! - C arguments: the container's runtime tag (indexed array or hash), its pointer and the
//!   address of a record of `HEADERS_RECORD_WORDS` words. The record's first word is a
//!   `HEADERS_*` status; the next two are an owned string: the header text (empty when no
//!   header remains) or the error message.
//! - The lowering throws, because a runtime helper has no call site to throw from. For
//!   `HEADERS_BAD_VALUE` and `HEADERS_BAD_ITEM` the message lacks the name of the refused
//!   value's type, and the last three words carry that value: a class name may come from the
//!   eval bridge, which only the lowering can ask.
//! - An element list keeps being read after an element is refused, as in php-src, so the last
//!   refusal is the one reported. php chains the earlier ones as `getPrevious()`; the record
//!   carries only the last.
//! - A message shows a header name up to its first NUL byte, as php's `%s` does up to 8.5;
//!   php 8.6 prints the whole name (`FLAG_WHOLE_NAMES`).
//! - Before php 8.2 a value may hold a `\n` that no `\r` precedes, and every refused value has
//!   the same message.

use super::send::{branch_unless, FLAG_WHOLE_NAMES};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::strings::strbuf::STRBUF_SIZE;
use crate::codegen_support::{abi, compile_php_version, emit::Emitter};
use crate::php_version::PhpVersion;

/// Status: the record holds the header text.
pub const HEADERS_OK: i64 = 0;
/// Status: the record holds a complete `TypeError` message.
pub const HEADERS_TYPE_ERROR: i64 = 1;
/// Status: the record holds a complete `ValueError` message.
pub const HEADERS_VALUE_ERROR: i64 = 2;
/// Status: a header is neither a string nor an array; `<type> given` completes the message.
pub const HEADERS_BAD_VALUE: i64 = 3;
/// Status: a list element is not a string; `<type> found` completes the message.
pub const HEADERS_BAD_ITEM: i64 = 4;
/// Words of the record: status, text pointer and length, and the refused value's tag and payload.
pub const HEADERS_RECORD_WORDS: usize = 6;

const TAG_STRING: i64 = 1;
const TAG_ARRAY: i64 = 4;
const TAG_HASH: i64 = 5;
const TAG_MIXED: i64 = 7;
/// A hash entry whose key length is this value has an integer key in the key pointer word.
const INT_KEY: i64 = -1;

const HEADER: (&str, &str) = ("_mail_e_header", "Header \"");
const HEADER_NAME: (&str, &str) = ("_mail_e_header_name", "Header name \"");
const NUMERIC: (&str, &str) = ("_mail_e_numeric", "Header name cannot be numeric, ");
const GIVEN: (&str, &str) = ("_mail_e_given", " given");
const RESERVED: (&str, &str) = ("_mail_e_reserved", "The additional headers cannot contain the \"");
const RESERVED_END: (&str, &str) = ("_mail_e_reserved_end", "\" header");
const TO: (&str, &str) = ("_mail_e_to", "To");
const SUBJECT: (&str, &str) = ("_mail_e_subject", "Subject");
const SINGLE: (&str, &str) = ("_mail_e_single", "\" must be of type string, array given");
const BAD_VALUE: (&str, &str) = ("_mail_e_bad_value", "\" must be of type array|string, ");
const BAD_ITEM: (&str, &str) = ("_mail_e_bad_item", "\" must only contain values of type string, ");
const STRING_KEY: (&str, &str) = ("_mail_e_string_key", "\" must only contain numeric keys, \"");
const FOUND: (&str, &str) = ("_mail_e_found", "\" found");
const BAD_NAME: (&str, &str) = ("_mail_e_bad_name", "\" contains invalid characters");
const HAS_LF: (&str, &str) = ("_mail_e_lf", "\" contains LF character that is not allowed in the header");
const HAS_CR: (&str, &str) = ("_mail_e_cr", "\" contains CR character that is not allowed in the header");
const HAS_CRLF: (&str, &str) = (
    "_mail_e_crlf",
    "\" contains CRLF characters that are used as a line separator and are not allowed in the header",
);
const HAS_NUL: (&str, &str) = ("_mail_e_nul", "\" contains NULL character that is not allowed in the header");
/// What php before 8.2 says about any refused value.
const BAD_FORMAT: (&str, &str) = ("_mail_e_bad_format", "\" has invalid format, or contains invalid characters");
/// The two headers `mail()` writes itself, in the lower case the comparison uses.
const RESERVED_TO: (&str, &str) = ("_mail_h_to", "to");
const RESERVED_SUBJECT: (&str, &str) = ("_mail_h_subject", "subject");
const COLON: (&str, &str) = ("_mail_colon", ": ");
const CRLF: (&str, &str) = ("_mail_crlf", "\r\n");

/// The headers RFC 2822 allows once, whose value cannot be a list. php names them in lower case.
const SINGLE_HEADERS: [(&str, &str); 9] = [
    ("_mail_h_orig_date", "orig-date"),
    ("_mail_h_from", "from"),
    ("_mail_h_sender", "sender"),
    ("_mail_h_reply_to", "reply-to"),
    ("_mail_h_cc", "cc"),
    ("_mail_h_bcc", "bcc"),
    ("_mail_h_message_id", "message-id"),
    ("_mail_h_references", "references"),
    ("_mail_h_in_reply_to", "in-reply-to"),
];

/// Returns the data symbols and texts the helper reads.
pub(super) fn texts() -> Vec<(&'static str, &'static str)> {
    let mut texts = vec![
        HEADER, HEADER_NAME, NUMERIC, GIVEN, RESERVED, RESERVED_END, TO, SUBJECT, SINGLE, BAD_VALUE, BAD_ITEM,
        STRING_KEY, FOUND, BAD_NAME, HAS_LF, HAS_CR, HAS_CRLF, HAS_NUL, BAD_FORMAT, COLON, CRLF,
        RESERVED_TO, RESERVED_SUBJECT,
    ];
    texts.extend(SINGLE_HEADERS);
    texts
}

const RECORD: usize = 8;
const TABLE: usize = 16;
/// The hash an indexed container was projected to, or 0.
const TABLE_OWNED: usize = 24;
const CURSOR: usize = 32;
const NAME: usize = 40;
const NAME_LEN: usize = 48;
/// The header name's length up to its first NUL byte.
const SHOWN_LEN: usize = 56;
const TAG: usize = 64;
const VALUE: usize = 72;
const VALUE_HIGH: usize = 80;
/// The list being read as a hash, or 0 while the walk is on the outer array.
const LIST: usize = 88;
const LIST_OWNED: usize = 96;
const LIST_CURSOR: usize = 104;
const ITEM_KEY: usize = 112;
const ITEM_KEY_LEN: usize = 120;
/// The status to report, `HEADERS_OK` until something is refused.
const STATUS: usize = 128;
const MESSAGE: usize = 136;
const MESSAGE_LEN: usize = 144;
/// Start of the string buffer descriptor.
const BUFFER: usize = 144 + STRBUF_SIZE;
const FRAME: usize = 208;

/// One piece of an error message.
enum Piece {
    /// A static text.
    Text((&'static str, &'static str)),
    /// The text whose pointer and length are in these frame slots.
    Slots(usize, usize),
}

/// Appends the text in the second and third C argument registers to the buffer.
fn append(a: &mut Asm<'_>) {
    let (descriptor, extra) = (a.arg(0), a.arg(3));
    a.area(descriptor, BUFFER);
    a.li(extra, 0);
    a.call("__rt_strbuf_append");
}

/// Appends a static text to the buffer.
fn append_text(a: &mut Asm<'_>, (symbol, text): (&str, &str)) {
    let (source, count) = (a.arg(1), a.arg(2));
    a.symbol(source, symbol);
    a.li(count, text.len() as i64);
    append(a);
}

/// Appends the text whose pointer and length are in two frame slots.
fn append_slots(a: &mut Asm<'_>, pointer: usize, length: usize) {
    let (source, count) = (a.arg(1), a.arg(2));
    a.load(source, pointer);
    a.load(count, length);
    append(a);
}

/// Drops the text built so far and opens an empty buffer.
fn reopen(a: &mut Asm<'_>) {
    let descriptor = a.arg(0);
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_release");
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_init");
}

/// Records a refusal: the message replaces the one of an earlier refusal, which is freed.
fn refuse(a: &mut Asm<'_>, status: i64, pieces: &[Piece]) {
    let t0 = a.t[0];
    let ret = a.ret;
    let [text, text_len] = a.text;
    reopen(a);
    for piece in pieces {
        match piece {
            Piece::Text(text) => append_text(a, *text),
            Piece::Slots(pointer, length) => append_slots(a, *pointer, *length),
        }
    }
    a.load(ret, MESSAGE);
    a.call("__rt_heap_free_safe");
    let descriptor = a.arg(0);
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_finish");
    a.call("__rt_str_persist");
    a.store(text, MESSAGE);
    a.store(text_len, MESSAGE_LEN);
    a.li(t0, status);
    a.store(t0, STATUS);
    // The finished text was copied or adopted: the buffer starts over.
    let descriptor = a.arg(0);
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_init");
}

/// Copies the value being checked into the record, for the lowering to name its type.
fn publish_value(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    a.load(t0, RECORD);
    for (word, slot) in [TAG, VALUE, VALUE_HIGH].into_iter().enumerate() {
        a.load(t1, slot);
        a.store_word(t1, t0, (word + 3) * 8);
    }
}

/// Loads the entry at `cursor` of the hash in `table`, storing its key and unboxed value, a
/// reference read through; jumps to `done` after the last one.
fn next_entry(a: &mut Asm<'_>, table: usize, cursor: usize, key: usize, key_len: usize, done: &str) {
    let t0 = a.t[0];
    let ret = a.ret;
    let concrete = a.fresh("concrete");
    let (hash, position) = (a.arg(0), a.arg(1));
    a.load(hash, table);
    a.load(position, cursor);
    a.call("__rt_hash_iter_next_value");
    let entry = a.entry;
    a.bri(Cond::Eq, entry[0], -1, done);
    for (register, slot) in entry.into_iter().zip([cursor, key, key_len, VALUE, VALUE_HIGH, TAG]) {
        a.store(register, slot);
    }
    a.load(t0, TAG);
    a.branch_const(Cond::Ne, t0, TAG_MIXED, &concrete);
    a.load(ret, VALUE);
    a.call("__rt_mixed_unbox");
    let unboxed = a.unboxed;
    for (register, slot) in unboxed.into_iter().zip([TAG, VALUE, VALUE_HIGH]) {
        a.store(register, slot);
    }
    a.bind(&concrete);
}

/// Jumps to `label` when the header name equals the lower-case `name`, ignoring ASCII case.
fn branch_if_named(a: &mut Asm<'_>, (symbol, name): (&str, &str), label: &str) {
    let [t0, t1, t2, t3, t4, _] = a.t;
    let differs = a.fresh("differs");
    let compare = a.fresh("compare");
    let lower = a.fresh("lower");
    a.load(t0, NAME_LEN);
    a.branch_const(Cond::Ne, t0, name.len() as i64, &differs);
    a.load(t0, NAME);
    a.symbol(t1, symbol);
    a.li(t2, 0);
    a.bind(&compare);
    a.ldrb(t3, t0, t2);
    a.branch_const(Cond::Lo, t3, b'A' as i64, &lower);
    a.branch_const(Cond::Hi, t3, b'Z' as i64, &lower);
    a.addi(t3, 32);
    a.bind(&lower);
    a.ldrb(t4, t1, t2);
    a.branch(Cond::Ne, t3, t4, &differs);
    a.addi(t2, 1);
    a.branch_const(Cond::Lo, t2, name.len() as i64, &compare);
    a.jmp(label);
    a.bind(&differs);
}

/// Emits `__rt_mail_headers(tag, container, record)`.
pub(super) fn emit_headers(emitter: &mut Emitter) {
    // The frame's top sixteen bytes hold the saved frame pointer and return address.
    assert!(FRAME % 16 == 0 && BUFFER <= FRAME - 16);
    emitter.blank();
    emitter.comment("--- runtime: mail_headers ---");
    emitter.label_global("__rt_mail_headers");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_mail_headers");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let [text, text_len] = a.text;
    let (tag, container, record) = (a.arg(0), a.arg(1), a.arg(2));
    a.store(record, RECORD);
    a.store(container, TABLE);
    a.store(tag, TAG);
    a.li(t0, 0);
    for slot in [TABLE_OWNED, CURSOR, LIST, LIST_OWNED, MESSAGE, MESSAGE_LEN, STATUS] {
        a.store(t0, slot);
    }
    let descriptor = a.arg(0);
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_init");
    a.load(t0, TAG);
    a.bri(Cond::Ne, t0, TAG_ARRAY, "next");
    a.note("-- an indexed array is walked through a hash projection --");
    let array = a.arg(0);
    a.load(array, TABLE);
    a.call("__rt_array_to_hash");
    a.store(ret, TABLE);
    a.store(ret, TABLE_OWNED);

    a.label("next");
    a.load(t0, STATUS);
    a.bri(Cond::Ne, t0, HEADERS_OK, "finish");
    next_entry(&mut a, TABLE, CURSOR, NAME, NAME_LEN, "finish");
    a.load(t0, NAME_LEN);
    a.bri(Cond::Eq, t0, INT_KEY, "numeric");

    emit_shown_length(&mut a, "shown", NAME, NAME_LEN, SHOWN_LEN);

    branch_if_named(&mut a, RESERVED_TO, "reserved_to");
    branch_if_named(&mut a, RESERVED_SUBJECT, "reserved_subject");
    a.load(t0, TAG);
    a.bri(Cond::Eq, t0, TAG_STRING, "element");
    a.bri(Cond::Eq, t0, TAG_ARRAY, "list");
    a.bri(Cond::Eq, t0, TAG_HASH, "list");
    publish_value(&mut a);
    refuse(&mut a, HEADERS_BAD_VALUE, &[Piece::Text(HEADER), Piece::Slots(NAME, SHOWN_LEN), Piece::Text(BAD_VALUE)]);
    a.jmp("finish");

    a.label("numeric");
    a.load(ret, NAME);
    a.call("__rt_itoa");
    // The digits sit in the scratch the message is built in: keep a copy until it is built.
    a.call("__rt_str_persist");
    a.store(text, ITEM_KEY);
    a.store(text_len, ITEM_KEY_LEN);
    refuse(&mut a, HEADERS_TYPE_ERROR, &[Piece::Text(NUMERIC), Piece::Slots(ITEM_KEY, ITEM_KEY_LEN), Piece::Text(GIVEN)]);
    a.load(ret, ITEM_KEY);
    a.call("__rt_heap_free_safe");
    a.jmp("finish");

    for (label, name) in [("reserved_to", TO), ("reserved_subject", SUBJECT)] {
        a.label(label);
        refuse(&mut a, HEADERS_VALUE_ERROR, &[Piece::Text(RESERVED), Piece::Text(name), Piece::Text(RESERVED_END)]);
        a.jmp("finish");
    }

    a.note("-- a list: one header per element, except for the headers RFC 2822 allows once --");
    a.label("list");
    for (index, header) in SINGLE_HEADERS.into_iter().enumerate() {
        branch_if_named(&mut a, header, &format!("single_{index}"));
    }
    a.load(t0, VALUE);
    a.store(t0, LIST);
    a.li(t1, 0);
    a.store(t1, LIST_OWNED);
    a.store(t1, LIST_CURSOR);
    a.load(t0, TAG);
    a.bri(Cond::Eq, t0, TAG_HASH, "item");
    let array = a.arg(0);
    a.load(array, VALUE);
    a.call("__rt_array_to_hash");
    a.store(ret, LIST);
    a.store(ret, LIST_OWNED);
    a.label("item");
    next_entry(&mut a, LIST, LIST_CURSOR, ITEM_KEY, ITEM_KEY_LEN, "list_done");
    a.load(t0, ITEM_KEY_LEN);
    a.bri(Cond::Ne, t0, INT_KEY, "string_key");
    a.load(t0, TAG);
    a.bri(Cond::Eq, t0, TAG_STRING, "element");
    publish_value(&mut a);
    refuse(&mut a, HEADERS_BAD_ITEM, &[Piece::Text(HEADER), Piece::Slots(NAME, SHOWN_LEN), Piece::Text(BAD_ITEM)]);
    a.jmp("list_done");
    a.label("string_key");
    // php prints the element's key the same way.
    emit_shown_length(&mut a, "key_shown", ITEM_KEY, ITEM_KEY_LEN, ITEM_KEY_LEN);
    refuse(&mut a, HEADERS_TYPE_ERROR, &[
        Piece::Text(HEADER), Piece::Slots(NAME, SHOWN_LEN), Piece::Text(STRING_KEY),
        Piece::Slots(ITEM_KEY, ITEM_KEY_LEN), Piece::Text(FOUND),
    ]);
    a.label("list_done");
    a.load(ret, LIST_OWNED);
    a.li(t0, 0);
    a.store(t0, LIST);
    a.store(t0, LIST_OWNED);
    a.bri(Cond::Eq, ret, 0, "next");
    a.call("__rt_decref_hash");
    a.jmp("next");
    for (index, header) in SINGLE_HEADERS.into_iter().enumerate() {
        a.label(&format!("single_{index}"));
        refuse(&mut a, HEADERS_TYPE_ERROR, &[Piece::Text(HEADER), Piece::Text(header), Piece::Text(SINGLE)]);
        a.jmp("finish");
    }

    emit_element(&mut a);

    a.label("finish");
    a.load(ret, TABLE_OWNED);
    a.bri(Cond::Eq, ret, 0, "report");
    a.call("__rt_decref_hash");
    a.label("report");
    a.load(t0, STATUS);
    a.bri(Cond::Eq, t0, HEADERS_OK, "join");
    a.note("-- the elements after a refused one were still appended: drop their text --");
    let descriptor = a.arg(0);
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_release");
    a.jmp("publish");
    a.label("join");
    let descriptor = a.arg(0);
    a.area(descriptor, BUFFER);
    a.call("__rt_strbuf_finish");
    a.note("-- the last header keeps no line break --");
    a.bri(Cond::Eq, text_len, 0, "empty");
    a.subi(text_len, 2);
    a.label("empty");
    a.call("__rt_str_persist");
    a.store(text, MESSAGE);
    a.store(text_len, MESSAGE_LEN);
    a.label("publish");
    a.load(t0, RECORD);
    for (word, slot) in [STATUS, MESSAGE, MESSAGE_LEN].into_iter().enumerate() {
        a.load(t1, slot);
        a.store_word(t1, t0, word * 8);
    }
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Stores in `shown` how much of the name at `text` a message prints: up to its first NUL byte,
/// or all of it for a php 8.6 program. `label` names the helper's jump targets.
fn emit_shown_length(a: &mut Asm<'_>, label: &str, text: usize, length: usize, shown: usize) {
    let [t0, t1, t2, t3, ..] = a.t;
    let (cut, done) = (format!("{label}_cut"), format!("{label}_done"));
    a.note("-- a message shows the name up to its first NUL byte before php 8.6 --");
    branch_unless(a, FLAG_WHOLE_NAMES, &cut);
    a.load(t2, length);
    a.jmp(&done);
    a.label(&cut);
    a.load(t0, length);
    a.load(t1, text);
    a.li(t2, 0);
    a.label(label);
    a.br(Cond::Hs, t2, t0, &done);
    a.ldrb(t3, t1, t2);
    a.bri(Cond::Eq, t3, 0, &done);
    a.addi(t2, 1);
    a.jmp(label);
    a.label(&done);
    a.store(t2, shown);
}

/// Emits the check of one `name: value` pair, php-src's `php_mail_build_headers_elem()`, which
/// continues with the list being read or with the outer array.
fn emit_element(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, _] = a.t;
    let before_8_2 = compile_php_version() < PhpVersion::Php82;
    a.note("-- the name: printable ASCII other than a colon --");
    a.label("element");
    a.load(t0, NAME);
    a.load(t1, NAME_LEN);
    a.li(t2, 0);
    a.label("name");
    a.br(Cond::Hs, t2, t1, "name_ok");
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Lo, t3, 33, "bad_name");
    a.bri(Cond::Hi, t3, 126, "bad_name");
    a.bri(Cond::Eq, t3, b':' as i64, "bad_name");
    a.addi(t2, 1);
    a.jmp("name");
    a.label("name_ok");

    a.note("-- the value: a line break only before a space or a tab, which folds the header --");
    a.load(t0, VALUE);
    a.load(t1, VALUE_HIGH);
    a.li(t2, 0);
    a.label("value");
    a.br(Cond::Hs, t2, t1, "value_ok");
    a.ldrb(t3, t0, t2);
    a.addi(t2, 1);
    a.bri(Cond::Eq, t3, b'\r' as i64, "carriage");
    if !before_8_2 {
        a.bri(Cond::Eq, t3, b'\n' as i64, "newline");
    }
    a.bri(Cond::Ne, t3, 0, "value");
    a.jmp("has_nul");
    a.label("carriage");
    a.br(Cond::Hs, t2, t1, "has_cr");
    a.ldrb(t4, t0, t2);
    a.bri(Cond::Ne, t4, b'\n' as i64, "has_cr");
    a.addi(t2, 1);
    fold(a, "has_crlf");
    a.label("newline");
    fold(a, "has_lf");

    a.label("value_ok");
    append_slots(a, NAME, NAME_LEN);
    append_text(a, COLON);
    append_slots(a, VALUE, VALUE_HIGH);
    append_text(a, CRLF);
    a.label("element_done");
    a.load(t0, LIST);
    a.bri(Cond::Ne, t0, 0, "item");
    a.jmp("next");

    a.label("bad_name");
    refuse(a, HEADERS_VALUE_ERROR, &[Piece::Text(HEADER_NAME), Piece::Slots(NAME, SHOWN_LEN), Piece::Text(BAD_NAME)]);
    a.jmp("element_done");
    for (label, message) in [("has_lf", HAS_LF), ("has_cr", HAS_CR), ("has_crlf", HAS_CRLF), ("has_nul", HAS_NUL)] {
        let message = if before_8_2 { BAD_FORMAT } else { message };
        a.label(label);
        refuse(a, HEADERS_VALUE_ERROR, &[Piece::Text(HEADER), Piece::Slots(NAME, SHOWN_LEN), Piece::Text(message)]);
        a.jmp("element_done");
    }
}

/// Continues the value scan past a fold, a space or a tab at the scan position; anything else,
/// the end included, goes to `refused`.
fn fold(a: &mut Asm<'_>, refused: &str) {
    let [t0, t1, t2, _, t4, _] = a.t;
    let folded = a.fresh("folded");
    a.br(Cond::Hs, t2, t1, refused);
    a.ldrb(t4, t0, t2);
    a.branch_const(Cond::Eq, t4, b' ' as i64, &folded);
    a.bri(Cond::Ne, t4, b'\t' as i64, refused);
    a.bind(&folded);
    a.addi(t2, 1);
    a.jmp("value");
}
