//! Purpose:
//! Emits storage operations for the nested output capture buffers.
//!
//! Called from:
//! - The compiler's output-buffering runtime and web request reset.
//!
//! Key details:
//! - Memoir owns slot capacity policy; the compiler chooses handler phases and output routing.
//! - A closed slot is detached before payload releases and before its handler can reenter.
//! - These routines emit target assembly from the compiler.

use std::mem::{offset_of, size_of};

use crate::{Arch, Emitter};

/// Number of slots in the output-buffer stack.
pub const MAX_LEVELS: i64 = 64;
/// Initial bytes allocated for an output buffer without an automatic-flush chunk size.
pub const DEFAULT_CAPACITY: usize = 16_384;
/// Power-of-two page shift used to size a chunked output buffer.
const CHUNK_PAGE_SHIFT: usize = 12;

/// Returns the initial byte capacity for a requested automatic-flush chunk size.
pub const fn initial_capacity_for_chunk(chunk: usize) -> usize {
    if chunk == 0 {
        DEFAULT_CAPACITY
    } else {
        ((chunk >> CHUNK_PAGE_SHIFT) + 1) << CHUNK_PAGE_SHIFT
    }
}

/// Selects the initial byte capacity from the requested automatic-flush chunk size.
pub fn emit_select_initial_capacity(
    emitter: &mut impl Emitter,
    chunk: &str,
    result: &str,
    chunk_label: &str,
    ready_label: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbnz {chunk}, {chunk_label}"));       // branch when automatic flushing supplies a chunk size
            emitter.instruction(&format!("mov {result}, #{DEFAULT_CAPACITY}")); // use the default capacity when automatic flushing is disabled
            emitter.instruction(&format!("b {ready_label}"));                   // skip the chunk-derived capacity calculation
            emitter.label(chunk_label);
            emitter.instruction(&format!(
                "lsr {result}, {chunk}, #{CHUNK_PAGE_SHIFT}"
            ));                                                                 // convert the requested chunk size into whole page units
            emitter.instruction(&format!("add {result}, {result}, #1"));        // reserve the next page above the requested chunk size
            emitter.instruction(&format!(
                "lsl {result}, {result}, #{CHUNK_PAGE_SHIFT}"
            ));                                                                 // convert the rounded page count back into bytes
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {chunk}, {chunk}"));             // check whether automatic flushing supplies a chunk size
            emitter.instruction(&format!("jnz {chunk_label}"));                 // derive capacity from a nonzero chunk size
            emitter.instruction(&format!("mov {result}, {DEFAULT_CAPACITY}"));  // use the default capacity when automatic flushing is disabled
            emitter.instruction(&format!("jmp {ready_label}"));                 // skip the chunk-derived capacity calculation
            emitter.label(chunk_label);
            emitter.instruction(&format!("mov {result}, {chunk}"));             // copy the requested automatic-flush chunk size
            emitter.instruction(&format!("shr {result}, {CHUNK_PAGE_SHIFT}"));  // convert the requested chunk size into whole page units
            emitter.instruction(&format!("add {result}, 1"));                   // reserve the next page above the requested chunk size
            emitter.instruction(&format!("shl {result}, {CHUNK_PAGE_SHIFT}"));  // convert the rounded page count back into bytes
        }
    }
}

/// One field of the per-level native output storage.
pub enum BufferField {
    /// The owned byte allocation, borrowed by this read.
    Pointer,
    /// The initialized byte count.
    Length,
    /// The allocated byte capacity.
    Capacity,
}

/// One word-array field in the per-level output-buffer row.
#[derive(Clone, Copy)]
pub enum SlotField {
    /// Owned byte-allocation pointer.
    Pointer,
    /// Initialized byte count.
    Length,
    /// Allocated byte capacity.
    Capacity,
    /// Handler entry pointer.
    HandlerStub,
    /// Handler environment owner.
    HandlerEnvironment,
    /// Owned handler-name pointer.
    NamePointer,
    /// Handler-name byte length.
    NameLength,
    /// Automatic flush threshold.
    ChunkSize,
    /// Handler capability and lifecycle flags.
    Flags,
    /// Whether the handler has already received its start phase.
    Started,
}

/// One process-wide output-control scalar.
#[derive(Clone, Copy)]
pub enum ControlField {
    /// Output emitted from inside a handler must be discarded.
    InHandler,
    /// A shutdown flush is already draining the stack.
    Flushing,
    /// Compatibility state set by `ob_implicit_flush`.
    ImplicitFlush,
    /// Number of active highlighting bodies.
    Hold,
    /// First exception parked by an output callback.
    HeldException,
}

/// One protected output-buffer operation shared with its callback adapters.
#[repr(C)]
pub struct ProcessRecord<T> {
    /// Selected output-buffer slot.
    pub slot: T,
    /// Requested handler phase.
    pub phase: T,
    /// Whether surviving bytes must be forwarded.
    pub write: T,
    /// Whether the handler supplied replacement bytes.
    pub replaced: T,
    /// Owned replacement byte allocation.
    pub replacement_pointer: T,
    /// Replacement byte count.
    pub replacement_length: T,
    /// Pending Throwable owner from a protected step.
    pub pending: T,
    /// Incoming output-handler recursion guard.
    pub incoming_guard: T,
}

/// Selects one word from a protected output-buffer operation record.
#[derive(Clone, Copy)]
pub enum ProcessField {
    /// Selected output-buffer slot.
    Slot,
    /// Requested handler phase.
    Phase,
    /// Whether surviving bytes must be forwarded.
    Write,
    /// Whether the handler supplied replacement bytes.
    Replaced,
    /// Owned replacement byte allocation.
    ReplacementPointer,
    /// Replacement byte count.
    ReplacementLength,
    /// Pending Throwable owner from a protected step.
    Pending,
    /// Incoming output-handler recursion guard.
    IncomingGuard,
}

impl ProcessField {
    /// Returns the field displacement inside one protected operation record.
    const fn offset(self) -> usize {
        match self {
            Self::Slot => offset_of!(ProcessRecord<u64>, slot),
            Self::Phase => offset_of!(ProcessRecord<u64>, phase),
            Self::Write => offset_of!(ProcessRecord<u64>, write),
            Self::Replaced => offset_of!(ProcessRecord<u64>, replaced),
            Self::ReplacementPointer => offset_of!(ProcessRecord<u64>, replacement_pointer),
            Self::ReplacementLength => offset_of!(ProcessRecord<u64>, replacement_length),
            Self::Pending => offset_of!(ProcessRecord<u64>, pending),
            Self::IncomingGuard => offset_of!(ProcessRecord<u64>, incoming_guard),
        }
    }
}

/// Bytes occupied by one protected output-buffer operation record.
pub const PROCESS_RECORD_BYTES: usize = size_of::<ProcessRecord<u64>>();

const _: () = assert!(PROCESS_RECORD_BYTES == 64);

impl ControlField {
    /// Returns the private assembly symbol backing this scalar.
    const fn symbol(self) -> &'static str {
        match self {
            Self::InHandler => "_ob_in_handler",
            Self::Flushing => "_ob_flushing",
            Self::Hold => "_ob_hold",
            Self::HeldException => "_ob_held_exc",
            Self::ImplicitFlush => "_ob_implicit_flush",
        }
    }
}

impl SlotField {
    /// Returns the private assembly symbol backing this field.
    const fn symbol(self) -> &'static str {
        match self {
            Self::Pointer => "_ob_ptrs",
            Self::Length => "_ob_lens",
            Self::Capacity => "_ob_caps",
            Self::HandlerStub => "_ob_handler_stubs",
            Self::HandlerEnvironment => "_ob_handler_envs",
            Self::NamePointer => "_ob_name_ptrs",
            Self::NameLength => "_ob_name_lens",
            Self::ChunkSize => "_ob_chunk_sizes",
            Self::Flags => "_ob_flags",
            Self::Started => "_ob_started",
        }
    }
}

/// Materializes one per-level word-array field without exposing its symbol to the caller.
pub fn emit_slot_field_address(
    emitter: &mut impl Emitter,
    destination: &str,
    field: SlotField,
) {
    emitter.emit_symbol_address(destination, field.symbol());
}

/// Forms the address of one checked output-buffer slot field.
///
/// `destination` must not alias `index`, because it first receives the field-array base.
pub fn emit_slot_field_entry_address(
    emitter: &mut impl Emitter,
    destination: &str,
    index: &str,
    field: SlotField,
) {
    emit_slot_field_address(emitter, destination, field);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!(
            "add {destination}, {destination}, {index}, lsl #3"
        )),                                                                     // select the checked output-buffer row
        Arch::X86_64 => emitter.instruction(&format!(
            "lea {destination}, [{destination} + {index} * 8]"
        )),                                                                     // select the checked output-buffer row
    }
}

/// Loads one word from a checked output-buffer slot field.
///
/// `address` remains the selected field-entry address so a later publication can reuse it.
pub fn emit_load_slot_field(
    emitter: &mut impl Emitter,
    destination: &str,
    index: &str,
    address: &str,
    field: SlotField,
) {
    emit_slot_field_entry_address(emitter, address, index, field);
    emitter.emit_load_from_address(destination, address, 0);
}

/// Stores one word through a field-entry address retained by [`emit_load_slot_field`].
pub fn emit_store_slot_field_entry(
    emitter: &mut impl Emitter,
    source: &str,
    address: &str,
) {
    emitter.emit_store_to_address(source, address, 0);
}

/// Stores one word into a checked output-buffer slot field.
///
/// `address` must not alias `source` or `index`.
pub fn emit_store_slot_field(
    emitter: &mut impl Emitter,
    source: &str,
    index: &str,
    address: &str,
    field: SlotField,
) {
    emit_slot_field_entry_address(emitter, address, index, field);
    emitter.emit_store_to_address(source, address, 0);
}

/// Clears one checked output-buffer slot field.
pub fn emit_clear_slot_field(
    emitter: &mut impl Emitter,
    index: &str,
    address: &str,
    field: SlotField,
) {
    emit_slot_field_entry_address(emitter, address, index, field);
    emitter.emit_store_zero_to_address(address, 0);
}

/// Materializes the address of the visible output-buffer stack depth.
pub fn emit_depth_address(emitter: &mut impl Emitter, destination: &str) {
    emitter.emit_symbol_address(destination, "_ob_level");
}

/// Publishes the output-buffer stack depth from a caller-selected register.
pub fn emit_store_depth(emitter: &mut impl Emitter, source: &str) {
    emitter.emit_store_reg_to_symbol(source, "_ob_level", 0);
}

/// Materializes the address of one process output-control scalar.
pub fn emit_control_address(
    emitter: &mut impl Emitter,
    destination: &str,
    field: ControlField,
) {
    emitter.emit_symbol_address(destination, field.symbol());
}

/// Publishes one process output-control scalar from a caller-selected register.
pub fn emit_store_control(emitter: &mut impl Emitter, source: &str, field: ControlField) {
    emitter.emit_store_reg_to_symbol(source, field.symbol(), 0);
}

/// Loads one process output-control scalar into a caller-selected register.
pub fn emit_load_control(emitter: &mut impl Emitter, destination: &str, field: ControlField) {
    emitter.emit_load_symbol_to_reg(destination, field.symbol(), 0);
}

/// Clears one process output-control scalar.
pub fn emit_clear_control(emitter: &mut impl Emitter, field: ControlField) {
    emitter.emit_store_zero_to_symbol(field.symbol(), 0);
}

/// Loads one typed word from a protected output-buffer operation record.
pub fn emit_load_process_field(
    emitter: &mut impl Emitter,
    destination: &str,
    record: &str,
    field: ProcessField,
) {
    emitter.emit_load_from_address(destination, record, field.offset());
}

/// Stores one typed word into a protected output-buffer operation record.
pub fn emit_store_process_field(
    emitter: &mut impl Emitter,
    source: &str,
    record: &str,
    field: ProcessField,
) {
    emitter.emit_store_to_address(source, record, field.offset());
}

/// Clears one typed word in a protected output-buffer operation record.
pub fn emit_clear_process_field(
    emitter: &mut impl Emitter,
    record: &str,
    field: ProcessField,
) {
    emitter.emit_store_zero_to_address(record, field.offset());
}

/// Loads the requested field for a level already checked by the caller.
pub fn emit_load_buffer_field(
    emitter: &mut impl Emitter, field: BufferField, address: &str, level: &str, destination: &str,
) {
    let field = match field {
        BufferField::Pointer => SlotField::Pointer,
        BufferField::Length => SlotField::Length,
        BufferField::Capacity => SlotField::Capacity,
    };
    emit_slot_field_address(emitter, address, field);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("ldr {destination}, [{address}, {level}, lsl #3]")), // project one field of the selected slot
        Arch::X86_64 => emitter.instruction(&format!("mov {destination}, QWORD PTR [{address} + {level}*8]")), // project one field of the selected slot
    }
}

/// Allocates and publishes the slot's byte storage from the capacity selected by the caller.
/// Keeps the depth and slot index in their native start-helper registers.
pub fn emit_allocate_slot(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => aarch64_allocate_slot(emitter),
        Arch::X86_64 => x86_64_allocate_slot(emitter),
    }
}

/// Appends the staged bytes and leaves the updated length and index for the flush policy.
pub fn emit_append_bytes(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => aarch64_append_bytes(emitter),
        Arch::X86_64 => x86_64_append_bytes(emitter),
    }
}

/// Per-level word arrays carrying the handler owners.
const HANDLER_OWNERS: [&str; 3] = ["_ob_handler_stubs", "_ob_handler_envs", "_ob_name_ptrs"];
/// Per-level fields cleared when the owners detach.
const HANDLER_METADATA: [&str; 4] = ["_ob_name_lens", "_ob_chunk_sizes", "_ob_flags", "_ob_started"];

/// Declares the handler rows with the same level limit as the output storage.
pub fn append_handler_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for field in HANDLER_OWNERS.into_iter().chain(HANDLER_METADATA) {
        out.push_str(&target.common(field, MAX_LEVELS as usize * 8));
    }
}

/// Declares process-wide output control scalars beside the stack storage they govern.
pub fn append_control_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for field in [
        ControlField::InHandler,
        ControlField::Flushing,
        ControlField::Hold,
        ControlField::HeldException,
        ControlField::ImplicitFlush,
    ] {
        out.push_str(&target.common(field.symbol(), 8));
    }
}

/// Publishes initialized handler storage and then makes the next output level visible.
pub fn emit_publish_slot(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.emit_symbol_address("x11", "_ob_handler_stubs");              // materialize the handler-stub slot array
        emitter.instruction("ldr x12, [sp, #0]");                               // reload the handler stub
        emitter.instruction("str x12, [x11, x10, lsl #3]");                     // record the handler stub
        emitter.emit_symbol_address("x11", "_ob_handler_envs");               // materialize the handler-env slot array
        emitter.instruction("ldr x12, [sp, #8]");                               // reload the handler env word
        emitter.instruction("str x12, [x11, x10, lsl #3]");                     // record the handler env word
        emitter.emit_symbol_address("x11", "_ob_name_ptrs");                  // materialize the handler-name pointer array
        emitter.instruction("ldr x12, [sp, #32]");                              // reload the owned name pointer
        emitter.instruction("str x12, [x11, x10, lsl #3]");                     // record the owned name pointer
        emitter.emit_symbol_address("x11", "_ob_name_lens");                  // materialize the handler-name length array
        emitter.instruction("ldr x12, [sp, #40]");                              // reload the owned name length
        emitter.instruction("str x12, [x11, x10, lsl #3]");                     // record the owned name length
        emitter.emit_symbol_address("x11", "_ob_chunk_sizes");                // materialize the chunk-size slot array
        emitter.instruction("ldr x12, [sp, #16]");                              // reload the chunk size
        emitter.instruction("str x12, [x11, x10, lsl #3]");                     // record the chunk size
        emitter.emit_symbol_address("x11", "_ob_flags");                      // materialize the flags slot array
        emitter.instruction("ldr x12, [sp, #24]");                              // reload the flags word
        emitter.instruction("and x12, x12, #0xfffffffffffffff0");               // handler type is selected by the runtime rather than caller flags
        emitter.instruction("bic x12, x12, #0xf000");                           // PHP 8.4 and later forbid caller-supplied status bits
        emitter.instruction("str x12, [x11, x10, lsl #3]");                     // record the flags word
        emitter.emit_symbol_address("x11", "_ob_started");                    // materialize the started-flag slot array
        emitter.instruction("str xzr, [x11, x10, lsl #3]");                     // the handler has not run yet
        emitter.instruction("add x10, x10, #1");                                // the stack is now one level deeper
        emitter.instruction("str x10, [x9]");                                   // publish the new depth
    } else {
        emitter.emit_symbol_address("r11", "_ob_handler_stubs");              // materialize the handler-stub slot array
        emitter.instruction("mov rcx, QWORD PTR [rbp - 8]");                    // reload the handler stub
        emitter.instruction("mov QWORD PTR [r11 + r10*8], rcx");                // record the handler stub
        emitter.emit_symbol_address("r11", "_ob_handler_envs");               // materialize the handler-env slot array
        emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                   // reload the handler env word
        emitter.instruction("mov QWORD PTR [r11 + r10*8], rcx");                // record the handler env word
        emitter.emit_symbol_address("r11", "_ob_name_ptrs");                  // materialize the handler-name pointer array
        emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                   // reload the owned name pointer
        emitter.instruction("mov QWORD PTR [r11 + r10*8], rcx");                // record the owned name pointer
        emitter.emit_symbol_address("r11", "_ob_name_lens");                  // materialize the handler-name length array
        emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                   // reload the owned name length
        emitter.instruction("mov QWORD PTR [r11 + r10*8], rcx");                // record the owned name length
        emitter.emit_symbol_address("r11", "_ob_chunk_sizes");                // materialize the chunk-size slot array
        emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                   // reload the chunk size
        emitter.instruction("mov QWORD PTR [r11 + r10*8], rcx");                // record the chunk size
        emitter.emit_symbol_address("r11", "_ob_flags");                      // materialize the flags slot array
        emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                   // reload the flags word
        emitter.instruction("and rcx, -61456");                                 // clear caller-supplied handler type and lifecycle status bits
        emitter.instruction("mov QWORD PTR [r11 + r10*8], rcx");                // record the flags word
        emitter.emit_symbol_address("r11", "_ob_started");                    // materialize the started-flag slot array
        emitter.instruction("mov QWORD PTR [r11 + r10*8], 0");                  // the handler has not run yet
        emitter.instruction("add r10, 1");                                      // the stack is now one level deeper
        emitter.instruction("mov QWORD PTR [r9], r10");                         // publish the new depth
    }
}

/// Detaches the top slot and frees its byte storage and owned name before handler retirement.
/// The caller selects the release path using the returned stub and environment.
pub fn emit_pop_storage(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => aarch64_pop_storage(emitter, HANDLER_OWNERS, &HANDLER_METADATA),
        Arch::X86_64 => x86_64_pop_storage(emitter, HANDLER_OWNERS, &HANDLER_METADATA),
    }
}

/// Emits the return path for an empty output stack after the handler dispatcher.
pub fn emit_pop_empty_return(emitter: &mut impl Emitter) {
    emitter.label("__rt_ob_pop_empty");
    match emitter.arch() {
        Arch::AArch64 => aarch64_pop_empty_return(emitter),
        Arch::X86_64 => x86_64_pop_empty_return(emitter),
    }
}

/// Truncates the selected buffer while retaining its bytes allocation.
/// The index is staged in `x10` or `r10` by the flush and clean operation.
pub fn emit_truncate_slot(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_symbol_address("x11", "_ob_lens");
            emitter.instruction("str xzr, [x11, x10, lsl #3]");                 // clear the visible used length
        }
        Arch::X86_64 => {
            emitter.emit_symbol_address("r11", "_ob_lens");
            emitter.instruction("mov QWORD PTR [r11 + r10*8], 0");              // clear the visible used length
        }
    }
}

/// Drops the active depth when the request hands ownership of its heap back to the arena.
pub fn emit_reset_depth(emitter: &mut impl Emitter) {
    emitter.emit_store_zero_to_symbol("_ob_level", 0);
}

/// Allocates a buffer and records it in the free slot on aarch64.
fn aarch64_allocate_slot(emitter: &mut impl Emitter) {
    emitter.label("__rt_ob_start_alloc");
    emitter.instruction("str x0, [sp, #48]");                                   // save the chosen capacity
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the capture buffer (raw kind)
    // -- record every per-slot field --
    emitter.emit_symbol_address("x9", "_ob_level");                       // materialize the address of the buffer-stack depth
    emitter.instruction("ldr x10, [x9]");                                       // reload the depth (the new slot index)
    emitter.emit_symbol_address("x11", "_ob_ptrs");                       // materialize the buffer-pointer slot array
    emitter.instruction("str x0, [x11, x10, lsl #3]");                          // record the new buffer base pointer
    emitter.emit_symbol_address("x11", "_ob_lens");                       // materialize the used-bytes slot array
    emitter.instruction("str xzr, [x11, x10, lsl #3]");                         // the new buffer starts empty
    emitter.emit_symbol_address("x11", "_ob_caps");                       // materialize the capacity slot array
    emitter.instruction("ldr x12, [sp, #48]");                                  // reload the chosen capacity
    emitter.instruction("str x12, [x11, x10, lsl #3]");                         // record the capacity
}

/// Grows, copies and publishes the appended bytes on aarch64.
fn aarch64_append_bytes(emitter: &mut impl Emitter) {
    emitter.emit_symbol_address("x9", "_ob_level");                       // materialize the address of the buffer-stack depth
    emitter.instruction("ldr x10, [x9]");                                       // load the current buffer-stack depth
    emitter.instruction("cbz x10, __rt_ob_append_done");                        // no active buffer, defensive no-op
    emitter.instruction("sub x10, x10, #1");                                    // top slot index = depth - 1
    emitter.instruction("str x10, [sp, #16]");                                  // save the top slot index
    emitter.emit_symbol_address("x11", "_ob_lens");                       // materialize the used-bytes slot array
    emitter.instruction("ldr x12, [x11, x10, lsl #3]");                         // load the top buffer's used byte count
    emitter.instruction("str x12, [sp, #24]");                                  // save the used byte count
    emitter.emit_symbol_address("x13", "_ob_caps");                       // materialize the capacity slot array
    emitter.instruction("ldr x14, [x13, x10, lsl #3]");                         // load the top buffer's capacity
    emitter.instruction("ldr x15, [sp, #8]");                                   // reload the incoming byte length
    emitter.instruction("add x15, x12, x15");                                   // needed bytes = used + incoming length
    emitter.instruction("cmp x15, x14");                                        // does the payload fit the current capacity?
    emitter.instruction("b.ls __rt_ob_append_copy");                            // fits, skip the growth path
    // -- grow: double the capacity until the payload fits --
    emitter.label("__rt_ob_append_grow_size");
    emitter.instruction("lsl x14, x14, #1");                                    // double the candidate capacity
    emitter.instruction("cmp x14, x15");                                        // does the doubled capacity fit the payload?
    emitter.instruction("b.lo __rt_ob_append_grow_size");                       // keep doubling until it fits
    emitter.instruction("str x14, [sp, #32]");                                  // save the new capacity
    emitter.instruction("mov x0, x14");                                         // request the new capacity from the allocator
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the replacement buffer (raw kind)
    // -- copy the used prefix from the old buffer into the replacement --
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the top slot index
    emitter.emit_symbol_address("x11", "_ob_ptrs");                       // materialize the buffer-pointer slot array
    emitter.instruction("ldr x12, [x11, x10, lsl #3]");                         // load the old buffer base pointer
    emitter.instruction("ldr x13, [sp, #24]");                                  // reload the used byte count
    emitter.instruction("mov x14, #0");                                         // start the copy at offset zero
    emitter.label("__rt_ob_append_grow_copy");
    emitter.instruction("cmp x14, x13");                                        // copied all used bytes?
    emitter.instruction("b.ge __rt_ob_append_grow_swap");                       // yes, publish the replacement buffer
    emitter.instruction("ldrb w15, [x12, x14]");                                // load the next byte from the old buffer
    emitter.instruction("strb w15, [x0, x14]");                                 // store the byte into the replacement buffer
    emitter.instruction("add x14, x14, #1");                                    // advance the copy cursor
    emitter.instruction("b __rt_ob_append_grow_copy");                          // continue copying the used prefix
    emitter.label("__rt_ob_append_grow_swap");
    emitter.instruction("str x0, [x11, x10, lsl #3]");                          // publish the replacement buffer base pointer
    emitter.emit_symbol_address("x13", "_ob_caps");                       // materialize the capacity slot array
    emitter.instruction("ldr x14, [sp, #32]");                                  // reload the new capacity
    emitter.instruction("str x14, [x13, x10, lsl #3]");                         // publish the new capacity
    emitter.instruction("mov x0, x12");                                         // pass the old buffer to the deallocator
    emitter.instruction("bl __rt_heap_free");                                   // release the old buffer block
    // -- copy the incoming bytes to buffer base + used --
    emitter.label("__rt_ob_append_copy");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the top slot index
    emitter.emit_symbol_address("x11", "_ob_ptrs");                       // materialize the buffer-pointer slot array
    emitter.instruction("ldr x12, [x11, x10, lsl #3]");                         // load the (possibly replaced) buffer base pointer
    emitter.instruction("ldr x13, [sp, #24]");                                  // reload the used byte count
    emitter.instruction("add x12, x12, x13");                                   // destination cursor = base + used
    emitter.instruction("ldr x14, [sp, #0]");                                   // reload the source byte pointer
    emitter.instruction("ldr x15, [sp, #8]");                                   // reload the source byte length
    emitter.label("__rt_ob_append_copy_loop");
    emitter.instruction("cbz x15, __rt_ob_append_publish");                     // no bytes left, publish the new length
    emitter.instruction("ldrb w9, [x14]");                                      // load the next source byte
    emitter.instruction("strb w9, [x12]");                                      // store the byte at the destination cursor
    emitter.instruction("add x14, x14, #1");                                    // advance the source cursor
    emitter.instruction("add x12, x12, #1");                                    // advance the destination cursor
    emitter.instruction("sub x15, x15, #1");                                    // one byte fewer to copy
    emitter.instruction("b __rt_ob_append_copy_loop");                          // continue copying the incoming bytes
    emitter.label("__rt_ob_append_publish");
    emitter.instruction("ldr x13, [sp, #24]");                                  // reload the used byte count
    emitter.instruction("ldr x14, [sp, #8]");                                   // reload the incoming byte length
    emitter.instruction("add x13, x13, x14");                                   // new used count = used + incoming length
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the top slot index
    emitter.emit_symbol_address("x11", "_ob_lens");                       // materialize the used-bytes slot array
    emitter.instruction("str x13, [x11, x10, lsl #3]");                         // publish the new used byte count
}

/// Allocates a buffer and records it in the free slot on x86_64.
fn x86_64_allocate_slot(emitter: &mut impl Emitter) {
    emitter.label("__rt_ob_start_alloc_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the chosen capacity
    emitter.instruction("call __rt_heap_alloc");                                // allocate the capture buffer (raw kind)
    // -- record every per-slot field --
    emitter.emit_symbol_address("r9", "_ob_level");                       // materialize the address of the buffer-stack depth
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // reload the depth (the new slot index)
    emitter.emit_symbol_address("r11", "_ob_ptrs");                       // materialize the buffer-pointer slot array
    emitter.instruction("mov QWORD PTR [r11 + r10*8], rax");                    // record the new buffer base pointer
    emitter.emit_symbol_address("r11", "_ob_lens");                       // materialize the used-bytes slot array
    emitter.instruction("mov QWORD PTR [r11 + r10*8], 0");                      // the new buffer starts empty
    emitter.emit_symbol_address("r11", "_ob_caps");                       // materialize the capacity slot array
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // reload the chosen capacity
    emitter.instruction("mov QWORD PTR [r11 + r10*8], rcx");                    // record the capacity
}

/// Grows, copies and publishes the appended bytes on x86_64.
fn x86_64_append_bytes(emitter: &mut impl Emitter) {
    emitter.emit_symbol_address("r9", "_ob_level");                       // materialize the address of the buffer-stack depth
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the current buffer-stack depth
    emitter.instruction("test r10, r10");                                       // is any buffer active?
    emitter.instruction("jz __rt_ob_append_done_x86");                          // no active buffer, defensive no-op
    emitter.instruction("sub r10, 1");                                          // top slot index = depth - 1
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // save the top slot index
    emitter.emit_symbol_address("r11", "_ob_lens");                       // materialize the used-bytes slot array
    emitter.instruction("mov rcx, QWORD PTR [r11 + r10*8]");                    // load the top buffer's used byte count
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save the used byte count
    emitter.emit_symbol_address("r11", "_ob_caps");                       // materialize the capacity slot array
    emitter.instruction("mov rdx, QWORD PTR [r11 + r10*8]");                    // load the top buffer's capacity
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // reload the incoming byte length
    emitter.instruction("add r8, rcx");                                         // needed bytes = used + incoming length
    emitter.instruction("cmp r8, rdx");                                         // does the payload fit the current capacity?
    emitter.instruction("jbe __rt_ob_append_copy_x86");                         // fits, skip the growth path
    // -- grow: double the capacity until the payload fits --
    emitter.label("__rt_ob_append_grow_size_x86");
    emitter.instruction("shl rdx, 1");                                          // double the candidate capacity
    emitter.instruction("cmp rdx, r8");                                         // does the doubled capacity fit the payload?
    emitter.instruction("jb __rt_ob_append_grow_size_x86");                     // keep doubling until it fits
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // save the new capacity
    emitter.instruction("mov rax, rdx");                                        // request the new capacity from the allocator
    emitter.instruction("call __rt_heap_alloc");                                // allocate the replacement buffer (raw kind)
    // -- copy the used prefix from the old buffer into the replacement --
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the top slot index
    emitter.emit_symbol_address("r11", "_ob_ptrs");                       // materialize the buffer-pointer slot array
    emitter.instruction("mov rcx, QWORD PTR [r11 + r10*8]");                    // load the old buffer base pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // reload the used byte count
    emitter.instruction("xor r8d, r8d");                                        // start the copy at offset zero
    emitter.label("__rt_ob_append_grow_copy_x86");
    emitter.instruction("cmp r8, rdx");                                         // copied all used bytes?
    emitter.instruction("jge __rt_ob_append_grow_swap_x86");                    // yes, publish the replacement buffer
    emitter.instruction("mov r9b, BYTE PTR [rcx + r8]");                        // load the next byte from the old buffer
    emitter.instruction("mov BYTE PTR [rax + r8], r9b");                        // store the byte into the replacement buffer
    emitter.instruction("add r8, 1");                                           // advance the copy cursor
    emitter.instruction("jmp __rt_ob_append_grow_copy_x86");                    // continue copying the used prefix
    emitter.label("__rt_ob_append_grow_swap_x86");
    emitter.instruction("mov QWORD PTR [r11 + r10*8], rax");                    // publish the replacement buffer base pointer
    emitter.emit_symbol_address("r9", "_ob_caps");                        // materialize the capacity slot array
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // reload the new capacity
    emitter.instruction("mov QWORD PTR [r9 + r10*8], rdx");                     // publish the new capacity
    emitter.instruction("mov rax, rcx");                                        // pass the old buffer to the deallocator
    emitter.instruction("call __rt_heap_free");                                 // release the old buffer block
    // -- copy the incoming bytes to buffer base + used --
    emitter.label("__rt_ob_append_copy_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the top slot index
    emitter.emit_symbol_address("r11", "_ob_ptrs");                       // materialize the buffer-pointer slot array
    emitter.instruction("mov rcx, QWORD PTR [r11 + r10*8]");                    // load the (possibly replaced) buffer base pointer
    emitter.instruction("add rcx, QWORD PTR [rbp - 32]");                       // destination cursor = base + used
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the source byte pointer
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // reload the source byte length
    emitter.label("__rt_ob_append_copy_loop_x86");
    emitter.instruction("test r8, r8");                                         // any bytes left to copy?
    emitter.instruction("jz __rt_ob_append_publish_x86");                       // no bytes left, publish the new length
    emitter.instruction("mov r9b, BYTE PTR [rdx]");                             // load the next source byte
    emitter.instruction("mov BYTE PTR [rcx], r9b");                             // store the byte at the destination cursor
    emitter.instruction("add rdx, 1");                                          // advance the source cursor
    emitter.instruction("add rcx, 1");                                          // advance the destination cursor
    emitter.instruction("sub r8, 1");                                           // one byte fewer to copy
    emitter.instruction("jmp __rt_ob_append_copy_loop_x86");                    // continue copying the incoming bytes
    emitter.label("__rt_ob_append_publish_x86");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the used byte count
    emitter.instruction("add rcx, QWORD PTR [rbp - 16]");                       // new used count = used + incoming length
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the top slot index
    emitter.emit_symbol_address("r11", "_ob_lens");                       // materialize the used-bytes slot array
    emitter.instruction("mov QWORD PTR [r11 + r10*8], rcx");                    // publish the new used byte count
}

/// Copies the display name into the pending registration's native frame.
pub fn emit_acquire_start_name(emitter: &mut impl Emitter) {
    let (pointer, length) = emitter.string_result_regs();
    let (name, name_len) = match emitter.arch() {
        Arch::AArch64 => ("x4", "x5"),
        Arch::X86_64 => ("r8", "r9"),
    };
    emitter.emit_reg_move(pointer, name);
    emitter.emit_reg_move(length, name_len);
    emitter.emit_call_label("__rt_str_persist");
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("stp x1, x2, [sp, #32]");                       // spill the owned name pair
        }
        Arch::X86_64 => {
            emitter.store_at_offset(pointer, 40);
            emitter.store_at_offset(length, 48);
        }
    }
}

/// Retires a display name when the pending registration fails before publication.
pub fn emit_retire_start_name(emitter: &mut impl Emitter) {
    let slot = match emitter.arch() {
        Arch::AArch64 => 32,
        Arch::X86_64 => 40,
    };
    crate::frame_owners::emit_retire_runtime_slot(
        emitter, slot, crate::cleanup::NativeOwnerRelease::Dynamic,
    );
}

/// Copies the contents and roots the snapshot while a get-and-pop operation invokes its handler.
pub fn emit_acquire_removal_snapshot(emitter: &mut impl Emitter) {
    let (pointer, length) = emitter.string_result_regs();
    let (base, index) = match emitter.arch() {
        Arch::AArch64 => ("x11", "x10"),
        Arch::X86_64 => ("r11", "r10"),
    };
    emit_load_buffer_field(emitter, BufferField::Pointer, base, index, pointer);
    emit_load_buffer_field(emitter, BufferField::Length, base, index, length);
    emitter.emit_call_label("__rt_str_persist");
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("stp x1, x2, [sp, #8]");                        // preserve the contents pair during handler execution
            crate::guarded_owners::emit_publish_frame_owner(emitter, pointer, 24, 64);
        }
        Arch::X86_64 => {
            emitter.store_at_offset(pointer, 16);
            emitter.store_at_offset(length, 24);
            crate::guarded_owners::emit_publish_in_frame(emitter, 24, 64);
        }
    }
}

/// Transfers the raw pre-handler snapshot out of the get-and-pop guard.
pub fn emit_take_removal_snapshot(emitter: &mut impl Emitter) {
    crate::guarded_owners::emit_detach_in_frame(emitter, 24, 64);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldp x1, x2, [sp, #8]");                        // return the protected contents pair
        }
        Arch::X86_64 => {
            emitter.load_at_offset("rax", 16);
            emitter.load_at_offset("rdx", 24);
        }
    }
}

/// Emits `__rt_ob_contents`: return a persisted copy of the top buffer contents.
///
/// No inputs. Returns the platform string result pair (AArch64 `x1`=ptr, `x2`=len /
/// x86_64 `rax`=ptr, `rdx`=len); a null pointer signals "no active buffer" so the
/// caller can box PHP `false`.
pub fn emit_ob_contents(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_ob_contents_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: ob_contents ---");
    emitter.label_global("__rt_ob_contents");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish a frame pointer for the persist call
    emitter.emit_symbol_address("x9", "_ob_level");                       // materialize the address of the buffer-stack depth
    emitter.instruction("ldr x10, [x9]");                                       // load the current buffer-stack depth
    emitter.instruction("cbz x10, __rt_ob_contents_none");                      // no active buffer, return the null failure pair
    emitter.instruction("sub x10, x10, #1");                                    // top slot index = depth - 1
    emitter.emit_symbol_address("x11", "_ob_ptrs");                       // materialize the buffer-pointer slot array
    emitter.instruction("ldr x1, [x11, x10, lsl #3]");                          // load the top buffer base pointer
    emitter.emit_symbol_address("x11", "_ob_lens");                       // materialize the used-bytes slot array
    emitter.instruction("ldr x2, [x11, x10, lsl #3]");                          // load the top buffer's used byte count
    emitter.instruction("bl __rt_str_persist");                                 // copy the contents into an owned heap string
    emitter.instruction("b __rt_ob_contents_done");                             // return the persisted string pair
    emitter.label("__rt_ob_contents_none");
    emitter.instruction("mov x1, #0");                                          // null pointer signals "no active buffer"
    emitter.instruction("mov x2, #0");                                          // zero length for the failure pair
    emitter.label("__rt_ob_contents_done");
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return the string result pair
}

/// Emits the Linux x86_64 variant of `__rt_ob_contents`.
fn emit_ob_contents_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ob_contents ---");
    emitter.label_global("__rt_ob_contents");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer across the persist call
    emitter.instruction("mov rbp, rsp");                                        // establish a frame pointer for the persist call
    emitter.emit_symbol_address("r9", "_ob_level");                       // materialize the address of the buffer-stack depth
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the current buffer-stack depth
    emitter.instruction("test r10, r10");                                       // is any buffer active?
    emitter.instruction("jz __rt_ob_contents_none_x86");                        // no active buffer, return the null failure pair
    emitter.instruction("sub r10, 1");                                          // top slot index = depth - 1
    emitter.emit_symbol_address("r11", "_ob_ptrs");                       // materialize the buffer-pointer slot array
    emitter.instruction("mov rax, QWORD PTR [r11 + r10*8]");                    // load the top buffer base pointer
    emitter.emit_symbol_address("r11", "_ob_lens");                       // materialize the used-bytes slot array
    emitter.instruction("mov rdx, QWORD PTR [r11 + r10*8]");                    // load the top buffer's used byte count
    emitter.instruction("call __rt_str_persist");                               // copy the contents into an owned heap string
    emitter.instruction("jmp __rt_ob_contents_done_x86");                       // return the persisted string pair
    emitter.label("__rt_ob_contents_none_x86");
    emitter.instruction("xor eax, eax");                                        // null pointer signals "no active buffer"
    emitter.instruction("xor edx, edx");                                        // zero length for the failure pair
    emitter.label("__rt_ob_contents_done_x86");
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the string result pair
}
/// Detaches and retires buffer-owned allocations on aarch64.
fn aarch64_pop_storage(emitter: &mut impl Emitter, handler_fields: [&str; 3], metadata: &[&str]) {
    emitter.instruction("sub sp, sp, #48");                                     // reserve four detached fields plus native linkage
    emitter.instruction("stp x29, x30, [sp, #32]");                             // preserve the caller across storage release
    emitter.instruction("add x29, sp, #32");                                    // establish the detached-buffer frame
    emitter.emit_symbol_address("x9", "_ob_level");
    emitter.instruction("ldr x10, [x9]");                                       // inspect the current output depth
    emitter.instruction("cbz x10, __rt_ob_pop_empty");                          // no buffer owns fields to release
    emitter.instruction("sub x10, x10, #1");                                    // identify the slot being removed
    emitter.instruction("str x10, [x9]");                                       // publish the closed buffer before running any cleanup
    for (index, symbol) in handler_fields.into_iter().chain(["_ob_ptrs"]).enumerate() {
        emitter.emit_symbol_address("x11", symbol);
        emitter.instruction("ldr x12, [x11, x10, lsl #3]");                     // copy one retired slot field before external cleanup
        emitter.instruction(&format!("str x12, [sp, #{}]", index * 8));         // keep detached fields independent of any replacement buffer
        emitter.instruction("str xzr, [x11, x10, lsl #3]");                     // remove the old slot's ownership claim
    }
    for symbol in ["_ob_lens", "_ob_caps"].into_iter().chain(metadata.iter().copied()) {
        emitter.emit_symbol_address("x11", symbol);
        emitter.instruction("str xzr, [x11, x10, lsl #3]");                     // clear metadata before the slot may be reused
    }
    emitter.instruction("ldr x0, [sp, #16]");                                   // consume the copied display-name owner
    emitter.instruction("bl __rt_decref_any");                                  // retire display bytes while no PHP destructor can run
    emitter.instruction("ldr x0, [sp, #24]");                                   // consume the detached capture-storage block
    emitter.instruction("bl __rt_heap_free");                                   // free buffer bytes before a callback owner can reenter output APIs
    emitter.instruction("ldr x12, [sp]");                                       // identify the detached callback representation
    emitter.instruction("ldr x0, [sp, #8]");                                    // transfer its environment word to the appropriate release path
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore linkage after every non-callback owner has been consumed
    emitter.instruction("add sp, sp, #48");                                     // leave no buffer-owned state beneath the callback destructor
}

/// Returns from an empty pop on aarch64.
fn aarch64_pop_empty_return(emitter: &mut impl Emitter) {
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore linkage for an empty stack
    emitter.instruction("add sp, sp, #48");                                     // release the unused detached-field frame
    emitter.instruction("ret");                                                 // leave an empty buffer stack unchanged
}

/// Detaches and retires buffer-owned allocations on x86_64.
fn x86_64_pop_storage(emitter: &mut impl Emitter, handler_fields: [&str; 3], metadata: &[&str]) {
    emitter.instruction("push rbp");                                            // align the stack and preserve caller linkage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame for detached owners
    emitter.instruction("sub rsp, 32");                                         // reserve the four retired slot fields
    emitter.emit_symbol_address("r9", "_ob_level");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // inspect the current stack depth
    emitter.instruction("test r10, r10");                                       // distinguish an empty stack from a live buffer
    emitter.instruction("jz __rt_ob_pop_empty");                                // skip cleanup when no buffer is active
    emitter.instruction("sub r10, 1");                                          // identify the slot being closed
    emitter.instruction("mov QWORD PTR [r9], r10");                             // publish the removal before any cleanup callback
    for (index, symbol) in handler_fields.into_iter().chain(["_ob_ptrs"]).enumerate() {
        emitter.emit_symbol_address("r11", symbol);
        emitter.instruction("mov rax, QWORD PTR [r11 + r10*8]");                // snapshot one field before the slot may be reused
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", index * 8)); // retain detached ownership across allocator calls
        emitter.instruction("mov QWORD PTR [r11 + r10*8], 0");                  // remove this field from the retired stack slot
    }
    for symbol in ["_ob_lens", "_ob_caps"].into_iter().chain(metadata.iter().copied()) {
        emitter.emit_symbol_address("r11", symbol);
        emitter.instruction("mov QWORD PTR [r11 + r10*8], 0");                  // erase metadata before a destructor can replace this slot
    }
    emitter.instruction("mov rax, QWORD PTR [rsp + 16]");                       // transfer the persisted display-name owner
    emitter.instruction("call __rt_decref_any");                                // release auxiliary name bytes before callback destruction
    emitter.instruction("mov rax, QWORD PTR [rsp + 24]");                       // transfer the detached buffer allocation
    emitter.instruction("call __rt_heap_free");                                 // retire capture storage before any PHP reentry
    emitter.instruction("mov r11, QWORD PTR [rsp]");                            // recover the callback representation
    emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                        // transfer the retained descriptor or eval registration id
    emitter.instruction("leave");                                               // remove the detached-owner frame before the final release
}

/// Returns from an empty pop on x86_64.
fn x86_64_pop_empty_return(emitter: &mut impl Emitter) {
    emitter.instruction("leave");                                               // restore the caller when the output stack was empty
    emitter.instruction("ret");                                                 // complete the no-op pop
}

/// Emits the borrowed handler row queries used by the eval C interface.
pub fn emit_handler_queries(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.label_global(&emitter.extern_symbol("__elephc_eval_ob_slot_meta"));
        emitter.emit_symbol_address("x9", "_ob_level");       // materialize the address of the buffer-stack depth
        emitter.instruction("ldr x10, [x9]");                                   // load the current buffer-stack depth
        emitter.instruction("cmp x0, x10");                                     // is the requested slot index within the stack?
        emitter.instruction("b.hs __elephc_eval_ob_slot_meta_none");            // out-of-range index, report failure
        emitter.emit_symbol_address("x11", "_ob_chunk_sizes"); // materialize the chunk-size slot array
        emitter.instruction("ldr x12, [x11, x0, lsl #3]");                      // load the slot's chunk size
        emitter.instruction("str x12, [x1]");                                   // store it through the caller's out_chunk
        emitter.emit_symbol_address("x11", "_ob_flags");      // materialize the flags slot array
        emitter.instruction("ldr x12, [x11, x0, lsl #3]");                      // load the slot's stored flags word
        emitter.instruction("str x12, [x2]");                                   // store it through the caller's out_flags
        emitter.emit_symbol_address("x11", "_ob_handler_stubs"); // materialize the handler-stub slot array
        emitter.instruction("ldr x12, [x11, x0, lsl #3]");                      // load the slot's handler stub
        emitter.instruction("cmp x12, #0");                                     // is a user handler installed?
        emitter.instruction("cset x12, ne");                                    // bit 0 = user-handler flag
        emitter.emit_symbol_address("x11", "_ob_started");    // materialize the started-flag slot array
        emitter.instruction("ldr x13, [x11, x0, lsl #3]");                      // load the slot's started flag
        emitter.instruction("cmp x13, #0");                                     // has the handler run at least once?
        emitter.instruction("cset x13, ne");                                    // normalize the started flag to 0/1
        emitter.instruction("orr x12, x12, x13, lsl #1");                       // bit 1 = started flag
        emitter.instruction("str x12, [x3]");                                   // store the packed user/started bits
        emitter.instruction("mov x0, #1");                                      // report success to Rust
        emitter.instruction("ret");                                             // return to Rust
        emitter.label("__elephc_eval_ob_slot_meta_none");
        emitter.instruction("mov x0, #0");                                      // report "no such buffer" to Rust
        emitter.instruction("ret");                                             // return to Rust

        emitter.label_global(&emitter.extern_symbol("__elephc_eval_ob_slot_name"));
        emitter.emit_symbol_address("x9", "_ob_level");       // materialize the address of the buffer-stack depth
        emitter.instruction("ldr x10, [x9]");                                   // load the current buffer-stack depth
        emitter.instruction("cmp x0, x10");                                     // is the requested slot index within the stack?
        emitter.instruction("b.hs __elephc_eval_ob_slot_name_none");            // out-of-range index, report failure
        emitter.emit_symbol_address("x11", "_ob_name_ptrs");  // materialize the handler-name pointer array
        emitter.instruction("ldr x12, [x11, x0, lsl #3]");                      // load the slot's display-name pointer
        emitter.instruction("str x12, [x1]");                                   // store it through the caller's out_ptr
        emitter.emit_symbol_address("x11", "_ob_name_lens");  // materialize the handler-name length array
        emitter.instruction("ldr x12, [x11, x0, lsl #3]");                      // load the slot's display-name length
        emitter.instruction("str x12, [x2]");                                   // store it through the caller's out_len
        emitter.instruction("mov x0, #1");                                      // report success to Rust (bytes copied immediately)
        emitter.instruction("ret");                                             // return to Rust
        emitter.label("__elephc_eval_ob_slot_name_none");
        emitter.instruction("mov x0, #0");                                      // report "no such buffer" to Rust
        emitter.instruction("ret");                                             // return to Rust
    } else {
        emitter.label_global(&emitter.extern_symbol("__elephc_eval_ob_slot_meta"));
        emitter.emit_symbol_address("r9", "_ob_level");       // materialize the address of the buffer-stack depth
        emitter.instruction("mov r10, QWORD PTR [r9]");                         // load the current buffer-stack depth
        emitter.instruction("cmp rdi, r10");                                    // is the requested slot index within the stack?
        emitter.instruction("jae __elephc_eval_ob_slot_meta_none_x86");         // out-of-range index, report failure
        emitter.emit_symbol_address("r11", "_ob_chunk_sizes"); // materialize the chunk-size slot array
        emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                // load the slot's chunk size
        emitter.instruction("mov QWORD PTR [rsi], rax");                        // store it through the caller's out_chunk
        emitter.emit_symbol_address("r11", "_ob_flags");      // materialize the flags slot array
        emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                // load the slot's stored flags word
        emitter.instruction("mov QWORD PTR [rdx], rax");                        // store it through the caller's out_flags
        emitter.emit_symbol_address("r11", "_ob_handler_stubs"); // materialize the handler-stub slot array
        emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                // load the slot's handler stub
        emitter.instruction("test rax, rax");                                   // is a user handler installed?
        emitter.instruction("setnz al");                                        // bit 0 = user-handler flag
        emitter.instruction("movzx rax, al");                                   // zero-extend the packed bits
        emitter.emit_symbol_address("r11", "_ob_started");    // materialize the started-flag slot array
        emitter.instruction("mov r10, QWORD PTR [r11 + rdi*8]");                // load the slot's started flag
        emitter.instruction("test r10, r10");                                   // has the handler run at least once?
        emitter.instruction("jz __elephc_eval_ob_slot_meta_store_x86");         // an unstarted handler keeps bit 1 clear
        emitter.instruction("or rax, 2");                                       // bit 1 = started flag
        emitter.label("__elephc_eval_ob_slot_meta_store_x86");
        emitter.instruction("mov QWORD PTR [rcx], rax");                        // store the packed user/started bits
        emitter.instruction("mov eax, 1");                                      // report success to Rust
        emitter.instruction("ret");                                             // return to Rust
        emitter.label("__elephc_eval_ob_slot_meta_none_x86");
        emitter.instruction("xor eax, eax");                                    // report "no such buffer" to Rust
        emitter.instruction("ret");                                             // return to Rust

        emitter.label_global(&emitter.extern_symbol("__elephc_eval_ob_slot_name"));
        emitter.emit_symbol_address("r9", "_ob_level");       // materialize the address of the buffer-stack depth
        emitter.instruction("mov r10, QWORD PTR [r9]");                         // load the current buffer-stack depth
        emitter.instruction("cmp rdi, r10");                                    // is the requested slot index within the stack?
        emitter.instruction("jae __elephc_eval_ob_slot_name_none_x86");         // out-of-range index, report failure
        emitter.emit_symbol_address("r11", "_ob_name_ptrs");  // materialize the handler-name pointer array
        emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                // load the slot's display-name pointer
        emitter.instruction("mov QWORD PTR [rsi], rax");                        // store it through the caller's out_ptr
        emitter.emit_symbol_address("r11", "_ob_name_lens");  // materialize the handler-name length array
        emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                // load the slot's display-name length
        emitter.instruction("mov QWORD PTR [rdx], rax");                        // store it through the caller's out_len
        emitter.instruction("mov eax, 1");                                      // report success to Rust (bytes copied immediately)
        emitter.instruction("ret");                                             // return to Rust
        emitter.label("__elephc_eval_ob_slot_name_none_x86");
        emitter.instruction("xor eax, eax");                                    // report "no such buffer" to Rust
        emitter.instruction("ret");                                             // return to Rust
    }
}

/// Maps a handler cell to a replacement pair under guards for the cell and replacement bytes.
/// The classifier branches to persist borrowed bytes or discard the cell, or falls through to cast.
pub fn emit_handler_result_mapping<E: Emitter>(
    emitter: &mut E,
    classify: impl FnOnce(&mut E, &str, &str),
) {
    use crate::{FrameOffset, frame_owners, guarded_owners::GuardedFrameOwners, return_ownership};

    const FRAME: usize = 96;
    const OWNERS: GuardedFrameOwners = GuardedFrameOwners::new(FrameOffset::new(0), 2, FRAME);
    const CELL: usize = 0;
    const REPLACEMENT: usize = 1;
    const BORROWED: &str = "__rt_ob_res_persist";
    const OWNED: &str = "__rt_ob_res_owned";
    const DISCARD: &str = "__rt_ob_res_discard";
    const NONE: &str = "__rt_ob_res_none";
    const DONE: &str = "__rt_ob_res_done";

    let result = emitter.int_result_reg();
    let (pointer, _) = emitter.string_result_regs();
    let spill = match emitter.arch() {
        Arch::AArch64 => 64,
        Arch::X86_64 => 8,
    };

    emitter.blank();
    emitter.comment("--- runtime: ob_result_to_bytes ---");
    emitter.label_global("__rt_ob_result_to_bytes");
    emitter.emit_frame_prologue(FRAME);
    emitter.emit_branch_if_int_result_zero(NONE);
    frame_owners::emit_store_runtime_slot(emitter, result, spill);
    OWNERS.emit_publish_empty(emitter);
    frame_owners::emit_load_runtime_slot(emitter, result, spill);
    OWNERS.emit_save(emitter, CELL);
    emitter.emit_call_label("__rt_mixed_unbox");
    classify(emitter, BORROWED, DISCARD);

    frame_owners::emit_load_runtime_slot(emitter, result, spill);
    emitter.emit_call_label("__rt_mixed_cast_string");
    return_ownership::emit_branch_if_php_return_owned(emitter, OWNED);
    emitter.label(BORROWED);
    emitter.emit_call_label("__rt_str_persist");
    emitter.label(OWNED);
    crate::strings::owner_pair::emit_preserve_result_pair(emitter, 64, 8, "rdi", |emitter| {
        if result != pointer {
            emitter.emit_reg_move(result, pointer);
        }
        OWNERS.emit_save(emitter, REPLACEMENT);
        OWNERS.emit_release(emitter, CELL);
        OWNERS.emit_detach(emitter);
    });
    emitter.emit_load_int_immediate(result, 1);
    emitter.emit_jump(DONE);

    emitter.label(DISCARD);
    OWNERS.emit_release(emitter, CELL);
    OWNERS.emit_detach(emitter);
    emitter.label(NONE);
    emitter.emit_load_int_immediate(result, 0);
    emitter.label(DONE);
    emitter.emit_frame_restore(FRAME);
    emitter.emit_return();
}

/// Drops the replacement bytes after the parent's write returns or records a throw.
pub fn emit_retire_process_replacement(emitter: &mut impl Emitter, skip: &str) {
    let result = emitter.int_result_reg();
    let (frame, flag) = match emitter.arch() {
        Arch::AArch64 => ("sp", "x9"),
        Arch::X86_64 => ("rsp", "r9"),
    };
    emit_load_process_field(emitter, flag, frame, ProcessField::Replaced);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("cbz {flag}, {skip}")),   // pass-through bytes remain output-buffer owned
        Arch::X86_64 => emitter.emit_branch_if_zero_wide(flag, skip),
    }
    emit_load_process_field(emitter, result, frame, ProcessField::ReplacementPointer);
    emitter.emit_call_label(crate::cleanup::NativeOwnerRelease::Dynamic.entry());
}

/// Emits a request-boundary discard that releases every detached eval handler.
///
/// A private snapshot of the active IDs allows their destructors to reenter output handling.
/// The request owns native byte storage independently, so this only retires Rust-backed owners.
pub fn emit_discard_eval_handlers(emitter: &mut impl Emitter, entry: &str) {
    const FRAME: usize = 560;
    const COUNT: usize = 24;
    const IDS: usize = COUNT + MAX_LEVELS as usize * 8;
    let batch = format!("{entry}_batch");
    let scan = format!("{entry}_scan");
    let next = format!("{entry}_next");
    let release = format!("{entry}_release");
    let finish = format!("{entry}_finish");
    let done = format!("{entry}_done");
    let arm = emitter.arch() == Arch::AArch64;
    let result = emitter.int_result_reg();
    let (stubs, envs, trampoline, ids, index, count, word) = if arm {
        ("x11", "x12", "x13", "x14", "x9", "x15", "x16")
    } else {
        ("r9", "r10", "r11", "r8", "rsi", "rcx", "rdx")
    };
    let cleanup = crate::cleanup::Scope { arm: FRAME - 32, x86: 16 };
    emitter.label_global(entry);
    emitter.emit_frame_prologue(FRAME);
    cleanup.begin(emitter);
    emitter.label(&batch);
    emitter.emit_load_symbol_to_reg(result, "_ob_level", 0);
    emitter.emit_branch_if_int_result_zero(&finish);
    emitter.emit_store_zero_to_symbol("_ob_level", 0);
    emitter.emit_store_zero_to_symbol("_ob_in_handler", 0);
    emitter.emit_store_zero_to_symbol("_ob_flushing", 0);
    emitter.emit_symbol_address(stubs, "_ob_handler_stubs");
    emitter.emit_symbol_address(envs, "_ob_handler_envs");
    emitter.emit_symbol_address(trampoline, "__rt_ob_eval_trampoline");
    emitter.emit_frame_slot_address(ids, IDS);
    emitter.emit_load_int_immediate(index, 0);
    emitter.emit_load_int_immediate(count, 0);
    emitter.label(&scan);
    if arm {
        emitter.instruction(&format!("ldr {word}, [{stubs}, {index}, lsl #3]")); // inspect the detached slot's dispatch stub
        emitter.instruction(&format!("cmp {word}, {trampoline}"));              // only eval stubs carry a Rust registry owner
        emitter.instruction(&format!("b.ne {next}"));                           // skip non-eval storage
        emitter.instruction(&format!("ldr {word}, [{envs}, {index}, lsl #3]")); // copy its monotonic registry id
        emitter.instruction(&format!("str {word}, [{ids}, {count}, lsl #3]"));  // snapshot the identity before any destructor runs
        emitter.instruction(&format!("add {count}, {count}, #1"));              // append the handler owner
    } else {
        emitter.instruction(&format!("cmp QWORD PTR [{stubs} + {index} * 8], {trampoline}")); // recognize an eval registry owner
        emitter.instruction(&format!("jne {next}"));                            // skip non-eval storage
        emitter.instruction(&format!("mov {word}, QWORD PTR [{envs} + {index} * 8]")); // copy its monotonic registry id
        emitter.instruction(&format!("mov QWORD PTR [{ids} + {count} * 8], {word}")); // snapshot the identity before any destructor runs
        emitter.instruction(&format!("inc {count}"));                           // append the handler owner
    }
    emitter.label(&next);
    if arm {
        emitter.instruction(&format!("add {index}, {index}, #1"));              // scan the next abandoned buffer
        emitter.instruction(&format!("cmp {index}, {result}"));                 // compare against the detached depth
        emitter.instruction(&format!("b.lo {scan}"));                           // snapshot the full abandoned stack
    } else {
        emitter.instruction(&format!("inc {index}"));                           // scan the next abandoned buffer
        emitter.instruction(&format!("cmp {index}, {result}"));                 // compare against the detached depth
        emitter.instruction(&format!("jb {scan}"));                             // snapshot the full abandoned stack
    }
    emitter.store_at_offset(count, COUNT);
    emitter.label(&release);
    emitter.load_at_offset(result, COUNT);
    emitter.emit_branch_if_int_result_zero(&batch);
    emitter.emit_frame_slot_address(ids, IDS);
    if arm {
        emitter.instruction("sub x0, x0, #1");                                  // release from the top of the detached stack
    } else {
        emitter.instruction("dec rax");                                         // release from the top of the detached stack
    }
    emitter.store_at_offset(result, COUNT);
    if arm {
        emitter.instruction(&format!("ldr x0, [{ids}, x0, lsl #3]"));           // retrieve the exact Rust handler id
    } else {
        emitter.instruction(&format!("mov rax, QWORD PTR [{ids} + rax * 8]"));  // retrieve the exact Rust handler id
    }
    cleanup.call(emitter, "__rt_ob_release_eval_handler", false);
    emitter.emit_jump(&release);
    emitter.label(&finish);
    cleanup.finish(emitter);
    emitter.emit_frame_restore(FRAME);
    emitter.emit_branch_if_int_result_zero(&done);
    emitter.emit_jump("__rt_throw_current");
    emitter.label(&done);
    emitter.emit_return();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Output-buffer capacity selection keeps the default and next-page chunk policy.
    #[test]
    fn initial_capacity_policy_matches_the_native_storage_contract() {
        assert_eq!(initial_capacity_for_chunk(0), DEFAULT_CAPACITY);
        assert_eq!(initial_capacity_for_chunk(1), 4_096);
        assert_eq!(initial_capacity_for_chunk(4_095), 4_096);
        assert_eq!(initial_capacity_for_chunk(4_096), 8_192);
    }
}

/// Emits `__rt_ob_hold_exception`: moves the exception a callback just threw from `_exc_value`
/// to `_ob_held_exc`. A second one, which cannot arise while user handlers are skipped, is
/// released instead.
pub fn hold_exception(emitter: &mut impl Emitter) {
    emitter.label_global("__rt_ob_hold_exception");
    if emitter.arch() == Arch::AArch64 {
        emitter.emit_load_symbol_to_reg("x0", "_exc_value", 0);
        emitter.emit_store_zero_to_symbol("_exc_value", 0);
        emitter.emit_load_symbol_to_reg("x9", "_ob_held_exc", 0);
        emitter.instruction("cbnz x9, __rt_ob_hold_exception_drop");            // one is held already: php has only one pending exception
        emitter.emit_store_reg_to_symbol("x0", "_ob_held_exc", 0);
        emitter.instruction("ret");                                             // held until the highlight body ends
        emitter.label("__rt_ob_hold_exception_drop");
        emitter.instruction("b __rt_decref_any");                               // release the newer exception and return to the caller
    } else {
        emitter.emit_load_symbol_to_reg("rax", "_exc_value", 0);
        emitter.emit_store_zero_to_symbol("_exc_value", 0);
        emitter.emit_load_symbol_to_reg("r9", "_ob_held_exc", 0);
        emitter.instruction("test r9, r9");                                     // is one held already?
        emitter.instruction("jnz __rt_ob_hold_exception_drop");                 // php has only one pending exception
        emitter.emit_store_reg_to_symbol("rax", "_ob_held_exc", 0);
        emitter.instruction("ret");                                             // held until the highlight body ends
        emitter.label("__rt_ob_hold_exception_drop");
        emitter.instruction("jmp __rt_decref_any");                             // release the newer exception and return to the caller
    }
}

/// Parks a protected callback failure before forwarding bytes to the parent buffer.
pub fn emit_hold_process_exception(emitter: &mut impl Emitter) {
    let (frame, flag) = if emitter.arch() == Arch::AArch64 { ("sp", "x9") } else { ("rsp", "r9") };
    emit_load_process_field(emitter, flag, frame, ProcessField::Pending);
    emitter.emit_branch_if_zero_wide(flag, "__rt_ob_process_forward");
    emit_load_control(emitter, flag, ControlField::Hold);
    emitter.emit_branch_if_zero_wide(flag, "__rt_ob_process_forward");
    emit_clear_process_field(emitter, frame, ProcessField::Pending);
    emitter.emit_call_label("__rt_ob_hold_exception");
    emitter.label("__rt_ob_process_forward");
}

/// Discards all open output state on the non-returning handler fatal path.
pub fn emit_clear_fatal_state(emitter: &mut impl Emitter) {
    for word in ["_print_r_mode", "_ob_in_handler", "_ob_level", "_ob_hold", "_ob_held_exc"] {
        emitter.emit_store_zero_to_symbol(word, 0);
    }
}
