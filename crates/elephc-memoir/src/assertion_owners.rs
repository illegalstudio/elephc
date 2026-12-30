//! Purpose: retain directive text, callback bindings and deferred exceptions.
//! Called from: assertion setup, directive changes and request teardown.
//! Key details: clear owner slots before invoking callbacks that may throw.

use crate::{abi, Arch, Emitter, exception_state::ACTIVE_EXCEPTION, portable::{Asm, Cond}};

pub const TAG_NULL: i64 = 8;
pub const BINDING_CURRENT: i64 = 0;
pub const BINDING_STARTUP: i64 = 1;
/// Descriptor, scope, error pointer and error length.
pub const BINDING_BYTES: usize = 32;
pub const BINDING_DESCRIPTOR: usize = 0;
pub const BINDING_SCOPE: usize = 8;
pub const BINDING_ERROR: usize = 16;
pub const BINDING_ERROR_LEN: usize = 24;
pub const S_DIRECTIVE: usize = 8;
pub const S_MODE: usize = 16;
pub const S_TEXT: usize = 24;
pub const S_TEXT_LEN: usize = 32;
pub const S_VALUE: usize = 40;
pub const S_NULL: usize = 48;
pub const S_OLD: usize = 56;
pub const S_OLD_LEN: usize = 64;
pub const S_RESULT: usize = 72;
pub const S_NEGATIVE: usize = 80;
pub const S_THROWN: usize = 88;
pub const S_FRAME: usize = 112;
pub const G_FRAME: usize = 32;
pub const B_WHICH: usize = 8;
pub const B_FIRST: usize = 16;
pub const B_SECOND: usize = 24;
pub const B_FRAME: usize = 48;

/// Reserves the persistent owner slots for one request.
pub fn append_storage(out: &mut String, target: &impl crate::data::DataTarget, count: usize) {
    out.push_str(&target.common("_assert_texts", 16 * count));
    out.push_str(&target.common("_assert_callback", 8));
    out.push_str(&target.common("_assert_bindings", BINDING_BYTES * 2));
    out.push_str(&target.common("_assert_callback_pending", 8));
    out.push_str(&target.common("_assert_deferred_throw", 8));
}

/// Loads into `dst` the address of the `stride`-byte entry `index_slot` names in the table at
/// `symbol`; `scratch` is clobbered.
pub fn entry_address(a: &mut Asm<'_, impl Emitter>, dst: &str, scratch: &str, symbol: &str, index_slot: usize, stride_bits: u32) {
    a.symbol(dst, symbol);
    a.load(scratch, index_slot);
    a.shl(scratch, stride_bits);
    a.add(dst, scratch);
}

/// Boxes a constant tag with zero payload words into a fresh `Mixed` cell in `ret`.
pub fn box_constant(a: &mut Asm<'_, impl Emitter>, tag: i64, payload: i64) {
    let [kind, low, high] = a.boxed;
    a.li(kind, tag);
    a.li(low, payload);
    a.li(high, 0);
    crate::values::mixed_boxing::emit_prepared(a.e);
}

/// Emits `__rt_assert_reset`: frees the texts and the callback the program installed, releases
/// an exception still waiting in `_assert_deferred_throw`, and puts the startup values back. The prologues call it before any PHP code, the exit path, the end
/// of a web request and the next request's reset after the shutdown functions.
pub fn emit_reset(emitter: &mut impl Emitter, count: usize) {
    emitter.blank();
    emitter.comment("--- runtime: assertion directives reset ---");
    emitter.label_global("__rt_assert_reset");
    abi::emit_frame_prologue(emitter, G_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_reset");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    for index in 0..count {
        a.symbol(t1, "_assert_texts");
        a.load_word(ret, t1, 16 * index);
        a.li(t0, 0);
        a.store_word(t0, t1, 16 * index);
        a.store_word(t0, t1, 16 * index + 8);
        crate::buffers::owned_bytes::emit_release_safe_result(a.e);
    }
    a.note("-- RSHUTDOWN drops the callback --");
    a.symbol(t1, "_assert_callback");
    a.load_word(ret, t1, 0);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.bri(Cond::Eq, ret, 0, "unbind");
    a.call("__rt_decref_mixed");
    a.label("unbind");
    drop_current_binding(&mut a);
    a.note("-- a deferred exception no binding settled goes with the program or request --");
    a.symbol(t1, "_assert_deferred_throw");
    a.load_word(ret, t1, 0);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.bri(Cond::Eq, ret, 0, "values");
    a.call("__rt_decref_object");
    a.label("values");
    a.symbol(t1, "_assert_startup_values");
    a.symbol(t2, "_assert_values");
    for index in 0..count {
        a.load_word(t0, t1, 8 * index);
        a.store_word(t0, t2, 8 * index);
    }
    abi::emit_frame_restore(a.e, G_FRAME);
    abi::emit_return(a.e);
}

/// Takes the callback cell out of `_assert_callback` and releases it through
/// `__rt_ini_assert_release`, then binds `tag`. A destructor that throws does not stop the
/// change: as php-src's `zend_objects_destroy_object()` does, the new exception takes the one
/// waiting in `S_THROWN` as its previous and waits there in turn.
pub fn release_callback(a: &mut Asm<'_, impl Emitter>, tag: &str) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, tag);
    let cell = a.arg(0);
    a.mov(cell, t0);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.call("__rt_ini_assert_release");
    a.bri(Cond::Eq, ret, 0, tag);
    wait_thrown(a, &format!("{tag}_thrown"));
    a.label(tag);
}

/// Moves the throwable a protected helper left in `_exc_value` into `S_THROWN`, chaining the
/// one already waiting there as its previous (`zend_exception_set_previous()`); `skip` is a
/// fresh local label name.
pub fn wait_thrown(a: &mut Asm<'_, impl Emitter>, skip: &str) {
    let [t0, t1, t2, ..] = a.t;
    crate::exception_state::ACTIVE_EXCEPTION.emit_address(a.e, t1);
    a.load_word(t0, t1, 0);
    a.li(t2, 0);
    a.store_word(t2, t1, 0);
    a.load(t2, S_THROWN);
    a.store(t0, S_THROWN);
    a.bri(Cond::Eq, t2, 0, skip);
    let (current, previous) = if a.e.arch() == Arch::X86_64 {
        (a.ret, a.arg(0))
    } else {
        (a.arg(0), a.arg(1))
    };
    a.mov(previous, t2);
    a.mov(current, t0);
    a.call("__rt_exception_chain");
    a.label(skip);
}

/// The body of `__rt_ini_assert_release(cell)`, an exception boundary that answers 2 when the
/// destructor that releasing the `Mixed` cell runs throws.
pub fn release_body(emitter: &mut impl Emitter) {
    let ret = abi::int_result_reg(emitter);
    crate::protected_callback::ProtectedCallbackFrame::emit_load_argument(emitter, 0, ret);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
}

/// Drops the binding of the callback installed at run time and clears the pending flag: the
/// callback is about to change.
pub fn drop_current_binding(a: &mut Asm<'_, impl Emitter>) {
    let which = a.arg(0);
    a.li(which, BINDING_CURRENT);
    a.call("__rt_assert_callback_drop");
    let [t0, t1, ..] = a.t;
    a.li(t0, 0);
    a.symbol(t1, "_assert_callback_pending");
    a.store_word(t0, t1, 0);
}

/// Flags the callback just stored in `_assert_callback` for the compiled code to bind.
pub fn mark_callback_pending(a: &mut Asm<'_, impl Emitter>) {
    let [t0, t1, ..] = a.t;
    a.li(t0, 1);
    a.symbol(t1, "_assert_callback_pending");
    a.store_word(t0, t1, 0);
}

/// Loads into `dst` the address of the `_assert_bindings` entry `B_WHICH` names; `scratch` is
/// clobbered.
pub fn binding_address(a: &mut Asm<'_, impl Emitter>, dst: &str, scratch: &str) {
    entry_address(a, dst, scratch, "_assert_bindings", B_WHICH, 5);
}

/// Emits the helpers behind a callback's binding, each taking the `_assert_bindings` entry
/// ([`BINDING_CURRENT`] or [`BINDING_STARTUP`]) first:
/// - `__rt_assert_callback_drop(which)` releases the descriptor and the refusal text;
/// - `__rt_assert_callback_bind(which, descriptor, scope)` stores a descriptor whose owner it
///   takes, and the scope word of the site that bound it;
/// - `__rt_assert_callback_refuse(which, text, length)` stores a copy of php-src's
///   `Invalid callback ...` text for a callback that cannot be called;
/// - `__rt_assert_callback_take()` answers the callback stored since the last binding, retained,
///   or null, and clears the pending flag;
/// - `__rt_assert_callback_release_startup()` drops the startup binding when the program or
///   a web request ends, and before a web request's heap arena is reset;
/// - `__rt_assert_callback_settle()` throws what an error handler threw for the deprecation of
///   the `assert.callback` change just bound, if anything.
pub fn emit_callback_bindings(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: assertion callback binding drop ---");
    emitter.label_global("__rt_assert_callback_drop");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_drop");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let which = a.arg(0);
    a.store(which, B_WHICH);
    binding_address(&mut a, t1, t2);
    a.load_word(ret, t1, BINDING_DESCRIPTOR);
    a.li(t0, 0);
    a.store_word(t0, t1, BINDING_DESCRIPTOR);
    a.store_word(t0, t1, BINDING_SCOPE);
    a.bri(Cond::Eq, ret, 0, "text");
    a.call("__rt_callable_descriptor_release");
    a.label("text");
    binding_address(&mut a, t1, t2);
    a.load_word(ret, t1, BINDING_ERROR);
    a.li(t0, 0);
    a.store_word(t0, t1, BINDING_ERROR);
    a.store_word(t0, t1, BINDING_ERROR_LEN);
    crate::buffers::owned_bytes::emit_release_safe_result(a.e);
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion callback binding ---");
    emitter.label_global("__rt_assert_callback_bind");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_bind");
    let [t0, t1, t2, ..] = a.t;
    for (index, slot) in [B_WHICH, B_FIRST, B_SECOND].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    let which = a.arg(0);
    a.load(which, B_WHICH);
    a.call("__rt_assert_callback_drop");
    binding_address(&mut a, t1, t2);
    a.load(t0, B_FIRST);
    a.store_word(t0, t1, BINDING_DESCRIPTOR);
    a.load(t0, B_SECOND);
    a.store_word(t0, t1, BINDING_SCOPE);
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion callback refusal ---");
    emitter.label_global("__rt_assert_callback_refuse");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_refuse");
    let [t0, t1, t2, ..] = a.t;
    for (index, slot) in [B_WHICH, B_FIRST, B_SECOND].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    let which = a.arg(0);
    a.load(which, B_WHICH);
    a.call("__rt_assert_callback_drop");
    let [pointer, length] = a.text;
    a.load(pointer, B_FIRST);
    a.load(length, B_SECOND);
    a.call("__rt_str_persist");
    a.mov(t0, pointer);
    binding_address(&mut a, t1, t2);
    a.store_word(t0, t1, BINDING_ERROR);
    a.store_word(length, t1, BINDING_ERROR_LEN);
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion callback take ---");
    emitter.label_global("__rt_assert_callback_take");
    abi::emit_frame_prologue(emitter, B_FRAME);
    let mut a = Asm::new(emitter, "__rt_assert_callback_take");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.symbol(t1, "_assert_callback_pending");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "none");
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "none");
    a.store(t0, B_FIRST);
    a.mov(ret, t0);
    a.call("__rt_incref");
    a.load(ret, B_FIRST);
    a.jmp("done");
    a.label("none");
    box_constant(&mut a, TAG_NULL, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, B_FRAME);
    abi::emit_return(a.e);

    emitter.blank();
    emitter.comment("--- runtime: assertion startup callback release ---");
    emitter.label_global("__rt_assert_callback_release_startup");
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter, 0), BINDING_STARTUP);
    abi::emit_jump(emitter, "__rt_assert_callback_drop");

    emitter.blank();
    emitter.comment("--- runtime: assertion callback settle ---");
    emitter.label_global("__rt_assert_callback_settle");
    let mut a = Asm::new(emitter, "__rt_assert_callback_settle");
    let [t0, t1, ..] = a.t;
    a.symbol(t1, "_assert_deferred_throw");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "none");
    a.note("-- the callback is bound: what the deprecation's error handler threw leaves now --");
    let zero = a.t[2];
    a.li(zero, 0);
    a.store_word(zero, t1, 0);
    ACTIVE_EXCEPTION.emit_publish(a.e, t0);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("none");
    abi::emit_return(a.e);
}

/// Transfers the old pair to the result frame and installs an independent copy.
pub fn replace_text(a: &mut Asm<'_, impl Emitter>, restore: i64) {
    let [t0, t1, t2, ..] = a.t;
    a.note("-- the handler succeeded: the text changes hands and the caller gets the old one --");
    entry_address(a, t1, t2, "_assert_texts", S_DIRECTIVE, 4);
    a.load_word(t0, t1, 0);
    a.store(t0, S_OLD);
    a.load_word(t0, t1, 8);
    a.store(t0, S_OLD_LEN);
    a.li(t0, 0);
    a.store_word(t0, t1, 0);
    a.store_word(t0, t1, 8);
    a.load(t0, S_MODE);
    a.bri(Cond::Eq, t0, restore, "answer");
    let [pointer, length] = a.text;
    a.load(pointer, S_TEXT);
    a.load(length, S_TEXT_LEN);
    a.call("__rt_str_persist");
    a.mov(t0, pointer);
    entry_address(a, t1, t2, "_assert_texts", S_DIRECTIVE, 4);
    a.store_word(t0, t1, 0);
    a.store_word(length, t1, 8);
}

/// Publishes the transferred owner in its request slot.
pub fn publish_callback(a: &mut Asm<'_, impl Emitter>, value: &str) {
    let t1 = a.t[1];
    a.symbol(t1, "_assert_callback");
    a.store_word(value, t1, 0);
}

/// Publishes the transferred owner in its request slot.
pub fn defer_exception(a: &mut Asm<'_, impl Emitter>, value: &str) {
    let t1 = a.t[1];
    a.symbol(t1, "_assert_deferred_throw");
    a.store_word(value, t1, 0);
}
pub const O_OPTION: usize = 8;
pub const O_GIVEN: usize = 16;
pub const O_CELL: usize = 24;
pub const O_DIRECTIVE: usize = 32;
pub const O_OLD: usize = 40;
pub const O_RESULT: usize = 48;
pub const O_TAG: usize = 56;
pub const O_TEXT: usize = 64;
pub const O_TEXT_LEN: usize = 72;
/// Frame slot for the activation that owns O_CELL during conversion.
pub const O_GUARD: usize = 128;
pub const O_FRAME: usize = 144;

/// Replaces the current callback, then releases the previous cell and binding.
pub fn replace_callback(a: &mut Asm<'_, impl Emitter>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let tag = a.unboxed[0];
    a.note("-- a given value replaces the callback; null forgets it --");
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.store(t0, O_OLD);
    a.load(ret, O_CELL);
    a.call("__rt_mixed_unbox");
    a.load(t0, O_CELL);
    a.bri(Cond::Ne, tag, TAG_NULL, "callback_store");
    a.load(ret, O_CELL);
    a.call("__rt_decref_mixed");
    a.li(t0, 0);
    a.label("callback_store");
    a.symbol(t1, "_assert_callback");
    a.store_word(t0, t1, 0);
    a.store(t0, O_TEXT);
    a.load(ret, O_OLD);
    a.bri(Cond::Eq, ret, 0, "callback_unbind");
    a.call("__rt_decref_mixed");
    a.label("callback_unbind");
    a.note("-- the new callback is bound by the compiled code after the call --");
    drop_current_binding(a);
    a.load(t0, O_TEXT);
    a.bri(Cond::Eq, t0, 0, "callback_done");
    mark_callback_pending(a);
}

// Frame of `__rt_assert`.
pub const A_TRUTH: usize = 8;
pub const A_KIND: usize = 16;
pub const A_FIRST: usize = 24;
pub const A_SECOND: usize = 32;
pub const A_MESSAGE: usize = 40;
pub const A_MESSAGE_LEN: usize = 48;
pub const A_MESSAGE_OWNED: usize = 56;
pub const A_DESCRIBED: usize = 64;
pub const A_THROWABLE: usize = 72;
pub const A_CELL: usize = 80;
pub const A_TAG: usize = 88;
pub const A_PAYLOAD: usize = 96;
pub const A_STRICT: usize = 104;
/// The exception the callback left, owned until it is thrown or chained.
pub const A_PENDING: usize = 112;
/// The description's length before the NUL cut: the callback receives all of it.
pub const A_FULL_LEN: usize = 120;
pub const A_DESCRIPTOR: usize = 128;
pub const A_SCOPE: usize = 136;
/// The call site, which the callback's own calls republish: put back once it returns.
pub const A_DIAG_FILE: usize = 144;
pub const A_DIAG_FILE_LEN: usize = 152;
pub const A_DIAG_LINE: usize = 160;
pub const A_ARGS: usize = 168;
pub const A_ERROR: usize = 176;
pub const A_ERROR_LEN: usize = 184;
/// The `{pointer, length}` row of a rejected eval class's name. It shares the callback error's
/// slots, which a rejection never reaches; the pointer is the lower word.
pub const A_NAME: usize = A_ERROR_LEN;
pub const A_NAME_LEN: usize = A_ERROR;
/// The 24-byte eval bridge result of the class-name lookup: kind, value cell, throwable cell.
/// It shares the cleanup record's area, which is linked only after the result was read.
pub const A_BRIDGE: usize = A_GUARD;
pub const A_BRIDGE_VALUE: usize = A_BRIDGE - 8;
/// The 48-byte cleanup record that publishes `A_CELL` while a conversion can throw.
pub const A_GUARD: usize = 240;
pub const A_FRAME: usize = 256;


/// Releases what `__rt_assert` owns: a converted description and an owned description cell.
/// Safe to run more than once.
pub fn release_description(a: &mut Asm<'_, impl Emitter>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    let kept = a.fresh("message_kept");
    let cell_kept = a.fresh("cell_kept");
    a.load(t0, A_MESSAGE_OWNED);
    a.branch_const(Cond::Eq, t0, 0, &kept);
    a.load(ret, A_MESSAGE);
    crate::buffers::owned_bytes::emit_release_safe_result(a.e);
    a.li(t0, 0);
    a.store(t0, A_MESSAGE_OWNED);
    a.bind(&kept);
    a.load(ret, A_CELL);
    a.branch_const(Cond::Eq, ret, 0, &cell_kept);
    a.call("__rt_decref_mixed");
    a.li(t0, 0);
    a.store(t0, A_CELL);
    a.bind(&cell_kept);
}


/// Moves the throwable the unwinder published in `_exc_value` into `A_PENDING`.
pub fn take_exception(a: &mut Asm<'_, impl Emitter>) {
    // Clearing the symbol uses x9 (t0) as address scratch on AArch64.
    ACTIVE_EXCEPTION.emit_take(a.e, a.ret);
    a.store(a.ret, A_PENDING);
}

/// Appends the `Mixed` cell in the result register to the argument array in `A_ARGS`.
pub fn push_argument(a: &mut Asm<'_, impl Emitter>) {
    let ret = a.ret;
    let (array, value) = (a.arg(0), a.arg(1));
    a.mov(value, ret);
    a.load(array, A_ARGS);
    a.call("__rt_array_push_int");
    a.store(ret, A_ARGS);
}

/// Selects and retains the current descriptor across callback replacement.
pub fn acquire_callback(a: &mut Asm<'_, impl Emitter>, directive: i64) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.note("-- the callback in use, else the startup assert.callback, which ASSERTG(cb) keeps --");
    a.symbol(t1, "_assert_callback");
    a.load_word(t0, t1, 0);
    a.bri(Cond::Eq, t0, 0, "callback_startup");
    a.symbol(t1, "_assert_bindings");
    a.jmp("callback_binding");
    a.label("callback_startup");
    a.symbol(t1, "_assert_startup_texts");
    a.load_word(t0, t1, 16 * directive as usize + 8);
    a.bri(Cond::Eq, t0, 0, "callback_done");
    a.symbol(t1, "_assert_bindings");
    a.addi(t1, BINDING_BYTES as u32);
    a.label("callback_binding");
    a.load_word(t0, t1, BINDING_ERROR);
    a.bri(Cond::Ne, t0, 0, "callback_invalid");
    a.load_word(t0, t1, BINDING_DESCRIPTOR);
    a.bri(Cond::Eq, t0, 0, "callback_done");
    a.store(t0, A_DESCRIPTOR);
    a.load_word(t0, t1, BINDING_SCOPE);
    a.store(t0, A_SCOPE);
    a.note("-- the call owns a retained descriptor: the callback may install another one --");
    a.load(ret, A_DESCRIPTOR);
    a.call("__rt_incref");
}

/// Replaces the assertion description with the owned eval name before reusing the bridge area.
pub fn adopt_eval_class_name(a: &mut Asm<'_, impl Emitter>) {
    let [t0, ..] = a.t;
    a.store(t0, A_NAME);
    release_description(a);
    a.load(t0, A_NAME);
    a.store(t0, A_CELL);
    let ret = a.ret;
    a.load(ret, A_CELL);
    a.call("__rt_mixed_unbox");
    let [_, pointer, length] = a.unboxed;
    a.store(pointer, A_NAME);
    a.store(length, A_NAME_LEN);
}
