//! Purpose:
//! Shares the storage layout of native activations, guards and foreign reference slots.
//!
//! Called from:
//! - Native assembly emitters and Magician's stable record storage.
//!
//! Key details:
//! - The activation and argument records have different contracts despite their equal size.
//! - These layouts do not acquire cell owners or invoke runtime callbacks.

use core::mem::{offset_of, size_of};

/// Internal Mixed tag identifying an invoker's reference marker.
pub const INVOKER_ARG_REF_CELL_TAG: u64 = crate::ValueTag::REFERENCE_CELL.raw() as u64;
/// Source representation of an inline nullable integer.
pub const INVOKER_ARG_TAGGED_SCALAR_SOURCE: u64 = 12;

/// Distinguishes a resource cell from an object pointer in the shared GC child callback.
pub const GC_RESOURCE_CELL_TAG: u64 = 1 << 62;

/// Full writable storage used to stage native invoker arguments.
///
/// The second word can hold a string length or nullable integer tag. Staged
/// scalars also reserve both words because a native variadic writer can
/// publish a complete pair. A borrowed native scalar may have only one word.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvokerSlotWords {
    /// Scalar value, heap address, or first word of an inline pair.
    pub word: u64,
    /// Optional second word of an inline pair.
    pub high: u64,
}

impl InvokerSlotWords {
    /// Offset of the first native word.
    pub const WORD: usize = offset_of!(Self, word);
    /// Offset of the second word of a complete pair.
    pub const HIGH: usize = offset_of!(Self, high);
    /// Size of a complete writable pair.
    pub const BYTES: usize = size_of::<Self>();

    /// Forms an initialized pair for a native writer.
    pub const fn new(word: u64, high: u64) -> Self { Self { word, high } }
}

/// The native guard's borrowed receiver and property name, linked on its caller's stack.
#[repr(C)]
#[derive(Default)]
struct MagicSetGuardWords {
    next: u64,
    receiver: u64,
    name_pointer: u64,
    name_length: u64,
}

/// Pinned storage written by the native magic-setter guard chain.
#[repr(transparent)]
#[derive(Default)]
pub struct MagicSetGuard {
    words: core::cell::UnsafeCell<MagicSetGuardWords>,
    _pin: core::marker::PhantomPinned,
}

impl MagicSetGuard {
    /// Link toward the older guard on the same Fiber.
    pub const NEXT: usize = offset_of!(MagicSetGuardWords, next);
    /// Identity of the borrowed receiver.
    pub const RECEIVER: usize = offset_of!(MagicSetGuardWords, receiver);
    /// Address of the borrowed property bytes.
    pub const NAME_POINTER: usize = offset_of!(MagicSetGuardWords, name_pointer);
    /// Length of the borrowed property name.
    pub const NAME_LENGTH: usize = offset_of!(MagicSetGuardWords, name_length);
    /// Size of the complete native guard.
    pub const BYTES: usize = size_of::<Self>();

    /// Exposes stable writable storage until the caller unlinks the native guard.
    pub fn as_ptr(self: core::pin::Pin<&Self>) -> *mut core::ffi::c_void {
        self.words.get().cast()
    }
}

/// The shared unwind prefix followed by the three extended activation words.
#[repr(C, align(16))]
#[derive(Default)]
pub struct ExtendedActivation {
    previous: u64,
    cleanup: u64,
    data: u64,
    reader_or_state: u64,
    line_or_stack: u64,
    owner_visitor: u64,
}

impl ExtendedActivation {
    /// Previous activation in the unwind chain.
    pub const PREVIOUS: usize = offset_of!(Self, previous);
    /// Cleanup callback used while unwinding.
    pub const CLEANUP: usize = offset_of!(Self, cleanup);
    /// Callback data, such as the address of the owning frame.
    pub const DATA: usize = offset_of!(Self, data);
    /// First word beyond the common unwind prefix.
    pub const EXTENSION: usize = offset_of!(Self, reader_or_state);
    /// Caller line or saved operand stack.
    pub const LINE_OR_STACK: usize = offset_of!(Self, line_or_stack);
    /// Pure callback that visits owner slots.
    pub const OWNER_VISITOR: usize = offset_of!(Self, owner_visitor);
    /// Total size of the extended record.
    pub const BYTES: usize = size_of::<Self>();
}

/// A stable lease linked into the native reference-validation chain.
#[repr(C)]
#[derive(Default)]
pub struct ValidationPin {
    previous: u64,
    next: u64,
    /// The sole cell or allocation owned by this record.
    pub owner: u64,
    /// The authenticated heap kind or argument transfer phase.
    pub kind: u64,
}

impl ValidationPin {
    /// Backlink from the following record toward the head.
    pub const PREVIOUS: usize = offset_of!(Self, previous);
    /// Link toward older leases.
    pub const NEXT: usize = offset_of!(Self, next);
    /// The address slot transferred back to the foreign caller on take.
    pub const OWNER: usize = offset_of!(Self, owner);
    /// The kind or phase word inspected by the native walkers.
    pub const KIND: usize = offset_of!(Self, kind);
    /// Total size of a validation lease.
    pub const BYTES: usize = size_of::<Self>();
}

/// A pending argument lease extending the validation record with its exact association.
#[repr(C)]
#[derive(Default)]
pub struct ArgumentPin {
    /// The common validation fields, including the owner slot.
    pub validation: ValidationPin,
    /// Native cell that may consume the owner.
    pub native_cell: u64,
    /// Identity of the staging lease that can cancel this association.
    pub staging: u64,
}

/// Native publisher context whose pending Throwable is owned by the active assignment.
#[repr(C)]
#[derive(Default)]
pub struct NativeValidationContext {
    caller_flags: u64,
    pending_throwable: u64,
}

impl NativeValidationContext {
    /// Caller-defined flags forwarded to declaration validators.
    pub const CALLER_FLAGS: usize = offset_of!(Self, caller_flags);
    /// Independently owned Throwable contained by protected callbacks.
    pub const PENDING_THROWABLE: usize = offset_of!(Self, pending_throwable);
    /// Size of the complete publisher context.
    pub const BYTES: usize = size_of::<Self>();
}

/// Scratch record handed to the protected declaration-coercion body.
#[repr(C)]
#[derive(Default)]
pub struct NativeValidationInvocation {
    entry: u64,
    context: u64,
    original: u64,
    output: u64,
}

/// Immutable declaration validator descriptor referenced by native source rows.
#[repr(C)]
#[derive(Default)]
pub struct NativePropertyValidator {
    entry: u64,
}

impl NativePropertyValidator {
    /// Protected declaration-coercion entry point.
    pub const ENTRY: usize = offset_of!(Self, entry);
    /// Size of the complete validator descriptor.
    pub const BYTES: usize = size_of::<Self>();
}

impl NativeValidationInvocation {
    /// Declaration validator entry point.
    pub const ENTRY: usize = offset_of!(Self, entry);
    /// Borrowed validation context.
    pub const CONTEXT: usize = offset_of!(Self, context);
    /// Borrowed original RHS Mixed cell.
    pub const ORIGINAL: usize = offset_of!(Self, original);
    /// Writable candidate owner slot.
    pub const OUTPUT: usize = offset_of!(Self, output);
    /// Size of the complete protected invocation record.
    pub const BYTES: usize = size_of::<Self>();
}

/// Result buffer written by the native reference-validation coordinator.
#[repr(C)]
#[derive(Default)]
pub struct NativeValidationOutcome {
    candidate: u64,
    first_source: [u64; 4],
    second_source: [u64; 4],
}

impl NativeValidationOutcome {
    /// Owned candidate transferred to the publisher on success.
    pub const CANDIDATE: usize = offset_of!(Self, candidate);
    /// First conflicting source descriptor.
    pub const FIRST_SOURCE: usize = offset_of!(Self, first_source);
    /// Second conflicting source descriptor.
    pub const SECOND_SOURCE: usize = offset_of!(Self, second_source);
    /// Size of the complete coordinator result.
    pub const BYTES: usize = size_of::<Self>();
}

impl ArgumentPin {
    /// Source lease still pending parameter acquisition.
    pub const PENDING: i64 = 0x105;
    /// A native parameter already consumed the source lease.
    pub const ACTIVE: i64 = 0x205;
    /// Address of the owner slot in the shared prefix.
    pub const OWNER: usize = offset_of!(Self, validation.owner);
    /// Exact native-cell identity.
    pub const NATIVE_CELL: usize = offset_of!(Self, native_cell);
    /// Exact staging-record identity.
    pub const STAGING: usize = offset_of!(Self, staging);
}

const _: () = {
    assert!(InvokerSlotWords::WORD == 0);
    assert!(InvokerSlotWords::HIGH == 8);
    assert!(InvokerSlotWords::BYTES == 16);
    assert!(core::mem::align_of::<InvokerSlotWords>() == 8);
    assert!(MagicSetGuard::NEXT == 0);
    assert!(MagicSetGuard::RECEIVER == 8);
    assert!(MagicSetGuard::NAME_POINTER == 16);
    assert!(MagicSetGuard::NAME_LENGTH == 24);
    assert!(MagicSetGuard::BYTES == 32);
    assert!(core::mem::align_of::<MagicSetGuard>() == 8);
    assert!(ExtendedActivation::BYTES == 48);
    assert!(core::mem::align_of::<ExtendedActivation>() == 16);
    assert!(ExtendedActivation::OWNER_VISITOR == 40);
    assert!(ValidationPin::BYTES == 32);
    assert!(core::mem::align_of::<ValidationPin>() == 8);
    assert!(ArgumentPin::OWNER == 16);
    assert!(ArgumentPin::NATIVE_CELL == 32);
    assert!(ArgumentPin::STAGING == 40);
    assert!(size_of::<ArgumentPin>() == 48);
    assert!(core::mem::align_of::<ArgumentPin>() == 8);
    assert!(NativeValidationContext::CALLER_FLAGS == 0);
    assert!(NativeValidationContext::PENDING_THROWABLE == 8);
    assert!(NativeValidationContext::BYTES == 16);
    assert!(NativeValidationInvocation::ENTRY == 0);
    assert!(NativeValidationInvocation::CONTEXT == 8);
    assert!(NativeValidationInvocation::ORIGINAL == 16);
    assert!(NativeValidationInvocation::OUTPUT == 24);
    assert!(NativeValidationInvocation::BYTES == 32);
    assert!(NativePropertyValidator::ENTRY == 0);
    assert!(NativePropertyValidator::BYTES == 8);
    assert!(NativeValidationOutcome::CANDIDATE == 0);
    assert!(NativeValidationOutcome::FIRST_SOURCE == 8);
    assert!(NativeValidationOutcome::SECOND_SOURCE == 40);
    assert!(NativeValidationOutcome::BYTES == 72);
};

/// A native count word followed by that many borrowed cell addresses.
pub struct EvalMethodArgPack;

impl EvalMethodArgPack {
    /// Number of bytes before the first cell address.
    pub const HEADER: usize = size_of::<usize>();

    /// Offset of a cell address relative to the first cell address.
    pub const fn cell_offset(index: usize) -> usize {
        index * size_of::<usize>()
    }

    /// Total record size for a count known to fit the native stack.
    pub const fn bytes(count: usize) -> usize {
        Self::HEADER + Self::cell_offset(count)
    }

    /// Reads the cells of a native pack as borrowed handles.
    ///
    /// # Safety
    /// A non-null, aligned pack must point to a readable count. If the count and
    /// the header fit in `isize::MAX` bytes, the same allocation must also contain
    /// that many initialized cell pointers. Their leases belong to the caller.
    #[cfg(feature = "runtime")]
    #[allow(unsafe_code)]
    pub unsafe fn decode(pack: *const usize) -> Option<Vec<crate::runtime_owners::RuntimeCellHandle>> {
        use crate::runtime_owners::RuntimeCell;

        if pack.is_null() || !pack.is_aligned() {
            return None;
        }
        let count = unsafe { *pack };
        if count > (isize::MAX as usize - Self::HEADER) / size_of::<usize>() {
            return None;
        }
        unsafe { decode_borrowed_cells(pack.add(1).cast::<*mut RuntimeCell>(), count as u64) }
    }
}

/// Decodes a counted native pointer vector without acquiring any cell owners.
///
/// # Safety
/// For a non-null, aligned vector and a nonzero count whose byte extent fits in
/// `isize::MAX`, the caller must supply that many initialized pointer words in one
/// readable allocation. Their owners must remain live while the handles are used.
#[cfg(feature = "runtime")]
#[allow(unsafe_code)]
pub unsafe fn decode_borrowed_cells(
    cells: *const *mut crate::runtime_owners::RuntimeCell, count: u64,
) -> Option<Vec<crate::runtime_owners::RuntimeCellHandle>> {
    use crate::runtime_owners::RuntimeCellHandle;

    let count = usize::try_from(count).ok()?;
    if count == 0 {
        return Some(Vec::new());
    }
    if cells.is_null() || !cells.is_aligned() || count > isize::MAX as usize / size_of::<usize>() {
        return None;
    }
    let cells = unsafe { core::slice::from_raw_parts(cells, count) };
    Some(cells.iter().map(|&cell| RuntimeCellHandle::from_raw(cell).borrowed()).collect())
}

/// A dynamic property write's borrowed cell and writable Throwable slot.
#[repr(C)]
pub struct EvalPropertyWriteWords {
    throwable: u64,
    reserved: u64,
    value: u64,
}

impl EvalPropertyWriteWords {
    /// Offset of the Throwable slot initialized and written by the bridge.
    pub const THROWABLE: usize = offset_of!(Self, throwable);
    /// Offset of the borrowed input cell.
    pub const VALUE: usize = offset_of!(Self, value);
    /// Stack space reserved for the record, including native stack alignment.
    pub const STACK_BYTES: usize = (size_of::<Self>() + 15) & !15;

    /// Reads the borrowed RHS and initializes the writable Throwable word.
    ///
    /// # Safety
    /// A non-null record must be aligned with a readable value word and a writable
    /// Throwable word. The caller must keep the RHS live.
    #[cfg(feature = "runtime")]
    #[allow(unsafe_code)]
    pub unsafe fn prepare(
        record: *mut *mut crate::runtime_owners::RuntimeCell,
    ) -> Option<(crate::runtime_owners::RuntimeCellHandle, crate::runtime_owner_out::RuntimeOwnerOut)> {
        use crate::runtime_owners::RuntimeCellHandle;
        if record.is_null() || !record.is_aligned() {
            return None;
        }
        let output = unsafe {
            crate::runtime_owner_out::RuntimeOwnerOut::prepare(record.byte_add(Self::THROWABLE))
        }?;
        let value = unsafe { record.byte_add(Self::VALUE).read() };
        Some((RuntimeCellHandle::from_raw(value).borrowed(), output))
    }

    /// Takes the successful call's temporary RHS before retiring it.
    #[cfg(feature = "codegen")]
    pub fn emit_retire_value(emitter: &mut impl crate::Emitter) {
        crate::frame_owners::emit_take_stack(emitter, crate::RecordOffset::new(Self::VALUE));
        emitter.emit_call_label("__rt_decref_mixed");
    }

    /// Installs the returned Throwable before retiring the temporary RHS through bounded cleanup.
    #[cfg(feature = "codegen")]
    pub fn emit_throw_after_retiring_value(emitter: &mut impl crate::Emitter) {
        crate::frame_owners::emit_take_stack(emitter, crate::RecordOffset::new(Self::THROWABLE));
        emitter.emit_call_label("__rt_throwable_take_boxed");
        let result = emitter.int_result_reg();
        crate::exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, result);
        crate::frame_owners::emit_take_stack(emitter, crate::RecordOffset::new(Self::VALUE));
        crate::cleanup_preserve::emit_unary_cleanup_preserving_exception(emitter, "__rt_decref_mixed", result);
    }
}

/// Result storage written by the eval bridge.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct EvalResultWords {
    /// Status-specific result kind.
    pub kind: u32,
    /// Boxed value returned by a successful operation.
    pub value_cell: *mut core::ffi::c_void,
    /// Error payload or boxed Throwable, interpreted by the caller's status.
    pub error: *mut core::ffi::c_void,
}

/// Selects which output slot receives ownership of a cell.
#[cfg(feature = "runtime")]
pub enum EvalResultOwner {
    /// A successful boxed return value.
    Value,
    /// An uncaught boxed Throwable.
    Throwable,
}

impl EvalResultWords {
    const EMPTY: Self = Self {
        kind: 0,
        value_cell: core::ptr::null_mut(),
        error: core::ptr::null_mut(),
    };

    /// Offset of the kind field.
    #[cfg(feature = "codegen")]
    pub(crate) const KIND: usize = offset_of!(Self, kind);
    /// Offset of the value cell.
    #[cfg(feature = "codegen")]
    pub(crate) const VALUE_CELL: usize = offset_of!(Self, value_cell);
    /// Offset of the error payload.
    #[cfg(feature = "codegen")]
    pub(crate) const ERROR: usize = offset_of!(Self, error);
    /// Size of the complete result record.
    pub const BYTES: usize = size_of::<Self>();

    /// Initializes a stack result before a foreign call can write its first owner.
    #[cfg(feature = "codegen")]
    pub fn emit_initialize_stack(emitter: &mut impl crate::Emitter, record: crate::RecordOffset) {
        let empty = emitter.secondary_scratch_reg();
        emitter.emit_load_int_immediate(empty, 0);
        for field in [Self::KIND, Self::VALUE_CELL, Self::ERROR] {
            emitter.emit_store_to_sp(empty, record.bytes() + field);
        }
    }

    /// Borrows a successful boxed result for rendering without transferring it.
    #[cfg(feature = "codegen")]
    pub fn emit_borrow_stack_cell(emitter: &mut impl crate::Emitter, record: crate::RecordOffset) {
        emitter.emit_load_temporary_stack_slot(emitter.int_result_reg(), record.bytes() + Self::VALUE_CELL);
    }

    /// Clears the rendered cell before releasing its owner.
    #[cfg(feature = "codegen")]
    pub fn emit_release_stack_cell(emitter: &mut impl crate::Emitter, record: crate::RecordOffset) {
        Self::emit_take_stack_cell(emitter, record);
        crate::reference_count::release(emitter);
    }

    /// Transfers the success cell into the result register and clears its former slot.
    #[cfg(feature = "codegen")]
    pub fn emit_take_stack_cell(emitter: &mut impl crate::Emitter, record: crate::RecordOffset) {
        crate::frame_owners::emit_take_stack(emitter, crate::RecordOffset::new(record.bytes() + Self::VALUE_CELL));
    }

    /// Detaches the box from an output already classified as an uncaught Throwable.
    #[cfg(feature = "codegen")]
    pub fn emit_take_stack_throwable_cell(emitter: &mut impl crate::Emitter, record: crate::RecordOffset) {
        crate::frame_owners::emit_take_stack(emitter, crate::RecordOffset::new(record.bytes() + Self::ERROR));
    }

    /// Releases the optional boxed error when the caller is discarding the entire stack record.
    #[cfg(feature = "codegen")]
    pub fn emit_discard_stack_error_cell(emitter: &mut impl crate::Emitter, record: crate::RecordOffset) {
        let offset = record.bytes() + Self::ERROR;
        match emitter.arch() {
            crate::Arch::AArch64 => {
                emitter.instruction(&format!("ldr x0, [sp, #{offset}]"));       // load the optional error cell from the retired record
            }
            crate::Arch::X86_64 => {
                emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {offset}]")); // load the optional error cell from the retired record
            }
        }
        emitter.emit_call_label("__rt_decref_any");
    }

    /// Detaches and unboxes an output already classified as an uncaught Throwable.
    #[cfg(feature = "codegen")]
    pub fn emit_take_stack_throwable(emitter: &mut impl crate::Emitter, record: crate::RecordOffset) {
        Self::emit_take_stack_throwable_cell(emitter, record);
        emitter.emit_call_label("__rt_throwable_take_boxed");
    }

    /// Detaches and unboxes a Throwable in a result record addressed by the caller.
    #[cfg(feature = "codegen")]
    pub fn emit_take_addressed_throwable(emitter: &mut impl crate::Emitter, record: &str) {
        crate::frame_owners::emit_take_addressed(emitter, record, crate::RecordOffset::new(Self::ERROR));
        emitter.emit_call_label("__rt_throwable_take_boxed");
    }

    /// Initializes a caller-provided record, including previously uninitialized storage.
    ///
    /// # Safety
    /// A non-null pointer must be aligned, writable and carry no outstanding owners.
    #[cfg(feature = "runtime")]
    #[allow(unsafe_code)]
    pub unsafe fn clear_output(out: *mut Self) {
        if !out.is_null() {
            unsafe { out.write(Self::EMPTY); }
        }
    }

    /// Transfers an owned result or drains it and any cleanup throws when output is omitted.
    ///
    /// # Safety
    /// A non-null pointer must be aligned, writable and carry no outstanding owners.
    #[cfg(feature = "runtime")]
    #[allow(unsafe_code)]
    pub unsafe fn publish_owned_or_retire(
        out: *mut Self, kind: EvalResultOwner, mut owner: crate::runtime_owners::RuntimeCellHandle,
        mut retire: impl FnMut(crate::runtime_owners::RuntimeCellHandle) -> Option<crate::runtime_owners::RuntimeCellHandle>,
    ) {
        debug_assert!(!owner.is_borrowed(), "result records require an owned runtime cell");
        if out.is_null() {
            while let Some(thrown) = retire(owner) { owner = thrown; }
            return;
        }
        let value = match kind {
            EvalResultOwner::Value => Self { value_cell: owner.as_ptr(), ..Self::EMPTY },
            EvalResultOwner::Throwable => Self { kind: 3, error: owner.as_ptr(), ..Self::EMPTY },
        };
        unsafe { out.write(value); }
    }

    /// Resets result storage to the bridge's normal-null placeholder.
    pub fn clear(&mut self) {
        *self = Self::EMPTY;
    }
}

/// Borrowed name bytes and optional boxed constant payload for one dynamic declaration.
#[repr(C)]
#[derive(Default)]
pub struct EvalInventoryWords {
    /// Start of the name bytes.
    pub name_ptr: *const u8,
    /// Length of the name bytes.
    pub name_len: u64,
    /// Optional borrowed constant cell.
    pub value_cell: *mut core::ffi::c_void,
}

impl EvalInventoryWords {
    /// Offset of the borrowed name pointer.
    pub const NAME_PTR: usize = offset_of!(Self, name_ptr);
    /// Offset of the name length.
    pub const NAME_LEN: usize = offset_of!(Self, name_len);
    /// Offset of the borrowed cell.
    pub const VALUE_CELL: usize = offset_of!(Self, value_cell);
}

#[cfg(all(test, feature = "runtime"))]
#[allow(unsafe_code)]
mod eval_cell_vectors_tests {
    use super::*;
    use crate::runtime_owners::RuntimeCell;

    /// The property bridge borrows its RHS and initializes only the Throwable output.
    #[test]
    fn eval_property_record_borrows_rhs_and_clears_only_the_throwable_word() {
        use crate::runtime_owners::RuntimeCellHandle;

        let mut rhs = 0u64;
        let mut exception = 0u64;
        let rhs = (&raw mut rhs).cast::<RuntimeCell>();
        let exception = (&raw mut exception).cast::<RuntimeCell>();
        let mut words = [exception, rhs, rhs];
        let (borrowed, out) = unsafe { EvalPropertyWriteWords::prepare(words.as_mut_ptr()) }.unwrap();
        assert!(borrowed.is_borrowed());
        assert_eq!(borrowed.as_ptr(), rhs);
        assert_eq!(words, [core::ptr::null_mut(), rhs, rhs]);
        assert!(out.publish_optional(Some(RuntimeCellHandle::from_raw(exception))));
        assert_eq!(words, [exception, rhs, rhs]);
    }

    /// Header and split-count vectors lend the same initialized cell slots.
    #[test]
    fn eval_argument_decoders_borrow_and_reject_invalid_extents() {
        let mut cell = 0u64;
        let pointer = core::ptr::from_mut(&mut cell).cast::<RuntimeCell>();
        let raw = [pointer, core::ptr::null_mut()];
        let packed = [2, pointer as usize, 0];
        let split = unsafe { decode_borrowed_cells(raw.as_ptr(), 2) }.unwrap();
        let inline = unsafe { EvalMethodArgPack::decode(packed.as_ptr()) }.unwrap();
        assert_eq!(split, inline);
        assert!(split.iter().all(|cell| cell.is_borrowed()));
        assert_eq!(split[0].as_ptr(), pointer);
        assert!(unsafe { decode_borrowed_cells(core::ptr::null(), 0) }.unwrap().is_empty());
        assert!(unsafe { decode_borrowed_cells(core::ptr::null(), 1) }.is_none());
        assert!(unsafe { decode_borrowed_cells(raw.as_ptr(), u64::MAX) }.is_none());
        let oversized_pack = [usize::MAX];
        assert!(unsafe { EvalMethodArgPack::decode(oversized_pack.as_ptr()) }.is_none());
    }
}
