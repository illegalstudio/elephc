//! Purpose:
//! Stages the private output and cleanup owners of a regex replacement callback.
//!
//! Called from:
//! - The target runtime emitter for preg_replace_callback.
//!
//! Key details:
//! - A callback may reuse shared scratch or unwind. The latest output allocation
//!   and the other owners remain in stack slots throughout the callback.
//! - The host supplies the deallocator for its opaque regex handle.

use crate::buffers::native_words::{self, RetireSlot};
use crate::frame_owners;
use crate::{Arch, Emitter, RecordOffset};

/// A growable heap block whose base, write cursor, and capacity survive callbacks.
#[derive(Clone, Copy)]
pub struct OwnedOutputWindow {
    base: usize,
    cursor: usize,
    capacity: usize,
}

impl OwnedOutputWindow {
    /// Identifies the three slots shared by the copy and growth paths.
    pub fn new(base: usize, cursor: usize, capacity: usize) -> Self {
        Self { base, cursor, capacity }
    }

    /// Allocates the initial block and publishes all three output fields.
    pub fn emit_open(self, emitter: &mut impl Emitter) {
        const INITIAL_CAPACITY: i64 = 4096;
        let result = emitter.int_result_reg();
        emitter.emit_load_int_immediate(result, INITIAL_CAPACITY);
        super::str_new_owned::emit_allocate_owned_string(emitter);
        emitter.emit_store_to_sp(result, self.base);
        emitter.emit_store_to_sp(result, self.cursor);
        emitter.emit_load_int_immediate(result, INITIAL_CAPACITY);
        emitter.emit_store_to_sp(result, self.capacity);
    }

    /// Grows the block for the bytes in the supplied register.
    pub fn emit_ensure(self, emitter: &mut impl Emitter, needed: &str) {
        emitter.emit_reg_move(emitter.int_arg_reg_name(3), needed);
        for (index, offset) in [self.base, self.cursor, self.capacity].into_iter().enumerate() {
            emitter.emit_temporary_stack_address(emitter.int_arg_reg_name(index), offset);
        }
        emitter.emit_call_label("__rt_preg_cb_ensure");
    }

    /// Grows the block for the byte count saved in another stack slot.
    pub fn emit_ensure_stacked(self, emitter: &mut impl Emitter, needed: usize) {
        let argument = emitter.int_arg_reg_name(3);
        emitter.emit_load_temporary_stack_slot(argument, needed);
        self.emit_ensure(emitter, argument);
    }

    /// Reads the current allocation base, which the growth helper may have updated.
    pub fn emit_load_base(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_load_temporary_stack_slot(register, self.base);
    }

    /// Reads the write cursor after an operation that may have relocated the block.
    pub fn emit_load_cursor(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_load_temporary_stack_slot(register, self.cursor);
    }

    /// Saves the write cursor before growing the block or handing it to the caller.
    pub fn emit_publish_cursor(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_store_to_sp(register, self.cursor);
    }

    /// Releases the current heap block after it has been copied or abandoned.
    pub fn emit_retire(self, emitter: &mut impl Emitter) {
        emit_retire_stack(emitter, self.base, "__rt_heap_free_safe");
    }
}

/// The private owners held by one regex replacement activation.
#[derive(Clone, Copy)]
pub struct CallbackOwners {
    output: OwnedOutputWindow,
    subject: usize,
    result: usize,
    matches: usize,
    handle: usize,
    offset_pairs: usize,
}

impl CallbackOwners {
    /// Identifies owner slots with distinct array, heap, and native allocation domains.
    pub fn new(
        output: OwnedOutputWindow, subject: usize, result: usize, matches: usize,
        handle: usize, offset_pairs: usize,
    ) -> Self {
        Self { output, subject, result, matches, handle, offset_pairs }
    }

    /// Supplies the host's writable handle slot for regex compilation.
    pub fn emit_handle_out(self, emitter: &mut impl Emitter) {
        emitter.emit_temporary_stack_address(emitter.int_arg_reg_name(0), self.handle);
    }

    /// Borrows the compiled handle as the first argument of a host call.
    pub fn emit_load_handle(self, emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), self.handle);
    }

    /// Allocates and publishes the vector using the pair count in the supplied register.
    pub fn emit_allocate_pairs(self, emitter: &mut impl Emitter, count: &str, failure: &str) {
        crate::buffers::offset_pairs::emit_allocate(emitter, count, self.offset_pairs, failure);
    }

    /// Borrows the offset vector for matching or reading captures.
    pub fn emit_load_pairs(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_load_temporary_stack_slot(register, self.offset_pairs);
    }

    /// Allocates the private subject using the byte count in the native result register.
    pub fn emit_allocate_subject(self, emitter: &mut impl Emitter) {
        super::str_new_owned::emit_allocate_owned_string(emitter);
        emitter.emit_store_to_sp(emitter.int_result_reg(), self.subject);
    }

    /// Borrows the private subject base.
    pub fn emit_load_subject(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_load_temporary_stack_slot(register, self.subject);
    }

    /// Initializes per-match owners before installing the callback's unwind boundary.
    pub fn emit_initialize_match(self, emitter: &mut impl Emitter) {
        for offset in [self.result, self.matches] {
            emitter.emit_store_zero_to_address(stack_register(emitter), offset);
        }
    }

    /// Publishes an owned callback string after converting it from the boxed return.
    pub fn emit_publish_result(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_store_to_sp(register, self.result);
    }

    /// Loads the owned callback string for copying.
    pub fn emit_load_result(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_load_temporary_stack_slot(register, self.result);
    }

    /// Publishes the matches array after creation or a possibly growing push.
    pub fn emit_publish_matches(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_store_to_sp(register, self.matches);
    }

    /// Loads the matches array for appending captures or invoking the callback.
    pub fn emit_load_matches(self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_load_temporary_stack_slot(register, self.matches);
    }

    /// Releases the activation's reference to the callback's matches array.
    pub fn emit_retire_matches(self, emitter: &mut impl Emitter) {
        emit_retire_stack(emitter, self.matches, "__rt_decref_array");
    }

    /// Releases the owned callback string after copying it.
    pub fn emit_retire_result(self, emitter: &mut impl Emitter) {
        emit_retire_stack(emitter, self.result, "__rt_heap_free_safe");
    }

    /// Detaches the opaque handle and passes it to the host's deallocator.
    pub fn emit_retire_handle<E: Emitter>(self, emitter: &mut E, release: impl FnOnce(&mut E)) {
        self.emit_load_handle(emitter);
        emitter.emit_store_zero_to_address(stack_register(emitter), self.handle);
        release(emitter);
    }

    /// Releases matching resources after unlinking the callback boundary.
    pub fn emit_finish_matching<E: Emitter>(self, emitter: &mut E, release: impl FnOnce(&mut E)) {
        emit_retire_stack(emitter, self.subject, "__rt_heap_free_safe");
        self.emit_retire_handle(emitter, release);
        native_words::emit_release_stack_vector(emitter, self.offset_pairs, RetireSlot::BeforeFree);
    }

    /// Retires all live owners on a callback unwind, preserving the existing release order.
    pub fn emit_abort<E: Emitter>(self, emitter: &mut E, release: impl FnOnce(&mut E)) {
        self.emit_retire_matches(emitter);
        emit_retire_stack(emitter, self.subject, "__rt_heap_free_safe");
        self.output.emit_retire(emitter);
        self.emit_retire_result(emitter);
        self.emit_retire_handle(emitter, release);
        native_words::emit_release_stack_vector(emitter, self.offset_pairs, RetireSlot::BeforeFree);
    }
}

/// Identifies the native base of these stack-relative owners.
fn stack_register(emitter: &impl Emitter) -> &'static str {
    match emitter.arch() {
        Arch::AArch64 => "sp",
        Arch::X86_64 => "rsp",
    }
}

/// Clears the slot before calling a runtime release routine.
fn emit_retire_stack(emitter: &mut impl Emitter, offset: usize, release: &str) {
    frame_owners::emit_take_stack(emitter, RecordOffset::new(offset));
    emitter.emit_call_label(release);
}
