//! Purpose:
//! Emits the compact native Throwable payload layout and cold-path initialization.
//!
//! Called from:
//! - Runtime error constructors and compiled Throwable lowering.
//!
//! Key details:
//! - The caller supplies the class and message, and publishes the completed payload.
//! - Recycled allocations require explicit initialization of each populated slot.

use crate::{abi, Arch, Emitter, FrameOffset, RecordOffset, TargetAbi};

/// Native storage size for a complete compact Throwable payload.
const PAYLOAD_BYTES: i64 = 56;
/// Offset of the class id word preceding the message pair.
const CLASS_ID: usize = 0;
/// Offset of the message pointer.
const MESSAGE_POINTER: usize = 8;
/// Offset of the message length.
const MESSAGE_LENGTH: usize = 16;
/// Offset of PHP's numeric exception code.
const CODE: usize = 24;
/// Offset of the creation line stored alongside the code.
pub(super) const CREATION_LINE_OFFSET: usize = 32;
/// Marks a creation line as tokenizer input with an explicitly empty filename.
const SCANNED_LOCATION_FLAG: u64 = 1 << 63;
/// Offset of the owned previous Throwable pointer.
const PREVIOUS: usize = 40;
/// Offset of the auxiliary word used by cold error paths.
const AUXILIARY: usize = 48;

const INITIALIZE_FRAME: usize = 96;
const INITIALIZE_RECEIVER: usize = 8;
const INITIALIZE_MESSAGE: usize = 16;
const INITIALIZE_MESSAGE_LEN: usize = 24;
const INITIALIZE_CODE: usize = 32;
const INITIALIZE_PREVIOUS: usize = 40;
const INITIALIZE_OLD_MESSAGE: usize = 48;
const INITIALIZE_OLD_PREVIOUS: usize = 56;
const INITIALIZE_PREVIOUS_SLOT: usize = 64;
const INITIALIZE_NEW_PREVIOUS: usize = 72;

/// Allocates a compact Throwable with one owner and an assigned native handle.
pub fn emit_allocate(emitter: &mut impl Emitter) {
    emitter.emit_load_int_immediate(emitter.int_result_reg(), PAYLOAD_BYTES);
    super::object_storage::emit_allocate_throwable(emitter);
}

/// Persists a rendered message and transfers it into a new active Throwable.
pub fn emit_publish_string_throwable(
    emitter: &mut impl Emitter, class_symbol: &str, message_slot: usize,
) {
    use crate::{exception_state::ACTIVE_EXCEPTION, frame_owners};

    emitter.emit_call_label("__rt_str_persist");
    let (pointer, length) = emitter.string_result_regs();
    let result = emitter.int_result_reg();
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("stp {pointer}, {length}, [sp, #{message_slot}]")); // protect the owned message across allocation
            emit_allocate(emitter);
            emitter.emit_load_symbol_to_reg("x9", class_symbol, 0);
            super::object_storage::emit_store_class_id(emitter, "x9", result);
            emitter.instruction(&format!("ldp x10, x11, [sp, #{message_slot}]")); // recover the owned message
            emit_store_message_pair(emitter, result, "x10", "x11");
        }
        Arch::X86_64 => {
            frame_owners::emit_store_runtime_slot(emitter, pointer, message_slot);
            frame_owners::emit_store_runtime_slot(emitter, length, message_slot + 8);
            emit_allocate(emitter);
            emitter.emit_load_symbol_to_reg("r10", class_symbol, 0);
            super::object_storage::emit_store_class_id(emitter, "r10", result);
            frame_owners::emit_load_runtime_slot(emitter, "r10", message_slot);
            frame_owners::emit_load_runtime_slot(emitter, "r11", message_slot + 8);
            emit_store_message_pair(emitter, result, "r10", "r11");
        }
    }
    emit_default_fields(emitter, result);
    ACTIVE_EXCEPTION.emit_publish(emitter, result);
}

/// Allocates a compact Throwable using the original x86-64 cold-path encoding.
pub fn emit_allocate_cold(emitter: &mut impl Emitter, x86_size_register: &str) {
    match emitter.arch() {
        Arch::AArch64 => emit_allocate(emitter),
        Arch::X86_64 => {
            emitter.emit_load_int_immediate(x86_size_register, PAYLOAD_BYTES);
            super::object_storage::emit_allocate_throwable_x86_64(emitter);
        }
    }
}

/// Encoding of the x86-64 static message length store used by a cold path.
#[derive(Clone, Copy)]
pub enum LengthStore {
    /// Store the length immediate directly into the payload.
    Immediate,
    /// Stage the length in the scratch register used to initialize the message.
    Register,
}

/// Stores the class id supplied by the program's class table.
pub fn emit_class_id(emitter: &mut impl TargetAbi, symbol: &str) {
    let payload = emitter.int_result_reg();
    let scratch = match emitter.arch() { Arch::AArch64 => "x9", Arch::X86_64 => "r10" };
    emitter.emit_load_symbol_to_reg(scratch, symbol, 0);
    emitter.emit_store_to_address(scratch, payload, CLASS_ID);
}

/// Stores an already prepared message pair at the physical Throwable offsets.
pub fn emit_message_pair(emitter: &mut impl TargetAbi, pointer: &str, length: &str) {
    emit_store_message_pair(emitter, emitter.int_result_reg(), pointer, length);
}

/// Stores a prepared message pair into a compact Throwable at an arbitrary base register.
pub fn emit_store_message_pair(emitter: &mut impl TargetAbi, payload: &str, pointer: &str, length: &str) {
    emitter.emit_store_to_address(pointer, payload, MESSAGE_POINTER);
    emitter.emit_store_to_address(length, payload, MESSAGE_LENGTH);
}

/// Native locations that can preserve a Throwable receiver across constructor helper calls.
#[derive(Clone, Copy)]
pub enum ConstructorReceiver {
    /// An offset above the temporary stack base on AArch64.
    Stack(RecordOffset),
    /// An offset below the native frame pointer on x86-64.
    Frame(FrameOffset),
}

impl ConstructorReceiver {
    /// Loads the active receiver without disturbing the current result pair.
    fn emit_load(self, emitter: &mut impl TargetAbi) -> &'static str {
        match self {
            Self::Stack(slot) => {
                emitter.emit_load_temporary_stack_slot("x9", slot.bytes());
                "x9"
            }
            Self::Frame(slot) => {
                emitter.load_at_offset("r11", slot.bytes());
                "r11"
            }
        }
    }

    /// Persists the borrowed native string pair before publishing it in the receiver.
    pub fn emit_install_message(self, emitter: &mut impl TargetAbi) {
        emitter.emit_call_label("__rt_str_persist");
        let payload = self.emit_load(emitter);
        let (pointer, length) = emitter.string_result_regs();
        emit_store_message_pair(emitter, payload, pointer, length);
    }

    /// Installs a validated previous Throwable with the owner required by the receiver layout.
    /// The unboxed object is still live in the native Mixed payload register. Ordinary receivers
    /// retain the original boxed argument, while compact receivers retain the raw object.
    pub fn emit_install_previous(self, emitter: &mut impl Emitter, argument: FrameOffset) {
        let payload = self.emit_load(emitter);
        let (metadata, select) = match emitter.arch() {
            Arch::AArch64 => ("x10", "csel x0, x1, x0, eq"),
            Arch::X86_64 => ("r10", "cmove rax, rdi"),
        };
        crate::heap_kind::emit_load_metadata(emitter, metadata, payload);
        crate::heap_kind::emit_extract_kind_byte(emitter, metadata, metadata);
        crate::heap_kind::emit_compare_kind(emitter, metadata, crate::layout::THROWABLE_KIND);
        let result = emitter.int_result_reg();
        emitter.load_at_offset(result, argument.bytes());
        emitter.instruction(select);                                            // select the raw object only for a compact receiver
        emitter.emit_call_label("__rt_incref");
        let payload = self.emit_load(emitter);
        emit_store_previous(emitter, payload, result);
    }
}

/// Installs a prepared message with one paired AArch64 store.
pub fn emit_message_pair_aarch64(emitter: &mut impl Emitter, pointer: &str, length: &str) {
    let payload = emitter.int_result_reg();
    emitter.instruction(&format!("stp {pointer}, {length}, [{payload}, #{MESSAGE_POINTER}]")); // transfer the prepared message pointer and byte count together
}

/// Installs a message spilled as consecutive words above the current stack pointer.
pub fn emit_stack_message(emitter: &mut impl TargetAbi, offset: usize) {
    emit_spilled_message(emitter, |emitter, scratch, relative| {
        emitter.emit_load_temporary_stack_slot(scratch, offset + relative);
    });
}

/// Installs a message spilled as consecutive words below the frame pointer.
pub fn emit_frame_message(emitter: &mut impl TargetAbi, offset: FrameOffset) {
    emit_spilled_message(emitter, |emitter, scratch, relative| {
        emitter.load_at_offset(scratch, offset.bytes() + relative);
    });
}

/// Publishes both spilled fields through one scratch register.
fn emit_spilled_message<E: TargetAbi>(emitter: &mut E, mut load: impl FnMut(&mut E, &str, usize)) {
    let payload = emitter.int_result_reg();
    let scratch = message_scratch(emitter);
    load(emitter, scratch, 0);
    emitter.emit_store_to_address(scratch, payload, MESSAGE_POINTER);
    load(emitter, scratch, 8);
    emitter.emit_store_to_address(scratch, payload, MESSAGE_LENGTH);
}

/// Borrows a static diagnostic and installs its complete message pair.
pub fn emit_static_message(emitter: &mut impl Emitter, symbol: &str, length: i64, store: LengthStore) {
    let scratch = message_scratch(emitter);
    emitter.emit_symbol_address(scratch, symbol);
    emit_static_message_fields(emitter, scratch, length, store);
}

/// Installs a local diagnostic while keeping its address PC-relative under PIC.
pub fn emit_local_static_message(emitter: &mut impl Emitter, symbol: &str, length: i64) {
    let scratch = message_scratch(emitter);
    emitter.emit_local_symbol_address(scratch, symbol);
    emit_static_message_fields(emitter, scratch, length, LengthStore::Immediate);
}

/// Selects the scratch register used by the message builders.
fn message_scratch(emitter: &impl TargetAbi) -> &'static str {
    match emitter.arch() {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    }
}

/// Stores the prepared static address and length using the caller's cold-path encoding.
fn emit_static_message_fields(
    emitter: &mut impl Emitter,
    scratch: &str,
    length: i64,
    store: LengthStore,
) {
    let payload = emitter.int_result_reg();
    emitter.emit_store_to_address(scratch, payload, MESSAGE_POINTER);
    if emitter.arch() == Arch::X86_64 && matches!(store, LengthStore::Immediate) {
        emitter.instruction(&format!("mov QWORD PTR [rax + {MESSAGE_LENGTH}], {length}")); // store the complete static diagnostic length
    } else {
        emitter.emit_load_int_immediate(scratch, length);
        emitter.emit_store_to_address(scratch, payload, MESSAGE_LENGTH);
    }
}

/// Initializes the exception code of a fresh compact error to zero.
pub fn emit_default_code(emitter: &mut impl TargetAbi, payload: &str) {
    emitter.emit_store_zero_to_address(payload, CODE);
}

/// Stores the normalized integer code in a Throwable payload.
pub fn emit_store_code(emitter: &mut impl TargetAbi, payload: &str, code: &str) {
    emitter.emit_store_to_address(code, payload, CODE);
}

/// Loads the compact Throwable message pointer and byte count.
pub fn emit_load_message_pair(
    emitter: &mut impl TargetAbi,
    pointer: &str,
    length: &str,
    payload: &str,
) {
    if pointer == payload {
        emitter.emit_load_from_address(length, payload, MESSAGE_LENGTH);
        emitter.emit_load_from_address(pointer, payload, MESSAGE_POINTER);
    } else {
        emitter.emit_load_from_address(pointer, payload, MESSAGE_POINTER);
        emitter.emit_load_from_address(length, payload, MESSAGE_LENGTH);
    }
}

/// Loads the compact Throwable integer code.
pub fn emit_load_code(emitter: &mut impl TargetAbi, destination: &str, payload: &str) {
    emitter.emit_load_from_address(destination, payload, CODE);
}

/// Publishes the already-retained previous owner in the constructor's payload.
pub fn emit_store_previous(emitter: &mut impl TargetAbi, payload: &str, previous: &str) {
    emitter.emit_store_to_address(previous, payload, PREVIOUS);
}

/// Detaches the default message and previous owners before constructor initialization.
pub fn emit_release_constructor_defaults(emitter: &mut impl Emitter, object_frame_offset: FrameOffset) {
    let object = emitter.symbol_scratch_reg();
    let value = emitter.int_result_reg();
    for (offset, release) in [(MESSAGE_POINTER, "__rt_heap_free_safe"), (PREVIOUS, "__rt_decref_any")] {
        emitter.load_at_offset(object, object_frame_offset.bytes());
        emitter.emit_load_from_address(value, object, offset);
        // Detach before release, since a previous exception may run a user destructor.
        emitter.emit_store_zero_to_address(object, offset);
        if offset == MESSAGE_POINTER {
            emitter.emit_store_zero_to_address(object, MESSAGE_LENGTH);
        }
        emitter.emit_call_label(release);
    }
}

/// Writes the marker used when a Throwable has no recorded creation line.
pub fn emit_throwable_creation_line_unknown(emitter: &mut impl TargetAbi, payload: &str) {
    emitter.emit_store_zero_to_address(payload, CREATION_LINE_OFFSET);
}

/// Stores the prepared source line in the Throwable without changing its other owners.
pub fn emit_store_creation_line(emitter: &mut impl TargetAbi, payload: &str, line: &str) {
    emitter.emit_store_to_address(line, payload, CREATION_LINE_OFFSET);
}

/// Loads the compact Throwable creation line without exposing its physical offset.
pub fn emit_load_creation_line(
    emitter: &mut impl TargetAbi,
    destination: &str,
    payload: &str,
) {
    emitter.emit_load_from_address(destination, payload, CREATION_LINE_OFFSET);
}

/// Materializes the compact creation-line displacement for a dynamic layout selection.
pub fn emit_load_creation_line_offset(emitter: &mut impl TargetAbi, destination: &str) {
    emitter.emit_load_int_immediate(destination, CREATION_LINE_OFFSET as i64);
}

/// Marks a creation line as originating from an explicitly named scanned buffer.
pub fn emit_mark_scanned_creation_line(emitter: &mut impl Emitter, line: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("orr {line}, {line}, #{SCANNED_LOCATION_FLAG}")), // set the high marker bit
        Arch::X86_64 => emitter.instruction(&format!("bts {line}, 63")),        // set the high marker bit
    }
}

/// Branches when a creation line has no scanned-buffer marker.
pub fn emit_branch_if_native_creation_line(
    emitter: &mut impl Emitter,
    line: &str,
    label: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("tbz {line}, #63, {label}")), // native source lines leave the marker clear
        Arch::X86_64 => {
            emitter.instruction(&format!("test {line}, {line}"));               // expose the high marker through the sign flag
            emitter.instruction(&format!("jns {label}"));                       // a nonnegative line came from native source
        }
    }
}

/// Removes the scanned-buffer marker from a PHP-visible creation line.
pub fn emit_clear_scanned_creation_line(emitter: &mut impl Emitter, line: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("and {line}, {line}, #{}", !SCANNED_LOCATION_FLAG)), // retain only the visible line
        Arch::X86_64 => emitter.instruction(&format!("btr {line}, 63")),        // clear the internal source marker
    }
}

/// Stores a one-based creation line immediate through caller-selected scratch storage.
pub fn emit_store_creation_line_immediate(
    emitter: &mut impl TargetAbi,
    payload: &str,
    scratch: &str,
    line: u32,
) {
    if line == 0 {
        emit_throwable_creation_line_unknown(emitter, payload);
        return;
    }
    emitter.emit_load_int_immediate(scratch, i64::from(line));
    emit_store_creation_line(emitter, payload, scratch);
}

/// Initializes the previous-owner slot to null.
pub fn emit_empty_previous(emitter: &mut impl TargetAbi, payload: &str) {
    emitter.emit_store_zero_to_address(payload, PREVIOUS);
}

/// Initializes the default code, location marker and empty previous-owner slot.
pub fn emit_default_fields(emitter: &mut impl TargetAbi, payload: &str) {
    emit_default_fields_with_line(emitter, payload, emit_throwable_creation_line_unknown);
}

/// Initializes the code and previous owner around a caller-supplied creation line.
pub fn emit_default_fields_with_line<E: TargetAbi>(
    emitter: &mut E,
    payload: &str,
    write_line: impl FnOnce(&mut E, &str),
) {
    emit_default_code(emitter, payload);
    write_line(emitter, payload);
    emit_empty_previous(emitter, payload);
}

/// Replaces every constructor-owned Throwable field before retiring displaced owners.
pub fn emit_initialize(emitter: &mut impl Emitter) {
    let result = abi::int_result_reg(emitter);
    let object = emitter.symbol_scratch_reg();
    let scratch = abi::secondary_scratch_reg(emitter);
    let (string, length) = abi::string_result_regs(emitter);

    emitter.blank();
    emitter.label_global("__rt_throwable_initialize");
    abi::emit_frame_prologue(emitter, INITIALIZE_FRAME);
    for (index, offset) in [
        INITIALIZE_RECEIVER,
        INITIALIZE_MESSAGE,
        INITIALIZE_MESSAGE_LEN,
        INITIALIZE_CODE,
        INITIALIZE_PREVIOUS,
    ]
    .into_iter()
    .enumerate()
    {
        let argument = abi::int_arg_reg_name(emitter, index);
        abi::store_at_offset(emitter, argument, offset);
    }
    abi::load_at_offset(emitter, result, INITIALIZE_RECEIVER);
    abi::emit_call_label(emitter, "__rt_throwable_previous_slot");
    abi::store_at_offset(emitter, result, INITIALIZE_PREVIOUS_SLOT);
    abi::emit_load_from_address(emitter, scratch, result, 0);
    abi::store_at_offset(emitter, scratch, INITIALIZE_OLD_PREVIOUS);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cbnz x1, __rt_throwable_initialize_boxed");    // ordinary properties retain the normalized Mixed parameter
        }
        Arch::X86_64 => {
            emitter.instruction("test rdx, rdx");                               // inspect the previous slot's physical representation
            emitter.instruction("jnz __rt_throwable_initialize_boxed");         // boxed slots must not receive a raw Throwable pointer
        }
    }
    abi::load_at_offset(emitter, result, INITIALIZE_PREVIOUS);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::OBJECT); // a normalized nullable Throwable is either an object or null
            emitter.instruction("csel x0, x1, xzr, eq");                        // compact storage owns the object directly or canonical zero
        }
        Arch::X86_64 => {
            crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::OBJECT); // a normalized nullable Throwable is either an object or null
            emitter.instruction("mov eax, 0");                                  // seed the raw-null representation without changing flags
            emitter.instruction("cmove rax, rdi");                              // compact storage owns the object directly when present
        }
    }
    abi::emit_jump(emitter, "__rt_throwable_initialize_retain");
    emitter.label("__rt_throwable_initialize_boxed");
    abi::load_at_offset(emitter, result, INITIALIZE_PREVIOUS);
    emitter.label("__rt_throwable_initialize_retain");
    abi::emit_call_label(emitter, "__rt_incref");
    abi::store_at_offset(emitter, result, INITIALIZE_NEW_PREVIOUS);

    abi::load_at_offset(emitter, string, INITIALIZE_MESSAGE);
    abi::load_at_offset(emitter, length, INITIALIZE_MESSAGE_LEN);
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::load_at_offset(emitter, object, INITIALIZE_RECEIVER);
    abi::emit_load_from_address(emitter, scratch, object, MESSAGE_POINTER);
    abi::store_at_offset(emitter, scratch, INITIALIZE_OLD_MESSAGE);
    abi::emit_store_to_address(emitter, string, object, MESSAGE_POINTER);
    abi::emit_store_to_address(emitter, length, object, MESSAGE_LENGTH);
    abi::load_at_offset(emitter, scratch, INITIALIZE_CODE);
    abi::emit_store_to_address(emitter, scratch, object, CODE);
    abi::load_at_offset(emitter, object, INITIALIZE_PREVIOUS_SLOT);
    abi::load_at_offset(emitter, result, INITIALIZE_NEW_PREVIOUS);
    abi::emit_store_to_address(emitter, result, object, 0);
    abi::load_at_offset(emitter, result, INITIALIZE_OLD_MESSAGE);
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    abi::load_at_offset(emitter, result, INITIALIZE_OLD_PREVIOUS);
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_frame_restore(emitter, INITIALIZE_FRAME);
    abi::emit_return(emitter);
}

/// Builds a compact error with a zeroed auxiliary word using the caller ABI scratch register.
pub fn emit_error_with_auxiliary_zero<E: Emitter>(
    emitter: &mut E, class_symbol: &str, message: &str, length: i64,
    write_line: impl FnOnce(&mut E, &str),
) {
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_int_immediate(emitter, result, PAYLOAD_BYTES);
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::THROWABLE_KIND); // allocate and classify the compact Throwable payload
    abi::emit_call_label(emitter, "__rt_object_handle_acquire");
    abi::emit_load_symbol_to_reg(emitter, scratch, class_symbol, 0);
    abi::emit_store_to_address(emitter, scratch, result, CLASS_ID);
    abi::emit_symbol_address(emitter, scratch, message);
    abi::emit_store_to_address(emitter, scratch, result, MESSAGE_POINTER);
    abi::emit_load_int_immediate(emitter, scratch, length);
    abi::emit_store_to_address(emitter, scratch, result, MESSAGE_LENGTH);
    abi::emit_load_int_immediate(emitter, scratch, 0);
    for offset in [CODE, PREVIOUS, AUXILIARY] {
        abi::emit_store_to_address(emitter, scratch, result, offset);
    }
    write_line(emitter, result);
}

/// Projects borrowed compact Throwable fields into a four-word C result buffer.
pub fn emit_c_projection(emitter: &mut impl Emitter) {
    emitter.label_global(&emitter.extern_symbol("elephc_phpext_native_throwable_fields"));
    let object = emitter.int_arg_reg_name(0);
    let output = emitter.int_arg_reg_name(1);
    let scratch = emitter.secondary_scratch_reg();
    for (index, offset) in [CLASS_ID, MESSAGE_POINTER, MESSAGE_LENGTH, CODE].into_iter().enumerate() {
        emitter.emit_load_from_address(scratch, object, offset);
        emitter.emit_store_to_address(scratch, output, index * 8);
    }
    emitter.emit_return();
}

/// Returns the source line and scanned flag without leaking the packed trace owner.
pub fn emit_strip_trace(emitter: &mut impl Emitter, result: &str, scratch: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("and {result}, {result}, #0x80000000ffffffff")); // drop the trace reference stored between the line and the flag
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {scratch}, {result}"));           // keep the scanned-buffer flag while the line is isolated
            emitter.instruction(&format!("shr {scratch}, 63"));                 // reduce the word to its flag
            emitter.instruction(&format!("shl {scratch}, 63"));                 // and return the flag to its position
            emitter.instruction(&format!("shl {result}, 32"));                  // drop the trace reference above the line
            emitter.instruction(&format!("shr {result}, 32"));                  // leave the zero-extended line
            emitter.instruction(&format!("or {result}, {scratch}"));            // rejoin the line with its flag
        }
    }
}

/// Replaces the scanned line while preserving the trace reference in the same word.
pub fn emit_update_scanned_line(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0, x10]");                           // the word may already hold this Throwable's trace reference
            emitter.instruction("bfxil x9, x1, #0, #32");                       // replace only the creation line
            emitter.instruction("orr x9, x9, #0x8000000000000000");             // and mark it as a scanned-buffer location
            emitter.instruction("str x9, [x0, x10]");                           // stamp the borrowed receiver without touching PHP values
        }
        Arch::X86_64 => {
            emitter.instruction("mov DWORD PTR [rax + r10], ecx");              // replace only the creation line, keeping any trace reference
            emitter.instruction("or BYTE PTR [rax + r10 + 7], 0x80");           // mark it as a scanned-buffer location
        }
    }
}
