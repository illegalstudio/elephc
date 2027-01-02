//! Purpose:
//! Emits what `is_callable()` needs beyond the callability check itself: the answer of its
//! `$syntax_only` mode and the text it writes to `$callable_name`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`, through
//!   `crate::codegen_support::runtime::callables`.
//!
//! Key details:
//! - Written once for both architectures on `crate::codegen_support::runtime::portable`.
//! - Ports php-src's `zend_is_callable_ex()` syntax check and `zend_get_callable_name_ex()`:
//!   the name does not depend on whether the value can be called.
//! - A callable array has exactly two elements, under the keys 0 and 1, in either order: an
//!   object or a class name, then a method name. Every other array is named `Array`.
//! - A closure is named as its descriptor is (`{closure:file:line}`, `strlen`, `A::m`); an
//!   invokable object held as a callable is still that object, `A::__invoke`.
//! - With the eval bridge, an object of a class declared by `eval()` carries its compiled
//!   parent's class id, so the bridge is asked for its name first. It answers in an owned
//!   boxed cell, released once the name is built.

use crate::codegen_support::callable_descriptor as desc;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// `(tag, low)`: 1 or 0 when the syntax check settles `is_callable()` for a value with that
/// runtime tag and low word, -1 when the full check must answer. `TAG_HEAP` stands for a raw
/// heap pointer whose header names the value.
pub(crate) const SYNTAX: &str = "__rt_is_callable_syntax";
/// `(value)`: the callable name of a borrowed boxed `Mixed`, in the string result registers.
pub(crate) const NAME: &str = "__rt_callable_name";
/// `(container, parts)`: 1 when the array is shaped like a callable, with its receiver
/// and method written to the `PARTS_*` words of `parts`, else 0.
const PARTS: &str = "__rt_callable_array_parts";
/// `(object, cell)`: the class name of a raw object, in the string result registers. `cell`
/// addresses a zeroed word that receives the owned eval cell holding the name, if any.
const CLASS: &str = "__rt_callable_class_name";

/// The tag `__rt_is_callable_syntax` takes for an `iterable`, a raw heap pointer.
pub(crate) const TAG_HEAP: i64 = -1;
/// Runtime value tags.
const TAG_STRING: i64 = 1;
const TAG_ARRAY: i64 = 4;
const TAG_HASH: i64 = 5;
const TAG_OBJECT: i64 = 6;
const TAG_MIXED: i64 = 7;
const TAG_CALLABLE: i64 = 10;

/// Heap kinds of the containers, the low byte of their header's kind word.
const KIND_ARRAY: i64 = 2;
const KIND_HASH: i64 = 3;
const KIND_MIXED: i64 = 5;

/// Words of the record `__rt_callable_array_parts` fills.
const PARTS_TAG: usize = 0;
const PARTS_LOW: usize = 8;
const PARTS_HIGH: usize = 16;
const PARTS_METHOD: usize = 24;
const PARTS_METHOD_LEN: usize = 32;
/// The size of that record.
const PARTS_BYTES: usize = 40;

/// The first element of a packed array, after its header.
const PACKED_ELEMENTS: usize = 24;
/// The class id of an object whose class `unserialize()` did not find.
const INCOMPLETE_CLASS_ID: i64 = -2;
/// The length of `__PHP_Incomplete_Class`.
const INCOMPLETE_CLASS_LEN: i64 = 22;

/// Emits the syntax check, the callable name and their two helpers.
pub(crate) fn emit_callable_name(emitter: &mut Emitter, eval_bridge: bool) {
    emit_array_parts(emitter);
    emit_class_name(emitter, eval_bridge);
    emit_syntax(emitter);
    emit_name(emitter);
}

/// Emits `__rt_callable_array_parts(container, parts)`. The header tells a packed array from
/// a hash, because an array of mixed values can be either whatever its tag says.
fn emit_array_parts(emitter: &mut Emitter) {
    const OUT: usize = 8;
    const CONTAINER: usize = 16;
    const HEADER: usize = 24;
    const FRAME: usize = 48;
    emitter.blank();
    emitter.comment("--- runtime: callable array parts ---");
    emitter.label_global(PARTS);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, PARTS);
    let [t0, t1, t2, t3, _, _] = a.t;
    let ret = a.ret;
    a.store(a.arg(0), CONTAINER);
    a.store(a.arg(1), OUT);

    a.note("-- exactly two elements, whatever the storage --");
    a.load(t0, CONTAINER);
    a.bri(Cond::Eq, t0, 0, "no");
    a.load_word(t1, t0, 0);
    a.bri(Cond::Ne, t1, 2, "no");
    a.subi(t0, 8);
    a.load_word(t0, t0, 0);
    a.store(t0, HEADER);

    a.note("-- the receiver: a class name or an object, a closure included --");
    emit_element(&mut a, 0, HEADER, CONTAINER);
    a.load(t3, OUT);
    a.store_word(t0, t3, PARTS_TAG);
    a.store_word(t1, t3, PARTS_LOW);
    a.store_word(t2, t3, PARTS_HIGH);
    a.bri(Cond::Eq, t0, TAG_STRING, "method");
    a.bri(Cond::Eq, t0, TAG_OBJECT, "method");
    a.bri(Cond::Ne, t0, TAG_CALLABLE, "no");

    a.label("method");
    a.note("-- the method: always a string --");
    emit_element(&mut a, 1, HEADER, CONTAINER);
    a.bri(Cond::Ne, t0, TAG_STRING, "no");
    a.load(t3, OUT);
    a.store_word(t1, t3, PARTS_METHOD);
    a.store_word(t2, t3, PARTS_METHOD_LEN);
    a.li(ret, 1);
    a.jmp("return");

    a.label("no");
    a.li(ret, 0);
    a.label("return");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Reads the element under the integer key `index` of the array kept in the frame slot
/// `container`, whose header word is in the slot `header`, into the first three temporaries: its concrete tag, low and high words.
/// Branches to the local label `no` when a hash lacks the key or the packed elements are
/// neither strings nor boxed values.
fn emit_element(a: &mut Asm<'_>, index: usize, header: usize, container: usize) {
    let [t0, t1, t2, _, _, _] = a.t;
    let ret = a.ret;
    let [unboxed_tag, unboxed_low, unboxed_high] = a.unboxed;
    // What `__rt_hash_get` returns beside the found flag: the value's words and its tag.
    let [found_low, found_high, found_tag] = match a.e.target.arch {
        Arch::AArch64 => ["x1", "x2", "x3"],
        Arch::X86_64 => ["rdi", "rsi", "rcx"],
    };
    let hash = a.fresh("hash");
    let strings = a.fresh("strings");
    let unbox = a.fresh("unbox");
    let ready = a.fresh("ready");
    a.load(t1, header);
    a.mov(t0, t1);
    a.keep_low(t0, 8);
    a.branch_const(Cond::Eq, t0, KIND_HASH, &hash);

    a.note("-- packed: the header names what the slots hold --");
    a.load(t0, container);
    a.shr(t1, 8);
    a.keep_low(t1, 7);
    a.branch_const(Cond::Eq, t1, TAG_STRING, &strings);
    a.bri(Cond::Ne, t1, TAG_MIXED, "no");
    a.load_word(ret, t0, PACKED_ELEMENTS + index * 8);
    a.branch_const(Cond::Ne, ret, 0, &unbox);
    a.jmp("no");
    a.bind(&strings);
    a.load_word(t1, t0, PACKED_ELEMENTS + index * 16);
    a.load_word(t2, t0, PACKED_ELEMENTS + index * 16 + 8);
    a.li(t0, TAG_STRING);
    abi::emit_jump(a.e, &ready);

    a.note("-- hash: look the integer key up --");
    a.bind(&hash);
    a.load(a.arg(0), container);
    a.li(a.arg(1), index as i64);
    a.li(a.arg(2), -1);
    a.call("__rt_hash_get");
    a.bri(Cond::Eq, ret, 0, "no");
    a.mov(t0, found_tag);
    a.mov(t1, found_low);
    a.mov(t2, found_high);
    a.branch_const(Cond::Ne, t0, TAG_MIXED, &ready);
    a.mov(ret, t1);
    a.bind(&unbox);
    a.call("__rt_mixed_unbox");
    a.mov(t0, unboxed_tag);
    a.mov(t1, unboxed_low);
    a.mov(t2, unboxed_high);
    a.bind(&ready);
}

/// Emits `__rt_callable_class_name(object, cell)`.
fn emit_class_name(emitter: &mut Emitter, eval_bridge: bool) {
    const OBJECT: usize = 8;
    const CELL: usize = 16;
    /// The bridge's 24-byte result record: kind and padding, value cell, throwable cell.
    const RECORD: usize = 40;
    const RECORD_VALUE: usize = RECORD - 8;
    const RECORD_THROWABLE: usize = RECORD - 16;
    const FRAME: usize = 64;
    emitter.blank();
    emitter.comment("--- runtime: callable class name ---");
    emitter.label_global(CLASS);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, CLASS);
    let [t0, t1, _, _, _, _] = a.t;
    let ret = a.ret;
    let [text, text_len] = a.text;
    a.store(a.arg(0), OBJECT);
    a.store(a.arg(1), CELL);
    if eval_bridge {
        a.note("-- a class declared by eval() is known to the bridge only --");
        a.li(t0, 0);
        a.store(t0, RECORD);
        a.store(t0, RECORD_VALUE);
        a.store(t0, RECORD_THROWABLE);
        a.load(a.arg(0), OBJECT);
        a.li(a.arg(1), 0);
        a.area(a.arg(2), RECORD);
        let lookup = a.e.target.extern_symbol("__elephc_eval_dynamic_object_class_name");
        a.call(&lookup);
        a.sign_extend(ret, 4);
        a.bri(Cond::Ne, ret, 0, "compiled");
        a.load(ret, RECORD_VALUE);
        a.load(t0, CELL);
        a.store_word(ret, t0, 0);
        a.call("__rt_mixed_unbox");
        let [_, low, high] = a.unboxed;
        a.mov(t0, low);
        a.mov(t1, high);
        a.jmp("named");
        a.label("compiled");
    }
    a.load(t0, OBJECT);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Eq, t0, INCOMPLETE_CLASS_ID, "incomplete");
    a.symbol(t1, "_class_name_count");
    a.load_word(t1, t1, 0);
    a.br(Cond::Hs, t0, t1, "unknown");
    a.shl(t0, 4);
    a.symbol(t1, "_class_name_entries");
    a.add(t1, t0);
    a.load_word(t0, t1, 0);
    a.load_word(t1, t1, 8);
    a.jmp("named");
    a.label("incomplete");
    a.symbol(t0, "_incomplete_class_name");
    a.li(t1, INCOMPLETE_CLASS_LEN);
    a.jmp("named");
    a.label("unknown");
    a.symbol(t0, "_class_name_missing");
    a.li(t1, 0);
    a.label("named");
    a.mov(text, t0);
    a.mov(text_len, t1);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_is_callable_syntax(tag, low)`.
fn emit_syntax(emitter: &mut Emitter) {
    const PARTS_AT: usize = PARTS_BYTES;
    const LOW: usize = PARTS_BYTES + 8;
    const FRAME: usize = PARTS_BYTES + 24;
    emitter.blank();
    emitter.comment("--- runtime: is_callable syntax_only ---");
    emitter.label_global(SYNTAX);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, SYNTAX);
    let [t0, t1, _, _, _, _] = a.t;
    let ret = a.ret;
    let [unboxed_tag, unboxed_low, _] = a.unboxed;
    let (tag, low) = (a.arg(0), a.arg(1));
    a.store(low, LOW);
    a.mov(t0, tag);
    a.bri(Cond::Ne, t0, TAG_HEAP, "tagged");
    a.note("-- an iterable: its header names an array, an object or a boxed value --");
    a.load(ret, LOW);
    a.call("__rt_heap_kind");
    a.bri(Cond::Eq, ret, KIND_ARRAY, "array");
    a.bri(Cond::Eq, ret, KIND_HASH, "array");
    a.bri(Cond::Ne, ret, KIND_MIXED, "full");
    a.load(ret, LOW);
    a.call("__rt_mixed_unbox");
    a.mov(t0, unboxed_tag);
    a.mov(t1, unboxed_low);
    a.store(t1, LOW);
    a.label("tagged");
    a.bri(Cond::Eq, t0, TAG_STRING, "yes");
    a.note("-- an object is callable or not whatever the mode --");
    a.bri(Cond::Eq, t0, TAG_OBJECT, "full");
    a.bri(Cond::Eq, t0, TAG_CALLABLE, "full");
    a.bri(Cond::Eq, t0, TAG_ARRAY, "array");
    a.bri(Cond::Ne, t0, TAG_HASH, "no");
    a.label("array");
    a.load(t1, LOW);
    call_parts(&mut a, t1, PARTS_AT);
    a.jmp("return");
    a.label("yes");
    a.li(ret, 1);
    a.jmp("return");
    a.label("no");
    a.li(ret, 0);
    a.jmp("return");
    a.label("full");
    a.li(ret, -1);
    a.label("return");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Calls `__rt_callable_array_parts` on the container held in a temporary, with its record at
/// the frame offset `parts`.
fn call_parts(a: &mut Asm<'_>, container: &str, parts: usize) {
    a.mov(a.arg(0), container);
    a.area(a.arg(1), parts);
    a.call(PARTS);
}

/// Emits `__rt_callable_name(value)`: the name is concat scratch while it fits and owned heap
/// storage otherwise, never the bytes of `value`.
fn emit_name(emitter: &mut Emitter) {
    const PARTS_AT: usize = PARTS_BYTES;
    const VALUE: usize = PARTS_AT + 8;
    const FIRST: usize = PARTS_AT + 16;
    const FIRST_LEN: usize = PARTS_AT + 24;
    /// The method, or a null pointer when the name has one part.
    const METHOD: usize = PARTS_AT + 32;
    const METHOD_LEN: usize = PARTS_AT + 40;
    /// The eval cell the class name lives in, or zero.
    const CELL: usize = PARTS_AT + 48;
    /// The string a scalar was converted to, or zero.
    const CONVERTED: usize = PARTS_AT + 56;
    const OUT: usize = PARTS_AT + 64;
    const OUT_LEN: usize = PARTS_AT + 72;
    const FRAME: usize = PARTS_AT + 88;
    /// A word of the record at `PARTS_AT` as a frame slot.
    const fn part(word: usize) -> usize {
        PARTS_AT - word
    }
    emitter.blank();
    emitter.comment("--- runtime: callable name ---");
    emitter.label_global(NAME);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, NAME);
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let [tag, low, high] = a.unboxed;
    let [text, text_len] = a.text;
    a.store(a.arg(0), VALUE);
    a.li(t0, 0);
    a.store(t0, METHOD);
    a.store(t0, METHOD_LEN);
    a.store(t0, CELL);
    a.store(t0, CONVERTED);
    a.load(ret, VALUE);
    a.call("__rt_mixed_unbox");
    a.mov(t0, tag);
    a.mov(t1, low);
    a.mov(t2, high);
    a.bri(Cond::Eq, t0, TAG_STRING, "one_part");
    a.bri(Cond::Eq, t0, TAG_ARRAY, "array");
    a.bri(Cond::Eq, t0, TAG_HASH, "array");
    a.bri(Cond::Eq, t0, TAG_OBJECT, "object");
    a.bri(Cond::Eq, t0, TAG_CALLABLE, "callable");

    a.note("-- a scalar, null or a resource: its string conversion --");
    a.load(ret, VALUE);
    a.call("__rt_mixed_cast_string");
    a.store(text, CONVERTED);
    a.store(text, FIRST);
    a.store(text_len, FIRST_LEN);
    a.jmp("join");

    a.label("one_part");
    a.store(t1, FIRST);
    a.store(t2, FIRST_LEN);
    a.jmp("join");

    a.note("-- an array: Class::method when it is shaped like a callable, else Array --");
    a.label("array");
    call_parts(&mut a, t1, PARTS_AT);
    a.bri(Cond::Ne, ret, 0, "pair");
    a.symbol(t1, "_iterable_array_str");
    a.li(t2, 5);
    a.jmp("one_part");
    a.label("pair");
    a.load(t0, part(PARTS_METHOD));
    a.store(t0, METHOD);
    a.load(t0, part(PARTS_METHOD_LEN));
    a.store(t0, METHOD_LEN);
    a.load(t0, part(PARTS_TAG));
    a.load(t1, part(PARTS_LOW));
    a.load(t2, part(PARTS_HIGH));
    a.bri(Cond::Eq, t0, TAG_STRING, "one_part");
    a.bri(Cond::Eq, t0, TAG_OBJECT, "class");
    a.note("-- a closure as the receiver is an object of class Closure --");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, desc::CALLABLE_DESC_KIND_OBJECT_INVOKE as i64, "receiver");
    a.symbol(t1, "_sprintf_closure_class_name");
    a.li(t2, 7);
    a.jmp("one_part");

    a.note("-- a callable: its own name, or the invokable object it holds --");
    a.label("callable");
    a.li(t2, 0);
    a.bri(Cond::Eq, t1, 0, "one_part");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, desc::CALLABLE_DESC_KIND_OBJECT_INVOKE as i64, "invokable");
    a.load_word(t2, t1, desc::CALLABLE_DESC_NAME_LENGTH_OFFSET);
    a.load_word(t1, t1, desc::CALLABLE_DESC_NAME_OFFSET);
    a.jmp("one_part");
    a.label("invokable");
    a.load_word(t1, t1, desc::CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET);

    a.note("-- an object: Class::__invoke, whether the class has the method or not --");
    a.label("object");
    a.symbol(t0, "_callable_invoke_name");
    a.store(t0, METHOD);
    a.li(t0, 8);
    a.store(t0, METHOD_LEN);
    a.jmp("class");
    a.label("receiver");
    a.load_word(t1, t1, desc::CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET);
    a.label("class");
    a.mov(a.arg(0), t1);
    a.area(a.arg(1), CELL);
    a.call(CLASS);
    a.store(text, FIRST);
    a.store(text_len, FIRST_LEN);

    a.label("join");
    a.load(ret, FIRST_LEN);
    a.load(t0, METHOD_LEN);
    a.add(ret, t0);
    a.addi(ret, 2);
    a.call("__rt_concat_reserve");
    a.store(ret, OUT);
    a.load(t3, OUT);
    a.li(t4, 0);
    a.load(t0, FIRST);
    a.load(t1, FIRST_LEN);
    a.append_bytes(t3, t4, t0, t1, [t2, t5]);
    a.load(t0, METHOD);
    a.bri(Cond::Eq, t0, 0, "copied");
    a.li(t5, i64::from(b':'));
    a.strb(t5, t3, t4);
    a.addi(t4, 1);
    a.strb(t5, t3, t4);
    a.addi(t4, 1);
    a.load(t1, METHOD_LEN);
    a.append_bytes(t3, t4, t0, t1, [t2, t5]);
    a.label("copied");
    a.store(t4, OUT_LEN);

    a.note("-- publish the bytes, then drop what the parts lived in --");
    a.load(text, OUT);
    a.load(text_len, OUT_LEN);
    a.call("__rt_concat_publish");
    a.load(ret, CONVERTED);
    a.call("__rt_heap_free_safe");
    a.load(ret, CELL);
    a.bri(Cond::Eq, ret, 0, "return");
    a.call("__rt_decref_any");
    a.label("return");
    a.load(text, OUT);
    a.load(text_len, OUT_LEN);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Returns the assembly of the helpers for one target.
    fn assembly(target: &str, eval_bridge: bool) -> String {
        let mut emitter = Emitter::new(Target::parse(target).expect("supported target"));
        emit_callable_name(&mut emitter, eval_bridge);
        emitter.output()
    }

    /// Verifies both architectures define every helper, and that only a program linked with
    /// the eval bridge refers to its class lookup.
    #[test]
    fn helpers_are_emitted_on_all_targets() {
        for target in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let plain = assembly(target, false);
            for symbol in [SYNTAX, NAME, PARTS, CLASS] {
                assert!(plain.contains(&format!("{symbol}:")), "{target}: {symbol}");
            }
            let lookup = "__elephc_eval_dynamic_object_class_name";
            assert!(!plain.contains(lookup), "{target}: no bridge, no lookup");
            assert!(assembly(target, true).contains(lookup), "{target}: the bridge names eval classes");
        }
    }
}
