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
//! - `__rt_closure_loose_eq` shares that comparison for `==` on two Closure objects, where
//!   php-src's `zend_closure_compare()` lets two closures made from the same callable match.
//! - Removal and release unlink an entry and free its block before releasing its owners,
//!   because their destructors may run PHP code, and release both owners inside a cleanup
//!   boundary, so a throwing destructor leaks neither; the exception propagates afterwards.

use crate::codegen_support::callable_descriptor::{
    CallableDescriptorShape, CALLABLE_DESC_ENTRY_OFFSET, CALLABLE_DESC_INVOCATION_OFFSET,
    CALLABLE_DESC_KIND_CALLBACK_ADAPTER, CALLABLE_DESC_KIND_CLOSURE, CALLABLE_DESC_KIND_FIRST_CLASS,
    CALLABLE_DESC_KIND_INSTANCE_METHOD, CALLABLE_DESC_KIND_OBJECT_INVOKE,
    CALLABLE_DESC_NAME_LENGTH_OFFSET, CALLABLE_DESC_NAME_OFFSET,
    CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET,
};
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::CleanupScope;
use crate::codegen_support::{abi, emit::Emitter};

/// The data words of the tick list and counter, each eight bytes.
pub(crate) const TICK_WORDS: [&str; 3] = ["_rt_tick_head", "_rt_tick_tail", "_rt_tick_count"];

const NODE_BYTES: i64 = 40;
const NODE_NEXT: usize = 0;
const NODE_DESCRIPTOR: usize = 8;
const NODE_ARGUMENTS: usize = 16;
const NODE_SCOPE: usize = 24;
const NODE_CALLING: usize = 32;

const R_DESCRIPTOR: usize = 8;
const R_ARGUMENTS: usize = 16;
const R_SCOPE: usize = 24;
const REGISTER_FRAME: usize = 48;

const RUN_NODE: usize = 8;
const RUN_FRAME: usize = 32;

const U_DESCRIPTOR: usize = 8;
const U_PREVIOUS: usize = 16;
const U_NODE: usize = 24;
const U_STATUS: usize = 32;
const U_ARGUMENTS: usize = 40;
const U_CALLBACK: usize = 48;
const UNREGISTER_FRAME: usize = 80;
/// The cleanup record of `__rt_tick_unregister`, in the two words below its slots.
const UNREGISTER_CLEANUP: CleanupScope = CleanupScope { arm: 0, x86: UNREGISTER_FRAME - 16 };

const RELEASE_NODE: usize = 8;
const RELEASE_DESCRIPTOR: usize = 16;
const RELEASE_ARGUMENTS: usize = 24;
const RELEASE_FRAME: usize = 64;
/// The cleanup record of `__rt_tick_release`, in the two words below its slots.
const RELEASE_CLEANUP: CleanupScope = CleanupScope { arm: 0, x86: RELEASE_FRAME - 16 };

const S_LEFT: usize = 8;
const S_RIGHT: usize = 16;
/// `__rt_closure_loose_eq` only: the left kind after normalization, then both invocation records.
const S_KIND: usize = 24;
const S_LEFT_INVOCATION: usize = 32;
const S_RIGHT_INVOCATION: usize = 40;
const SAME_FRAME: usize = 64;

/// Words of a descriptor's invocation record: the shape, the receiver class name and its length,
/// then the method name and its length.
const INVOCATION_SHAPE: usize = 0;
const INVOCATION_RECEIVER: usize = 8;
const INVOCATION_RECEIVER_LENGTH: usize = 16;
const INVOCATION_METHOD: usize = 24;
const INVOCATION_METHOD_LENGTH: usize = 32;
/// The method an invokable object normalizes to, eight bytes compared as one word.
const INVOKE_NAME: &[u8; 8] = b"__invoke";

/// The receiver of a receiver-bound descriptor, in its first runtime capture slot.
const RECEIVER_OFFSET: usize = CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET;
/// The called class id a `static::m(...)` descriptor keeps in the same first capture slot.
const CALLED_CLASS_OFFSET: usize = CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET;
/// The receiver name of a `static::m(...)` invocation record, read as four and two bytes.
const LATE_STATIC_RECEIVER: &[u8; 6] = b"static";

/// Emits `__rt_tick_count`, `__rt_tick_register`, `__rt_tick_run`, `__rt_tick_call`,
/// `__rt_tick_unregister`, `__rt_callable_same_target` and `__rt_tick_release`.
pub fn emit_tick_functions(emitter: &mut Emitter) {
    assert!(REGISTER_FRAME - 16 >= R_SCOPE && RUN_FRAME - 16 >= RUN_NODE);
    assert!(UNREGISTER_FRAME - 32 >= U_CALLBACK && RELEASE_FRAME - 32 >= RELEASE_ARGUMENTS);
    assert!(SAME_FRAME - 16 >= S_RIGHT_INVOCATION && SAME_FRAME.is_multiple_of(16));
    emit_count(emitter);
    emit_register(emitter);
    emit_run(emitter);
    emit_call(emitter);
    emit_unregister(emitter);
    emit_same_target(emitter, false);
    emit_same_target(emitter, true);
    emit_release(emitter);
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

/// Emits `__rt_tick_register(descriptor, boxed_arguments, scope)`, which appends one entry
/// owning both references.
fn emit_register(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: tick_register ---");
    emitter.label_global("__rt_tick_register");
    abi::emit_frame_prologue(emitter, REGISTER_FRAME);
    let mut a = Asm::new(emitter, "__rt_tick_register");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [R_DESCRIPTOR, R_ARGUMENTS, R_SCOPE].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.li(ret, NODE_BYTES);
    a.call("__rt_heap_alloc");
    a.li(t0, 0);
    a.store_word(t0, ret, NODE_NEXT);
    a.store_word(t0, ret, NODE_CALLING);
    for (slot, field) in [(R_DESCRIPTOR, NODE_DESCRIPTOR), (R_ARGUMENTS, NODE_ARGUMENTS), (R_SCOPE, NODE_SCOPE)] {
        a.load(t0, slot);
        a.store_word(t0, ret, field);
    }
    a.note("-- append: the first entry is also the head --");
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_tick_tail", 0);
    a.bri(Cond::Ne, t1, 0, "link");
    abi::emit_store_reg_to_symbol(a.e, ret, "_rt_tick_head", 0);
    a.jmp("linked");
    a.label("link");
    a.store_word(ret, t1, NODE_NEXT);
    a.label("linked");
    abi::emit_store_reg_to_symbol(a.e, ret, "_rt_tick_tail", 0);
    abi::emit_frame_restore(a.e, REGISTER_FRAME);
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
    a.call("__rt_incref");
    a.load(node, RUN_NODE);
    a.load_word(ret, node, NODE_ARGUMENTS);
    a.call("__rt_incref");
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
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- pass the retained descriptor, arguments and scope to the owned-args call --
            emitter.instruction("ldr x0, [sp, #224]");                          // reload the descriptor owner the boundary retained
            emitter.instruction("ldr x1, [sp, #232]");                          // reload the argument container owner
            emitter.instruction("ldr x2, [sp, #240]");                          // reload the registration site's scope word
        }
        Arch::X86_64 => {
            // -- pass the retained descriptor, arguments and scope to the owned-args call --
            emitter.instruction("mov rdi, QWORD PTR [rsp + 224]");              // reload the descriptor owner the boundary retained
            emitter.instruction("mov rsi, QWORD PTR [rsp + 232]");              // reload the argument container owner
            emitter.instruction("mov rdx, QWORD PTR [rsp + 240]");              // reload the registration site's scope word
        }
    }
    abi::emit_call_label(emitter, "__rt_callable_invoke_owned_descriptor_args");
    abi::emit_call_label(emitter, "__rt_decref_mixed");
}

/// Emits `__rt_tick_unregister(descriptor) -> running`, which removes the first entry whose
/// callable equals the borrowed descriptor. It skips a running match and returns 1 when it met
/// one, so the caller raises php-src's `Error`; otherwise it returns 0.
fn emit_unregister(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: tick_unregister ---");
    emitter.label_global("__rt_tick_unregister");
    abi::emit_frame_prologue(emitter, UNREGISTER_FRAME);
    let mut a = Asm::new(emitter, "__rt_tick_unregister");
    let [t0, t1, node, successor, ..] = a.t;
    let ret = a.ret;
    let descriptor = a.arg(0);
    a.store(descriptor, U_DESCRIPTOR);
    a.li(t0, 0);
    a.store(t0, U_PREVIOUS);
    a.store(t0, U_STATUS);
    abi::emit_load_symbol_to_reg(a.e, node, "_rt_tick_head", 0);
    a.label("next");
    a.bri(Cond::Eq, node, 0, "done");
    a.store(node, U_NODE);
    let (left, right) = (a.arg(0), a.arg(1));
    a.load_word(left, node, NODE_DESCRIPTOR);
    a.load(right, U_DESCRIPTOR);
    a.call("__rt_callable_same_target");
    a.load(node, U_NODE);
    a.bri(Cond::Eq, ret, 0, "skip");
    a.load_word(t0, node, NODE_CALLING);
    a.bri(Cond::Eq, t0, 0, "remove");
    a.note("-- a running match stays, and the caller raises php-src's Error --");
    a.li(t0, 1);
    a.store(t0, U_STATUS);
    a.label("skip");
    a.store(node, U_PREVIOUS);
    a.load_word(node, node, NODE_NEXT);
    a.jmp("next");

    a.label("remove");
    a.note("-- unlink first: releasing the owners may run destructors --");
    a.load_word(successor, node, NODE_NEXT);
    a.load(t1, U_PREVIOUS);
    a.bri(Cond::Ne, t1, 0, "link_previous");
    abi::emit_store_reg_to_symbol(a.e, successor, "_rt_tick_head", 0);
    a.jmp("unlinked");
    a.label("link_previous");
    a.store_word(successor, t1, NODE_NEXT);
    a.label("unlinked");
    a.load(node, U_NODE);
    abi::emit_load_symbol_to_reg(a.e, successor, "_rt_tick_tail", 0);
    a.br(Cond::Ne, successor, node, "released");
    a.load(t1, U_PREVIOUS);
    abi::emit_store_reg_to_symbol(a.e, t1, "_rt_tick_tail", 0);
    a.label("released");
    a.note("-- the owners move to the frame and the raw block is freed before any destructor --");
    a.load(node, U_NODE);
    a.load_word(t0, node, NODE_ARGUMENTS);
    a.store(t0, U_ARGUMENTS);
    a.load_word(t0, node, NODE_DESCRIPTOR);
    a.store(t0, U_CALLBACK);
    a.mov(ret, node);
    a.call("__rt_heap_free_safe");
    UNREGISTER_CLEANUP.begin(a.e);
    emit_release_owners(&mut a, UNREGISTER_CLEANUP, U_ARGUMENTS, U_CALLBACK);
    UNREGISTER_CLEANUP.finish(a.e);
    a.bri(Cond::Eq, ret, 0, "done");
    abi::emit_frame_restore(a.e, UNREGISTER_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");

    a.label("done");
    a.load(ret, U_STATUS);
    abi::emit_frame_restore(a.e, UNREGISTER_FRAME);
    abi::emit_return(a.e);
}

/// Releases the argument box and then the descriptor a removed entry owned, each inside the
/// cleanup boundary `scope` the caller began, so a destructor that throws in the first still
/// lets the second run. The scope's `finish()` reports whether one of them threw.
fn emit_release_owners(a: &mut Asm<'_>, scope: CleanupScope, arguments: usize, descriptor: usize) {
    let ret = a.ret;
    a.load(ret, arguments);
    scope.call(a.e, "__rt_decref_mixed", false);
    a.load(ret, descriptor);
    scope.call(a.e, "__rt_callable_descriptor_release", false);
}

/// Emits `__rt_callable_same_target(left, right) -> equal`, php-src's `zend_fcc_equals()` over
/// two callable descriptors, and `__rt_closure_loose_eq(left, right) -> equal`, php-src's
/// `zend_closure_compare()` behind `==` on two Closure objects.
///
/// The same descriptor is always equal. For `__rt_callable_same_target` a PHP Closure object
/// equals only itself: an actual Closure carries an object handle, and a closure or first-class
/// callable descriptor that records no string or array origin stands for one too, except the
/// receiver-bound `__invoke` an invokable object normalizes to. Any other pair is equal when it
/// has the same kind, the same entry, which already selects the called class of a static method,
/// the same name up to ASCII case, and, for an object method, the same receiver.
///
/// `__rt_closure_loose_eq` takes the opposite side: only Closure objects made from a callable
/// (`Closure::fromCallable()`, `f(...)`), php-src's fake closures, compare by that target, while
/// a closure literal and an eval callback adapter equal only themselves, and an implicit string
/// or array callable keeps its identity comparison. Every receiver-bound method kind compares
/// as one, and a static method compares by its called class and method name.
fn emit_same_target(emitter: &mut Emitter, loose: bool) {
    let symbol = if loose { "__rt_closure_loose_eq" } else { "__rt_callable_same_target" };
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", &symbol[5..]));
    emitter.label_global(symbol);
    abi::emit_frame_prologue(emitter, SAME_FRAME);
    let mut a = Asm::new(emitter, symbol);
    let [kind, other, word, other_word, left_copy, right_copy] = a.t;
    let ret = a.ret;
    let (left, right) = (a.arg(0), a.arg(1));
    a.br(Cond::Eq, left, right, "equal");
    a.bri(Cond::Eq, left, 0, "different");
    a.bri(Cond::Eq, right, 0, "different");
    a.store(left, S_LEFT);
    a.store(right, S_RIGHT);
    for (side, slot) in [S_LEFT, S_RIGHT].into_iter().enumerate() {
        let (bare, fake) = (format!("bare_{side}"), format!("fake_{side}"));
        a.load(ret, slot);
        a.call("__rt_object_handle_of");
        if !loose {
            a.note("-- a PHP Closure object equals only itself --");
            a.bri(Cond::Ne, ret, 0, "different");
            a.load(ret, slot);
            emit_closure_check(&mut a, ret, kind, word, "different", &fake);
            a.label(&fake);
            continue;
        }
        a.bri(Cond::Eq, ret, 0, &bare);
        a.note("-- a closure literal or an eval callback adapter equals only itself --");
        a.load(ret, slot);
        a.load_word(kind, ret, 0);
        a.keep_low(kind, 8);
        a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_CLOSURE as i64, "different");
        a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_CALLBACK_ADAPTER as i64, "different");
        a.jmp(&fake);
        a.label(&bare);
        a.load(ret, slot);
        emit_closure_check(&mut a, ret, kind, word, &fake, "different");
        a.label(&fake);
    }
    a.load(left_copy, S_LEFT);
    a.load(right_copy, S_RIGHT);
    a.load_word(kind, left_copy, 0);
    a.keep_low(kind, 8);
    a.load_word(other, right_copy, 0);
    a.keep_low(other, 8);
    if loose {
        emit_loose_instance_kind(&mut a, kind, left_copy, word, "left");
        emit_loose_instance_kind(&mut a, other, right_copy, word, "right");
    }
    a.br(Cond::Ne, kind, other, "different");
    if loose {
        a.store(kind, S_KIND);
        emit_loose_scope_check(&mut a);
    } else {
        a.load_word(word, left_copy, CALLABLE_DESC_ENTRY_OFFSET);
        a.load_word(other_word, right_copy, CALLABLE_DESC_ENTRY_OFFSET);
        a.br(Cond::Ne, word, other_word, "different");
    }
    a.note("-- the same method entry on two objects is two targets --");
    a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_INSTANCE_METHOD as i64, "receiver");
    a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_OBJECT_INVOKE as i64, "receiver");
    a.load_word(word, left_copy, CALLABLE_DESC_INVOCATION_OFFSET);
    a.bri(Cond::Eq, word, 0, "names");
    a.load_word(word, word, INVOCATION_SHAPE);
    a.bri(Cond::Ne, word, CallableDescriptorShape::InstanceMethod as i64, "names");
    a.label("receiver");
    a.load_word(word, left_copy, RECEIVER_OFFSET);
    a.load_word(other_word, right_copy, RECEIVER_OFFSET);
    a.br(Cond::Ne, word, other_word, "different");

    a.label("names");
    emit_folded_names_equal(&mut a, CALLABLE_DESC_NAME_OFFSET, CALLABLE_DESC_NAME_LENGTH_OFFSET, "name");
    a.jmp("equal");

    a.label("equal");
    a.li(ret, 1);
    abi::emit_frame_restore(a.e, SAME_FRAME);
    abi::emit_return(a.e);
    a.label("different");
    a.li(ret, 0);
    abi::emit_frame_restore(a.e, SAME_FRAME);
    abi::emit_return(a.e);
}

/// Rewrites the kind in `kind` of the descriptor in `descriptor` to `InstanceMethod` when it
/// calls a method on a bound receiver: an invokable object converted to a callable
/// (`ObjectInvoke`), and a first-class callable whose invocation record is an instance method.
///
/// `__rt_callable_closure_copy` turns an `ObjectInvoke` into an `InstanceMethod` kind, while
/// `$o->__invoke(...)` and `Closure::fromCallable($o)` keep `FirstClass`. php-src compares the
/// function and the bound object, so all three name one target. Clobbers `word`.
fn emit_loose_instance_kind(a: &mut Asm<'_>, kind: &str, descriptor: &str, word: &str, tag: &str) {
    let (bound, done) = (format!("{tag}_bound"), format!("{tag}_kind_done"));
    a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_OBJECT_INVOKE as i64, &bound);
    a.bri(Cond::Ne, kind, CALLABLE_DESC_KIND_FIRST_CLASS as i64, &done);
    a.load_word(word, descriptor, CALLABLE_DESC_INVOCATION_OFFSET);
    a.bri(Cond::Eq, word, 0, &done);
    a.load_word(word, word, INVOCATION_SHAPE);
    a.bri(Cond::Ne, word, CallableDescriptorShape::InstanceMethod as i64, &done);
    a.label(&bound);
    a.li(kind, CALLABLE_DESC_KIND_INSTANCE_METHOD as i64);
    a.label(&done);
}

/// Continues `__rt_closure_loose_eq` once both normalized kinds, the left one in `S_KIND`, match.
///
/// Each `f(...)` or `C::m(...)` site wraps the target in its own entry, so different entries
/// still name one target, and the names compared next tell them apart. A static method is
/// compared here instead, as php-src does, by its called class and method name: one
/// `static::m(...)` site serves every called class, which it keeps in its first capture, and
/// its descriptor name spells `static::m`. Reloads the descriptor copies and the left kind.
fn emit_loose_scope_check(a: &mut Asm<'_>) {
    let [kind, other, word, other_word, left_copy, right_copy] = a.t;
    a.load_word(word, left_copy, CALLABLE_DESC_INVOCATION_OFFSET);
    a.load_word(other_word, right_copy, CALLABLE_DESC_INVOCATION_OFFSET);
    a.bri(Cond::Eq, word, 0, "scope_done");
    a.bri(Cond::Eq, other_word, 0, "scope_done");
    a.load_word(kind, word, INVOCATION_SHAPE);
    a.load_word(other, other_word, INVOCATION_SHAPE);
    a.br(Cond::Ne, kind, other, "different");
    a.bri(Cond::Ne, kind, CallableDescriptorShape::StaticMethod as i64, "scope_done");
    a.note("-- the same static method called on two classes is two targets --");
    a.store(word, S_LEFT_INVOCATION);
    a.store(other_word, S_RIGHT_INVOCATION);
    emit_called_class_row(a, word, left_copy, S_LEFT, "left");
    emit_called_class_row(a, other_word, right_copy, S_RIGHT, "right");
    emit_folded_names_equal(a, 0, 8, "scope");
    a.load(left_copy, S_LEFT_INVOCATION);
    a.load(right_copy, S_RIGHT_INVOCATION);
    emit_folded_names_equal(a, INVOCATION_METHOD, INVOCATION_METHOD_LENGTH, "method");
    a.jmp("equal");
    a.label("scope_done");
    a.load(left_copy, S_LEFT);
    a.load(right_copy, S_RIGHT);
    a.load(kind, S_KIND);
}

/// Points `row` at the called class name of the static-method invocation record in
/// `invocation`, as a name/length word pair: the record's own receiver, or, for a
/// `static::m(...)` record, the `_class_identity_name_entries` row of the class id the descriptor
/// in frame slot `descriptor` captured. Compiled class names are what the records spell.
/// Clobbers the first two scratch registers and the result register.
fn emit_called_class_row(
    a: &mut Asm<'_>,
    invocation: &str,
    row: &str,
    descriptor: usize,
    tag: &str,
) {
    let [name, value] = [a.t[0], a.t[1]];
    let constant = a.ret;
    let done = format!("{tag}_called_done");
    a.mov(row, invocation);
    a.addi(row, INVOCATION_RECEIVER as u32);
    a.load_word(value, invocation, INVOCATION_RECEIVER_LENGTH);
    a.bri(Cond::Ne, value, LATE_STATIC_RECEIVER.len() as i64, &done);
    a.load_word(name, invocation, INVOCATION_RECEIVER);
    a.li(value, 0);
    a.load_le(value, name, value, 4);
    let [s0, s1, s2, s3, s4, s5] = *LATE_STATIC_RECEIVER;
    a.li(constant, i64::from(u32::from_le_bytes([s0, s1, s2, s3])));
    a.br(Cond::Ne, value, constant, &done);
    a.li(value, 4);
    a.load_le(value, name, value, 2);
    a.li(constant, i64::from(u16::from_le_bytes([s4, s5])));
    a.br(Cond::Ne, value, constant, &done);
    a.note("-- a late-bound record names the class the descriptor captured --");
    a.load(value, descriptor);
    a.load_word(value, value, CALLED_CLASS_OFFSET);
    a.shl(value, 4);
    a.symbol(row, "_class_identity_name_entries");
    a.add(row, value);
    a.label(&done);
}

/// Falls through when the strings at `name`/`length` of the records in the left and right copy
/// registers are equal up to ASCII case, as PHP compares function and class names, and branches
/// to `different` otherwise. Clobbers every scratch register.
fn emit_folded_names_equal(a: &mut Asm<'_>, name: usize, length: usize, tag: &str) {
    let [kind, other, word, other_word, left_copy, right_copy] = a.t;
    let (byte_label, equal_label) = (format!("{tag}_byte"), format!("{tag}_equal"));
    let length_reg = word;
    a.load_word(length_reg, left_copy, length);
    a.load_word(other_word, right_copy, length);
    a.br(Cond::Ne, length_reg, other_word, "different");
    let (name_reg, other_name) = (kind, other);
    a.load_word(name_reg, left_copy, name);
    a.load_word(other_name, right_copy, name);
    a.note("-- both names are read now, so the record registers become the loop's scratch --");
    let (index, byte, other_byte) = (left_copy, other_word, right_copy);
    a.li(index, 0);
    a.label(&byte_label);
    a.br(Cond::Hs, index, length_reg, &equal_label);
    a.ldrb(byte, name_reg, index);
    a.ldrb(other_byte, other_name, index);
    for (register, skip) in [(byte, "folded"), (other_byte, "other_folded")] {
        let skip = format!("{tag}_{skip}");
        a.subi(register, 65);
        a.bri(Cond::Hi, register, 25, &skip);
        a.addi(register, 32);
        a.label(&skip);
    }
    a.br(Cond::Ne, byte, other_byte, "different");
    a.addi(index, 1);
    a.jmp(&byte_label);
    a.label(&equal_label);
}

/// Branches to `closure` when the handle-less descriptor in `descriptor` stands for a PHP Closure
/// object made from a callable: a first-class callable that records no string or array origin
/// and is not the receiver-bound `__invoke` of an invokable object. A closure literal goes to
/// `different` and any other descriptor, an implicit callable, to `implicit`. Clobbers `kind`
/// and `word`.
fn emit_closure_check(
    a: &mut Asm<'_>,
    descriptor: &str,
    kind: &'static str,
    word: &'static str,
    closure: &str,
    implicit: &str,
) {
    a.load_word(word, descriptor, 0);
    a.mov(kind, word);
    a.keep_low(kind, 8);
    a.bri(Cond::Eq, kind, CALLABLE_DESC_KIND_CLOSURE as i64, "different");
    a.bri(Cond::Ne, kind, CALLABLE_DESC_KIND_FIRST_CLASS as i64, implicit);
    a.note("-- a first-class callable that stands for a string or an array is not a Closure --");
    a.shr(word, 8);
    a.keep_low(word, 2);
    a.bri(Cond::Ne, word, 0, implicit);
    a.note("-- an invokable object normalizes to its receiver-bound __invoke --");
    a.load_word(word, descriptor, CALLABLE_DESC_INVOCATION_OFFSET);
    a.bri(Cond::Eq, word, 0, closure);
    a.load_word(kind, word, INVOCATION_SHAPE);
    a.bri(Cond::Ne, kind, CallableDescriptorShape::InstanceMethod as i64, closure);
    a.load_word(kind, word, INVOCATION_METHOD_LENGTH);
    a.bri(Cond::Ne, kind, INVOKE_NAME.len() as i64, closure);
    a.load_word(kind, word, INVOCATION_METHOD);
    a.load_word(kind, kind, 0);
    a.li(word, i64::from_le_bytes(*INVOKE_NAME));
    a.br(Cond::Ne, kind, word, closure);
    a.jmp(implicit);
}

/// Emits `__rt_tick_release`, which drops every tick function without calling it and resets
/// the counter, as php-src's request shutdown does. The CLI epilogue calls it after the
/// script's own variables are released, and `--web` between requests.
///
/// Each entry is unlinked, and the list's tail cleared with its last entry, before the owners
/// are released, so a destructor that registers a tick function starts a list the loop then
/// drops too. A destructor that throws does not stop the release: the exception propagates
/// once the list is empty.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: tick_release ---");
    emitter.label_global("__rt_tick_release");
    abi::emit_frame_prologue(emitter, RELEASE_FRAME);
    let mut a = Asm::new(emitter, "__rt_tick_release");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    RELEASE_CLEANUP.begin(a.e);
    a.label("next");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_tick_head", 0);
    a.bri(Cond::Eq, t0, 0, "done");
    a.note("-- the entry stays in the frame: a symbol store may borrow a temporary as scratch --");
    a.store(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_NEXT);
    abi::emit_store_reg_to_symbol(a.e, t1, "_rt_tick_head", 0);
    a.load(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_NEXT);
    a.bri(Cond::Ne, t1, 0, "unlinked");
    a.note("-- the last entry leaves an empty list, which a registration then starts afresh --");
    abi::emit_store_zero_to_symbol(a.e, "_rt_tick_tail", 0);
    a.label("unlinked");
    a.load(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_ARGUMENTS);
    a.store(t1, RELEASE_ARGUMENTS);
    a.load_word(t1, t0, NODE_DESCRIPTOR);
    a.store(t1, RELEASE_DESCRIPTOR);
    a.mov(ret, t0);
    a.call("__rt_heap_free_safe");
    emit_release_owners(&mut a, RELEASE_CLEANUP, RELEASE_ARGUMENTS, RELEASE_DESCRIPTOR);
    a.jmp("next");
    a.label("done");
    for symbol in TICK_WORDS {
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    RELEASE_CLEANUP.finish(a.e);
    a.bri(Cond::Eq, ret, 0, "released");
    a.note("-- an escaping destructor propagates once every entry is released --");
    abi::emit_frame_restore(a.e, RELEASE_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("released");
    abi::emit_frame_restore(a.e, RELEASE_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the tick helpers are emitted on both architectures and reach the owned-args
    /// invocation boundary, the release helpers and the rethrow path.
    #[test]
    fn tick_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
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
                "__rt_closure_loose_eq:",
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
