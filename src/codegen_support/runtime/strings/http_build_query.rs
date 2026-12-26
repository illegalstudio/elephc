//! Purpose:
//! Emits the `__rt_http_build_query` runtime helper for the PHP `http_build_query` builtin,
//! and `__rt_http_build_query_walk`, which it recurses through.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - A port of php-src `http.c` `php_url_encode_hash_ex()`, written once for both
//!   architectures on `crate::codegen_support::runtime::portable`.
//! - C arguments: the address of the tag/payload cell that holds `$data` (a managed box or a
//!   cell borrowed on the caller's stack), the numeric prefix pointer and length, the
//!   separator pointer and length, and `$encoding_type`. The backend has already rejected a
//!   `$data` that is neither an array nor an object. The result is the string pair; the
//!   caller persists it.
//! - Every container is walked as a hash: an indexed array through `__rt_array_to_hash` and
//!   an object through `__rt_object_to_hash` with the global scope, so only the properties
//!   visible outside the class contribute, as in PHP. Both projections are released after
//!   their walk.
//! - The pairs are streamed into one `__rt_strbuf_*` buffer whose descriptor lives in the
//!   entry frame with the call's options; the walk receives that record's address. Nested
//!   formatters (`__rt_itoa`, `__rt_ftoa`, the URL encoders) write to the scratch, so the
//!   buffer is synced before each of them.
//! - The name of an element (`prefix%5Bkey%5D`, or the numeric prefix and the key at the top)
//!   is composed in a heap block that the walk of a nested container borrows as its prefix.
//! - A null value and a value that is neither a scalar nor a container contribute nothing.
//!   A float goes through its string form before it is encoded, so an exponent sign is
//!   percent-encoded like any other byte, and a NAN raises PHP 8.5's coercion warning; the
//!   backend publishes the call site for it.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::strings::strbuf::STRBUF_SIZE;
use crate::codegen_support::{abi, emit::Emitter};
use elephc_memoir::{FrameOffset, ValueTag, frame_owners, strings::{query_owners, scoped_stream}};

/// `PHP_QUERY_RFC3986`: spaces become `%20`, as `rawurlencode()` writes them.
const RFC3986: i64 = 2;

/// The bracket a nested name opens with, percent-encoded.
const OPEN: (&str, &str) = ("_http_query_open", "%5B");
/// The bracket a nested name closes with, percent-encoded.
const CLOSE: (&str, &str) = ("_http_query_close", "%5D");
/// The byte between a name and its value.
const EQUALS: (&str, &str) = ("_http_query_equals", "=");
/// The separator of a call that passes none: php-src's default `arg_separator.output`.
pub const DEFAULT_SEPARATOR: (&str, &str) = ("_http_query_ampersand", "&");

/// Returns the data symbols and texts `http_build_query()` writes.
pub fn http_build_query_texts() -> [(&'static str, &'static str); 4] {
    [OPEN, CLOSE, EQUALS, DEFAULT_SEPARATOR]
}

// The record the entry frame shares with every walk: the buffer descriptor, then the options.
const R_PREFIX: usize = STRBUF_SIZE;
const R_PREFIX_LEN: usize = STRBUF_SIZE + 8;
const R_SEPARATOR: usize = STRBUF_SIZE + 16;
const R_SEPARATOR_LEN: usize = STRBUF_SIZE + 24;
const R_ENCODING: usize = STRBUF_SIZE + 32;
const RECORD_BYTES: usize = STRBUF_SIZE + 40;

// Entry frame.
const E_DATA: usize = 8;
const E_OWNED: usize = query_owners::OUTPUT_HASH.bytes();
const E_ROOT: usize = 24;
/// Start of the shared record in the entry frame.
const E_RECORD: usize = 24 + RECORD_BYTES;
const ENTRY_FRAME: usize = 128 + query_owners::ACTIVATION_BYTES;

// Walk frame.
const HASH: usize = 8;
const PREFIX: usize = 16;
const PREFIX_LEN: usize = 24;
const RECORD: usize = 32;
const CURSOR: usize = 40;
const KEY: usize = 48;
const KEY_LEN: usize = 56;
const VALUE: usize = 64;
const VALUE_HIGH: usize = 72;
const TAG: usize = 80;
const NAME: usize = query_owners::WALK_NAME.bytes();
const NAME_LEN: usize = 96;
const ENCODED: usize = 104;
const ENCODED_LEN: usize = 112;
const OWNED: usize = query_owners::WALK_HASH.bytes();
const WALK_FRAME: usize = 144 + query_owners::ACTIVATION_BYTES;

/// A hash entry whose key length is this value has an integer key in the key pointer word.
const INT_KEY: i64 = -1;

/// Emits `__rt_http_build_query` and `__rt_http_build_query_walk` for the active target.
pub fn emit_http_build_query(emitter: &mut Emitter) {
    // The frame's top sixteen bytes hold the saved frame pointer and return address.
    assert!(ENTRY_FRAME - 16 >= E_RECORD && WALK_FRAME - 16 >= OWNED);
    assert!(ENTRY_FRAME % 16 == 0 && WALK_FRAME % 16 == 0);
    emit_entry(emitter);
    emit_walk(emitter);
    query_owners::emit_callbacks(emitter, FrameOffset::new(E_RECORD));
}

/// Emits the entry: it opens the buffer, turns `$data` into a hash, walks it and returns
/// the finished text.
fn emit_entry(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: http_build_query ---");
    emitter.label_global("__rt_http_build_query");
    abi::emit_frame_prologue(emitter, ENTRY_FRAME);
    let mut a = Asm::new(emitter, "__rt_http_build_query");
    let [t0, _, record, ..] = a.t;
    let ret = a.ret;
    let [tag, low, _] = a.unboxed;
    a.area(record, E_RECORD);
    for (index, offset) in [R_PREFIX, R_PREFIX_LEN, R_SEPARATOR, R_SEPARATOR_LEN, R_ENCODING].into_iter().enumerate() {
        let argument = a.arg(index + 1);
        a.store_word(argument, record, offset);
    }
    let data = a.arg(0);
    a.store(data, E_DATA);
    a.li(t0, 0);
    a.store(t0, E_OWNED);
    a.store(t0, E_ROOT);
    query_owners::emit_save_cursor(a.e);
    let descriptor = a.arg(0);
    a.area(descriptor, E_RECORD);
    a.call("__rt_strbuf_init");
    query_owners::emit_publish_output(a.e);

    a.note("-- an indexed array and an object are walked through a hash projection --");
    a.load(ret, E_DATA);
    a.call("__rt_mixed_unbox");
    a.bri(Cond::Eq, tag, ValueTag::ASSOC_ARRAY.abi_i64(), "hash");
    a.bri(Cond::Eq, tag, ValueTag::OBJECT.abi_i64(), "object");
    a.bri(Cond::Ne, tag, ValueTag::INDEXED_ARRAY.abi_i64(), "finish");
    let array = a.arg(0);
    a.mov(array, low);
    a.call("__rt_array_to_hash");
    a.jmp("projected");
    a.label("object");
    project_object(&mut a, low);
    a.label("projected");
    a.store(ret, E_OWNED);
    a.store(ret, E_ROOT);
    a.jmp("start");
    a.label("hash");
    a.store(low, E_ROOT);
    a.mov(ret, low);
    elephc_memoir::reference_count::retain(a.e);
    a.load(ret, E_ROOT);
    a.store(ret, E_OWNED);
    a.label("start");
    let (root, prefix, prefix_len, shared) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.load(root, E_ROOT);
    a.li(prefix, 0);
    a.li(prefix_len, 0);
    a.area(shared, E_RECORD);
    a.call("__rt_http_build_query_walk");
    a.load(ret, E_OWNED);
    a.bri(Cond::Eq, ret, 0, "finish");
    frame_owners::emit_release(a.e, query_owners::OUTPUT_HASH, "__rt_decref_hash");
    a.label("finish");
    let descriptor = a.arg(0);
    a.area(descriptor, E_RECORD);
    a.call("__rt_strbuf_finish");
    query_owners::emit_detach(a.e);
    abi::emit_frame_restore(a.e, ENTRY_FRAME);
    abi::emit_return(a.e);
}

/// Emits the walk of one hash: `(hash, prefix pointer, prefix length, shared record)`. A null
/// prefix pointer marks the top level, where the numeric prefix applies instead.
fn emit_walk(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: http_build_query_walk ---");
    emitter.label_global("__rt_http_build_query_walk");
    abi::emit_frame_prologue(emitter, WALK_FRAME);
    let mut a = Asm::new(emitter, "__rt_http_build_query_walk");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let [text, text_len] = a.text;
    for (index, slot) in [HASH, PREFIX, PREFIX_LEN, RECORD].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.li(t0, 0);
    a.store(t0, CURSOR);
    query_owners::emit_publish_walk(a.e);

    a.label("next");
    let (table, cursor) = (a.arg(0), a.arg(1));
    a.load(table, HASH);
    a.load(cursor, CURSOR);
    a.call("__rt_hash_iter_next");
    let entry = a.entry;
    a.bri(Cond::Eq, entry[0], -1, "done");
    for (register, slot) in entry.into_iter().zip([CURSOR, KEY, KEY_LEN, VALUE, VALUE_HIGH, TAG]) {
        a.store(register, slot);
    }
    a.load(t0, TAG);
    a.bri(Cond::Ne, t0, ValueTag::MIXED.abi_i64(), "concrete");
    a.load(ret, VALUE);
    a.call("__rt_mixed_unbox");
    let unboxed = a.unboxed;
    for (register, slot) in unboxed.into_iter().zip([TAG, VALUE, VALUE_HIGH]) {
        a.store(register, slot);
    }
    a.label("concrete");
    a.note("-- null, and anything that is neither a scalar nor a container, is left out --");
    a.load(t0, TAG);
    a.bri(Cond::Hi, t0, ValueTag::OBJECT.abi_i64(), "next");

    a.note("-- the key as text: an integer in decimal, a string percent-encoded --");
    sync(&mut a);
    a.load(t0, KEY_LEN);
    a.bri(Cond::Eq, t0, INT_KEY, "int_key");
    a.load(text, KEY);
    a.load(text_len, KEY_LEN);
    encode(&mut a);
    a.jmp("key_text");
    a.label("int_key");
    a.load(ret, KEY);
    a.call("__rt_itoa");
    a.label("key_text");
    a.store(text, ENCODED);
    a.store(text_len, ENCODED_LEN);

    a.note("-- the element name, in a block a nested walk borrows as its prefix --");
    a.load(t0, ENCODED_LEN);
    a.load(t1, PREFIX);
    a.bri(Cond::Eq, t1, 0, "top_size");
    a.load(t1, PREFIX_LEN);
    a.add(t0, t1);
    a.addi(t0, (OPEN.1.len() + CLOSE.1.len()) as u32);
    a.jmp("allocate");
    a.label("top_size");
    a.load(t1, KEY_LEN);
    a.bri(Cond::Ne, t1, INT_KEY, "allocate");
    a.load(t1, RECORD);
    a.load_word(t1, t1, R_PREFIX_LEN);
    a.add(t0, t1);
    a.label("allocate");
    a.mov(ret, t0);
    frame_owners::emit_allocate_bytes_with_spare(a.e, query_owners::WALK_NAME);
    a.load(t0, NAME);
    a.li(t1, 0);
    a.load(t2, PREFIX);
    a.bri(Cond::Eq, t2, 0, "top_name");
    a.load(t3, PREFIX_LEN);
    a.append_bytes(t0, t1, t2, t3, [t4, t5]);
    a.append_symbol(t0, t1, OPEN.0, OPEN.1.len(), [t2, t3, t4]);
    a.load(t2, ENCODED);
    a.load(t3, ENCODED_LEN);
    a.append_bytes(t0, t1, t2, t3, [t4, t5]);
    a.append_symbol(t0, t1, CLOSE.0, CLOSE.1.len(), [t2, t3, t4]);
    a.jmp("named");
    a.label("top_name");
    a.load(t2, KEY_LEN);
    a.bri(Cond::Ne, t2, INT_KEY, "top_key");
    a.load(t3, RECORD);
    a.load_word(t2, t3, R_PREFIX);
    a.load_word(t3, t3, R_PREFIX_LEN);
    a.append_bytes(t0, t1, t2, t3, [t4, t5]);
    a.label("top_key");
    a.load(t2, ENCODED);
    a.load(t3, ENCODED_LEN);
    a.append_bytes(t0, t1, t2, t3, [t4, t5]);
    a.label("named");
    a.store(t1, NAME_LEN);
    release_encoded(&mut a);

    a.load(t0, TAG);
    a.bri(Cond::Hs, t0, ValueTag::INDEXED_ARRAY.abi_i64(), "container");

    a.note("-- a scalar: separator unless this is the first pair, then name=value --");
    a.load(t0, RECORD);
    scoped_stream::emit_load_start(a.e, t1, t0);
    scoped_stream::emit_load_cursor(a.e, t2, t0);
    a.br(Cond::Eq, t1, t2, "first_pair");
    let (source, count) = (a.arg(1), a.arg(2));
    a.load_word(source, t0, R_SEPARATOR);
    a.load_word(count, t0, R_SEPARATOR_LEN);
    append(&mut a);
    a.label("first_pair");
    a.load(source, NAME);
    a.load(count, NAME_LEN);
    append(&mut a);
    a.symbol(source, EQUALS.0);
    a.li(count, EQUALS.1.len() as i64);
    append(&mut a);
    a.load(t0, TAG);
    a.bri(Cond::Eq, t0, ValueTag::INT.abi_i64(), "int");
    a.bri(Cond::Eq, t0, ValueTag::STRING.abi_i64(), "string");
    a.bri(Cond::Eq, t0, ValueTag::FLOAT.abi_i64(), "float");
    a.note("-- a boolean is 1 or 0 --");
    a.symbol(source, "_hex_digits");
    a.load(t0, VALUE);
    a.bri(Cond::Eq, t0, 0, "false");
    a.addi(source, 1);
    a.label("false");
    a.li(count, 1);
    append(&mut a);
    a.jmp("entry_done");
    a.label("int");
    sync(&mut a);
    a.load(ret, VALUE);
    a.call("__rt_itoa");
    a.jmp("value_text");
    a.label("float");
    sync(&mut a);
    a.load(t0, VALUE);
    a.bits_to_float_arg(t0);
    let ordered = a.fresh("ordered");
    crate::codegen_support::runtime::emit_nan_string_coercion_probe(a.e, &ordered);
    a.load(t0, VALUE);
    a.bits_to_float_arg(t0);
    a.call("__rt_ftoa");
    encode(&mut a);
    a.jmp("value_text");
    a.label("string");
    sync(&mut a);
    a.load(text, VALUE);
    a.load(text_len, VALUE_HIGH);
    encode(&mut a);
    a.label("value_text");
    a.store(text, ENCODED);
    a.store(text_len, ENCODED_LEN);
    a.load(source, ENCODED);
    a.load(count, ENCODED_LEN);
    append(&mut a);
    release_encoded(&mut a);
    a.label("entry_done");
    frame_owners::emit_release_raw_bytes(a.e, query_owners::WALK_NAME);
    a.jmp("next");

    a.note("-- a container: its elements take this element's name as their prefix --");
    a.label("container");
    a.li(t1, 0);
    a.store(t1, OWNED);
    a.bri(Cond::Eq, t0, ValueTag::ASSOC_ARRAY.abi_i64(), "nested");
    a.bri(Cond::Eq, t0, ValueTag::OBJECT.abi_i64(), "object");
    let array = a.arg(0);
    a.load(array, VALUE);
    a.call("__rt_array_to_hash");
    a.jmp("projected");
    a.label("object");
    a.load(t0, VALUE);
    project_object(&mut a, t0);
    a.label("projected");
    a.store(ret, OWNED);
    a.store(ret, VALUE);
    a.label("nested");
    for (index, slot) in [VALUE, NAME, NAME_LEN, RECORD].into_iter().enumerate() {
        let argument = a.arg(index);
        a.load(argument, slot);
    }
    a.call("__rt_http_build_query_walk");
    a.load(ret, OWNED);
    a.bri(Cond::Eq, ret, 0, "entry_done");
    frame_owners::emit_release(a.e, query_owners::WALK_HASH, "__rt_decref_hash");
    a.jmp("entry_done");

    a.label("done");
    query_owners::emit_detach(a.e);
    abi::emit_frame_restore(a.e, WALK_FRAME);
    abi::emit_return(a.e);
}

/// Projects the object in `object` to the hash of the properties visible from the global
/// scope and leaves the owned hash in the result register.
fn project_object(a: &mut Asm<'_>, object: &str) {
    let ret = a.ret;
    let [cast_mode, scope] = a.projection;
    a.mov(ret, object);
    a.li(cast_mode, 0);
    a.li(scope, -1);
    a.call("__rt_object_to_hash");
}

/// Points the scratch past the buffer before a nested formatter writes to it. The walk
/// frame's record slot is the buffer descriptor's address.
fn sync(a: &mut Asm<'_>) {
    let descriptor = a.arg(0);
    a.load(descriptor, RECORD);
    a.call("__rt_strbuf_sync");
}

/// Appends the bytes in the second and third C argument registers to the buffer.
fn append(a: &mut Asm<'_>) {
    let (descriptor, extra) = (a.arg(0), a.arg(3));
    a.load(descriptor, RECORD);
    a.li(extra, 0);
    a.call("__rt_strbuf_append");
}

/// Percent-encodes the text in the string pair under the call's `$encoding_type`.
fn encode(a: &mut Asm<'_>) {
    let scratch = a.t[0];
    let raw = a.fresh("raw");
    let encoded = a.fresh("encoded");
    a.load(scratch, RECORD);
    a.load_word(scratch, scratch, R_ENCODING);
    a.branch_const(Cond::Eq, scratch, RFC3986, &raw);
    a.call("__rt_urlencode");
    abi::emit_jump(a.e, &encoded);
    a.bind(&raw);
    a.call("__rt_rawurlencode");
    a.bind(&encoded);
}

/// Releases the encoded text when the encoder had to place it on the heap; a scratch
/// result is left alone.
fn release_encoded(a: &mut Asm<'_>) {
    let ret = a.ret;
    a.load(ret, ENCODED);
    elephc_memoir::buffers::owned_bytes::emit_release_safe_result(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies all targets emit the entry, the recursive walk and their cleanup helpers.
    #[test]
    fn http_build_query_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_http_build_query(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_http_build_query:", "__rt_http_build_query_walk:", "__rt_http_build_query_walk_container:",
                "__rt_http_build_query_walk_float:", "__rt_http_build_query_walk_done:",
                "__rt_http_query_cleanup_walk:", "__rt_http_query_cleanup_output:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in [
                "__rt_strbuf_init", "__rt_strbuf_sync", "__rt_strbuf_append", "__rt_strbuf_finish",
                "__rt_strbuf_release",
                "__rt_hash_iter_next", "__rt_array_to_hash", "__rt_object_to_hash", "__rt_decref_hash",
                "__rt_urlencode", "__rt_rawurlencode", "__rt_itoa", "__rt_ftoa", "__rt_heap_free_safe",
            ] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
        }
    }

    /// Verifies the shared record fits the entry frame below the entry's own slots.
    #[test]
    fn the_shared_record_fits_the_entry_frame() {
        assert_eq!(RECORD_BYTES, 72);
        assert!(E_RECORD - RECORD_BYTES >= E_ROOT);
        assert!(E_RECORD <= ENTRY_FRAME - 16);
    }
}
