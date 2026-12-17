//! Purpose:
//! Defines EIR instructions, opcodes, immediates, and instruction identifiers.
//!
//! Called from:
//! - `crate::ir::builder`, `crate::ir::validator`, `crate::ir::print`, and
//!   future lowering/codegen passes.
//!
//! Key details:
//! - Each opcode exposes a conservative default effect set. Call-like opcodes
//!   may be refined by builders once semantic metadata is available.

use std::fmt;

use crate::ir::effects::Effects;
use crate::ir::function::{FunctionId, LocalSlotId};
use crate::ir::module::DataId;
use crate::ir::runtime_call::RuntimeCallTarget;
use crate::ir::runtime_fn::RuntimeFnId;
use crate::ir::types::{IrHeapKind, IrType};
use crate::ir::value::{Ownership, ValueId};
use crate::span::Span;
use crate::types::PhpType;

/// Function-local identifier for an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InstId(u32);

impl InstId {
    /// Creates an instruction identifier from its raw zero-based table index.
    pub fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the raw zero-based table index represented by this identifier.
    pub fn as_raw(self) -> u32 {
        self.0
    }
}

/// Instruction payload stored in a function-level instruction table.
#[derive(Debug, Clone)]
pub struct Instruction {
    pub op: Op,
    pub operands: crate::ir::Operands,
    pub immediate: Option<Immediate>,
    pub result: Option<ValueId>,
    pub result_type: IrType,
    pub result_php_type: crate::ir::TypeRef,
    pub result_ownership: Ownership,
    pub effects: Effects,
    pub span: Option<Span>,
    /// Optimization-pass provenance: set when a pass rewrote this instruction
    /// (const-fold) or moved it (LICM), so source maps can explain assembly
    /// that no longer matches the source shape. `None` for instructions
    /// lowered directly from the AST. A one-byte enum rather than a string:
    /// `Instruction` sits in the recursive lowering paths' stack frames, and
    /// growing it measurably shrinks the headroom before test threads overflow.
    pub origin: Option<PassOrigin>,
}

// `Instruction` is passed by value through recursive AST-to-EIR lowering. Keep this assertion in
// production builds so ordinary `cargo check --lib` catches metadata changes that would exhaust
// the smaller stacks used by test threads on linux-aarch64.
const _: () = assert!(std::mem::size_of::<Instruction>() <= 80);

/// Optimization pass recorded as an instruction's provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOrigin {
    ArrayFillLoop,
    ArrayGetBounds,
    ArraySumLoop,
    SqrtSumLoop,
    JsonDecodeCountHoist,
    BufferAccess,
    ConstFold,
    CountHoist,
    ConcatResetHoist,
    IntegerRange,
    Licm,
    LoopOptimize,
    /// The null store of an `unset($local)` whose slot may hold a reference cell at run time.
    UnsetStore,
    /// The property read a compound assignment makes of its own target: php throws for a
    /// non-object receiver before reading, so this read must not warn about the receiver.
    CompoundSelfRead,
    /// A `release_local_slot` that a consuming local store emits for a slot whose final frame
    /// storage may turn out boxed: kept only when the slot ends up `Mixed` or a union, erased
    /// otherwise because a raw slot's owner moved into the consuming operation.
    MixedStorageRelease,
}

/// One statically inlined include's synthetic PHP frame.
///
/// The compiler expands a resolved `require_once`/`include_once` body inline, so PHP's own
/// `require_once('<path>')` frame disappears from `debug_backtrace()` and Throwable traces.
/// `Op::IncludeFrameEnter`/`Exit` republish that frame on the activation chain around the body.
#[derive(Debug, Clone, PartialEq)]
pub struct IncludeFrameImmediate {
    /// Frozen physical source identity of the included file (the frame's `args[0]`).
    pub source: crate::ir::SourceId,
    /// `require_once` when true, `include_once` when false.
    pub required: bool,
    /// Per-function frame slot holding this site's 48-byte activation record.
    pub slot: u32,
}

/// Declaration identity carried by `Immediate::ClassLikeActivation`.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassLikeActivationImmediate {
    pub source: crate::ir::SourceId,
    pub site: Span,
    pub kind: crate::parser::ast::ClassLikeKind,
    pub name: DataId,
    /// The event registers the activation cell but leaves it clear (see
    /// `StmtKind::ClassLikeActivate::starts_inactive`).
    pub starts_inactive: bool,
}

impl Immediate {
    /// Builds a class-like activation immediate.
    pub fn class_like_activation(
        source: crate::ir::SourceId,
        site: Span,
        kind: crate::parser::ast::ClassLikeKind,
        name: DataId,
    ) -> Self {
        Self::ClassLikeActivation(Box::new(ClassLikeActivationImmediate {
            source,
            site,
            kind,
            name,
            starts_inactive: false,
        }))
    }

    /// Marks a class-like activation immediate as registering its cell without raising it.
    pub fn starting_inactive(mut self) -> Self {
        if let Self::ClassLikeActivation(activation) = &mut self {
            activation.starts_inactive = true;
        }
        self
    }
}

/// PHP boundary whose nominal object contract is enforced by a runtime class check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NominalObjectBoundary {
    /// A value crossing a declared parameter boundary.
    Parameter,
    /// A value crossing a declared property-storage boundary.
    Property,
    /// A value crossing a declared return boundary.
    Return,
}

impl PassOrigin {
    /// Returns the lower-case spelling used by source maps and the EIR printer.
    pub fn name(self) -> &'static str {
        match self {
            PassOrigin::ArrayFillLoop => "array_fill_loop",
            PassOrigin::ArrayGetBounds => "array_get_bounds",
            PassOrigin::ArraySumLoop => "array_sum_loop",
            PassOrigin::SqrtSumLoop => "sqrt_sum_loop",
            PassOrigin::JsonDecodeCountHoist => "json_decode_count_hoist",
            PassOrigin::BufferAccess => "buffer_access",
            PassOrigin::ConstFold => "const_fold",
            PassOrigin::CountHoist => "count_hoist",
            PassOrigin::ConcatResetHoist => "concat_reset_hoist",
            PassOrigin::IntegerRange => "integer_range",
            PassOrigin::Licm => "licm",
            PassOrigin::LoopOptimize => "loop_optimize",
            PassOrigin::UnsetStore => "unset_store",
            PassOrigin::CompoundSelfRead => "compound_self_read",
            PassOrigin::MixedStorageRelease => "mixed_storage_release",
        }
    }
}

impl Instruction {
    /// Creates a new instruction payload with all semantic metadata attached.
    pub fn new(
        op: Op,
        operands: impl Into<crate::ir::Operands>,
        immediate: Option<Immediate>,
        result: Option<ValueId>,
        result_type: IrType,
        result_php_type: PhpType,
        result_ownership: Ownership,
        effects: Effects,
        span: Option<Span>,
    ) -> Self {
        Self {
            op,
            operands: operands.into(),
            immediate,
            result,
            result_type,
            result_php_type: result_php_type.into(),
            result_ownership,
            effects,
            span,
            origin: None,
        }
    }

    /// Returns true when this instruction has no SSA result value.
    pub fn is_void(&self) -> bool {
        self.result.is_none() || self.result_type.is_void()
    }

    /// Returns whether this instruction writes a FRESH transient string: new bytes in concat
    /// scratch or, once the scratch is full, a new heap block stamped `CONCAT_TEMP_HEAP_KIND`.
    ///
    /// Only these results can be claimed with `EnsureOwned`. The other values whose release is a
    /// no-op ([`Self::string_release_is_noop`]) include borrowed views: `substr($s, 0)`,
    /// `ltrim($s)` with nothing to trim and `$s[0]` answer with a pointer into a live string, and
    /// claiming one would hand the caller a release of storage another owner still holds.
    pub fn creates_transient_string(&self) -> bool {
        matches!(
            self.op,
            Op::StrConcat
                | Op::StrInterpolate
                | Op::IToStr
                | Op::FToStr
                | Op::BoolToStr
                | Op::ResourceToStr
        )
    }

    /// Returns whether ordinary string cleanup must skip this producer.
    ///
    /// Scratch values and borrowed views do not carry an owned string reference here. Producers
    /// recognized by [`Self::creates_transient_string`] need a separate conditional release:
    /// the backend frees their heap block only while its kind is still `CONCAT_TEMP_HEAP_KIND`.
    /// If persistence has adopted the block, its owned-string reference belongs to the consumer;
    /// scratch storage and these already adopted results stay untouched by producer cleanup.
    /// Runtime calls skip ordinary release unless their result is fresh or independently owned.
    pub fn string_release_is_noop(&self) -> bool {
        if self.op == Op::RuntimeCall {
            let result_is_releasable = match self.immediate {
                Some(Immediate::RuntimeCall(
                    RuntimeCallTarget::ArrayFetchForWrite
                    | RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed
                    | RuntimeCallTarget::PendingAppendFetchForWrite
                    | RuntimeCallTarget::PendingAppendFetchForWriteAlreadyDiagnosed,
                )) => false,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(target)))
                | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                    target,
                    ..
                })) => {
                    matches!(
                        target.result_ownership(),
                        crate::builtins::semantics::BuiltinResultOwnership::Fresh
                            | crate::builtins::semantics::BuiltinResultOwnership::Independent
                    ) || matches!(target, RuntimeFnId::GetClass | RuntimeFnId::GetParentClass)
                }
                // `implode($array)` persists its join (`emit_owned_implode`) exactly like the
                // two-operand `RuntimeFnId` form, so its string is an owner to release: skipping it
                // leaked one block per `"q" . implode($a)`.
                Some(Immediate::RuntimeCall(
                    RuntimeCallTarget::UnaryString(_)
                    | RuntimeCallTarget::StringOffsetSet
                    | RuntimeCallTarget::PositionalImplode,
                )) => true,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::ExecutablePath)) => true,
                // An included file's `return` value is an owned string, not scratch.
                Some(Immediate::RuntimeCall(RuntimeCallTarget::DynamicInclude { .. })) => true,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Pcntl(target))) => matches!(
                    target.result_ownership(),
                    crate::builtins::semantics::BuiltinResultOwnership::Fresh
                ),
                _ => false,
            };
            // Class-name lookups return static metadata or an owned eval string, never
            // concat scratch. Validated release ignores metadata and retires detached copies.
            // An Independent string lives in concat scratch while it fits and in an owned
            // heap block past 64 KiB (`__rt_concat_reserve`); `acquire` duplicates both, so
            // the original must still be released or every large result leaks. The heap
            // block is never the `.` operator's takeover kind, and scratch is skipped.
            return !result_is_releasable;
        }
        // MixedCastString detaches an owned buffer for string-tagged inputs. Its
        // other tags return scratch or literals, both ignored by validated release.
        matches!(
            self.op,
            Op::IToStr
                | Op::FToStr
                | Op::BoolToStr
                | Op::ResourceToStr
                | Op::StrConcat
                | Op::StrBitAnd
                | Op::StrBitOr
                | Op::StrBitXor
                | Op::StrSetOffset
                // Not `StrCharAt`: `$s[$i]` is a Borrowed view of one byte of `$s`; the `StrPersist` copy
                // that stabilizes it is the owned value, and its release must run.
                | Op::StrInterpolate
        )
    }
}

/// Literal or metadata operand attached to an opcode.
#[derive(Debug, Clone, PartialEq)]
pub enum Immediate {
    I64(i64),
    F64(f64),
    Bool(bool),
    /// Reports PHP's array-key diagnostic while converting a float to an integer key.
    FloatKeyDiagnostic,
    /// Converts a string offset with runtime cast diagnostics for boxed values.
    StringOffsetCast,
    /// Marks a `StrToI`/`StrToF` that converts an ARITHMETIC operand (`%`), not a cast: a
    /// leading-numeric string (`"9a"`) reports php's `A non-numeric value encountered` warning.
    ArithmeticOperand,
    /// Marks a `DynamicPropSet` whose declared untyped slot `unset()` emptied: the class's
    /// `__set` takes the write instead of the slot.
    MagicSetUnsetSlot,
    /// A `PropInitialized` that answers "is this slot NOT in the explicitly-unset state": the
    /// slot holds a value, or it was never initialized (a typed property no constructor set yet).
    /// php sends a write or read of an `unset()` property to `__set`/`__get` and of a never
    /// initialized typed one to the ordinary path. Carries the property name.
    PropNotUnset(DataId),
    /// `ArithmeticOperand` plus the `TypeError` message php raises when the string has no numeric
    /// prefix at all (`Unsupported operand types: string % int`), built at lowering from the
    /// operands' static types.
    ArithmeticOperandChecked(DataId),
    /// Binds an already validated float-shaped runtime argument to int with precision diagnostics.
    ImplicitIntCast,
    /// Converts a float to int the way php's weak mode does at a declared `int` slot: an integral
    /// value silently, a fractional one with the "loses precision" deprecation, and NaN, the
    /// infinities or an out-of-range value with a `TypeError`.
    WeakFloatToInt,
    /// A `HashSet` whose receiver is a declared property read borrowed: the property's own
    /// reference is the one the write consumes, and codegen publishes into the slot.
    InPlacePropertyWrite,
    /// Marks an element op on a typed scalar packed local whose storage may already have been
    /// promoted to a hash at run time (heap kind 3). Codegen dispatches on the heap kind, and an
    /// `ArraySet` whose integer key would skip a slot (or is negative) promotes the array to a
    /// hash instead of zero-filling the gap, as PHP does.
    PromotableArray,
    /// Marks `DynamicObjectNewMixed` as `ReflectionClass::newInstance()` rather than
    /// `new $class`, so constructor refusals raise `ReflectionException` instead of `Error`.
    ReflectionConstruction,
    /// Marks `NormalizeCallable` on a value declared `callable`: a runtime name it resolves is
    /// limited to user functions, static methods and the builtin names written as literals at
    /// declared callables (`Module::declared_callable_names`).
    DeclaredCallableNames,
    /// Marks a callable-factory `NormalizeCallable` (`Closure::fromCallable()`, or the dynamic
    /// factory when `true`) whose source is a value declared `callable`: its runtime names are
    /// limited exactly like `DeclaredCallableNames`, so the conversion and `$callable()` agree.
    DeclaredCallableFactory(bool),
    Data(DataId),
    /// The declared `int` a checked integer result binds to: `Op::TypedLocalCheckedToInt` and
    /// the `IChecked*ToInt` producer a declared return or typed local was fused into.
    IntBoundary(IntBoundary),
    /// Frozen physical-source identity, separate from the literal pool.
    Source(crate::ir::SourceId),
    /// Synthetic include frame republished around a statically inlined include body.
    IncludeFrame(Box<IncludeFrameImmediate>),
    /// A physical declaration site, not proof of an active PHP symbol binding. Boxed, like
    /// `UnresolvedSource`, to keep `Instruction` within its size budget.
    ClassLikeActivation(Box<ClassLikeActivationImmediate>),
    /// Diagnostic-only lowering recovery; validation rejects this before codegen.
    UnresolvedSource(Box<std::path::PathBuf>),
    /// Named object target plus the PHP boundary that requested its runtime guard.
    NominalObject {
        target: DataId,
        boundary: NominalObjectBoundary,
    },
    /// Data-pool reference carrying the strict-PHP profile of its physical call site.
    ProfiledData {
        /// Referenced string or name data.
        data: DataId,
        /// Whether strict PHP is effective at this call site.
        strict_php: bool,
    },
    LocalSlot(LocalSlotId),
    LocalSlotPair {
        first: LocalSlotId,
        second: LocalSlotId,
    },
    /// A hidden property-reference cell plus its typed-reference diagnostic metadata.
    ///
    /// `first` is the promoted temporary, `second` its managed-cell owner, and
    /// `suffix_and_type` packs the 28-bit static diagnostic suffix below the four-bit
    /// acceptance code selected by the property's declared type. The packing keeps this
    /// immediate at three words so `Instruction` stays within its stack budget.
    PropertyRefCell {
        first: LocalSlotId,
        second: LocalSlotId,
        suffix_and_type: u32,
    },
    GlobalName(DataId),
    FunctionRef(FunctionId),
    BuiltinRef(BuiltinId),
    RuntimeRef(RuntimeId),
    RuntimeCall(RuntimeCallTarget),
    ExternRef(u32),
    ClassRef(u32),
    /// Explicit visibility scope for closure binding; `None` removes class scope.
    ClosureBindScope(Option<u32>),
    /// The third operand supplies an object scope, with an optional declared base class.
    ClosureBindObjectScope(Option<u32>),
    EnumCaseRef {
        enum_id: u32,
        case_id: u32,
    },
    MethodRef {
        class: u32,
        method: u32,
    },
    /// A physical class-id/property-index pair used by synthetic allocation initializers.
    PropertyRef {
        class: u32,
        property: u32,
    },
    /// A physical class-id/property-index pair used by statically resolved ReflectionProperty
    /// value access. This bypasses PHP caller visibility but still requires a compatible concrete
    /// receiver in the backend.
    ReflectionPropertyRef {
        class: u32,
        property: u32,
    },
    FieldRef {
        layout: u32,
        field: u32,
    },
    FunctionVariantRef {
        group: u32,
        variant: u32,
    },
    HeapKind(IrHeapKind),
    MixedTag(u8),
    TypePredicate(PhpTypePredicate),
    MixedNumericOp(MixedNumericOp),
    /// Ordered add/sub/mul operations in an unboxed checked numeric chain.
    CheckedNumericChain(Box<CheckedNumericChainImmediate>),
    CmpPredicate(CmpPredicate),
    CastTarget(IrType),
    TypeName(DataId),
    /// Declared parameter type plus the PHP strictness of the call site.
    ParameterType {
        name: DataId,
        strict_types: bool,
    },
    Capacity(u32),
    WidthBytes(u8),
    /// Selects php's read-vs-probe fetch semantics for one runtime-name property read.
    ///
    /// Carried by `Op::DynamicPropGet`. Absent means `PropertyFetchMode::Read`, which is the
    /// raising, warning variant, so an emitter that forgets the immediate cannot silently turn a
    /// value read into a silent probe.
    PropertyFetchMode(PropertyFetchMode),
    /// Compact metadata for `Op::IterStart`.
    IterStart(IterStartMetadata),
}

impl Immediate {
    /// Builds the packed immediate for a typed-property reference promotion.
    pub fn property_ref_cell(
        first: LocalSlotId,
        second: LocalSlotId,
        suffix: DataId,
        type_code: u8,
    ) -> Self {
        debug_assert!(type_code < 16, "typed-property acceptance code must fit four bits");
        debug_assert!(suffix.as_raw() < (1 << 28), "property diagnostic data id exceeds 28 bits");
        Immediate::PropertyRefCell {
            first,
            second,
            suffix_and_type: suffix.as_raw() | (u32::from(type_code) << 28),
        }
    }

    /// Returns the slot pair, diagnostic suffix and acceptance code of a property promotion.
    pub(crate) fn property_ref_cell_parts(
        &self,
    ) -> Option<(LocalSlotId, LocalSlotId, DataId, u8)> {
        let Immediate::PropertyRefCell {
            first,
            second,
            suffix_and_type,
        } = self
        else {
            return None;
        };
        Some((
            *first,
            *second,
            DataId::from_raw(*suffix_and_type & ((1 << 28) - 1)),
            (*suffix_and_type >> 28) as u8,
        ))
    }
}

/// Value-semantic metadata for `Op::IterStart`.
/// Value-semantic metadata for `Op::IterStart`.
///
/// `state` is the addressable local that owns the iterator's cursor and private relocation
/// anchors. Cleanup names this slot directly instead of retaining an SSA value across exits.
///
/// `owner` is the OwnedTemp Mixed slot that holds a successful
/// `IteratorAggregate::getIterator()` result for the iterator lifetime. The iterator source word
/// then borrows that payload. `None` means this start cannot produce such a result (arrays, direct
/// `Iterator`, generators).
///
/// `origin` is the local slot the by-reference source was promoted into, and it is only set for a
/// simple-variable by-reference foreach. Growth and copy-on-write inside the loop body republish
/// the replacement table into that slot, so `IterNext` reloads the live table from the origin
/// instead of trusting the pointer captured at `IterStart`. `None` means the iterator must keep
/// using its own captured source word, which is the case for by-value loops and for
/// element/property sources.
///
/// The optional slots use `u32::MAX` as their absent sentinel. A real function cannot contain that
/// slot because local tables are indexed in memory, so the encoding retains all realizable EIR
/// while keeping this payload at 12 bytes. In particular, adding `origin` does not grow
/// `Immediate` or the stack-sensitive `Instruction` type.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct IterStartMetadata {
    owner: PackedOptionalLocalSlot,
    origin: PackedOptionalLocalSlot,
    state_and_by_ref: PackedIteratorState,
}

impl IterStartMetadata {
    /// Creates iterator-start metadata from its semantic fields.
    pub fn new(
        state: LocalSlotId,
        by_ref: bool,
        owner: Option<LocalSlotId>,
        origin: Option<LocalSlotId>,
    ) -> Self {
        Self {
            owner: PackedOptionalLocalSlot::new(owner),
            origin: PackedOptionalLocalSlot::new(origin),
            state_and_by_ref: PackedIteratorState::new(state, by_ref),
        }
    }

    /// Returns the addressable iterator-state slot.
    pub fn state(self) -> LocalSlotId {
        self.state_and_by_ref.state()
    }

    /// Returns whether the foreach binds each value by reference.
    pub fn is_by_ref(self) -> bool {
        self.state_and_by_ref.is_by_ref()
    }

    /// Returns the optional Mixed slot owning a `getIterator()` result.
    pub fn owner(self) -> Option<LocalSlotId> {
        self.owner.get()
    }

    /// Returns the optional local that republishes a relocated by-reference source container.
    pub fn origin(self) -> Option<LocalSlotId> {
        self.origin.get()
    }

    /// Iterates the mandatory state slot followed by optional owner and origin slots.
    pub fn local_slots(self) -> impl Iterator<Item = LocalSlotId> {
        [Some(self.state()), self.owner(), self.origin()]
            .into_iter()
            .flatten()
    }

    /// Replaces the optional Mixed owner slot.
    pub fn set_owner(&mut self, owner: Option<LocalSlotId>) {
        self.owner = PackedOptionalLocalSlot::new(owner);
    }

    /// Replaces the optional relocated-container origin slot.
    pub fn set_origin(&mut self, origin: Option<LocalSlotId>) {
        self.origin = PackedOptionalLocalSlot::new(origin);
    }

    /// Replaces the addressable iterator-state slot without changing reference mode.
    pub fn set_state(&mut self, state: LocalSlotId) {
        self.state_and_by_ref = PackedIteratorState::new(state, self.is_by_ref());
    }
}

impl fmt::Debug for IterStartMetadata {
    /// Formats iterator-start metadata with its unpacked state and reference mode.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IterStartMetadata")
            .field("state", &self.state())
            .field("by_ref", &self.is_by_ref())
            .field("owner", &self.owner())
            .field("origin", &self.origin())
            .finish()
    }
}

/// Iterator-state slot packed with the by-reference flag in its high bit.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PackedIteratorState(u32);

impl PackedIteratorState {
    const BY_REF: u32 = 1 << 31;
    const SLOT_MASK: u32 = !Self::BY_REF;

    /// Packs an iterator-state slot with its by-reference flag, rejecting reserved high bits.
    fn new(state: LocalSlotId, by_ref: bool) -> Self {
        let raw = state.as_raw();
        assert_eq!(
            raw & Self::BY_REF,
            0,
            "iterator-state local slot exceeds the compact metadata range",
        );
        Self(raw | if by_ref { Self::BY_REF } else { 0 })
    }

    /// Extracts the iterator-state local slot without the packed reference flag.
    fn state(self) -> LocalSlotId {
        LocalSlotId::from_raw(self.0 & Self::SLOT_MASK)
    }

    /// Reports the reference-iteration flag stored in compact iterator metadata.
    fn is_by_ref(self) -> bool {
        self.0 & Self::BY_REF != 0
    }
}

/// Optional local-slot encoding that does not carry `Option`'s extra discriminant word.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PackedOptionalLocalSlot(u32);

impl PackedOptionalLocalSlot {
    const NONE: u32 = u32::MAX;

    /// Encodes an optional local slot while reserving the absent-slot sentinel.
    fn new(slot: Option<LocalSlotId>) -> Self {
        match slot {
            Some(slot) => {
                let raw = slot.as_raw();
                assert_ne!(raw, Self::NONE, "u32::MAX is reserved for an absent local slot");
                Self(raw)
            }
            None => Self(Self::NONE),
        }
    }

    /// Decodes an optional local slot, treating the reserved sentinel as absent.
    fn get(self) -> Option<LocalSlotId> {
        (self.0 != Self::NONE).then(|| LocalSlotId::from_raw(self.0))
    }
}

const _: () = assert!(std::mem::size_of::<IterStartMetadata>() <= 12);

/// How a value narrowed to a DECLARED `int` (a typed local, a declared return) binds a float
/// that checked add/sub/mul promoted on overflow, and the `TypeError` it throws otherwise.
///
/// Coercive mode binds like a coercive `int` parameter: a float inside `[-2^63, 2^63)` becomes
/// that integer (an overflowed add/sub/mul float is always integral, so no deprecation), any
/// other float throws. `strict` is `declare(strict_types=1)`, where every float throws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IntBoundary {
    /// The complete `TypeError` message. An unfused `TypedLocalCheckedToInt` may prefix it
    /// with [`RETURN_INT_RELEASE_ON_REFUSAL`]; a fused producer never does.
    pub message: DataId,
    /// Whether every float is refused (`declare(strict_types=1)`).
    pub strict: bool,
}

/// Heap-backed operation sequence carried by a fused checked numeric chain immediate.
///
/// `boundary` is set when the chain was sunk into a declared `int` (`Op::TypedLocalCheckedToInt`):
/// a strict boundary throws at the first overflow, because add, sub and mul keep a promoted
/// float a float; a coercive one finishes the chain in PHP float semantics and binds the result
/// like an `int` parameter. Without it the chain finishes in float semantics and casts the
/// result to `int`, as the explicit `(int)` it was sunk from does.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckedNumericChainImmediate {
    operations: Vec<MixedNumericOp>,
    boundary: Option<IntBoundary>,
}

impl CheckedNumericChainImmediate {
    /// Creates a compact immediate from its ordered left-associated operations.
    pub fn new(operations: Vec<MixedNumericOp>) -> Self {
        Self { operations, boundary: None }
    }

    /// Creates a chain whose result binds to the declared `int` described by `boundary`.
    pub fn bound(operations: Vec<MixedNumericOp>, boundary: IntBoundary) -> Self {
        Self { operations, boundary: Some(boundary) }
    }

    /// Returns the ordered operations evaluated by the fused chain.
    pub fn operations(&self) -> &[MixedNumericOp] {
        &self.operations
    }

    /// Returns the declared `int` the chain's result binds to, if it was sunk into one.
    pub fn boundary(&self) -> Option<IntBoundary> {
        self.boundary
    }
}

/// Direction and tie policy of one `Op::MixedMinMax` selection over its operands.
///
/// php-src selects in one of two modes. While every argument so far is an `int` or a `float`
/// (and no integer that a double cannot represent has met a float) it compares numbers
/// directly; the first other argument switches the rest of the call to the generic
/// `zend_compare`, which reports every unordered (`NAN`) comparison as "greater".
///
/// The pair rules are the two-argument forms, `a >= b ? a : b` for `max()` and
/// `a < b ? a : b` for `min()`: a two-argument `min()` returns its right operand on a tie,
/// and an unordered numeric pair returns the right operand. The fold rules cover three or
/// more arguments in one instruction: a later argument replaces the running result only on
/// a strict win, and an unordered numeric comparison keeps the earlier argument. In generic
/// mode an unordered comparison instead keeps the left operand of a two-argument `max()`
/// and replaces the running result of a longer `max()`; `min()` is the same in both modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i64)]
pub enum MinMaxRule {
    /// Two-argument `max()`: the left operand wins when `left >= right`.
    MaxPair = 0,
    /// `max()` of three or more operands: a later operand wins only when it is greater.
    MaxFold = 1,
    /// Two-argument `min()`: the left operand wins only when `left < right`.
    MinPair = 2,
    /// `min()` of three or more operands: a later operand wins only when it is smaller.
    MinFold = 3,
}

impl MinMaxRule {
    /// Decodes the `I64` immediate of an `Op::MixedMinMax` instruction.
    pub const fn from_immediate(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::MaxPair),
            1 => Some(Self::MaxFold),
            2 => Some(Self::MinPair),
            3 => Some(Self::MinFold),
            _ => None,
        }
    }

    /// Returns the `I64` immediate that encodes this rule.
    pub const fn immediate(self) -> i64 {
        self as i64
    }

    /// Returns true for the two-argument rules, false for the three-or-more-argument rules.
    pub const fn is_pair(self) -> bool {
        matches!(self, Self::MaxPair | Self::MinPair)
    }

    /// Returns true when an instruction with this rule may carry `operands` operands.
    pub const fn accepts_operand_count(self, operands: usize) -> bool {
        if self.is_pair() { operands == 2 } else { operands >= 3 }
    }

    /// Returns the rule of a `min()`/`max()` call with `operands` arguments.
    pub const fn for_call(want_max: bool, operands: usize) -> Self {
        match (want_max, operands == 2) {
            (true, true) => Self::MaxPair,
            (true, false) => Self::MaxFold,
            (false, true) => Self::MinPair,
            (false, false) => Self::MinFold,
        }
    }
}

/// Runtime arithmetic operation carried by `Op::MixedNumericBinop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MixedNumericOp {
    Add,
    Sub,
    Mul,
    Pow,
    /// php `/`: an exact quotient of integer operands stays `int`; a zero divisor raises.
    Div,
    BitAnd,
    BitOr,
    BitXor,
}

/// php's fetch mode for one object property access, php-src's `BP_VAR_R` vs `BP_VAR_IS`.
///
/// The two differ ONLY in how they answer a name the scope may not reach or has not created:
/// a value read raises `Cannot access private property D::$n` and warns `Undefined property`,
/// while `isset()`, `empty()` and the left operand of `??` / `??=` answer `null` in silence.
/// php never reports either diagnostic from a probe, so the mode has to travel with the read
/// rather than be re-derived by each consumer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PropertyFetchMode {
    /// An ordinary value read: refuse an inaccessible name, warn on an undefined one.
    Read,
    /// An unset container fetch: quiet declared slots, direct `__get`, and missing dynamic null slots.
    QuietRead,
    /// A silent existence probe: an inaccessible or undefined name answers `null`.
    Probe,
    /// The probe `isset()` makes: silent like `Probe`, and only the answer's nullness is used,
    /// so a class answering through magic is asked `__isset` alone, never `__get`, as php does.
    Isset,
    /// The probe `empty()` makes: like `Probe`, except that a class with `__get` but no
    /// `__isset` reports the name absent without calling `__get`, as php does. (`??` does call
    /// `__get` there.)
    Empty,
    /// The left operand of `??`: silent like `Probe`, but a class that declares `__get` is
    /// asked for the value (after `__isset`, when it declares one). `isset()` keeps `Probe`
    /// because php never calls `__get` there.
    Coalesce,
}

impl PropertyFetchMode {
    /// Returns the stable textual spelling used by the EIR printer.
    pub const fn as_eir(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::QuietRead => "quiet_read",
            Self::Probe => "probe",
            Self::Isset => "isset",
            Self::Empty => "empty",
            Self::Coalesce => "coalesce",
        }
    }

    /// Returns whether a class with `__get` but no `__isset` answers this probe as absent
    /// without calling `__get`: php's `isset()` and `empty()`, not `??`.
    pub const fn skips_get_without_isset(self) -> bool {
        matches!(self, Self::Isset | Self::Empty)
    }

    /// Selects a value getter and ordinary visibility checks instead of an isset guard.
    pub const fn uses_magic_get(self) -> bool {
        matches!(self, Self::Read | Self::QuietRead)
    }

    /// Returns whether missing and uninitialized slots use ordinary value-read diagnostics.
    pub const fn is_read(self) -> bool {
        matches!(self, Self::Read)
    }
}

/// PHP runtime type category tested by the backend-neutral `TypePredicate` opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhpTypePredicate {
    Array,
    Bool,
    /// `is_countable()`: an array, or an object whose class implements `Countable`.
    Countable,
    Float,
    Int,
    Iterable,
    Object,
    Resource,
    Scalar,
    String,
}

impl PhpTypePredicate {
    /// Returns the stable textual spelling used by the EIR printer.
    pub const fn as_eir(self) -> &'static str {
        match self {
            Self::Array => "array",
            Self::Bool => "bool",
            Self::Countable => "countable",
            Self::Float => "float",
            Self::Int => "int",
            Self::Iterable => "iterable",
            Self::Object => "object",
            Self::Resource => "resource",
            Self::Scalar => "scalar",
            Self::String => "string",
        }
    }
}

impl MixedNumericOp {
    /// Returns the lower-case textual spelling used by the EIR printer.
    pub fn as_eir(self) -> &'static str {
        match self {
            MixedNumericOp::Add => "add",
            MixedNumericOp::Sub => "sub",
            MixedNumericOp::Mul => "mul",
            MixedNumericOp::Pow => "pow",
            MixedNumericOp::Div => "div",
            MixedNumericOp::BitAnd => "bit_and",
            MixedNumericOp::BitOr => "bit_or",
            MixedNumericOp::BitXor => "bit_xor",
        }
    }
}

/// Comparison predicate for integer and floating-point compare opcodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CmpPredicate {
    Eq,
    Ne,
    Slt,
    Sle,
    Sgt,
    Sge,
    Olt,
    Ole,
    Ogt,
    Oge,
}

/// Stable identifier for a builtin entry in the future IR metadata table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BuiltinId(pub u32);

/// Stable identifier for a runtime helper entry in the future IR metadata table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RuntimeId(pub u32);

/// Typed selector for PHP cycle-collector control and status operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i64)]
pub enum GcControlOp {
    /// Runs the collector even when automatic collection is disabled.
    Collect = 0,
    /// Disables automatic collection safe points.
    Disable = 1,
    /// Enables automatic collection safe points.
    Enable = 2,
    /// Reads the automatic-collection enabled flag.
    Enabled = 3,
    /// Releases allocator caches and reports reclaimed bytes.
    MemCaches = 4,
    /// Reads whether the collector is currently running.
    Running = 5,
    /// Reads whether collector-triggered releases are protected.
    Protected = 6,
    /// Reads the number of productive collector runs.
    Runs = 7,
    /// Reads the cumulative number of collected graph nodes.
    Collected = 8,
    /// Reads the number of live cycle-collector candidate blocks.
    Roots = 9,
    /// Reads elapsed application time in seconds.
    ApplicationTime = 10,
    /// Reads cumulative collector time in seconds.
    CollectorTime = 11,
    /// Reads cumulative destructor time during collection in seconds.
    DestructorTime = 12,
    /// Reads cumulative graph-free time in seconds.
    FreeTime = 13,
}

impl GcControlOp {
    /// Returns the stable integer stored in the EIR immediate.
    pub const fn as_i64(self) -> i64 {
        self as i64
    }

    /// Decodes a validated EIR immediate into its typed GC operation.
    pub const fn from_i64(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::Collect),
            1 => Some(Self::Disable),
            2 => Some(Self::Enable),
            3 => Some(Self::Enabled),
            4 => Some(Self::MemCaches),
            5 => Some(Self::Running),
            6 => Some(Self::Protected),
            7 => Some(Self::Runs),
            8 => Some(Self::Collected),
            9 => Some(Self::Roots),
            10 => Some(Self::ApplicationTime),
            11 => Some(Self::CollectorTime),
            12 => Some(Self::DestructorTime),
            13 => Some(Self::FreeTime),
            _ => None,
        }
    }

    /// Returns the precise conservative effects of this collector operation.
    pub const fn effects(self) -> Effects {
        use Effects as E;
        match self {
            // Destructors are arbitrary PHP callbacks. In particular, omitting MAY_THROW
            // lets AST pruning discard the catch around an explicit collection call.
            Self::Collect => E::all(),
            Self::Disable | Self::Enable => E::WRITES_GLOBAL,
            Self::Enabled
            | Self::Running
            | Self::Protected
            | Self::Runs
            | Self::Collected
            | Self::Roots
            | Self::CollectorTime
            | Self::DestructorTime
            | Self::FreeTime => E::READS_GLOBAL,
            Self::ApplicationTime => {
                Effects::from_bits_retain(E::READS_GLOBAL.bits() | E::READS_PROCESS.bits())
            }
            Self::MemCaches => {
                Effects::from_bits_retain(E::READS_HEAP.bits() | E::WRITES_HEAP.bits())
            }
        }
    }
}

/// Typed selector for PHP Core runtime and introspection builtins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i64)]
pub enum CoreBuiltinOp {
    DebugBacktrace = 0,
    DebugPrintBacktrace = 1,
    ErrorReporting = 2,
    RestoreErrorHandler = 3,
    RestoreExceptionHandler = 4,
    SetErrorHandler = 5,
    SetExceptionHandler = 6,
    TriggerError = 7,
    GetDefinedConstants = 8,
    GetDefinedFunctions = 9,
    GetDefinedVars = 10,
    GetExtensionFuncs = 11,
    GetIncludedFiles = 12,
    GetMangledObjectVars = 13,
    GetResources = 14,
    GetErrorHandler = 15,
    GetExceptionHandler = 16,
    /// An internal prelude warning at PHP E_WARNING severity.
    BuiltinWarning = 17,
    /// An internal version-gated PHP E_DEPRECATED diagnostic.
    BuiltinDeprecated = 18,
    /// Reads the nearest source call site through compiler-generated diagnostic frames.
    DiagnosticCallerLine = 19,
    /// Stores the constructing file's `strict_types` state for the next constructor call.
    PublishCallStrictness = 20,
    /// Reads the `strict_types` state published by the nearest constructor call site.
    CallStrictTypes = 21,
    /// Reads the file published by the nearest real PHP call site.
    ///
    /// Prelude code has synthetic spans, so it cannot bake the user call site's file; this
    /// reads the value `prepare_call_site` published before entering the prelude frame.
    DiagnosticCallerFile = 22,
    /// Reports whether a once-per-site runtime notice has not fired yet, marking it as fired.
    ///
    /// The flag is module-private storage keyed by the instruction's span, not a PHP global:
    /// a synthetic `MT_RAND_PHP` constant-expression read uses it to match php-src's
    /// first-evaluation-only deprecation.
    DeprecatedOnceBegin = 23,
    /// An internal prelude warning reported at an explicit source line.
    BuiltinWarningAt = 24,
    /// An internal prelude deprecation reported at an explicit source line.
    BuiltinDeprecatedAt = 25,
    /// Wipes a uniquely owned PHP string payload before `sodium_memzero` resets it.
    StrZero = 26,
    /// An engine E_NOTICE raised by an injected PHP extension.
    BuiltinNotice = 27,
    /// Queues a normalized callable descriptor and its argument container for shutdown.
    ///
    /// Operands: the descriptor and the argument container built like `call_user_func()`'s.
    /// The backend keeps its own owners of both; the EIR temporaries are released after it.
    RegisterShutdownFunction = 28,
    /// Counts one tickable statement of `declare(ticks=N)` code and, every N statements,
    /// dispatches pending PCNTL signals and runs the registered tick functions.
    ///
    /// Operand: the statement's `N`. Tick functions are user code, so the operation is opaque.
    Tick = 29,
    /// Appends a normalized callable descriptor and its argument container to the tick list.
    ///
    /// Operands: the descriptor and the argument container built like `call_user_func()`'s.
    /// The backend keeps its own owners of both and yields PHP's `true`.
    RegisterTickFunction = 30,
    /// Removes the first tick function whose callable matches a normalized descriptor.
    ///
    /// Operand: the borrowed descriptor. Yields 1 when a match was skipped because that tick
    /// function is running, which lowering reports as php-src's `Error`; otherwise 0.
    UnregisterTickFunction = 31,
}

impl CoreBuiltinOp {
    /// Returns the shared ownership contract consumed by builtin and temporary lowering.
    pub const fn result_ownership(self) -> crate::builtins::semantics::BuiltinResultOwnership {
        use crate::builtins::semantics::BuiltinResultOwnership;
        match self {
            Self::DebugBacktrace
            | Self::SetErrorHandler
            | Self::SetExceptionHandler
            | Self::GetDefinedConstants
            | Self::GetDefinedFunctions
            | Self::GetDefinedVars
            | Self::GetExtensionFuncs
            | Self::GetIncludedFiles
            | Self::GetMangledObjectVars
            | Self::GetResources
            | Self::GetErrorHandler
            | Self::GetExceptionHandler => BuiltinResultOwnership::Fresh,
            Self::DebugPrintBacktrace
            | Self::ErrorReporting
            | Self::RestoreErrorHandler
            | Self::RestoreExceptionHandler
            | Self::TriggerError | Self::BuiltinNotice | Self::BuiltinWarning | Self::BuiltinDeprecated
            | Self::DiagnosticCallerLine
            | Self::PublishCallStrictness
            | Self::CallStrictTypes
            | Self::DiagnosticCallerFile
            | Self::DeprecatedOnceBegin
            | Self::BuiltinWarningAt
            | Self::BuiltinDeprecatedAt
            | Self::StrZero
            | Self::RegisterShutdownFunction
            | Self::Tick
            | Self::RegisterTickFunction
            | Self::UnregisterTickFunction => BuiltinResultOwnership::NonHeap,
        }
    }

    /// Returns the stable integer stored in the EIR immediate.
    pub const fn as_i64(self) -> i64 {
        self as i64
    }

    /// Decodes a validated EIR immediate into its typed Core operation.
    pub const fn from_i64(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::DebugBacktrace),
            1 => Some(Self::DebugPrintBacktrace),
            2 => Some(Self::ErrorReporting),
            3 => Some(Self::RestoreErrorHandler),
            4 => Some(Self::RestoreExceptionHandler),
            5 => Some(Self::SetErrorHandler),
            6 => Some(Self::SetExceptionHandler),
            7 => Some(Self::TriggerError),
            8 => Some(Self::GetDefinedConstants),
            9 => Some(Self::GetDefinedFunctions),
            10 => Some(Self::GetDefinedVars),
            11 => Some(Self::GetExtensionFuncs),
            12 => Some(Self::GetIncludedFiles),
            13 => Some(Self::GetMangledObjectVars),
            14 => Some(Self::GetResources),
            15 => Some(Self::GetErrorHandler),
            16 => Some(Self::GetExceptionHandler),
            17 => Some(Self::BuiltinWarning),
            18 => Some(Self::BuiltinDeprecated),
            19 => Some(Self::DiagnosticCallerLine),
            20 => Some(Self::PublishCallStrictness),
            21 => Some(Self::CallStrictTypes),
            22 => Some(Self::DiagnosticCallerFile),
            23 => Some(Self::DeprecatedOnceBegin),
            24 => Some(Self::BuiltinWarningAt),
            25 => Some(Self::BuiltinDeprecatedAt),
            26 => Some(Self::StrZero),
            27 => Some(Self::BuiltinNotice),
            28 => Some(Self::RegisterShutdownFunction),
            29 => Some(Self::Tick),
            30 => Some(Self::RegisterTickFunction),
            31 => Some(Self::UnregisterTickFunction),
            _ => None,
        }
    }

    /// Returns the normalized EIR operand count required by this operation.
    pub const fn operand_count(self) -> usize {
        match self {
            Self::DebugBacktrace | Self::DebugPrintBacktrace => 2,
            Self::ErrorReporting
            | Self::GetDefinedConstants
            | Self::GetExtensionFuncs
            | Self::GetMangledObjectVars
            | Self::GetResources
            | Self::StrZero => 1,
            Self::SetErrorHandler => 3,
            Self::SetExceptionHandler
            | Self::RegisterShutdownFunction
            | Self::RegisterTickFunction => 2,
            Self::Tick | Self::UnregisterTickFunction => 1,
            Self::TriggerError
            | Self::BuiltinNotice
            | Self::BuiltinWarning
            | Self::BuiltinWarningAt
            | Self::BuiltinDeprecatedAt
            | Self::BuiltinDeprecated => 4,
            Self::RestoreErrorHandler
            | Self::RestoreExceptionHandler
            | Self::GetDefinedVars
            | Self::GetIncludedFiles
            | Self::GetErrorHandler
            | Self::GetExceptionHandler
            | Self::DiagnosticCallerLine
            | Self::CallStrictTypes
            | Self::DiagnosticCallerFile
            | Self::DeprecatedOnceBegin => 0,
            Self::PublishCallStrictness => 1,
            Self::GetDefinedFunctions => 1,
        }
    }

    /// Returns the conservative effects of the selected Core operation.
    pub const fn effects(self) -> Effects {
        use Effects as E;
        match self {
            Self::StrZero => Effects::from_bits_retain(
                E::READS_HEAP.bits() | E::WRITES_HEAP.bits(),
            ),
            Self::DiagnosticCallerLine => Effects::from_bits_retain(
                E::READS_GLOBAL.bits() | E::READS_HEAP.bits(),
            ),
            Self::PublishCallStrictness => E::WRITES_GLOBAL,
            Self::CallStrictTypes | Self::DiagnosticCallerFile => E::READS_GLOBAL,
            Self::DeprecatedOnceBegin => {
                Effects::from_bits_retain(E::READS_GLOBAL.bits() | E::WRITES_GLOBAL.bits())
            }
            Self::GetDefinedConstants
            | Self::GetDefinedFunctions
            | Self::GetDefinedVars
            | Self::GetExtensionFuncs
            | Self::GetIncludedFiles
            | Self::GetMangledObjectVars
            | Self::GetResources
            | Self::DebugBacktrace => Effects::from_bits_retain(
                E::READS_GLOBAL.bits()
                    | E::READS_LOCAL.bits()
                    | E::READS_HEAP.bits()
                    | E::WRITES_HEAP.bits()
                    | E::ALLOC_HEAP.bits()
                    | E::REFCOUNT_OP.bits()
                    | E::MAY_THROW.bits(),
            ),
            Self::DebugPrintBacktrace | Self::TriggerError | Self::BuiltinNotice | Self::BuiltinWarning | Self::BuiltinWarningAt | Self::BuiltinDeprecatedAt | Self::BuiltinDeprecated => E::all(),
            // A tick function can reach any variable a closure captured by reference, and so can
            // the destructor of a receiver or argument an unregistered entry releases.
            Self::Tick | Self::UnregisterTickFunction => E::all(),
            Self::ErrorReporting => {
                Effects::from_bits_retain(E::READS_GLOBAL.bits() | E::WRITES_GLOBAL.bits())
            }
            // Getters only read the active registration; boxing null or retaining the
            // stored callback allocates and touches refcounts but never runs PHP code.
            Self::GetErrorHandler | Self::GetExceptionHandler => Effects::from_bits_retain(
                E::READS_GLOBAL.bits()
                    | E::READS_HEAP.bits()
                    | E::ALLOC_HEAP.bits()
                    | E::REFCOUNT_OP.bits(),
            ),
            Self::RestoreErrorHandler
            | Self::RestoreExceptionHandler
            | Self::SetErrorHandler
            | Self::SetExceptionHandler
            | Self::RegisterShutdownFunction
            | Self::RegisterTickFunction => Effects::from_bits_retain(
                E::READS_GLOBAL.bits()
                    | E::WRITES_GLOBAL.bits()
                    | E::READS_HEAP.bits()
                    | E::WRITES_HEAP.bits()
                    | E::ALLOC_HEAP.bits()
                    | E::REFCOUNT_OP.bits()
                    | E::MAY_THROW.bits()
                    | E::MAY_FATAL.bits(),
            ),
        }
    }
}

/// Message-prefix marker of a `ReturnBoundaryMixedToInt` or `TypedLocalCheckedToInt` whose
/// operand is an owned temporary no cleanup root covers: a refusal publishes it as an unwind
/// owner before throwing, so the unwinder releases it after the `TypeError` is raised, as PHP
/// does. A pass that fuses the narrowing into its producer drops the marker: no box is left.
pub const RETURN_INT_RELEASE_ON_REFUSAL: &str = "r\u{1f}";

/// EIR opcode family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    ConstI64,
    ConstF64,
    ConstStr,
    ConstNull,
    ConstBool,
    ConstClassName,
    /// `self::class` inside a closure that may be rebound at run time: the class name of the
    /// scope `Closure::bind()` stamped into the hidden scope capture, or the lexical class named
    /// by the immediate (a class-name data id) while the closure still has its own scope.
    ClosureScopeClassName,
    ConstEnumCase,
    LoadCalledClassId,
    ObjectClassId,
    /// Address of the value inside the boxed Mixed a managed reference cell owns. A typed
    /// by-reference parameter writes its raw value there; through the cell itself it would
    /// overwrite the box pointer.
    RefCellMixedPayload,
    /// Resolves a runtime class-string (or boxed mixed string) to its no-interpreter class id.
    /// Returns `-1` when no class name matches.
    ClassNameToId,
    DataAddr,
    LoadLocal,
    StoreLocal,
    UnsetLocal,
    ZeroLocalSlot,
    LoadRefCell,
    /// Loads the raw managed-cell pointer stored in a hidden ref-cell owner slot.
    ///
    /// Operand: none. Immediate: the owner `LocalSlot`. The result is a one-word `Pointer`;
    /// unlike `LoadRefCell` it neither dereferences the cell nor interprets the slot with the
    /// cell payload's type, which would box a `string` owner as a Mixed cell.
    LoadLocalRefCellPtr,
    /// Copies the current value of a reference into an independent owning Mixed snapshot.
    /// The local's physical payload ABI stays unchanged, including for raw native parameters.
    LoadRefCellValue,
    /// Stores an original RHS through a reference. An optional second I64 PHP bool records
    /// assignment-site strictness for canonical publishers; legacy hand-built IR defaults weak.
    /// An optional third operand borrows a temporary source parking slot, which a canonical
    /// publisher clears and retires before the displaced value's destructor can execute.
    StoreRefCell,
    PromoteLocalRefCell,
    AliasLocalRefCell,
    /// Retains a nullable owner or authenticates an incoming managed by-ref parameter cell.
    /// Immediate: source/destination slots. Borrowed frame arguments produce null owners.
    RetainLocalRefCell,
    ReleaseLocalRefCell,
    ReleaseLocalSlot,
    /// Retires a raw local owner only when its runtime storage is not a reference-cell pointer.
    ReleaseRawLocalSlot,
    /// Publishes a cleanup record for the immediate owner slot. ReturnRefCell slots use stable
    /// frame records so pending returns do not change receiver/foreach temporary stack offsets.
    PushCallOperandOwner,
    /// Detaches the named owner's record, preserving newer fixed return-lease records.
    PopCallOperandOwner,
    LoadGlobal,
    /// Borrows the process-lifetime boxed value slot of a named global for a local reference.
    LoadGlobalRefCell,
    StoreGlobal,
    /// Answers whether a program global has been assigned at least once: `I64` 1 after the
    /// first store or reference binding, 0 for the zero-initialized marker. Immediate: global
    /// name.
    GlobalWritten,
    /// Sets a program global's written marker without replacing its value (a `global`
    /// declaration creates the symbol-table entry while leaving the payload untouched).
    MarkGlobalWritten,
    /// Clears a program global's written marker after `unset` removes the binding.
    ClearGlobalWritten,
    /// Acquires one ownership share of a named global's durable reference cell.
    /// Returns an internal pointer; the binding's hidden owner must consume it.
    GlobalRefCell,
    /// Rebinds a named global to another reference cell (`$GLOBALS['k'] = &$v`): the operand is a
    /// cell share (a `GlobalRefCell` result) the global's symbol takes over, and the cell the
    /// symbol held is released; its other aliases keep it. Immediate: the global name.
    RebindGlobalRefCell,
    /// Retains one more ownership share of the reference cell the operand points to and returns
    /// the same pointer (`$GLOBALS['k'] = &$local` hands the global a share of the local's cell).
    RetainRefCellShare,
    /// Removes the global name while existing reference-cell owners stay live.
    UnsetGlobal,
    LoadStaticLocal,
    StoreStaticLocal,
    InitStaticLocal,
    /// Answers whether a static local's one-time initializer has not run yet: `I64` 1 before
    /// the first `init_static_local` of the slot, 0 after. Lowering branches on it so the
    /// initializer expression is evaluated only while the static is still unset.
    StaticLocalUninitialized,
    LoadStaticProperty,
    /// Loads a static property selected by a runtime string name.
    LoadDynamicStaticProperty,
    /// Returns the address of a native static-property storage slot.
    ///
    /// The pointer is borrowed from process-lifetime symbol storage and lets a synthetic local
    /// reference publish container replacements back to the static property.
    LoadStaticPropertyRefCell,
    /// Moves an original RHS into static storage with an optional assignment-site Bool.
    /// An optional third borrowed LoadLocal operand names its unwind parking slot, cleared
    /// once a same-representation store transfers ownership to storage or its publisher.
    StoreStaticProperty,
    /// Stores a static property selected by a runtime string name.
    StoreDynamicStaticProperty,
    StaticPropInitialized,
    LoadReflectionStaticProperty,
    StoreReflectionStaticProperty,
    ReflectionStaticPropertyInitialized,
    IAdd,
    ISub,
    IMul,
    /// Reports whether signed add, subtract, or multiply of two `I64` integers overflows.
    ///
    /// The immediate is `MixedNumericOp::Add`, `Sub`, or `Mul`. The boolean result is `1`
    /// when the mathematical result does not fit in a signed 64-bit integer. The wrapping
    /// result, when needed, is a separate `IAdd`, `ISub`, or `IMul` of the same operands.
    IOverflows,
    ICheckedAdd,
    ICheckedSub,
    ICheckedMul,
    /// Adds two integers with PHP overflow promotion, then applies PHP's integer cast
    /// without materializing the intermediate boxed `Mixed` value.
    ///
    /// The immediate says what an overflow does (shared by `ICheckedSubToInt` and
    /// `ICheckedMulToInt`): `Bool(true)` converts the promoted double back to an int, as an
    /// explicit `(int)` cast does; `IntBoundary` binds the promoted double like the declared
    /// `int` return or typed local the value was sunk from (a coercive boundary accepts a float
    /// that fits the int range) and otherwise throws its catchable `TypeError`; anything else
    /// stops the program, because a raw int slot cannot hold the float.
    ICheckedAddToInt,
    /// Subtracts two integers with PHP overflow promotion, then applies PHP's integer
    /// cast without materializing the intermediate boxed `Mixed` value.
    ICheckedSubToInt,
    /// Multiplies two integers with PHP overflow promotion, then applies PHP's integer
    /// cast without materializing the intermediate boxed `Mixed` value.
    ICheckedMulToInt,
    /// Evaluates a left-associated integer add/sub/mul chain in registers, promotes the
    /// remaining suffix to PHP float semantics on first overflow, then casts to `int`.
    ICheckedNumericChainToInt,
    ICheckedPow,
    /// php `int / int`: an exact quotient stays `int`, any other is a double (boxed Mixed).
    ICheckedDiv,
    IDiv,
    ISDiv,
    ISMod,
    IPow,
    INeg,
    IBitAnd,
    IBitOr,
    IBitXor,
    IBitNot,
    IShl,
    IShrA,
    FAdd,
    FSub,
    FMul,
    FDiv,
    FPow,
    FNeg,
    MixedNumericBinop,
    /// Selects the PHP `min()`/`max()` of its operands and returns the winner as an owned
    /// Mixed value.
    ///
    /// Operands are raw `int`/`float` scalars or boxed Mixed cells, which are only read. The
    /// `I64` immediate is a [`MinMaxRule`] discriminant fixing the direction and the tie/NaN
    /// policy. The result never shares a cell with an operand: it is a copy of the winner in
    /// an owned heap cell or, for a number that is only read, in a frame cell. A retained
    /// operand cell would change when the operand's variable is written through a reference.
    MixedMinMax,
    StrIncDec,
    /// `$x = $x + k` on a boxed Mixed local, `k` the `I64` immediate (a negated `-` literal).
    ///
    /// One boxed Mixed operand, read-only to the program: a sole-owner integer box is updated in
    /// place, an overflowing integer or a float boxes the PHP result, and every other payload goes
    /// through the numeric add with PHP's coercion, warnings and TypeErrors. The result is an owned
    /// Mixed cell, possibly the operand cell itself with one more owner.
    MixedAddInt,
    /// `$x = $x - k`: `MixedAddInt` with the subtraction operator, so a non-numeric operand fails
    /// with `-` in its TypeError text.
    MixedSubInt,
    ICmp,
    FCmp,
    StrEq,
    StrCmp,
    StrLooseEq,
    StrictEq,
    StrictNotEq,
    LooseEq,
    LooseNotEq,
    PhpRelCmp,
    Spaceship,
    IsNull,
    IsTruthy,
    TypePredicate,
    IsEmpty,
    InstanceOf,
    IToF,
    FToI,
    IToStr,
    FToStr,
    BoolToStr,
    StrToI,
    StrToF,
    StrToNumber,
    ResourceToStr,
    Cast,
    MixedBox,
    /// Copies a boxed Mixed zval cell while retaining its nested payload for value semantics.
    MixedClone,
    InvokerRefArg,
    /// Boxes an owning marker for a promoted local reference cell stored in an array.
    ArrayLocalRefCell,
    MixedUnbox,
    MixedTagOf,
    ArrayToMixed,
    /// Consumes an owned indexed array bound to a pointer-array slot and returns it with raw
    /// `?ptr<T>` words: boxed Mixed slots (from a runtime bridge) become null or address words.
    ArrayToPointerWords,
    HashToMixed,
    MixedCastBool,
    MixedCastInt,
    MixedCastFloat,
    MixedCastString,
    StrConcat,
    /// Consumes a local string owner and returns its replacement for an adjacent store.
    StrAppend,
    StrBitAnd,
    StrBitOr,
    StrBitXor,
    /// Copies a PHP byte string while replacing one offset with the first replacement byte.
    StrSetOffset,
    StrLen,
    StrPersist,
    /// Guards a filesystem/process string argument against an embedded NUL byte, the way php
    /// rejects a path it would hand to libc as a C string (null-byte injection).
    ///
    /// Operand: the `Str` argument. Immediate: data id of the `ValueError` message, carried
    /// verbatim. Result: the same string, borrowed from the operand. The scan runs inline; a NUL
    /// found moves control to an out-of-line cold path that throws a catchable `ValueError`, so
    /// the guard adds no basic block. A `ConstStr` operand without a NUL is folded away at codegen.
    StrNulGuard,
    /// The non-throwing sibling of `StrNulGuard` for php's read-only queries (`file_exists`,
    /// `is_file`, `filesize`, ...), which answer `false` for a path with a NUL byte.
    ///
    /// Operand: the `Str` argument. No immediate. Result: the same string, borrowed from the
    /// operand, or the canonical empty string when a NUL byte is found, so the consuming query
    /// fails exactly as it does for `""`.
    StrNulToEmpty,
    /// Borrows a string offset view; an optional Bool immediate controls missing-offset warnings.
    StrCharAt,
    StrInterpolate,
    ConcatReset,
    WriteStrStdout,
    ArrayNew,
    HashNew,
    ArrayLen,
    HashLen,
    ArrayGet,
    /// Appends one raw int into a private, preallocated, int-shaped indexed array.
    ///
    /// Operands: array, value. No immediate. The producer proved the array is unique, non-null,
    /// int-shaped and has spare capacity for this append, so codegen stores the payload and
    /// advances the header length without COW, shape, growth or writeback work.
    ArrayPushReserved,
    /// Sums a dense int-shaped indexed array range into a fresh Mixed int/float cell.
    ///
    /// Operands: array, inclusive start, exclusive end, borrowed seed Mixed cell. No immediate.
    /// The producer proved the receiver is a private, non-null, int-shaped packed array and that
    /// the range is in bounds. The helper reproduces PHP's left-to-right `+` sequence, promoting
    /// to float at the first integer overflow, and returns an owned Mixed cell.
    ArraySumInt,
    /// Reads one element of a private, int-shaped indexed array at a proven in-bounds index.
    ///
    /// Operands: array, index. No immediate. The producing pass proved the receiver is non-null,
    /// not hash-promoted, not widened to boxed slots, and that `0 <= index < length` holds on
    /// every path reaching the read. Codegen emits one direct payload load; unlike [`Op::ArrayGet`]
    /// the op cannot warn, throw, allocate, or yield PHP null.
    ArrayGetUnchecked,
    ArrayGetSilent,
    /// Prepares an indexed element for mutation: boxed Mixed reads retain the owning cell, while
    /// typed container reads copy-on-write separate and republish the child in its parent slot.
    ArrayGetForWrite,
    HashGet,
    HashGetSilent,
    /// Prepares an associative element for mutation: boxed Mixed reads retain the owning cell,
    /// while typed container reads copy-on-write separate and republish the child in its entry.
    HashGetForWrite,
    ArrayIsset,
    HashIsset,
    ArrayElemAddr,
    ArraySet,
    HashSet,
    /// Promotes a hash element to a shared managed reference cell and yields the cell pointer.
    HashRefElement,
    /// Binds a hash element to an existing managed reference cell and yields the updated hash.
    HashBindRefElement,
    /// Makes `container[key]` a PHP reference in place and yields its shared cell, retained for
    /// the binder. Operands: a container with boxed Mixed elements (indexed or hash), then the
    /// key. The (possibly split, vivified or hash-promoted) container is stored back to the
    /// operand's place, as `HashRefElement` does.
    ElemRefCell,
    /// Writes an associative entry with binding-replacing semantics.
    ///
    /// Unlike `HashSet`, an existing tag-11 reference entry is detached and replaced instead
    /// of writing through its cell. Array literals use this so a duplicate key replaces an
    /// earlier `&$name` entry exactly like PHP, including when the replacement is itself a
    /// reference.
    HashSetValue,
    /// Writes one signature-unknown callable-descriptor argument WITHOUT PHP's numeric-string
    /// key normalization.
    ///
    /// A descriptor argument container is not a PHP array: its string keys are PARAMETER NAMES,
    /// and PHP binds `"12"` as the name `$12` rather than as position 12. `HashSet` would route
    /// the key through `__rt_hash_normalize_key` and turn it into the integer 12, which is the
    /// right answer for `$a["12"] = 1` and the wrong one here. Everything else, including string
    /// key persistence and the grown-table write-back, is exactly `HashSet`.
    DescriptorArgSet,
    /// Probes a descriptor argument container for a raw, unnormalized key.
    ///
    /// The `array_key_exists` counterpart of `DescriptorArgSet`, and the read a duplicate-name
    /// guard needs: it must see the same key space the write uses, so a container that already
    /// carries the NAME `"12"` is not reported free because the probe normalized to integer 12.
    DescriptorArgKeyExists,
    /// Raises PHP's catchable `Named parameter $<name> overwrites previous argument` `Error`.
    ///
    /// The offending name is a RUNTIME value: a `Traversable` hands the unpack walk whatever its
    /// `key()` returns, so the message cannot be a compile-time string. The single operand is
    /// that key read in the descriptor key space, exactly as `DescriptorArgKeyExists` reads it,
    /// and the text is composed by `__rt_throw_named_parameter_overwrite`, the same runtime
    /// helper the callable invoker's prevalidation walk calls. The helper never returns, so the
    /// emitting block ends `Unreachable`.
    ThrowNamedParameterOverwrite,
    /// Removes a hash key and optionally returns whether an entry was present, including null.
    HashUnset,
    /// Writes PHP null into `container[key]`, releasing whatever was there.
    ///
    /// Used by the nested-append lowering to hand a bucket's *only other* reference over to
    /// the temporary that is about to be appended to: after the read the bucket is owned by
    /// both the slot and the temp (refcount 2), which would make the append copy-on-write
    /// clone it — O(length) on every push, hence O(n^2) over a growing bucket. Nulling the
    /// slot drops it back to 1, so the append mutates in place, and the write-back then
    /// re-publishes the bucket into the very same slot.
    ///
    /// It can never free the bucket: it only ever runs *after* the read has taken its
    /// reference, so the refcount it decrements is at least 2.
    SlotDetach,
    ArrayPush,
    MixedArrayAppend,
    HashAppend,
    ArrayEnsureUnique,
    HashEnsureUnique,
    ArrayCloneShallow,
    HashCloneShallow,
    ArrayUnion,
    HashUnion,
    ArrayHashUnion,
    HashArrayUnion,
    HashSpread,
    ArrayToHash,
    MixedToHash,
    ArraySetMixedKey,
    ArrayGetMixedKey,
    ArrayGetMixedKeySilent,
    /// Reads a boxed element for an imminent nested write while dispatching a runtime key and a
    /// possibly promoted indexed/hash container.
    ArrayGetMixedKeyForWrite,
    ArrayKeyExists,
    OffsetExists,
    /// Removes an offset from a boxed PHP value, preserving array keys or calling ArrayAccess.
    /// An optional boolean result reports an array removal or conservatively permits collection
    /// for a non-array payload that can invoke callbacks.
    OffsetUnset,
    ListUnpack,
    IterStart,
    IterCurrentKey,
    IterCurrentValue,
    IterCurrentValueRef,
    IterNext,
    IterEnd,
    IteratorMethodCall,
    SplRuntimeCall,
    ObjectNew,
    EvalObjectNew,
    ObjectCloneShallow,
    DynamicObjectNew,
    DynamicObjectNewMixed,
    /// Skips constructors; `Bool(true)` permits abstract classes for native factories.
    DynamicObjectNewWithoutConstructorMixed,
    /// Builds a fresh `ReflectionClass` by calling the compiled materializer whose address a
    /// member reflector recorded (operand 0, a raw code address).
    ReflectionMaterialize,
    /// Finds the metadata-table row of the class-like whose lowercase name is operand 0
    /// (a string); the row index, or 0 when the module reflects no such class-like.
    ReflRowLookup,
    /// Reads word operand 1 of table row operand 0 (both ints): a count, a flag set, a line, or
    /// the address of a string pool.
    ReflWord,
    /// Reads string number operand 1 of the string pool at address operand 0 (an int).
    ReflPoolStr,
    /// Reads word number operand 1 of the table at address operand 0 (an int).
    ReflAt,
    /// The PHP name a callable descriptor carries (operand 0, a boxed callable): `{closure:...}`
    /// for a closure, the function name for a named one, "" for anything else.
    ReflCallableName,
    /// The `$this` a closure descriptor (operand 0, a boxed callable) carries in its runtime
    /// capture slots, as a fresh Mixed; null when it carries none or the operand is no closure.
    ReflClosureThis,
    /// Runs the compiled member filler whose address a class reflector recorded (operand 0, a
    /// raw code address) on that reflector (operand 1), filling its member-reflector slots.
    ReflectionFillMembers,
    /// Reserves the PHP object handle of a `new` before its constructor arguments run, as
    /// php-src allocates the object first (result: the handle, an int).
    ObjectHandleReserve,
    /// Marks a reserved handle (operand 0) for the next object allocation, its `new`'s own.
    ObjectHandlePend,
    /// Returns a pending reservation no allocation took to the handle pool.
    ObjectHandleUnpend,
    /// Reinterprets one runtime callable descriptor as an opaque bridge pointer.
    CallablePtr,
    /// Normalizes any supported PHP callable form into an owned descriptor.
    /// Bool selects scoped factory validation: true throws Error, false throws TypeError.
    NormalizeCallable,
    /// Returns the address of one compiler-emitted PDO callback adapter.
    PdoAdapterAddr,
    /// Reports whether an AOT class selected by runtime name has a constructor.
    DynamicClassHasConstructor,
    /// Reports whether an AOT class selected by runtime name is abstract.
    DynamicClassIsAbstract,
    /// Classifies a runtime class name for PDO statement construction.
    DynamicPdoStatementClassStatus,
    /// Classifies a runtime late-static class name for `PDO::connect()`.
    DynamicPdoCalledClassStatus,
    /// Invokes a PDO statement subclass constructor from a boxed argument container.
    DynamicPdoStatementConstructorCall,
    /// Initializes the private base state of a PDO statement subclass.
    DynamicPdoStatementInitialize,
    PropGet,
    PropGetForWrite,
    PropInitialized,
    /// Tests whether a statically named declared property is initialized and non-null without
    /// performing an observable property read. Operand: object; immediate: property-name data id.
    PropIsset,
    /// Stores through a property name, a physical PropertyRef inside its allocation initializer,
    /// or a trusted ReflectionPropertyRef for reflected value access. Physical initialization
    /// adds ALLOC_HEAP to the default effects for owned reference cells.
    PropSet,
    /// Guard of a store into a declared property: operands (object, boxed value, flags constant), the
    /// property name as data. Flags: bit 0 = strict_types (a kind the slot does not hold is refused, not
    /// converted), bit 1 = the store goes through a reference held by the property (php's
    /// `to reference held by property` wording). Throws php's TypeError; converts nothing.
    PropertyStoreGuard,
    /// Clears a declared instance-property slot for `unset($obj->prop)`: releases the
    /// refcounted payload the slot owned and stamps the uninitialized-typed-property
    /// marker, so the property stops being reported by `isset()` and by the
    /// descriptor walkers. Operand: object; immediate: property name data id.
    /// An initializer may instead supply PropertyRef to mark a freshly zeroed physical slot.
    /// That form adds ALLOC_HEAP to the default effects for owned reference cells.
    PropUnset,
    /// Removes `unset($object->{$name})` for a property NAME only known at run time.
    ///
    /// Operands: object, name string. There is no immediate: the name is a value, which is the
    /// whole difference from `PropUnset`. The backend compares the runtime name against the
    /// receiver's declared names and then takes php's answer for the matched name on the
    /// receiver's RUNTIME class: a visible declared slot is cleared, a name the scope may not
    /// reach raises the catchable `Error`, and a name php resolves dynamically is removed from
    /// that class's per-instance property hash. A name that matches nothing is removed from the
    /// hash too, or is php's no-op when the class reserves none.
    DynamicPropUnset,
    /// Loads the raw reference-cell pointer stored in a reference property's slot,
    /// without dereferencing it. Used to alias a local to `$obj->prop` and to return
    /// `$this->prop` by reference. Operand: object; immediate: property name data id.
    LoadPropRefCell,
    /// Loads a reference property's cell pointer for a BY-REFERENCE RETURN, after proving the
    /// slot's stored payload can be read with the declared result representation. Operand:
    /// object; immediate: property name data id; `result_php_type` is the DECLARED by-reference
    /// result, i.e. the representation the caller will dereference the transferred cell with.
    ///
    /// This is deliberately a distinct opcode from `LoadPropRefCell` rather than a flag on it:
    /// an ordinary `$x = &$obj->prop` alias produces a bare `Pointer` with no payload claim and
    /// must never be guarded against a property type, while this form carries exactly that claim
    /// and must be. A receiver whose class is only known at run time raises a catchable `Error`
    /// when the matched class stores an incompatible payload, so the effects below admit a throw.
    LoadPropRefCellChecked,
    /// Binds a reference property's slot to an already-live managed reference cell.
    ///
    /// Operands: object, cell pointer. Immediate: property name data id. The old cell is
    /// detached and released instead of being written through, so an existing alias keeps its
    /// own storage exactly as PHP's `$object->property =& $local` does.
    BindPropertyRefCell,
    /// Returns the cell for PHP element address-of. Indexed storage exposes its borrowed inline
    /// slot; associative or boxed storage creates or reuses a managed tag-11 cell, inserting a
    /// missing key as null before returning it. Operands: array, index. No immediate.
    LoadArrayElemRefCell,
    /// Fetches an existing element cell for a nested by-reference `foreach` source. Unlike a
    /// PHP address-of operation, a missing key warns and returns no cell without inserting null.
    /// Operands: array, index. No immediate.
    LoadArrayElemRefCellExisting,
    /// Binds a local slot to a ref-cell pointer. A LocalSlot immediate borrows the cell;
    /// a LocalSlotPair gives the target and an owned cell slot, retaining the cell for scope cleanup.
    BindRefCellPtr,
    /// Replaces a declared reference property's owned cell with another property's cell.
    /// Operands: target object, then source cell pointer; immediate: target property name.
    BindPropRefCell,
    /// Adopts a returned cell owner into an alias/owner slot pair without retaining it twice.
    AdoptRefCellPtr,
    /// Snapshots a reference-cell address as Pointer/I64 and retains its optional managed owner.
    /// Operand: addressed local/property; immediate: ReturnRefCell cleanup slot. Active bounded
    /// borrows publish a zero owner, never their interior address, into that cleanup slot.
    AcquireRefCell,
    /// Reads a property whose name is only known at run time. Operands: receiver, name.
    /// Immediate: `PropertyFetchMode`, php's read-vs-probe distinction; absent means `Read`.
    DynamicPropGet,
    /// Loads the raw reference-cell pointer for a runtime-named declared property.
    /// Operands: object, then the runtime property-name string.
    DynamicPropRefCell,
    DynamicPropSet,
    /// Raises PHP's call-site `TypeError` for a property argument whose declared storage cannot
    /// satisfy a typed by-reference parameter. Immediate: data id of the complete message.
    /// The runtime unwinder transfers control, so the callee call emitted after this in the
    /// same EIR block is unreachable but still well-formed.
    ReferenceArgumentTypeError,
    NullsafePropGet,
    NullsafeMethodCall,
    /// Rejects an abstract instance target before evaluating call arguments.
    /// Operand: receiver and a Data method name, or receiver/runtime name without an immediate.
    MethodLookup,
    MethodCall,
    StaticMethodCall,
    EvalStaticMethodCall,
    /// Coerces a PHP numeric string operand to its integer value for an int-backed enum
    /// `from()`/`tryFrom()` call. Operand: the string. Immediate: data id of the PHP
    /// `TypeError` message thrown when the string is not numeric. Result: `I64`.
    EnumBackingStringToInt,
    /// Converts a weak-mode string argument bound to a declared `int` parameter the way php does
    /// when the call runs: a numeric string binds (a fractional one after php's float-string
    /// precision `Deprecated:`), a non-numeric or out-of-range one throws `TypeError`. Operand: the
    /// string, which is only read. Immediate: data id of the complete `TypeError` message.
    /// Result: `I64`.
    ArgumentStringToInt,
    /// Binds a `Mixed` operand to a declared `int` parameter in coercive mode the way php does
    /// when the call runs: int and bool forward, a float binds when it is representable (a
    /// fractional one after php's precision `Deprecated:`), a numeric string binds (a
    /// fractional one after the float-string `Deprecated:`), and null, a non-numeric string, an
    /// array, an object or an unrepresentable float throw the callee's `TypeError`. Operand: the
    /// boxed value, only read. Immediate: data id of `<message prefix>\u{1}<message tail>`;
    /// codegen builds `prefix + "<type> given" + tail`. Result: `I64`.
    ArgumentMixedToInt,
    /// [`ArgumentMixedToInt`] for a declared `float` parameter: int and bool widen, a float
    /// forwards, a numeric string converts, everything else throws. Result: `F64`.
    ArgumentMixedToFloat,
    /// Binds a `Mixed` operand to a declared bool or scalar-union parameter (`bool`,
    /// `int|string`, `float|string`, `int|float`, ...) in coercive mode the way php does when the
    /// call runs: the runtime tag picks the union member by php's weak rules, a value the
    /// declaration cannot take throws the callee's `TypeError`. Operand: the boxed value, only
    /// read. Immediate: data id of `<message prefix>\u{1}<message tail>[\u{1}<file>\u{1}<line>]`,
    /// as for [`ArgumentMixedToInt`]. The declared type is the result's PHP type (a union of the
    /// declared members; `bool` is spelled as the one-member union). Result: a fresh OWNED boxed
    /// `Mixed`: an accepted value is retained, a coerced one is re-boxed.
    ArgumentMixedToUnion,
    /// Coerces a `Mixed` (dynamically-typed) operand to the integer backing value for an
    /// int-backed enum `from()`/`tryFrom()` call, dispatching on the runtime tag: int/bool
    /// forward the payload, float truncates, null becomes 0, a numeric string coerces (a
    /// non-numeric string throws `TypeError`), and array/object/resource/callable throw
    /// `TypeError`. Operand: the Mixed value. Immediate: data id of the PHP `TypeError`
    /// message prefix (`"E::from(): Argument #1 ($value) must be of type int, "`), to which
    /// codegen appends the runtime type word. Result: `I64`.
    EnumBackingMixedToInt,
    /// Narrows a `Mixed` value to the raw `I64` payload a packed `int` field stores, WITHOUT
    /// coercion: only the int tag passes; every other runtime tag throws `TypeError`. A packed
    /// field is a fixed-layout systems extension, so the PHP coercions `EnumBackingMixedToInt`
    /// performs (float truncation, numeric strings, null-to-0) would silently corrupt the very
    /// overflow the boxed value exists to report. Operand: the Mixed value. Immediate: data id
    /// of the `TypeError` message prefix (`"Packed field C::$f must be of type int, "`), to
    /// which codegen appends the runtime type word. Result: `I64`.
    PackedFieldMixedToInt,
    /// Narrows a `Mixed` value to the raw `F64` payload a fixed-layout `float` or `f32` field
    /// stores (a packed field, or an extern struct field reached through `ptr<T>`): a float
    /// passes, an int widens to the nearest double like PHP's int-to-float coercion, and every
    /// other runtime tag throws `TypeError`, so neither the box pointer nor a lax `(float)`
    /// cast of a string, null or array reaches the field. Operand: the Mixed value.
    /// Immediate: data id of the `TypeError` message prefix
    /// (`"Packed field C::$f must be of type float, "`), to which codegen appends the runtime
    /// type word. Result: `F64`.
    PackedFieldMixedToFloat,
    /// Narrows a `Mixed` value to the `0`/`1` payload a fixed-layout `bool` field stores: only
    /// the bool tag passes and every other runtime tag throws `TypeError`, where a truthiness
    /// cast would silently turn any value into a flag. Operand: the Mixed value. Immediate:
    /// data id of the `TypeError` message prefix (`"Packed field C::$f must be of type bool, "`).
    /// Result: `I64` holding a PHP `bool`.
    PackedFieldMixedToBool,
    /// Narrows a value reaching a DECLARED `int` return boundary with PHP's coercive-mode
    /// verification, replacing the silent truncation the plain int coercion performs.
    /// Matching `php -n` 8.5: int/bool forward the payload, a numeric string coerces, an
    /// in-range float truncates, and everything else — a non-numeric string, null, array,
    /// object, resource, Closure, or a float outside `[-2^63, 2^63)` (NaN included) — throws
    /// a catchable `TypeError`. Operand: the value (boxed Mixed or raw F64 after constant
    /// folding). Immediate: data id of the message prefix
    /// (`"f(): Return value must be of type int, "`), to which codegen appends the runtime
    /// type word and `" returned"`; a prefix starting with [`RETURN_INT_RELEASE_ON_REFUSAL`]
    /// marks an owned operand the refusal hands to the unwinder.
    /// Result: `I64`.
    ReturnBoundaryMixedToInt,
    /// Checks a boxed Mixed argument bound to a declared non-nullable scalar parameter and
    /// throws PHP's catchable `TypeError` when the parameter refuses it; produces no result.
    /// The hot path is one tag compare and a branch to an out-of-line cold path, so the
    /// check adds no basic block. Operand: the Mixed value. Immediate: data id of
    /// `"<mode>\u{1f}<prefix>\u{1f}<suffix>"`, where `<mode>` is `s`/`i`/`f`/`b` for the
    /// coercive `string`/`int`/`float`/`bool` rule (any scalar, plus a `Stringable` object for
    /// `string`) and the upper-case letter for `strict_types=1` (the exact scalar, plus `int`
    /// for `float`). The message is `<prefix>` + PHP's value-type name + `<suffix>`.
    ScalarParamGuard,
    /// Narrows a checked integer add/sub/mul result stored into a DECLARED `int` property.
    /// The operand can only hold an int or the float promoted by overflow (boxed Mixed, or a
    /// raw I64/F64 after constant folding): an int forwards, a float inside `[-2^63, 2^63)`
    /// truncates exactly (every such float is integral), and any other float throws the
    /// catchable `TypeError` whose complete text is the immediate's data id
    /// (`"Cannot assign float to property C::$p of type int"`). Result: `I64`.
    PropertyBoundaryCheckedToInt,
    /// Narrows a checked integer add/sub/mul result stored into a DECLARED `int` local or
    /// appended to a declared `array<int>` local. The immediate is an [`IntBoundary`]: an int
    /// forwards, a coercive boundary (a typed local outside `strict_types`) binds a float that
    /// fits the int range like an `int` parameter, and any other float (only an overflow
    /// produces one) throws the catchable `TypeError` whose complete text is the boundary's
    /// message (`"Typed local $t expects int"`, or `"Array write violates typed local
    /// array<int>"` for an element, which is always strict), optionally after
    /// [`RETURN_INT_RELEASE_ON_REFUSAL`] for an owned operand the refusal releases. Result: `I64`.
    /// `checked_int_sink` and `checked_numeric_chain` fuse it into the scalar producer.
    TypedLocalCheckedToInt,
    ClassConstant,
    ScopedConstantGet,
    ClassAttrNames,
    ClassAttrArgs,
    ClassGetAttributes,
    InstanceOfDynamic,
    Call,
    FunctionVariantCall,
    ClosureBind,
    LanguageConstructCall,
    EvalLiteralCall,
    EvalScopeGet,
    EvalScopeSet,
    EvalFunctionCall,
    EvalFunctionCallArray,
    EvalFunctionExists,
    EvalClassExists,
    EvalConstantExists,
    EvalConstantFetch,
    /// Reads a constant whose value may live in either the eval registry or native global
    /// storage. Operand zero is the native `LoadGlobal` value that a compiled `define()`
    /// writes; the immediate is the constant name. Codegen consumes the native operand only
    /// when the compiled `define()` actually ran (its flag is set), and otherwise fetches
    /// through the eval bridge, so a dead `define()` cannot hide an `eval()`-defined value.
    /// Result: `Mixed`.
    EvalConstantFetchOrGlobal,
    RuntimeCall,
    /// Reads through a boxed Mixed/ArrayAccess receiver for an imminent nested write.
    MixedArrayGetForWrite,
    ExternCall,
    ClosureNew,
    ClosureCapture,
    ClosureCall,
    ExprCall,
    FirstClassCallableNew,
    /// Materializes an implicit string/array callable descriptor without PHP object identity.
    CallableValueNew,
    CallableArrayNew,
    /// Invokes a descriptor with callback, argument container, and optional source-strict Bool.
    CallableDescriptorInvoke,
    PipeCall,
    PtrCast,
    PtrRead,
    PtrWrite,
    PtrReadString,
    PtrWriteString,
    PtrOffset,
    PtrCheckNonnull,
    BufferNew,
    BufferLen,
    BufferGet,
    /// Stores a scalar or copies a whole same-class packed record from its source address.
    BufferSet,
    /// Speculatively resolves a buffer handle to its static descriptor address, or 0 for an
    /// invalid, freed, or stale handle. Never faults: the access that consumes the descriptor
    /// reports the use-after-free, so the resolution can run ahead of it in a loop preheader.
    BufferResolve,
    /// `buffer_get` through a descriptor from `BufferResolve`: `[descriptor, index]`. Faults
    /// on a zero descriptor; a true immediate records a same-buffer proof that omits bounds.
    BufferGetResolved,
    /// Scalar store or packed record copy through `BufferResolve`: `[descriptor, index, value]`.
    /// A true immediate has the same proven-in-range meaning as `BufferGetResolved`.
    BufferSetResolved,
    BufferFree,
    PackedFieldGet,
    PackedFieldSet,
    ExternGlobalLoad,
    ExternGlobalStore,
    EchoValue,
    PrintValue,
    WriteStdout,
    VarDump,
    PrintR,
    ErrorSuppressBegin,
    ErrorSuppressEnd,
    Warn,
    ThrowException,
    ThrowError,
    ThrowErrorValue,
    /// Throws a catchable `TypeError` carrying a fixed message (data string immediate), no operands.
    ThrowTypeError,
    TryPushHandler,
    TryPopHandler,
    CatchCurrent,
    CatchBind,
    FinallyEnter,
    FinallyExit,
    FiberRuntimeCall,
    GeneratorNew,
    GeneratorYield,
    GeneratorYieldFrom,
    GeneratorReturn,
    IncludeOnceMark,
    IncludeOnceGuard,
    /// Links one synthetic include activation into `_exc_call_frame_top`.
    IncludeFrameEnter,
    /// Unlinks the site's synthetic include activation on normal completion.
    IncludeFrameExit,
    ClassLikeActivate,
    /// True when the string operand names a compiled class or enum whose activation cell is
    /// still down (its declaring file has not been included yet). One hashed lookup.
    ClassPending,
    /// Reads a program-wide once flag (the `.comm` symbol named by its data immediate) without
    /// setting it: `true` once an `IncludeOnceGuard` or `IncludeOnceMark` on it has run.
    IncludeOnceTest,
    FunctionVariantMark,
    FunctionVariantDispatch,
    Acquire,
    Release,
    ReleaseUnlessAliases,
    GcCollect,
    GcControl,
    CoreBuiltin,
    Move,
    Borrow,
    EnsureOwned,
    Nop,
}

impl Op {
    /// Returns whether a `string` this op produces is a heap payload a Mixed box may take over.
    ///
    /// Boxing such a string for a Mixed container moves it into the box instead of copying it,
    /// so the producer's reference is gone once the write happens. Any other string -- a cast, a
    /// concatenation, a literal -- is copied by the box and stays the producer's to release. The
    /// codegen decides which boxing to emit from this answer, and the lowering decides whether to
    /// release the value after the write from the same one; the two must never disagree.
    pub fn yields_box_absorbable_string(self) -> bool {
        use Op::*;
        matches!(
            self,
            Acquire
                | StrPersist
                // NOT `StrCharAt`: `$s[$i]` is a borrowed VIEW of one byte inside `$s`
                // (`lower_str_char_at` points the result into the receiver, issue #1908). A box
                // that absorbed it kept that pointer, which `stage_string_byte_view` had just
                // moved to the stack: `$mixed[0] = $local[8]` stored a dangling stack address.
                | Call
                | FunctionVariantCall
                | ExternCall
                | MethodCall
                | NullsafeMethodCall
                | StaticMethodCall
                | ClosureCall
                | CallableDescriptorInvoke
                | ExprCall
                | PipeCall
                | IteratorMethodCall
                | SplRuntimeCall
                | FiberRuntimeCall
        )
    }

    /// Returns the conservative default effect set for this opcode.
    pub fn default_effects(self) -> Effects {
        use Effects as E;
        use Op::*;
        match self {
            ConstI64
            | ConstF64
            | ConstStr
            | ConstNull
            | ConstBool
            | ConstClassName
            | DataAddr
            | IAdd
            | ISub
            | IMul
            | IOverflows
            | ICheckedAddToInt
            | ICheckedSubToInt
            | ICheckedMulToInt
            | ICheckedNumericChainToInt
            | IPow
            | INeg
            | IBitAnd
            | IBitOr
            | IBitXor
            | IBitNot
            | FAdd
            | FSub
            | FMul
            | FPow
            | FNeg
            | ICmp
            | FCmp
            | StrLen
            | IToF
            | FToI
            | BoolToStr
            | StrToI
            | StrToF
            | StrToNumber
            | MixedTagOf
            | IsEmpty
            | FunctionVariantDispatch
            | PtrCast
            | PtrOffset
            | CallablePtr
            | PdoAdapterAddr
            | DynamicClassHasConstructor
            | DynamicClassIsAbstract
            | DynamicPdoStatementClassStatus
            | DynamicPdoCalledClassStatus
            | Move
            | Borrow
            | Nop => E::PURE,
            // PHP 8 raises catchable errors here, so these are never removable, hoistable,
            // or CSE-able: `/` and `%` throw `DivisionByZeroError` for a zero divisor and
            // `<<` / `>>` throw `ArithmeticError` for a negative shift count.
            IDiv | ISDiv | ISMod => E::MAY_FATAL | E::MAY_THROW,
            IShl | IShrA | FDiv => E::MAY_THROW,
            Spaceship => E::READS_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP | E::MAY_DEOPT,
            PtrCheckNonnull => E::MAY_FATAL,
            PropertyStoreGuard => E::READS_HEAP | E::MAY_THROW | E::MAY_FATAL,
            ICheckedAdd | ICheckedSub | ICheckedMul | ICheckedPow => E::ALLOC_HEAP | E::READS_HEAP,
            // php raises DivisionByZeroError for a zero divisor before the helper runs.
            ICheckedDiv => E::ALLOC_HEAP | E::READS_HEAP | E::MAY_THROW,
            ConstEnumCase => E::ALLOC_HEAP,
            LoadCalledClassId | ClosureScopeClassName => E::READS_LOCAL,
            ObjectClassId | RefCellMixedPayload => E::READS_HEAP,
            ClassNameToId => E::READS_GLOBAL | E::READS_HEAP,
            LoadLocal | LoadStaticLocal | ClosureCapture => E::READS_LOCAL,
            LoadRefCell => E::READS_LOCAL | E::READS_HEAP,
            LoadLocalRefCellPtr => E::READS_LOCAL,
            LoadRefCellValue => E::READS_LOCAL | E::READS_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP,
            StoreLocal | UnsetLocal | ZeroLocalSlot | ListUnpack | FinallyEnter | FinallyExit => {
                E::WRITES_LOCAL
            }
            // A refcounted cell publishes replacement storage and can run the previous payload's
            // destructor immediately, so the store has the full user-code effect boundary.
            StoreRefCell => E::all(),
            PromoteLocalRefCell => {
                E::READS_LOCAL | E::WRITES_LOCAL | E::ALLOC_HEAP | E::WRITES_HEAP | E::REFCOUNT_OP
            }
            AliasLocalRefCell => E::READS_LOCAL | E::WRITES_LOCAL,
            RetainLocalRefCell => E::READS_LOCAL | E::WRITES_LOCAL | E::READS_HEAP | E::WRITES_HEAP | E::REFCOUNT_OP,
            // The last cell owner can run an arbitrary payload destructor.
            ReleaseLocalRefCell => E::all(),
            // Retiring the slot can invoke an arbitrary PHP destructor after clearing its owner.
            ReleaseLocalSlot | ReleaseRawLocalSlot => E::all(),
            PushCallOperandOwner | PopCallOperandOwner => {
                E::READS_LOCAL | E::READS_GLOBAL | E::WRITES_GLOBAL
            }
            GlobalRefCell => E::READS_GLOBAL | E::WRITES_GLOBAL | E::ALLOC_HEAP
                | E::WRITES_HEAP | E::REFCOUNT_OP | E::MAY_FATAL,
            UnsetGlobal => E::READS_GLOBAL | E::WRITES_GLOBAL | E::WRITES_HEAP
                | E::REFCOUNT_OP | E::MAY_FATAL,
            RebindGlobalRefCell => E::READS_GLOBAL | E::WRITES_GLOBAL | E::WRITES_HEAP
                | E::REFCOUNT_OP | E::MAY_FATAL,
            RetainRefCellShare => E::READS_HEAP | E::WRITES_HEAP | E::REFCOUNT_OP,
            LoadGlobal | LoadGlobalRefCell | GlobalWritten
            | LoadStaticProperty
            | StaticPropInitialized
            | StaticLocalUninitialized
            | LoadReflectionStaticProperty
            | ReflectionStaticPropertyInitialized
            | ScopedConstantGet
            | ClassAttrNames
            | ClassAttrArgs
            | ClassGetAttributes
            | CatchCurrent => E::READS_GLOBAL,
            LoadDynamicStaticProperty => E::READS_HEAP | E::MAY_FATAL,
            // Address selection can raise a catchable typed-uninitialized error or a
            // late-static visibility fatal before exposing the writable symbol slot.
            LoadStaticPropertyRefCell => E::READS_GLOBAL | E::MAY_THROW | E::MAY_FATAL,
            CatchBind => E::READS_GLOBAL | E::WRITES_GLOBAL,
            // Declared slots can reject a value with a catchable TypeError before the write.
            StoreStaticProperty | StoreReflectionStaticProperty => E::WRITES_GLOBAL | E::WRITES_LOCAL | E::MAY_THROW,
            StoreGlobal | MarkGlobalWritten | ClearGlobalWritten
            | StoreStaticLocal
            | InitStaticLocal
            | IncludeOnceMark
            | FunctionVariantMark
            | TryPushHandler
            | TryPopHandler => E::WRITES_GLOBAL,
            StoreDynamicStaticProperty => {
                E::WRITES_HEAP | E::READS_HEAP | E::MAY_FATAL | E::REFCOUNT_OP
            }
            IncludeOnceGuard => E::READS_GLOBAL | E::WRITES_GLOBAL,
            IncludeFrameEnter | IncludeFrameExit => E::READS_GLOBAL | E::WRITES_GLOBAL,
            IncludeOnceTest => E::READS_GLOBAL,
            IToStr | ResourceToStr | StrConcat | StrBitAnd | StrBitOr | StrBitXor
            | StrSetOffset | StrInterpolate
            | VarDump | PrintR => E::ALLOC_CONCAT,
            // NaN diagnostics and Mixed conversion callbacks may enter PHP handlers.
            FToStr | MixedCastString => E::ALLOC_CONCAT | E::MAY_WARN | E::MAY_THROW,
            StrCharAt => E::ALLOC_CONCAT | E::MAY_WARN,
            StrAppend => E::READS_LOCAL | E::WRITES_LOCAL | E::READS_HEAP
                | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP | E::MAY_FATAL,
            ConcatReset => E::WRITES_GLOBAL,
            Cast => {
                E::READS_HEAP
                    | E::ALLOC_HEAP
                    | E::ALLOC_CONCAT
                    | E::REFCOUNT_OP
                    | E::MAY_WARN
                    | E::MAY_FATAL
            }
            InvokerRefArg => E::READS_LOCAL | E::READS_GLOBAL | E::ALLOC_HEAP | E::REFCOUNT_OP,
            // Rewrites the (possibly split) array's slots and releases the boxed cells it replaces.
            ArrayToPointerWords => {
                E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP
            }
            ArrayLocalRefCell => E::READS_LOCAL | E::ALLOC_HEAP | E::REFCOUNT_OP,
            // Reads the array range and the seed cell, retains the seed for an empty range,
            // and allocates the boxed result. No PHP callback or warning runs inside.
            ArraySumInt => E::READS_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP | E::MAY_FATAL,
            // Stores one raw int into preallocated spare capacity and advances the header length.
            ArrayPushReserved => E::WRITES_HEAP,
            MixedBox | MixedClone | ArrayToMixed | HashToMixed | ArrayNew | HashNew | ObjectNew
            | FirstClassCallableNew | CallableValueNew | CallableArrayNew | BufferNew
            | GeneratorNew => {
                E::ALLOC_HEAP
            }
            NormalizeCallable => E::READS_HEAP | E::WRITES_HEAP | E::READS_GLOBAL
                | E::ALLOC_HEAP | E::REFCOUNT_OP | E::MAY_THROW | E::MAY_FATAL,
            ClosureNew => E::READS_LOCAL | E::WRITES_LOCAL
                | E::READS_HEAP | E::WRITES_HEAP | E::READS_GLOBAL
                | E::WRITES_GLOBAL | E::ALLOC_HEAP | E::MAY_THROW | E::REFCOUNT_OP,
            IsNull | IsTruthy | TypePredicate | MixedCastBool | MixedCastInt
            | MixedCastFloat | BufferGet | BufferLen | PackedFieldGet | PtrRead
            | PtrReadString | BufferGetResolved => {
                E::READS_HEAP | E::MAY_FATAL
            }
            // Reads the static descriptor registry and never faults.
            BufferResolve => E::READS_HEAP,
            // Scalar stores and whole POD record copies never replace refcounted elements.
            BufferSetResolved => E::READS_HEAP | E::WRITES_HEAP | E::MAY_FATAL,
            BufferSet => E::READS_HEAP | E::WRITES_HEAP | E::MAY_FATAL | E::REFCOUNT_OP,
            MixedUnbox => E::READS_HEAP | E::MAY_FATAL | E::MAY_THROW | E::REFCOUNT_OP,
            ArrayGetUnchecked
            | ArrayGetSilent
            | HashGetSilent
            | ArrayIsset
            | HashIsset
            | DescriptorArgKeyExists => E::READS_HEAP,
            ArrayGet | HashGet => E::READS_HEAP | E::MAY_WARN,
            // Not a pure read despite the name: the copy-on-write split rewrites the receiver's
            // element slot (and the receiver's own local slot), so it must never be treated as
            // reorderable or redundant against the plain reads around it.
            ArrayGetForWrite | HashGetForWrite => {
                E::READS_HEAP | E::WRITES_HEAP | E::WRITES_LOCAL | E::ALLOC_HEAP
                    | E::REFCOUNT_OP | E::MAY_WARN | E::MAY_FATAL
            }
            StrPersist | ArrayEnsureUnique | HashEnsureUnique | ArrayCloneShallow
            | HashCloneShallow | ObjectCloneShallow => {
                E::READS_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP
            }
            // Reads the string bytes; the guard throws a ValueError through the cold path.
            StrNulGuard => E::READS_HEAP | E::ALLOC_HEAP | E::MAY_THROW,
            // Reads the string bytes and never throws.
            StrNulToEmpty => E::READS_HEAP,
            ArrayLen | HashLen => E::READS_HEAP,
            ArrayKeyExists | OffsetExists | PropInitialized => E::READS_HEAP,
            // `LoadPropRefCell` now carries exactly its checked sibling's contract. Phase B2 made
            // the plain form raise php's catchable access `Error` for a name this scope may not
            // reach, and made the `Mixed` form raise instead of publishing a zero pointer as a
            // live cell, so the unguarded read it used to advertise is no longer what it does.
            // A throw unwinds through frame cleanup that can run PHP destructors, and modelling
            // it as a plain heap read would let the optimizer hoist, sink or drop the load across
            // the very cleanup the throw depends on.
            LoadPropRefCell => {
                E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP
                    | E::MAY_THROW | E::MAY_FATAL
            }
            // The payload guard allocates and throws a catchable `Error` for an incompatible
            // runtime class, and that throw unwinds through frame cleanup that can run PHP
            // destructors. Modelling it as a plain heap read would let the optimizer hoist,
            // sink or drop the guarded load across the very cleanup the throw depends on.
            LoadPropRefCellChecked => {
                E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP
                    | E::MAY_THROW | E::MAY_FATAL
            }
            BindPropertyRefCell => {
                E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP
                    | E::MAY_THROW | E::MAY_FATAL
            }
            PropGet | NullsafePropGet => {
                E::READS_HEAP | E::MAY_THROW | E::MAY_WARN | E::MAY_DEOPT
            }
            // Not a pure read despite the name, exactly like `ArrayGetForWrite`: the
            // copy-on-write split rewrites the receiver's PROPERTY slot, so it must never be
            // treated as reorderable or redundant against the plain property reads around it.
            PropGetForWrite => {
                E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP
                    | E::MAY_THROW | E::MAY_WARN | E::MAY_DEOPT
            }
            DynamicPropGet => {
                E::READS_HEAP | E::MAY_THROW | E::MAY_WARN | E::MAY_DEOPT
            }
            DynamicPropRefCell => E::READS_HEAP | E::MAY_FATAL,
            BindPropRefCell => E::READS_HEAP | E::WRITES_HEAP | E::REFCOUNT_OP | E::MAY_FATAL,
            // Nested by-reference source preparation can unbox a Mixed child, split or promote
            // its container, box hash entries, release the replaced owner, write the replacement
            // through the parent box, and promote the selected entry to a managed reference cell.
            LoadArrayElemRefCell => {
                E::READS_HEAP
                    | E::WRITES_HEAP
                    | E::ALLOC_HEAP
                    | E::REFCOUNT_OP
                    | E::MAY_FATAL
            }
            LoadArrayElemRefCellExisting => {
                E::READS_HEAP
                    | E::WRITES_HEAP
                    | E::ALLOC_HEAP
                    | E::REFCOUNT_OP
                    | E::MAY_WARN
                    | E::MAY_FATAL
            }
            BindRefCellPtr | AdoptRefCellPtr => {
                E::WRITES_LOCAL | E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP
            }
            // Replacing a pending return can retire a payload with an arbitrary destructor.
            AcquireRefCell => E::all(),
            // Offset removal can invoke arbitrary PHP methods, destructors or warning handlers.
            HashUnset | OffsetUnset => E::all(),
            // `DynamicPropUnset` carries exactly `PropUnset`'s contract: the same storage is
            // removed, the same destructors can run, the same access `Error` can be raised, and
            // the hash removal can reallocate the table.
            PropUnset | DynamicPropUnset => E::READS_HEAP
                | E::WRITES_HEAP | E::ALLOC_HEAP | E::MAY_THROW | E::MAY_FATAL | E::REFCOUNT_OP,
            // Marker writes can refuse an incompatible reference payload with a catchable Error.
            // Retiring the rejected or replaced value can also invoke arbitrary PHP destructors.
            ArraySet | HashSet | HashSetValue | DescriptorArgSet | ArraySetMixedKey => E::all(),
            ArrayPush | HashAppend
            | BufferFree | PackedFieldSet | PtrWrite
            | PtrWriteString => E::WRITES_HEAP | E::MAY_FATAL | E::REFCOUNT_OP,
            HashRefElement | HashBindRefElement | ElemRefCell => {
                E::READS_HEAP
                    | E::WRITES_HEAP
                    | E::ALLOC_HEAP
                    | E::WRITES_LOCAL
                    | E::MAY_FATAL
                    | E::REFCOUNT_OP
            }
            PropIsset => E::READS_HEAP | E::MAY_FATAL,
            // `PropSet` and `DynamicPropSet` now carry the SAME conservative contract, because
            // phase B2 gave them the same set of observable consequences. Either can create a
            // dynamic property in the receiver's per-instance hash, which READS the table,
            // ALLOCATES on a rehash and REFCOUNTS the boxed value; either can report php 8.5's
            // `Creation of dynamic property C::$p is deprecated` on the diagnostic stream, which
            // is `MAY_WARN` plus the global read and write the stream itself is; and either can
            // raise php's catchable access `Error` for a name this scope may not write, or a
            // `TypeError` for a value a declared slot refuses, which is `MAY_THROW`. Advertising
            // `DynamicPropSet` as a bare heap write let the optimizer reorder or drop a store
            // that now diagnoses and can unwind.
            ReferenceArgumentTypeError => E::all(),
            PropSet | DynamicPropSet => E::READS_GLOBAL | E::WRITES_GLOBAL | E::READS_HEAP
                | E::WRITES_HEAP | E::ALLOC_HEAP | E::MAY_THROW | E::MAY_WARN | E::MAY_FATAL
                | E::REFCOUNT_OP,
            MixedArrayAppend => E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::MAY_FATAL | E::REFCOUNT_OP,
            // ALLOC_HEAP because the hash-storage lowering goes through `__rt_hash_set`, which
            // checks its load factor and may grow/rehash the table before it even knows whether
            // the key is already present.
            SlotDetach => E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::MAY_FATAL | E::REFCOUNT_OP,
            ArrayElemAddr => {
                E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::MAY_FATAL | E::REFCOUNT_OP
            }
            ArrayGetMixedKey => E::READS_HEAP | E::ALLOC_HEAP | E::MAY_FATAL | E::MAY_WARN,
            ArrayGetMixedKeySilent => E::READS_HEAP | E::ALLOC_HEAP | E::MAY_FATAL,
            ArrayGetMixedKeyForWrite => {
                E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP | E::MAY_FATAL
            }
            ArrayUnion | HashUnion | ArrayHashUnion | HashArrayUnion | ArrayToHash => {
                E::READS_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP
            }
            MixedToHash => {
                E::READS_HEAP
                    | E::ALLOC_HEAP
                    | E::MAY_FATAL
                    | E::MAY_THROW
                    | E::REFCOUNT_OP
            }
            HashSpread => E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP,
            MethodLookup | MethodCall | NullsafeMethodCall => {
                E::READS_HEAP | E::MAY_THROW | E::MAY_DEOPT
            }
            // These opcodes drive PHP's Iterator protocol through hidden method calls.
            // The callbacks may observe or mutate arbitrary program state, allocate,
            // adjust ownership, emit output, or throw. Keep them conservative until
            // iterator method summaries become explicit EIR calls.
            IterStart | IterCurrentKey | IterCurrentValue | IterNext | IteratorMethodCall => {
                E::all()
            }
            // Constructorless allocation still creates default storage and a boxed owning result.
            DynamicObjectNewWithoutConstructorMixed => E::READS_HEAP | E::WRITES_HEAP
                | E::ALLOC_HEAP | E::REFCOUNT_OP | E::MAY_THROW | E::MAY_FATAL | E::MAY_DEOPT,
            SplRuntimeCall | DynamicObjectNew | DynamicObjectNewMixed
            | StaticMethodCall
            | MixedNumericBinop | PhpRelCmp => {
                E::READS_HEAP | E::MAY_DEOPT
            }
            InstanceOfDynamic => E::READS_HEAP | E::MAY_THROW | E::MAY_DEOPT,
            // Object/number conversion can invoke an arbitrary PHP warning handler.
            LooseEq | LooseNotEq => E::READS_HEAP | E::MAY_DEOPT | E::MAY_WARN | E::MAY_THROW,
            ReflectionMaterialize => E::READS_HEAP | E::ALLOC_HEAP,
            // Pure reads of immutable module tables.
            ReflRowLookup | ReflWord | ReflPoolStr | ReflAt | ReflCallableName => E::READS_GLOBAL,
            ReflClosureThis => E::READS_GLOBAL | E::ALLOC_HEAP,
            ReflectionFillMembers => E::READS_HEAP | E::WRITES_HEAP | E::ALLOC_HEAP,
            ObjectHandleReserve | ObjectHandlePend | ObjectHandleUnpend => {
                E::READS_GLOBAL | E::WRITES_GLOBAL
            }
            // `++`/`--` on a string reads the operand's payload, may write the shared
            // concat scratch while building the carried result, and always allocates the
            // boxed Mixed cell the new value is returned in.
            StrIncDec => E::READS_HEAP | E::ALLOC_CONCAT | E::ALLOC_HEAP | E::MAY_DEOPT,
            // The numeric add of a non-numeric operand warns or throws like any `+`.
            MixedAddInt | MixedSubInt => E::READS_HEAP | E::ALLOC_HEAP | E::MAY_DEOPT | E::MAY_WARN | E::MAY_THROW,
            // Reads the operand cells, compares non-numeric ones through `__rt_php_compare`
            // (which saves and restores the concat cursor around any number-to-string leg)
            // and boxes a copy of the winner, retaining a string, array or object payload.
            MixedMinMax => E::READS_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP | E::MAY_DEOPT,
            IterCurrentValueRef | GeneratorYield | GeneratorYieldFrom | GeneratorReturn => {
                E::READS_HEAP | E::WRITES_HEAP | E::MAY_DEOPT
            }
            IterEnd => E::READS_HEAP | E::WRITES_HEAP | E::REFCOUNT_OP | E::MAY_DEOPT,
            StrEq | StrCmp | StrLooseEq | StrictEq | StrictNotEq | InstanceOf => E::READS_HEAP,
            EnumBackingStringToInt | ArgumentStringToInt | ArgumentMixedToInt | ArgumentMixedToFloat
            | EnumBackingMixedToInt
            | PackedFieldMixedToInt | PackedFieldMixedToFloat | PackedFieldMixedToBool
            | ReturnBoundaryMixedToInt | ScalarParamGuard | PropertyBoundaryCheckedToInt
            | TypedLocalCheckedToInt => {
                E::READS_HEAP | E::ALLOC_HEAP | E::MAY_THROW
            }
            ArgumentMixedToUnion => {
                E::READS_HEAP | E::ALLOC_HEAP | E::REFCOUNT_OP | E::MAY_THROW
            }
            EvalFunctionExists | EvalClassExists | EvalConstantExists | ClassPending => E::READS_GLOBAL,
            EvalScopeGet => E::READS_HEAP | E::MAY_FATAL,
            EvalScopeSet => E::READS_HEAP | E::WRITES_HEAP | E::REFCOUNT_OP | E::MAY_FATAL,
            EvalConstantFetch | EvalConstantFetchOrGlobal => {
                E::READS_GLOBAL | E::READS_HEAP | E::WRITES_HEAP | E::REFCOUNT_OP | E::MAY_FATAL
            }
            Call
            | ClassLikeActivate
            | FunctionVariantCall
            | ClosureBind
            | LanguageConstructCall
            | EvalLiteralCall
            | EvalFunctionCall
            | EvalFunctionCallArray
            | EvalObjectNew
            | EvalStaticMethodCall
            | RuntimeCall
            | MixedArrayGetForWrite
            | DynamicPdoStatementConstructorCall
            | DynamicPdoStatementInitialize
            | ClosureCall
            | ExprCall
            | CallableDescriptorInvoke
            | PipeCall
            | FiberRuntimeCall => E::all().difference(E::REFCOUNT_OP),
            ExternCall | ExternGlobalLoad | ExternGlobalStore => {
                E::READS_HEAP | E::WRITES_HEAP | E::READS_PROCESS | E::WRITES_PROCESS | E::MAY_THROW
            }
            // A hosted PHP output or error handler can throw. These opcodes stay conservative
            // for every target so EIR passes never move them across a protected region.
            EchoValue | PrintValue | WriteStrStdout | WriteStdout | Warn => {
                E::OUTPUT | E::MAY_THROW
            }
            ErrorSuppressBegin | ErrorSuppressEnd => E::READS_GLOBAL | E::WRITES_GLOBAL,
            ThrowException => E::MAY_THROW | E::WRITES_GLOBAL,
            // Reads the key out of its boxed cell, allocates the composed message and the
            // `Error` payload, publishes `_exc_value`, then unwinds.
            ThrowNamedParameterOverwrite => {
                E::MAY_THROW | E::READS_HEAP | E::ALLOC_HEAP | E::WRITES_GLOBAL
            }
            ThrowError | ThrowErrorValue | ThrowTypeError => {
                E::MAY_THROW
                    | E::READS_GLOBAL
                    | E::WRITES_GLOBAL
                    | E::ALLOC_HEAP
                    | E::WRITES_HEAP
            }
            Acquire | Release | EnsureOwned => E::REFCOUNT_OP | E::WRITES_HEAP,
            ReleaseUnlessAliases => E::REFCOUNT_OP | E::WRITES_HEAP | E::READS_HEAP,
            GcCollect | GcControl => GcControlOp::Collect.effects(),
            CoreBuiltin => E::all(),
            ClassConstant => E::MAY_DEOPT,
        }
    }

    /// Returns the exact effects of extracting a concrete payload from a Mixed cell.
    /// Heap payloads and callable descriptors acquire an independent runtime reference.
    pub fn mixed_unbox_effects(result_type: &PhpType) -> Effects {
        let result_type = result_type.codegen_repr();
        let effects = Self::MixedUnbox.default_effects();
        if result_type.is_refcounted() || result_type == PhpType::Callable {
            effects | Effects::REFCOUNT_OP | Effects::WRITES_HEAP
        } else {
            effects
        }
    }

    /// Returns the exact effects of a `prop_get` or `prop_set` on a `packed class` record.
    ///
    /// The read is a single load from the record. The write is a single store of a scalar the
    /// lowering already narrowed or, for a nested packed record field, a copy of the source
    /// record, so it reads the heap as well; `MAY_FATAL` stays for the payload guard a
    /// `false`-typed field keeps and the null check of a `ptr<T>` copy source. Neither can warn,
    /// throw, run user code, or touch the concat scratch. Effect refinement attaches these to
    /// packed receivers with already materialized values; boxed sources keep default effects.
    /// The validator accepts exactly this value as the one refinement of an
    /// otherwise default-only `prop_set`.
    pub fn packed_field_access_effects(self) -> Effects {
        if self == Op::PropSet {
            Effects::READS_HEAP | Effects::WRITES_HEAP | Effects::MAY_FATAL
        } else {
            Effects::READS_HEAP
        }
    }

    /// Returns true when the builder may replace the conservative default effects.
    ///
    /// The arithmetic opcodes below default to `MAY_THROW` because PHP raises a catchable
    /// `DivisionByZeroError` / `ArithmeticError` for a zero divisor or a negative shift count.
    /// `ir_lower::expr::arithmetic_effects()` drops that bit when the right operand is a literal
    /// that rules the error out, so `$x << 3` and `$x / 2` stay removable, hoistable, and
    /// CSE-able exactly as they were before the guards existed.
    /// Element stores also refine their callback-capable defaults when container, key and
    /// replacement types prove that no marker, PHP coercion or destructor can be reached.
    /// Runtime-selected callable, function-variant and eval targets keep their defaults:
    /// whole-module refinement has no proof of every implementation they may invoke.
    pub fn allows_effect_refinement(self) -> bool {
        matches!(
            self,
            Op::IDiv
                | Op::ISDiv
                | Op::ISMod
                | Op::FDiv
                | Op::IShl
                | Op::IShrA
                | Op::Call
                | Op::ArraySet
                // A silent read keyed by a boxed checked-arithmetic result may warn about the
                // float key conversion (`array_access.rs` adds `MAY_WARN` then).
                | Op::ArrayGetSilent
                | Op::ArrayGetMixedKeySilent
                | Op::HashSet
                | Op::HashSetValue
                | Op::DescriptorArgSet
                | Op::ArraySetMixedKey
                | Op::ClosureBind
                | Op::LanguageConstructCall
                | Op::RuntimeCall
                | Op::ExternCall
                | Op::MethodCall
                | Op::StaticMethodCall
                | Op::PropGet
                | Op::NullsafePropGet
                | Op::DynamicPropGet
                | Op::IteratorMethodCall
                | Op::SplRuntimeCall
                | Op::FiberRuntimeCall
                | Op::GcControl
                | Op::CoreBuiltin
                // A float or boxed truthiness test may raise PHP 8.5's NaN-to-bool warning, so
                // it publishes its call site like any other warning raiser.
                | Op::IsTruthy
        )
    }

    /// Returns the lower-case textual opcode spelling.
    pub fn name(self) -> &'static str {
        use Op::*;
        match self {
            ConstI64 => "const_i64",
            ConstF64 => "const_f64",
            ConstStr => "const_str",
            ConstNull => "const_null",
            ConstBool => "const_bool",
            ConstClassName => "const_class_name",
            ClosureScopeClassName => "closure_scope_class_name",
            ConstEnumCase => "const_enum_case",
            LoadCalledClassId => "load_called_class_id",
            ObjectClassId => "object_class_id",
            RefCellMixedPayload => "ref_cell_mixed_payload",
            ClassNameToId => "class_name_to_id",
            DataAddr => "data_addr",
            LoadLocal => "load_local",
            StoreLocal => "store_local",
            UnsetLocal => "unset_local",
            ZeroLocalSlot => "zero_local_slot",
            LoadRefCell => "load_ref_cell",
            LoadLocalRefCellPtr => "load_local_ref_cell_ptr",
            LoadRefCellValue => "load_ref_cell_value",
            StoreRefCell => "store_ref_cell",
            PromoteLocalRefCell => "promote_local_ref_cell",
            AliasLocalRefCell => "alias_local_ref_cell",
            RetainLocalRefCell => "retain_local_ref_cell",
            ReleaseLocalRefCell => "release_local_ref_cell",
            ReleaseLocalSlot => "release_local_slot",
            ReleaseRawLocalSlot => "release_raw_local_slot",
            PushCallOperandOwner => "push_call_operand_owner",
            PopCallOperandOwner => "pop_call_operand_owner",
            LoadGlobal => "load_global",
            LoadGlobalRefCell => "load_global_ref_cell",
            StoreGlobal => "store_global",
            GlobalWritten => "global_written",
            MarkGlobalWritten => "mark_global_written",
            ClearGlobalWritten => "clear_global_written",
            GlobalRefCell => "global_ref_cell",
            UnsetGlobal => "unset_global",
            RebindGlobalRefCell => "rebind_global_ref_cell",
            RetainRefCellShare => "retain_ref_cell_share",
            LoadStaticLocal => "load_static_local",
            StoreStaticLocal => "store_static_local",
            InitStaticLocal => "init_static_local",
            StaticLocalUninitialized => "static_local_uninitialized",
            LoadStaticProperty => "load_static_property",
            LoadDynamicStaticProperty => "load_dynamic_static_property",
            LoadStaticPropertyRefCell => "load_static_property_ref_cell",
            StoreStaticProperty => "store_static_property",
            StoreDynamicStaticProperty => "store_dynamic_static_property",
            StaticPropInitialized => "static_prop_initialized",
            LoadReflectionStaticProperty => "load_reflection_static_property",
            StoreReflectionStaticProperty => "store_reflection_static_property",
            ReflectionStaticPropertyInitialized => "reflection_static_property_initialized",
            IAdd => "iadd",
            ISub => "isub",
            IMul => "imul",
            IOverflows => "ioverflows",
            ICheckedAdd => "ichecked_add",
            ICheckedSub => "ichecked_sub",
            ICheckedMul => "ichecked_mul",
            ICheckedAddToInt => "ichecked_add_to_int",
            ICheckedSubToInt => "ichecked_sub_to_int",
            ICheckedMulToInt => "ichecked_mul_to_int",
            ICheckedNumericChainToInt => "ichecked_numeric_chain_to_int",
            ICheckedPow => "ichecked_pow",
            ICheckedDiv => "ichecked_div",
            IDiv => "idiv",
            ISDiv => "isdiv",
            ISMod => "ismod",
            IPow => "ipow",
            INeg => "ineg",
            IBitAnd => "ibit_and",
            IBitOr => "ibit_or",
            IBitXor => "ibit_xor",
            IBitNot => "ibit_not",
            IShl => "ishl",
            IShrA => "ishr_a",
            FAdd => "fadd",
            FSub => "fsub",
            FMul => "fmul",
            FDiv => "fdiv",
            FPow => "fpow",
            FNeg => "fneg",
            MixedNumericBinop => "mixed_numeric_binop",
            MixedMinMax => "mixed_min_max",
            StrIncDec => "str_inc_dec",
            MixedAddInt => "mixed_add_int",
            MixedSubInt => "mixed_sub_int",
            ICmp => "icmp",
            FCmp => "fcmp",
            StrEq => "str_eq",
            StrCmp => "str_cmp",
            StrLooseEq => "str_loose_eq",
            StrictEq => "strict_eq",
            StrictNotEq => "strict_not_eq",
            LooseEq => "loose_eq",
            LooseNotEq => "loose_not_eq",
            PhpRelCmp => "php_rel_cmp",
            Spaceship => "spaceship",
            IsNull => "is_null",
            IsTruthy => "is_truthy",
            TypePredicate => "type_predicate",
            IsEmpty => "is_empty",
            InstanceOf => "instance_of",
            IToF => "i_to_f",
            FToI => "f_to_i",
            IToStr => "i_to_str",
            FToStr => "f_to_str",
            BoolToStr => "bool_to_str",
            StrToI => "str_to_i",
            StrToF => "str_to_f",
            StrToNumber => "str_to_number",
            ResourceToStr => "resource_to_str",
            Cast => "cast",
            MixedBox => "mixed_box",
            MixedClone => "mixed_clone",
            InvokerRefArg => "invoker_ref_arg",
            ArrayLocalRefCell => "array_local_ref_cell",
            MixedUnbox => "mixed_unbox",
            MixedTagOf => "mixed_tag_of",
            ArrayToMixed => "array_to_mixed",
            ArrayToPointerWords => "array_to_pointer_words",
            HashToMixed => "hash_to_mixed",
            MixedCastBool => "mixed_cast_bool",
            MixedCastInt => "mixed_cast_int",
            MixedCastFloat => "mixed_cast_float",
            MixedCastString => "mixed_cast_string",
            StrConcat => "str_concat",
            StrAppend => "str_append",
            StrBitAnd => "str_bit_and",
            StrBitOr => "str_bit_or",
            StrBitXor => "str_bit_xor",
            StrSetOffset => "str_set_offset",
            StrLen => "str_len",
            StrPersist => "str_persist",
            StrNulGuard => "str_nul_guard",
            StrNulToEmpty => "str_nul_to_empty",
            StrCharAt => "str_char_at",
            StrInterpolate => "str_interpolate",
            ConcatReset => "concat_reset",
            WriteStrStdout => "write_str_stdout",
            ArrayNew => "array_new",
            HashNew => "hash_new",
            ArrayLen => "array_len",
            HashLen => "hash_len",
            ArrayGet => "array_get",
            ArrayPushReserved => "array_push_reserved",
            ArraySumInt => "array_sum_int",
            ArrayGetUnchecked => "array_get_unchecked",
            ArrayGetSilent => "array_get_silent",
            ArrayGetForWrite => "array_get_for_write",
            HashGet => "hash_get",
            HashGetSilent => "hash_get_silent",
            HashGetForWrite => "hash_get_for_write",
            ArrayIsset => "array_isset",
            HashIsset => "hash_isset",
            ArrayElemAddr => "array_elem_addr",
            ArraySet => "array_set",
            HashSet => "hash_set",
            HashRefElement => "hash_ref_element",
            ElemRefCell => "elem_ref_cell",
            HashBindRefElement => "hash_bind_ref_element",
            HashSetValue => "hash_set_value",
            DescriptorArgSet => "descriptor_arg_set",
            DescriptorArgKeyExists => "descriptor_arg_key_exists",
            ThrowNamedParameterOverwrite => "throw_named_parameter_overwrite",
            HashUnset => "hash_unset",
            SlotDetach => "slot_detach",
            ArrayPush => "array_push",
            MixedArrayAppend => "mixed_array_append",
            HashAppend => "hash_append",
            ArrayEnsureUnique => "array_ensure_unique",
            HashEnsureUnique => "hash_ensure_unique",
            ArrayCloneShallow => "array_clone_shallow",
            HashCloneShallow => "hash_clone_shallow",
            ArrayUnion => "array_union",
            HashUnion => "hash_union",
            ArrayHashUnion => "array_hash_union",
            HashArrayUnion => "hash_array_union",
            HashSpread => "hash_spread",
            ArrayToHash => "array_to_hash",
            MixedToHash => "mixed_to_hash",
            ArraySetMixedKey => "array_set_mixed_key",
            ArrayGetMixedKey => "array_get_mixed_key",
            ArrayGetMixedKeySilent => "array_get_mixed_key_silent",
            ArrayGetMixedKeyForWrite => "array_get_mixed_key_for_write",
            ArrayKeyExists => "array_key_exists",
            OffsetExists => "offset_exists",
            OffsetUnset => "offset_unset",
            ListUnpack => "list_unpack",
            IterStart => "iter_start",
            IterCurrentKey => "iter_current_key",
            IterCurrentValue => "iter_current_value",
            IterCurrentValueRef => "iter_current_value_ref",
            IterNext => "iter_next",
            IterEnd => "iter_end",
            IteratorMethodCall => "iterator_method_call",
            SplRuntimeCall => "spl_runtime_call",
            ObjectNew => "object_new",
            EvalObjectNew => "eval_object_new",
            ObjectCloneShallow => "object_clone_shallow",
            DynamicObjectNew => "dynamic_object_new",
            DynamicObjectNewMixed => "dynamic_object_new_mixed",
            DynamicObjectNewWithoutConstructorMixed => {
                "dynamic_object_new_without_constructor_mixed"
            }
            ReflectionMaterialize => "reflection_materialize",
            ReflRowLookup => "refl_row_lookup",
            ReflWord => "refl_word",
            ReflPoolStr => "refl_pool_str",
            ReflCallableName => "refl_callable_name",
            ReflClosureThis => "refl_closure_this",
            ReflAt => "refl_at",
            ReflectionFillMembers => "reflection_fill_members",
            ObjectHandleReserve => "object_handle_reserve",
            ObjectHandlePend => "object_handle_pend",
            ObjectHandleUnpend => "object_handle_unpend",
            CallablePtr => "callable_ptr",
            NormalizeCallable => "normalize_callable",
            PdoAdapterAddr => "pdo_adapter_addr",
            DynamicClassHasConstructor => "dynamic_class_has_constructor",
            DynamicClassIsAbstract => "dynamic_class_is_abstract",
            DynamicPdoStatementClassStatus => "dynamic_pdo_statement_class_status",
            DynamicPdoCalledClassStatus => "dynamic_pdo_called_class_status",
            DynamicPdoStatementConstructorCall => "dynamic_pdo_statement_constructor_call",
            DynamicPdoStatementInitialize => "dynamic_pdo_statement_initialize",
            PropGet => "prop_get",
            PropGetForWrite => "prop_get_for_write",
            PropInitialized => "prop_initialized",
            PropIsset => "prop_isset",
            PropSet => "prop_set",
            PropertyStoreGuard => "property_store_guard",
            PropUnset => "prop_unset",
            LoadPropRefCell => "load_prop_ref_cell",
            LoadPropRefCellChecked => "load_prop_ref_cell_checked",
            BindPropertyRefCell => "bind_property_ref_cell",
            LoadArrayElemRefCell => "load_array_elem_ref_cell",
            LoadArrayElemRefCellExisting => "load_array_elem_ref_cell_existing",
            BindRefCellPtr => "bind_ref_cell_ptr",
            BindPropRefCell => "bind_prop_ref_cell",
            AdoptRefCellPtr => "adopt_ref_cell_ptr",
            AcquireRefCell => "acquire_ref_cell",
            DynamicPropGet => "dynamic_prop_get",
            DynamicPropRefCell => "dynamic_prop_ref_cell",
            ReferenceArgumentTypeError => "reference_argument_type_error",
            DynamicPropUnset => "dynamic_prop_unset",
            DynamicPropSet => "dynamic_prop_set",
            NullsafePropGet => "nullsafe_prop_get",
            NullsafeMethodCall => "nullsafe_method_call",
            MethodLookup => "method_lookup",
            MethodCall => "method_call",
            StaticMethodCall => "static_method_call",
            EvalStaticMethodCall => "eval_static_method_call",
            EnumBackingStringToInt => "enum_backing_string_to_int",
            ArgumentStringToInt => "argument_string_to_int",
            ArgumentMixedToInt => "argument_mixed_to_int",
            ArgumentMixedToFloat => "argument_mixed_to_float",
            ArgumentMixedToUnion => "argument_mixed_to_union",
            EnumBackingMixedToInt => "enum_backing_mixed_to_int",
            PackedFieldMixedToInt => "packed_field_mixed_to_int",
            PackedFieldMixedToFloat => "packed_field_mixed_to_float",
            PackedFieldMixedToBool => "packed_field_mixed_to_bool",
            ReturnBoundaryMixedToInt => "return_boundary_mixed_to_int",
            ScalarParamGuard => "scalar_param_guard",
            PropertyBoundaryCheckedToInt => "property_boundary_checked_to_int",
            TypedLocalCheckedToInt => "typed_local_checked_to_int",
            ClassConstant => "class_constant",
            ScopedConstantGet => "scoped_constant_get",
            ClassAttrNames => "class_attr_names",
            ClassAttrArgs => "class_attr_args",
            ClassGetAttributes => "class_get_attributes",
            InstanceOfDynamic => "instance_of_dynamic",
            Call => "call",
            FunctionVariantCall => "function_variant_call",
            ClosureBind => "closure_bind",
            LanguageConstructCall => "language_construct_call",
            EvalLiteralCall => "eval_literal_call",
            EvalScopeGet => "eval_scope_get",
            EvalScopeSet => "eval_scope_set",
            EvalFunctionCall => "eval_function_call",
            EvalFunctionCallArray => "eval_function_call_array",
            EvalFunctionExists => "eval_function_exists",
            EvalClassExists => "eval_class_exists",
            EvalConstantExists => "eval_constant_exists",
            EvalConstantFetch => "eval_constant_fetch",
            EvalConstantFetchOrGlobal => "eval_constant_fetch_or_global",
            RuntimeCall => "runtime_call",
            MixedArrayGetForWrite => "mixed_array_get_for_write",
            ExternCall => "extern_call",
            ClosureNew => "closure_new",
            ClosureCapture => "closure_capture",
            ClosureCall => "closure_call",
            ExprCall => "expr_call",
            FirstClassCallableNew => "first_class_callable_new",
            CallableValueNew => "callable_value_new",
            CallableArrayNew => "callable_array_new",
            CallableDescriptorInvoke => "callable_descriptor_invoke",
            PipeCall => "pipe_call",
            PtrCast => "ptr_cast",
            PtrRead => "ptr_read",
            PtrWrite => "ptr_write",
            PtrReadString => "ptr_read_string",
            PtrWriteString => "ptr_write_string",
            PtrOffset => "ptr_offset",
            PtrCheckNonnull => "ptr_check_nonnull",
            BufferNew => "buffer_new",
            BufferLen => "buffer_len",
            BufferGet => "buffer_get",
            BufferSet => "buffer_set",
            BufferResolve => "buffer_resolve",
            BufferGetResolved => "buffer_get_resolved",
            BufferSetResolved => "buffer_set_resolved",
            BufferFree => "buffer_free",
            PackedFieldGet => "packed_field_get",
            PackedFieldSet => "packed_field_set",
            ExternGlobalLoad => "extern_global_load",
            ExternGlobalStore => "extern_global_store",
            EchoValue => "echo_value",
            PrintValue => "print_value",
            WriteStdout => "write_stdout",
            VarDump => "var_dump",
            PrintR => "print_r",
            ErrorSuppressBegin => "error_suppress_begin",
            ErrorSuppressEnd => "error_suppress_end",
            Warn => "warn",
            ThrowException => "throw_exception",
            ThrowError => "throw_error",
            ThrowErrorValue => "throw_error_value",
            ThrowTypeError => "throw_type_error",
            TryPushHandler => "try_push_handler",
            TryPopHandler => "try_pop_handler",
            CatchCurrent => "catch_current",
            CatchBind => "catch_bind",
            FinallyEnter => "finally_enter",
            FinallyExit => "finally_exit",
            FiberRuntimeCall => "fiber_runtime_call",
            GeneratorNew => "generator_new",
            GeneratorYield => "generator_yield",
            GeneratorYieldFrom => "generator_yield_from",
            GeneratorReturn => "generator_return",
            IncludeOnceMark => "include_once_mark",
            IncludeOnceGuard => "include_once_guard",
            IncludeFrameEnter => "include_frame_enter",
            IncludeFrameExit => "include_frame_exit",
            ClassLikeActivate => "class_like_activate",
            ClassPending => "class_pending",
            IncludeOnceTest => "include_once_test",
            FunctionVariantMark => "function_variant_mark",
            FunctionVariantDispatch => "function_variant_dispatch",
            Acquire => "acquire",
            Release => "release",
            ReleaseUnlessAliases => "release_unless_aliases",
            GcCollect => "gc_collect",
            GcControl => "gc_control",
            CoreBuiltin => "core_builtin",
            Move => "move",
            Borrow => "borrow",
            EnsureOwned => "ensure_owned",
            Nop => "nop",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::IterStartMetadata;
    use crate::ir::LocalSlotId;

    /// `Instruction` is built by value inside the recursive AST->EIR lowering
    /// paths, so its size feeds every lowering stack frame. Growing it past
    /// main's 112 bytes shrank the headroom enough that 2 MiB test threads
    /// overflowed on linux-aarch64. Keep provenance and future metadata inside
    /// the existing padding.
    #[test]
    fn instruction_stays_112_bytes() {
        let size = std::mem::size_of::<super::Instruction>();
        assert!(size <= 112, "Instruction grew to {size} bytes");
    }

    /// Iterator metadata must remain inside the payload space already reserved by `Immediate`.
    #[test]
    fn iter_start_metadata_stays_12_bytes() {
        assert_eq!(std::mem::size_of::<IterStartMetadata>(), 12);
    }

    /// The compact encoding must preserve every semantic field exposed to EIR consumers.
    #[test]
    fn iter_start_metadata_round_trips_slots_and_flags() {
        let metadata = IterStartMetadata::new(
            LocalSlotId::from_raw(2),
            true,
            Some(LocalSlotId::from_raw(5)),
            Some(LocalSlotId::from_raw(8)),
        );

        assert_eq!(metadata.state(), LocalSlotId::from_raw(2));
        assert!(metadata.is_by_ref());
        assert_eq!(metadata.owner(), Some(LocalSlotId::from_raw(5)));
        assert_eq!(metadata.origin(), Some(LocalSlotId::from_raw(8)));
    }

    /// Remapping a copied payload must not mutate the source instruction's value metadata.
    #[test]
    fn iter_start_metadata_copies_independently() {
        let original = IterStartMetadata::new(LocalSlotId::from_raw(2), false, None, None);
        let mut remapped = original;
        remapped.set_state(LocalSlotId::from_raw(3));
        remapped.set_owner(Some(LocalSlotId::from_raw(4)));
        remapped.set_origin(Some(LocalSlotId::from_raw(5)));

        assert_eq!(original.state(), LocalSlotId::from_raw(2));
        assert_eq!(original.owner(), None);
        assert_eq!(original.origin(), None);
        assert_eq!(remapped.state(), LocalSlotId::from_raw(3));
        assert_eq!(remapped.owner(), Some(LocalSlotId::from_raw(4)));
        assert_eq!(remapped.origin(), Some(LocalSlotId::from_raw(5)));
    }
}
