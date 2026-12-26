//! Purpose:
//! Emits the runtime behind `declare(ticks=N)`: the program-wide tick counter, the list of
//! functions `register_tick_function()` appends, the runner every Nth tick calls, removal by
//! callable, and the per-request release.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The tick, registration and removal Core operations
//!   (`crate::codegen::lower_inst::core_builtins::ticks`).
//! - The CLI epilogue (`crate::codegen::frame`) and `--web` request cleanup call
//!   `__rt_tick_release`.
//!
//! Key details:
//! - `__rt_tick_count(n)` mirrors `ZEND_TICKS`: `++count >= n` resets the counter and reports
//!   that the handlers run. Statements under different `ticks` values share the one counter.
//! - Each entry is a 40-byte raw heap block: next, descriptor, boxed argument container, the
//!   registration site's scope word and the `calling` flag. The list owns one reference to the
//!   descriptor and the box.
//! - The runner walks the list as `zend_llist_apply()` does: it reads an entry's successor after
//!   the call, so an entry appended during a pass runs in that pass, and it skips an entry whose
//!   `calling` flag is set, so a tick function whose own statements tick does not re-enter.
//!   A running entry cannot be removed, so the walk never reads a freed block.
//! - Each call runs inside a native exception boundary: an exception escaping a tick function
//!   clears its `calling` flag, skips the rest of the pass and propagates to the statement that
//!   ticked, as php-src does.
//! - Removal deletes the first entry whose callable `__rt_callable_same_target` calls equal,
//!   php-src's `zend_fcc_equals()`. A matching entry that is running is skipped and reported, so
//!   the caller raises php-src's `Error` while a later duplicate is still removed.
//! - Removal and release unlink an entry and free its block before releasing its owners,
//!   because their destructors may run PHP code, and release both owners inside a cleanup
//!   boundary, so a throwing destructor leaks neither; the exception propagates afterwards.

use crate::codegen_support::callable_descriptor::{
    CALLABLE_DESC_KIND_CLOSURE, CALLABLE_DESC_KIND_FIRST_CLASS,
    CALLABLE_DESC_KIND_INSTANCE_METHOD, CALLABLE_DESC_KIND_OBJECT_INVOKE,
};
use elephc_memoir::callables::layout::{self, DescriptorField};
use crate::codegen_support::runtime::portable::{Asm, Cond};

use crate::codegen_support::{abi, emit::Emitter};
use elephc_memoir::callback_queue::*;
pub(crate) use elephc_memoir::callback_queue::TICK_WORDS;

const RUN_NODE: usize = 8;
const RUN_FRAME: usize = 32;

const S_LEFT: usize = 8;
const S_RIGHT: usize = 16;
const SAME_FRAME: usize = 32;

/// Words of a descriptor's invocation record: the shape, then the method name and its length.
const INVOCATION_SHAPE: usize = 0;
const INVOCATION_METHOD: usize = 24;
const INVOCATION_METHOD_LENGTH: usize = 32;
/// The method an invokable object normalizes to, eight bytes compared as one word.
const INVOKE_NAME: &[u8; 8] = b"__invoke";

/// Emits `__rt_tick_count`, `__rt_tick_register`, `__rt_tick_run`, `__rt_tick_call`,
/// `__rt_tick_unregister`, `__rt_callable_same_target` and `__rt_tick_release`.
pub fn emit_tick_functions(emitter: &mut Emitter) {
    assert!(RUN_FRAME - 16 >= RUN_NODE);
    assert!(SAME_FRAME - 16 >= S_RIGHT);
    emit_count(emitter);
    emit_register(emitter, true);
    emit_run(emitter);
    emit_call(emitter);
    emit_unregister(emitter);
    emit_same_target(emitter);
    emit_tick_release(emitter);
}

/// Emits `__rt_tick_count(n) -> fired`, `ZEND_TICKS`'s counter: it returns 1 and resets the
/// counter when the incremented count reaches `n`, and 0 otherwise.
fn emit_count(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: tick_count ---");
    emitter.label_global("__rt_tick_count");
    let mut a = Asm::new(emitter, "__rt_tick_count");
    let count = a.t[2];
    let ticks = a.arg(0);
    let ret = a.ret;
    abi::emit_load_symbol_to_reg(a.e, count, "_rt_tick_count", 0);
    a.addi(count, 1);
    a.br(Cond::Hs, count, ticks, "fire");
    abi::emit_store_reg_to_symbol(a.e, count, "_rt_tick_count", 0);
    a.li(ret, 0);
    abi::emit_return(a.e);
    a.label("fire");
    abi::emit_store_zero_to_symbol(a.e, "_rt_tick_count", 0);
    a.li(ret, 1);
    abi::emit_return(a.e);
}

/// Emits `__rt_tick_run`, which calls every tick function that is not already running, in
/// registration order, and rethrows an exception one of them lets escape.
fn emit_run(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: tick_run ---");
    emitter.label_global("__rt_tick_run");
    abi::emit_frame_prologue(emitter, RUN_FRAME);
    let mut a = Asm::new(emitter, "__rt_tick_run");
    let [t0, _, node, ..] = a.t;
    let ret = a.ret;
    abi::emit_load_symbol_to_reg(a.e, node, "_rt_tick_head", 0);
    a.label("next");
    a.bri(Cond::Eq, node, 0, "done");
    a.load_word(t0, node, NODE_CALLING);
    a.bri(Cond::Ne, t0, 0, "advance");
    a.li(t0, 1);
    a.store_word(t0, node, NODE_CALLING);
    a.note("-- the call consumes its own owners of the descriptor and the arguments --");
    a.store(node, RUN_NODE);
    a.load_word(ret, node, NODE_DESCRIPTOR);
    elephc_memoir::reference_count::retain(a.e);
    a.load(node, RUN_NODE);
    a.load_word(ret, node, NODE_ARGUMENTS);
    elephc_memoir::reference_count::retain(a.e);
    a.load(node, RUN_NODE);
    for (index, field) in [NODE_DESCRIPTOR, NODE_ARGUMENTS, NODE_SCOPE].into_iter().enumerate() {
        let argument = a.arg(index);
        a.load_word(argument, node, field);
    }
    a.call("__rt_tick_call");
    a.load(node, RUN_NODE);
    a.li(t0, 0);
    a.store_word(t0, node, NODE_CALLING);
    a.bri(Cond::Ne, ret, 0, "threw");
    a.label("advance");
    a.note("-- the successor is read after the call, so entries appended meanwhile run too --");
    a.load_word(node, node, NODE_NEXT);
    a.jmp("next");
    a.label("threw");
    a.note("-- the rest of the pass is skipped and the exception reaches the ticking statement --");
    abi::emit_frame_restore(a.e, RUN_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("done");
    abi::emit_frame_restore(a.e, RUN_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_tick_call(descriptor, arguments, scope) -> status`, which consumes both owners
/// through the owned-arguments invocation inside a native exception boundary: it returns 0
/// after the call and 2 when an exception escaped it, leaving that exception published.
fn emit_call(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: tick_call ---");
    crate::codegen_support::runtime::exceptions::emit_protected(emitter, "__rt_tick_call", call_body);
}

/// Calls the tick function with the inputs the protected boundary retained, then drops the
/// value it returns.
fn call_body(emitter: &mut Emitter) {
    for index in 0..3 {
        let destination = abi::int_arg_reg_name(emitter.target, index);
        elephc_memoir::protected_callback::ProtectedCallbackFrame::emit_load_argument(
            emitter, index, destination,
        );
    }
    abi::emit_call_label(emitter, "__rt_callable_invoke_owned_descriptor_args");
    abi::emit_call_label(emitter, "__rt_decref_mixed");
}

/// Emits `__rt_callable_same_target(left, right) -> equal`, php-src's `zend_fcc_equals()` over
/// two callable descriptors.
///
/// The same descriptor is always equal. A PHP Closure object equals only itself: an actual
/// Closure carries an object handle, and a closure or first-class callable descriptor that
/// records no string or array origin stands for one too, except the receiver-bound
/// `__invoke` an invokable object normalizes to. Any other pair is equal when it has the same
/// kind, the same entry, which already selects the called class of a static method, the same
/// name up to ASCII case, and, for an object method, the same receiver.
fn emit_same_target(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: callable_same_target ---");
    emitter.label_global("__rt_callable_same_target");
    abi::emit_frame_prologue(emitter, SAME_FRAME);
    let mut a = Asm::new(emitter, "__rt_callable_same_target");
    let [kind, other, word, other_word, left_copy, right_copy] = a.t;
    let ret = a.ret;
    let (left, right) = (a.arg(0), a.arg(1));
    a.br(Cond::Eq, left, right, "equal");
    a.bri(Cond::Eq, left, 0, "different");
    a.bri(Cond::Eq, right, 0, "different");
    a.store(left, S_LEFT);
    a.store(right, S_RIGHT);
    for (side, slot) in [S_LEFT, S_RIGHT].into_iter().enumerate() {
        a.note("-- a PHP Closure object equals only itself --");
        a.load(ret, slot);
        a.call("__rt_object_handle_of");
        a.bri(Cond::Ne, ret, 0, "different");
        a.load(ret, slot);
        emit_closure_check(&mut a, ret, kind, word, side);
    }
    a.load(left_copy, S_LEFT);
    a.load(right_copy, S_RIGHT);
    a.load_word(kind, left_copy, 0);
    a.keep_low(kind, 8);
    a.load_word(other, right_copy, 0);
    a.keep_low(other, 8);
    a.br(Cond::Ne, kind, other, "different");
    layout::emit_load_descriptor_field(a.e, word, left_copy, DescriptorField::Entry);
    layout::emit_load_descriptor_field(a.e, other_word, right_copy, DescriptorField::Entry);
    a.br(Cond::Ne, word, other_word, "different");
    a.note("-- the same method entry on two objects is two targets --");
    a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_INSTANCE_METHOD as i64, "receiver");
    a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_OBJECT_INVOKE as i64, "receiver");
    layout::emit_load_descriptor_field(a.e, word, left_copy, DescriptorField::Invocation);
    a.bri(Cond::Eq, word, 0, "names");
    a.load_word(word, word, INVOCATION_SHAPE);
    a.bri(Cond::Ne, word, CALLABLE_DESC_KIND_INSTANCE_METHOD as i64, "names");
    a.label("receiver");
    layout::emit_load_runtime_capture_word(a.e, word, left_copy, 0, 0);
    layout::emit_load_runtime_capture_word(a.e, other_word, right_copy, 0, 0);
    a.br(Cond::Ne, word, other_word, "different");

    a.label("names");
    let length = word;
    layout::emit_load_descriptor_field(a.e, length, left_copy, DescriptorField::NameLength);
    layout::emit_load_descriptor_field(a.e, other_word, right_copy, DescriptorField::NameLength);
    a.br(Cond::Ne, length, other_word, "different");
    let (name, other_name) = (kind, other);
    layout::emit_load_descriptor_field(a.e, name, left_copy, DescriptorField::Name);
    layout::emit_load_descriptor_field(a.e, other_name, right_copy, DescriptorField::Name);
    a.note("-- both names are read now, so the descriptor copies become the loop's scratch --");
    let (index, byte, other_byte) = (left_copy, other_word, right_copy);
    a.li(index, 0);
    a.label("byte");
    a.br(Cond::Hs, index, length, "equal");
    a.ldrb(byte, name, index);
    a.ldrb(other_byte, other_name, index);
    for (register, skip) in [(byte, "folded"), (other_byte, "other_folded")] {
        a.note("-- fold ASCII upper case, as PHP compares function and class names --");
        a.subi(register, 65);
        a.bri(Cond::Hi, register, 25, skip);
        a.addi(register, 32);
        a.label(skip);
    }
    a.br(Cond::Ne, byte, other_byte, "different");
    a.addi(index, 1);
    a.jmp("byte");

    a.label("equal");
    a.li(ret, 1);
    abi::emit_frame_restore(a.e, SAME_FRAME);
    abi::emit_return(a.e);
    a.label("different");
    a.li(ret, 0);
    abi::emit_frame_restore(a.e, SAME_FRAME);
    abi::emit_return(a.e);
}

/// Branches to `different` when the descriptor in `descriptor` stands for a PHP Closure object:
/// a closure, or a first-class callable that records no string or array origin and is not the
/// receiver-bound `__invoke` of an invokable object. Clobbers `kind` and `word`.
fn emit_closure_check(a: &mut Asm<'_>, descriptor: &str, kind: &'static str, word: &'static str, side: usize) {
    let callable = format!("implicit_{side}");
    a.load_word(word, descriptor, 0);
    a.mov(kind, word);
    a.keep_low(kind, 8);
    a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_CLOSURE as i64, "different");
    a.bri(Cond::Ne, kind, CALLABLE_DESC_KIND_FIRST_CLASS as i64, &callable);
    a.note("-- a first-class callable that stands for a string or an array is not a Closure --");
    a.shr(word, 8);
    a.keep_low(word, 2);
    a.bri(Cond::Ne, word, 0, &callable);
    a.note("-- an invokable object normalizes to its receiver-bound __invoke --");
    layout::emit_load_descriptor_field(a.e, word, descriptor, DescriptorField::Invocation);
    a.bri(Cond::Eq, word, 0, "different");
    a.load_word(kind, word, INVOCATION_SHAPE);
    a.bri(Cond::Ne, kind, CALLABLE_DESC_KIND_INSTANCE_METHOD as i64, "different");
    a.load_word(kind, word, INVOCATION_METHOD_LENGTH);
    a.bri(Cond::Ne, kind, INVOKE_NAME.len() as i64, "different");
    a.load_word(kind, word, INVOCATION_METHOD);
    a.load_word(kind, kind, 0);
    a.li(word, i64::from_le_bytes(*INVOKE_NAME));
    a.br(Cond::Ne, kind, word, "different");
    a.label(&callable);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the tick helpers are emitted on both architectures and reach the owned-args
    /// invocation boundary, the release helpers and the rethrow path.
    #[test]
    fn tick_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_tick_functions(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_tick_count:",
                "__rt_tick_register:",
                "__rt_tick_run:",
                "__rt_tick_call:",
                "__rt_tick_unregister:",
                "__rt_callable_same_target:",
                "__rt_tick_release:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in [
                "__rt_callable_invoke_owned_descriptor_args",
                "__rt_callable_descriptor_release",
                "__rt_cleanup_call",
                "__rt_decref_mixed",
                "__rt_heap_alloc",
                "__rt_heap_free_safe",
                "__rt_throw_current",
                "_rt_tick_count",
            ] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
        }
    }
}
