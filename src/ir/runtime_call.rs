//! Purpose:
//! Defines typed runtime operations referenced by EIR `RuntimeCall` instructions.
//! Keeps PHP builtin names, target registers, ABI placement, and linker symbols out of EIR.
//!
//! Called from:
//! - Backend-neutral builtin lowering through `BuiltinLoweringContext::emit_runtime_call()`.
//! - The EIR validator, printer, and target backend runtime-call dispatcher.
//!
//! Key details:
//! - Each target has one storage-level signature shared by lowering and validation.
//! - Backend code selects the concrete runtime symbol and physical ABI placement.

use crate::ir::{IrHeapKind, IrType};

/// Logical storage signature enforced for a typed runtime operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeCallSignature {
    /// One fixed list of storage-level parameters and one fixed result type.
    Fixed {
        /// Operand storage types in source-independent logical order.
        parameters: &'static [IrType],
        /// Storage type produced by the operation.
        result: IrType,
    },
    /// A runtime function whose values carry their polymorphic logical types in EIR.
    Polymorphic {
        /// Minimum accepted operand count after call-argument normalization.
        min_operands: usize,
        /// Maximum accepted operand count, or `None` for a variadic operation.
        max_operands: Option<usize>,
    },
}

/// PHP key-sort operation that requested a guarded nested-array promotion.
///
/// The runtime storage conversion is identical for both directions, but retaining the typed
/// operation lets the backend emit the correct builtin name when a dynamic cell is not an array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArrayKeySort {
    /// Ascending key order requested by `ksort()`.
    Ascending,
    /// Descending key order requested by `krsort()`.
    Descending,
}

impl ArrayKeySort {
    /// Returns the PHP builtin name used in runtime diagnostics.
    pub fn php_name(self) -> &'static str {
        match self {
            Self::Ascending => "ksort",
            Self::Descending => "krsort",
        }
    }
}

/// PHP bitwise operator with a byte-wise string form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BitwiseOperator {
    /// `&`, over the shorter string's length.
    And,
    /// `|`, over the longer string's length.
    Or,
    /// `^`, over the shorter string's length.
    Xor,
}

impl BitwiseOperator {
    /// Returns the operator number `__rt_mixed_bitwise` takes at run time.
    pub fn runtime_code(self) -> i64 {
        match self {
            Self::And => 0,
            Self::Or => 1,
            Self::Xor => 2,
        }
    }
}

/// Physical argument storage retained independently of a runtime function's PHP signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeArgumentLayout {
    /// Each supplied PHP parameter is a separate EIR operand.
    Values,
    /// One owned array of copied Mixed values retains the actual positional argument count.
    IndexedArray,
}

/// Typed runtime operation selected by backend-neutral EIR lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeCallTarget {
    /// Returns the writable layout of a reference place: boxed 0, attached raw 1, detached raw 2.
    ReferenceCellMutationLayout,
    /// Validates one original boxed RHS against immutable native property declaration metadata.
    ReferencePropertyCoerce { class_id: u64, slot: u32, is_static: bool },
    /// Releases the native owner represented by one private PHP host lease.
    PhpextObjectRelease,
    /// Publishes graph roots after excluding ordinary owners held by PHP wrappers.
    PhpextPublishObjectRoots,
    /// Reclaims native cycles after PHP has retired wrapper leases, even under heap pressure.
    PhpextCollectObjectCycles,
    /// Returns an owned string naming the currently running executable.
    ExecutablePath,
    /// Returns the unique live weak wrapper for an object, acquiring its returned owner.
    WeakReferenceCreate,
    /// Reads the stable identity of a validated boxed object or Closure.
    WeakObjectId,
    /// Returns a freshly boxed nullable referent without retaining it in the wrapper.
    WeakReferenceGet,
    /// `Directory::read()`: the next entry of the object's directory handle, boxed `string|false`.
    DirectoryRead,
    /// `Directory::rewind()`: rewinds the object's directory handle.
    DirectoryRewind,
    /// `Directory::close()`: closes the object's directory handle and marks its resource closed.
    DirectoryClose,
    /// Whether a dynamic class name names the internal `Directory`: 1 for a string equal to
    /// `Directory` or `\Directory` in any case, 0 for any other value. Reads only.
    DirectoryClassName,
    /// `new $class(...)` of the internal `Directory`: throws php-src's construction `Error` when
    /// the class name is a string naming it, as `DirectoryClassName` decides, and does nothing
    /// otherwise.
    DirectoryRefuseNew,
    /// Tests whether a concrete object has a trusted attached internal SPL getter.
    SplStorageHasAttachedWriteFetch,
    /// Snapshots whether a selected callable parameter binds by reference before argument effects.
    CallableParameterIsByRef,
    /// Initializes a builtin Throwable constructor without assuming a compact receiver layout.
    ThrowableInitialize,
    /// Renders a borrowed builtin Throwable and its previous chain as PHP's
    /// `Exception::__toString()` text and returns one caller-owned string.
    ThrowableToString,
    /// Appends an exception to the END of another's `previous` chain, as php-src's
    /// `zend_exception_set_previous` does when an exception leaves a `finally` that was entered
    /// with one pending. Borrows the new exception (operand 0) and CONSUMES the pending one
    /// (operand 1); an overlap between the two chains drops the pending owner instead of
    /// creating a cycle.
    ExceptionChain,
    /// Chains exceptions emitted by a `finally` escape and notifies hosted runtimes that the
    /// current escape crossed one older parked host-exception level.
    ExceptionFinallyChain,
    /// Notifies a hosted runtime that a `finally` jump discarded its pending exception.
    /// Standalone outputs have no host exception to retire, so their backend emits no code.
    ExceptionDiscard,
    /// Marks a native exception consumed by a user catch while it replaces a pending host escape.
    /// The hosted adapter keeps that host exception only when the caught native chain is rethrown.
    ExceptionCatchHostReplacement,
    /// Returns an existing indexed array or allocates an empty one for an undefined local.
    ///
    /// The operand is the raw slot load: a zero pointer means the variable has not been bound
    /// yet. PHP auto-vivifies such a variable on its first offset write, and publishing the
    /// result after the key/value expressions preserves the unbound state when they throw.
    AutoVivifyArray,
    /// Returns an existing hash or allocates an empty one for an undefined local.
    AutoVivifyHash,
    /// Rebinds an existing hash entry to an already-live managed reference cell.
    ///
    /// The entry must already exist (the caller inserts the source value first); the
    /// runtime promotes it to a reference cell and then replaces that cell with the
    /// caller's cell, so repeated `[&$x]` elements share one storage.
    HashEntryBindReference,
    /// Returns an owned managed cell that shares the PHP reference held by a boxed storage
    /// address, turning that storage into a reference first when it still holds a plain value.
    ReferenceCellShareStorage,
    /// Binds one associative-array entry to a managed reference cell, inserting the entry
    /// (at the end) when the key is absent and detaching any previous binding in place.
    HashEntrySetReference,
    /// Fetches an intermediate array element in write context, installing an
    /// empty child container when the addressed parent slot is missing or null.
    ArrayFetchForWrite,
    /// Fetches an owned attached cell from a known ordinary dynamic-property hash.
    PropertyHashFetchForWrite,
    /// Tests an ordinary dynamic-property hash entry without invoking PHP accessors.
    PropertyHashContains,
    /// Copies a stored dynamic-property value without accessors, returning null for a missing entry.
    PropertyHashRead,
    /// Fetches a parent whose key conversion was diagnosed by the update's preceding read.
    ArrayFetchForWriteAlreadyDiagnosed,
    /// Fetches through a pending append parent, preserving a payload-only survivor selected
    /// before a diagnostic callback instead of separating it through ordinary COW.
    PendingAppendFetchForWrite,
    /// Fetches through a pending append parent after the update read diagnosed its key.
    PendingAppendFetchForWriteAlreadyDiagnosed,
    /// Retains the concrete cell behind PHP wrappers and boxed caller-reference markers.
    MixedCellResolveForWrite,
    /// Copies a public getter value for write while preserving explicit PHP reference wrappers.
    MixedCellCopyForWrite,
    /// Checks whether exactly one of the selected array cell and its payload survives beyond
    /// the pending compiler lease. Non-array cells stay active; older compiler ancestor leases
    /// must already be retired.
    MixedArrayCellHasLiveOwner,
    /// Converts a PHP string-write offset, preserving catchable errors and conversion warnings.
    StringWriteOffset,
    /// Sends one complete PHP warning or deprecation line through the shared handler dispatcher.
    WriteDiagnostic,
    /// Tests whether a pinned Mixed cell still has an owner besides the pending write.
    MixedCellHasOtherOwner,
    /// Tests whether an object cell still has an owner besides the pending write.
    ObjectCellHasOtherOwner,
    /// Borrows a boxed PHP array and returns an independently owned hash for literal unpacking.
    /// Rejects non-array values without mutating the original cell or its payload.
    ArrayUnpackToHash,
    /// Promotes an indexed-array payload stored in a boxed Mixed cell to a
    /// Mixed-entry hash and installs the new payload back into that same cell.
    MixedCellPromoteToHash(ArrayKeySort),
    /// Promotes a boxed Mixed cell fetched for write from its parent and marks the returned hash
    /// as already published into that parent-owned cell.
    MixedCellPromoteAttachedToHash(ArrayKeySort),
    /// Creates an independently mutable boxed Mixed cell from one stored
    /// Mixed cell while retaining its tag-4/tag-5 payload ownership.
    MixedCellClone,
    /// Complements a borrowed PHP value, preserving string bytes and implicit float diagnostics.
    MixedBitNot,
    /// Combines two borrowed boxed values: byte by byte when both are strings, as integers otherwise.
    MixedBitwise(BitwiseOperator),
    /// Combines two borrowed strings byte by byte into an owned string.
    StringBitwise(BitwiseOperator),
    /// Flips every byte of a borrowed string into an owned string.
    StringBitNot,
    /// Registers an owner after the supplied guard (zero means chain head), returning its guard token.
    ExceptionGuardOwned,
    /// Removes an owned-value guard without releasing the value on the normal path.
    ExceptionUnguardOwned,
    /// Refreshes an active array guard after an append can relocate the container.
    ExceptionUpdateArrayGuard,
    /// Refreshes an active associative-array guard after insertion can relocate the hash.
    ExceptionUpdateHashGuard,
    /// Validates one boxed dynamic call-unpack source before argument accumulation mutates state.
    CallArgumentValidateUnpack,
    /// Appends the numeric entries from one validated call-unpack source to a positional hash.
    CallArgumentCollectPositionals,
    /// Copies the string entries from one validated call-unpack source to a named hash.
    CallArgumentCollectNamed,
    /// A one-string-to-one-string transform implemented by the shared runtime.
    UnaryString(UnaryStringRuntime),
    /// PHP's string offset write `$s[$i] = $v`: takes the subject, the resolved integer offset,
    /// and the string value, and returns the updated string as a fresh value. It can warn
    /// (illegal offset, multi-byte value) and throw `Error` (empty value).
    StringOffsetSet,
    /// A typed PCNTL process-control operation with target-aware availability.
    Pcntl(crate::ir::PcntlRuntime),
    /// PHP's direct positional `implode($array)` fast path binds its sole operand as the array.
    PositionalImplode,
    /// A stable runtime function whose target-aware implementation is backend-owned.
    Function(crate::ir::RuntimeFnId),
    /// A source-sensitive runtime function with visibility and parameter-coercion profiles.
    ProfiledFunction {
        /// Stable runtime function dispatched by the backend.
        target: crate::ir::RuntimeFnId,
        /// Physical operand layout, without changing the PHP-visible function signature.
        arguments: RuntimeArgumentLayout,
        /// Whether strict PHP is effective at the physical call site.
        strict_php: bool,
        /// PHP parameter strictness at a direct call site; None inherits the invoking caller.
        /// Generated callable wrappers defer this choice instead of capturing their creation site.
        strict_types: Option<bool>,
    },
}

impl RuntimeCallTarget {
    /// Returns the logical signature shared by EIR validation and backend lowering.
    pub fn signature(self) -> Option<RuntimeCallSignature> {
        match self {
            RuntimeCallTarget::ReferenceCellMutationLayout => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Mixed)], result: IrType::I64,
            }),
            RuntimeCallTarget::ReferencePropertyCoerce { .. } => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::I64, IrType::Heap(IrHeapKind::Mixed)],
                result: IrType::Heap(IrHeapKind::Mixed),
            }),
            RuntimeCallTarget::CallableParameterIsByRef => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Mixed), IrType::Str, IrType::I64],
                result: IrType::I64,
            }),
            RuntimeCallTarget::SplStorageHasAttachedWriteFetch => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object)], result: IrType::I64,
        }),
            RuntimeCallTarget::PhpextObjectRelease => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::I64], result: IrType::Void,
            }),
            RuntimeCallTarget::PhpextPublishObjectRoots | RuntimeCallTarget::PhpextCollectObjectCycles => Some(RuntimeCallSignature::Fixed {
                parameters: &[], result: IrType::Void,
            }),
            RuntimeCallTarget::WeakObjectId => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Mixed)],
                result: IrType::I64,
            }),
            RuntimeCallTarget::WeakReferenceCreate => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Mixed)],
                result: IrType::Heap(IrHeapKind::Object),
            }),
            RuntimeCallTarget::WeakReferenceGet => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object)],
                result: IrType::Heap(IrHeapKind::Mixed),
            }),
            RuntimeCallTarget::DirectoryRead => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object)],
                result: IrType::Heap(IrHeapKind::Mixed),
            }),
            RuntimeCallTarget::DirectoryRewind | RuntimeCallTarget::DirectoryClose => {
                Some(RuntimeCallSignature::Fixed {
                    parameters: &[IrType::Heap(IrHeapKind::Object)],
                    result: IrType::Void,
                })
            }
            // The class name is a `string` or a boxed `mixed`, as at `new $class`.
            RuntimeCallTarget::DirectoryClassName
            | RuntimeCallTarget::DirectoryRefuseNew => Some(RuntimeCallSignature::Polymorphic {
                min_operands: 1,
                max_operands: Some(1),
            }),
            RuntimeCallTarget::ExecutablePath => Some(RuntimeCallSignature::Fixed {
                parameters: &[],
                result: IrType::Str,
            }),
            RuntimeCallTarget::ThrowableInitialize => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object), IrType::Str, IrType::I64, IrType::Heap(IrHeapKind::Mixed)],
                result: IrType::Void,
            }),
            RuntimeCallTarget::ThrowableToString => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object)],
                result: IrType::Str,
            }),
            RuntimeCallTarget::ExceptionChain | RuntimeCallTarget::ExceptionFinallyChain => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object), IrType::Heap(IrHeapKind::Object)],
                result: IrType::Void,
            }),
            RuntimeCallTarget::ExceptionDiscard => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object)],
                result: IrType::Void,
            }),
            RuntimeCallTarget::ExceptionCatchHostReplacement => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object)],
                result: IrType::Void,
            }),
            RuntimeCallTarget::PropertyHashContains => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object), IrType::Str],
                result: IrType::I64,
            }),
            RuntimeCallTarget::PropertyHashFetchForWrite | RuntimeCallTarget::PropertyHashRead => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object), IrType::Str],
                result: IrType::Heap(IrHeapKind::Mixed),
            }),
            RuntimeCallTarget::AutoVivifyArray => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Array)],
                result: IrType::Heap(IrHeapKind::Array),
            }),
            RuntimeCallTarget::AutoVivifyHash => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Hash)],
                result: IrType::Heap(IrHeapKind::Hash),
            }),
            RuntimeCallTarget::ReferenceCellShareStorage => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::I64],
                result: IrType::I64,
            }),
            RuntimeCallTarget::HashEntryBindReference
            | RuntimeCallTarget::HashEntrySetReference => Some(RuntimeCallSignature::Polymorphic {
                min_operands: 3,
                max_operands: Some(3),
            }),
            RuntimeCallTarget::ArrayFetchForWrite
            | RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed
            | RuntimeCallTarget::PendingAppendFetchForWrite
            | RuntimeCallTarget::PendingAppendFetchForWriteAlreadyDiagnosed => Some(RuntimeCallSignature::Polymorphic {
                min_operands: 2,
                max_operands: Some(2),
            }),
            RuntimeCallTarget::StringWriteOffset => Some(RuntimeCallSignature::Polymorphic {
                min_operands: 1, max_operands: Some(1),
            }),
            RuntimeCallTarget::WriteDiagnostic => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Str], result: IrType::Void,
            }),
            RuntimeCallTarget::MixedArrayCellHasLiveOwner
            | RuntimeCallTarget::MixedCellHasOtherOwner => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Mixed)], result: IrType::I64,
            }),
            RuntimeCallTarget::ObjectCellHasOtherOwner => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Object)], result: IrType::I64,
            }),
            RuntimeCallTarget::MixedCellPromoteToHash(_)
            | RuntimeCallTarget::MixedCellPromoteAttachedToHash(_)
            | RuntimeCallTarget::ArrayUnpackToHash => {
                Some(RuntimeCallSignature::Fixed {
                    parameters: &[IrType::Heap(IrHeapKind::Mixed)],
                    result: IrType::Heap(IrHeapKind::Hash),
                })
            }
            RuntimeCallTarget::MixedCellClone
            | RuntimeCallTarget::MixedCellResolveForWrite
            | RuntimeCallTarget::MixedCellCopyForWrite
            | RuntimeCallTarget::MixedBitNot => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Mixed)],
                result: IrType::Heap(IrHeapKind::Mixed),
            }),
            RuntimeCallTarget::MixedBitwise(_) => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Mixed), IrType::Heap(IrHeapKind::Mixed)],
                result: IrType::Heap(IrHeapKind::Mixed),
            }),
            RuntimeCallTarget::StringBitwise(_) => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Str, IrType::Str],
                result: IrType::Str,
            }),
            RuntimeCallTarget::StringBitNot => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Str],
                result: IrType::Str,
            }),
            RuntimeCallTarget::ExceptionGuardOwned => Some(RuntimeCallSignature::Polymorphic {
                min_operands: 2,
                max_operands: Some(2),
            }),
            RuntimeCallTarget::ExceptionUnguardOwned => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::I64],
                result: IrType::Void,
            }),
            RuntimeCallTarget::ExceptionUpdateArrayGuard => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Array), IrType::I64],
                result: IrType::Void,
            }),
            RuntimeCallTarget::ExceptionUpdateHashGuard => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Heap(IrHeapKind::Hash), IrType::I64],
                result: IrType::Void,
            }),
            RuntimeCallTarget::CallArgumentValidateUnpack
            | RuntimeCallTarget::CallArgumentCollectPositionals
            | RuntimeCallTarget::CallArgumentCollectNamed => {
                Some(RuntimeCallSignature::Fixed {
                    parameters: &[
                        IrType::Heap(IrHeapKind::Hash),
                        IrType::Heap(IrHeapKind::Mixed),
                    ],
                    result: IrType::Void,
                })
            }
            RuntimeCallTarget::UnaryString(_) => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Str],
                result: IrType::Str,
            }),
            RuntimeCallTarget::StringOffsetSet => Some(RuntimeCallSignature::Fixed {
                parameters: &[IrType::Str, IrType::I64, IrType::Str],
                result: IrType::Str,
            }),
            RuntimeCallTarget::Pcntl(target) => Some(target.signature()),
            RuntimeCallTarget::PositionalImplode => Some(RuntimeCallSignature::Polymorphic {
                min_operands: 1, max_operands: Some(1),
            }),
            RuntimeCallTarget::Function(target) => {
                target.descriptor().logical_signature
            }
            RuntimeCallTarget::ProfiledFunction { target, arguments, .. } => {
                match arguments {
                    RuntimeArgumentLayout::Values => target.descriptor().logical_signature,
                    RuntimeArgumentLayout::IndexedArray if target.uses_mbstring_runtime() =>
                        Some(RuntimeCallSignature::Polymorphic { min_operands: 1, max_operands: Some(1) }),
                    RuntimeArgumentLayout::IndexedArray => None,
                }
            }
        }
    }

    /// Returns the stable backend-neutral spelling used by textual EIR.
    pub fn as_eir(self) -> &'static str {
        match self {
            RuntimeCallTarget::ReferenceCellMutationLayout => "reference.mutation_layout",
            RuntimeCallTarget::ReferencePropertyCoerce { .. } => "reference.property_coerce",
            RuntimeCallTarget::CallableParameterIsByRef => "callable.parameter_is_by_ref",
            RuntimeCallTarget::SplStorageHasAttachedWriteFetch => "object.spl_has_attached_write_fetch",
            RuntimeCallTarget::PhpextObjectRelease => "phpext.object_release",
            RuntimeCallTarget::PhpextPublishObjectRoots => "phpext.publish_object_roots",
            RuntimeCallTarget::PhpextCollectObjectCycles => "phpext.collect_object_cycles",
            RuntimeCallTarget::WeakObjectId => "object.weak_identity",
            RuntimeCallTarget::WeakReferenceCreate => "object.weak_reference_create",
            RuntimeCallTarget::WeakReferenceGet => "object.weak_reference_get",
            RuntimeCallTarget::DirectoryRead => "object.directory_read",
            RuntimeCallTarget::DirectoryRewind => "object.directory_rewind",
            RuntimeCallTarget::DirectoryClose => "object.directory_close",
            RuntimeCallTarget::DirectoryClassName => "object.directory_class_name",
            RuntimeCallTarget::DirectoryRefuseNew => "object.directory_refuse_new",
            RuntimeCallTarget::ExecutablePath => "process.executable_path",
            RuntimeCallTarget::ThrowableInitialize => "object.throwable_initialize",
            RuntimeCallTarget::ThrowableToString => "object.throwable_to_string",
            RuntimeCallTarget::ExceptionChain => "object.exception_chain",
            RuntimeCallTarget::ExceptionFinallyChain => "object.exception_finally_chain",
            RuntimeCallTarget::ExceptionDiscard => "object.exception_discard",
            RuntimeCallTarget::ExceptionCatchHostReplacement => {
                "object.exception_catch_host_replacement"
            }
            RuntimeCallTarget::ArrayFetchForWrite => "array.fetch_for_write",
            RuntimeCallTarget::PropertyHashFetchForWrite => "object.property_hash_fetch_for_write",
            RuntimeCallTarget::PropertyHashContains => "object.property_hash_contains",
            RuntimeCallTarget::PropertyHashRead => "object.property_hash_read",
            RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed => "array.fetch_for_write_already_diagnosed",
            RuntimeCallTarget::PendingAppendFetchForWrite => "array.pending_append_fetch_for_write",
            RuntimeCallTarget::PendingAppendFetchForWriteAlreadyDiagnosed => {
                "array.pending_append_fetch_for_write_already_diagnosed"
            }
            RuntimeCallTarget::AutoVivifyArray => "array.auto_vivify",
            RuntimeCallTarget::AutoVivifyHash => "hash.auto_vivify",
            RuntimeCallTarget::HashEntryBindReference => "array.hash_entry_bind_reference",
            RuntimeCallTarget::ReferenceCellShareStorage => "reference.cell_share_storage",
            RuntimeCallTarget::HashEntrySetReference => "array.hash_entry_set_reference",
            RuntimeCallTarget::StringWriteOffset => "string.write_offset",
            RuntimeCallTarget::MixedCellResolveForWrite => "array.mixed_cell_resolve_for_write",
            RuntimeCallTarget::MixedCellCopyForWrite => "array.mixed_cell_copy_for_write",
            RuntimeCallTarget::MixedArrayCellHasLiveOwner => "array.mixed_cell_has_live_owner",
            RuntimeCallTarget::WriteDiagnostic => "diagnostic.write",
            RuntimeCallTarget::MixedCellHasOtherOwner => "mixed.has_other_owner",
            RuntimeCallTarget::ObjectCellHasOtherOwner => "object.has_other_owner",
            RuntimeCallTarget::ArrayUnpackToHash => "array.unpack_to_hash",
            RuntimeCallTarget::MixedCellPromoteToHash(ArrayKeySort::Ascending) => {
                "array.mixed_cell_promote_to_hash_ksort"
            }
            RuntimeCallTarget::MixedCellPromoteToHash(ArrayKeySort::Descending) => {
                "array.mixed_cell_promote_to_hash"
            }
            RuntimeCallTarget::MixedCellPromoteAttachedToHash(ArrayKeySort::Ascending) => {
                "array.mixed_cell_promote_attached_to_hash_ksort"
            }
            RuntimeCallTarget::MixedCellPromoteAttachedToHash(ArrayKeySort::Descending) => {
                "array.mixed_cell_promote_attached_to_hash"
            }
            RuntimeCallTarget::MixedCellClone => "array.mixed_cell_clone",
            RuntimeCallTarget::MixedBitNot => "mixed.bit_not",
            RuntimeCallTarget::MixedBitwise(BitwiseOperator::And) => "mixed.bit_and",
            RuntimeCallTarget::MixedBitwise(BitwiseOperator::Or) => "mixed.bit_or",
            RuntimeCallTarget::MixedBitwise(BitwiseOperator::Xor) => "mixed.bit_xor",
            RuntimeCallTarget::StringBitwise(BitwiseOperator::And) => "string.bit_and",
            RuntimeCallTarget::StringBitwise(BitwiseOperator::Or) => "string.bit_or",
            RuntimeCallTarget::StringBitwise(BitwiseOperator::Xor) => "string.bit_xor",
            RuntimeCallTarget::StringBitNot => "string.bit_not",
            RuntimeCallTarget::ExceptionGuardOwned => "exception.guard_owned",
            RuntimeCallTarget::ExceptionUnguardOwned => "exception.unguard_owned",
            RuntimeCallTarget::ExceptionUpdateArrayGuard => "exception.update_array_guard",
            RuntimeCallTarget::ExceptionUpdateHashGuard => "exception.update_hash_guard",
            RuntimeCallTarget::CallArgumentValidateUnpack => "call_argument.validate_unpack",
            RuntimeCallTarget::CallArgumentCollectPositionals => {
                "call_argument.collect_positionals"
            }
            RuntimeCallTarget::CallArgumentCollectNamed => "call_argument.collect_named",
            RuntimeCallTarget::UnaryString(runtime) => runtime.as_eir(),
            RuntimeCallTarget::StringOffsetSet => "string.offset_set",
            RuntimeCallTarget::Pcntl(target) => target.as_eir(),
            RuntimeCallTarget::PositionalImplode => "implode.positional",
            RuntimeCallTarget::Function(target) => target.as_eir(),
            RuntimeCallTarget::ProfiledFunction { target, .. } => target.as_eir(),
        }
    }
}

/// Runtime implementations for PHP string transforms with a `Str -> Str` signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryStringRuntime {
    AddSlashes,
    Base64Encode,
    BinToHex,
    HexToBin,
    HtmlEntityDecode,
    NlToBr,
    QuoteMeta,
    QuotedPrintableEncode,
    RawUrlDecode,
    RawUrlEncode,
    StripSlashes,
    StrRot13,
    StrReverse,
    StrToLower,
    StrToUpper,
    UrlDecode,
    UrlEncode,
    Utf8Encode,
    Utf8Decode,
    StripCSlashes,
    QuotedPrintableDecode,
    ConvertUuencode,
    Soundex,
}

impl UnaryStringRuntime {
    /// Returns the stable backend-neutral spelling used by textual EIR and diagnostics.
    pub fn as_eir(self) -> &'static str {
        match self {
            UnaryStringRuntime::AddSlashes => "string.add_slashes",
            UnaryStringRuntime::Base64Encode => "string.base64_encode",
            UnaryStringRuntime::BinToHex => "string.bin_to_hex",
            UnaryStringRuntime::HexToBin => "string.hex_to_bin",
            UnaryStringRuntime::HtmlEntityDecode => "string.html_entity_decode",
            UnaryStringRuntime::NlToBr => "string.nl_to_br",
            UnaryStringRuntime::QuoteMeta => "string.quote_meta",
            UnaryStringRuntime::QuotedPrintableEncode => "string.quoted_printable_encode",
            UnaryStringRuntime::RawUrlDecode => "string.raw_url_decode",
            UnaryStringRuntime::RawUrlEncode => "string.raw_url_encode",
            UnaryStringRuntime::StripSlashes => "string.strip_slashes",
            UnaryStringRuntime::StrRot13 => "string.rot13",
            UnaryStringRuntime::StrReverse => "string.reverse",
            UnaryStringRuntime::StrToLower => "string.to_lower",
            UnaryStringRuntime::StrToUpper => "string.to_upper",
            UnaryStringRuntime::UrlDecode => "string.url_decode",
            UnaryStringRuntime::UrlEncode => "string.url_encode",
            UnaryStringRuntime::Utf8Encode => "string.utf8_encode",
            UnaryStringRuntime::Utf8Decode => "string.utf8_decode",
            UnaryStringRuntime::StripCSlashes => "string.strip_c_slashes",
            UnaryStringRuntime::QuotedPrintableDecode => "string.quoted_printable_decode",
            UnaryStringRuntime::ConvertUuencode => "string.convert_uuencode",
            UnaryStringRuntime::Soundex => "string.soundex",
        }
    }

    /// Whether the helper hands back an owned heap string rather than a view into the concat
    /// scratch buffer.
    ///
    /// The ASCII case transforms persist their result before returning (see
    /// `codegen_support::runtime::strings::ascii_case`); every other transform here answers in
    /// scratch. A caller that copies the result to keep it would leak an owned one, which is what
    /// the callable invoker did for `array_map(strtoupper(...), $a)` — one string per element.
    pub const fn returns_owned_string(self) -> bool {
        matches!(self, UnaryStringRuntime::StrToLower | UnaryStringRuntime::StrToUpper)
    }
}
