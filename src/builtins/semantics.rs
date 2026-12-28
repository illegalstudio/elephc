//! Purpose:
//! Defines backend-neutral semantic contracts shared by builtin checking, EIR
//! lowering, optimizer effects, ownership, callable dispatch, and requirements.
//!
//! Called from:
//! - `crate::builtins::spec::BuiltinSpec` for the single-source descriptor.
//! - `crate::types::checker::builtins` and `crate::ir_lower::expr` while consuming it.
//!
//! Key details:
//! - Semantic hooks see PHP types, AST arguments, EIR values/opcodes, profiles and source spans.
//! - Assembly contexts, physical registers, frame layout, ABI details, and raw symbols are absent.
//! - `PathArgument` declarations (the neutral contract's `BuiltinContract::path_arguments`,
//!   shared with the eval interpreter) make `lower_registry_call` guard string arguments against an embedded NUL byte with one
//!   `StrNulGuard` each, for every route into a registry builtin, and make
//!   `resolve_builtin_effects` report `MAY_THROW` for the `Throw` policy.

use std::fmt;

use crate::errors::CompileError;
use crate::ir::{Effects, Immediate, Op, PhpTypePredicate, RuntimeCallTarget, RuntimeFnId, ValueId};
use crate::parser::ast::Expr;
use crate::span::Span;
use crate::types::PhpType;

#[path = "semantics/numeric.rs"]
mod numeric;
pub use numeric::normalize_numeric_result;

#[path = "semantics/comparisons.rs"]
mod comparisons;
pub use comparisons::comparison_boundary_effects;

#[cfg(test)]
#[path = "semantics/profile_tests.rs"]
mod profile_tests;

pub use crate::builtins::requirements::{
    file_get_contents_requirements, file_put_contents_requirements, fopen_requirements,
    fsockopen_requirements, parse_ini_file_requirements, stream_filter_requirements, unlink_requirements, BuiltinRequirement,
    BuiltinRequirementInput, BuiltinRequirements, RequirementsFn,
};

/// Inputs shared by backend-neutral validation, result-type, and effect resolvers.
#[allow(dead_code)]
pub struct BuiltinSemanticInput<'a> {
    /// Immutable guarantees selected for this compilation and its runtime.
    pub semantic_profile: elephc_semantics::SemanticProfile,
    /// Invocation contract policy, independent of the physical mode of argument expressions.
    pub source_mode: crate::source::SourceMode,
    /// Canonical lower-case PHP builtin name.
    pub name: &'a str,
    /// Source-order argument expressions after common call normalization.
    pub args: &'a [Expr],
    /// Inferred PHP types in normalized source order.
    pub arg_types: &'a [PhpType],
    /// Source span of the complete call expression.
    pub span: Span,
}

/// Backend-neutral validator for argument semantics beyond signature and arity checks.
pub type ValidateFn = for<'a> fn(&BuiltinSemanticInput<'a>) -> Result<(), CompileError>;

/// Selects operation-specific argument domains while retaining the shared PHP signature.
pub type MixedInputsFn = for<'a> fn(&BuiltinSemanticInput<'a>) -> Vec<(usize, PhpType)>;

/// Backend-neutral resolver for argument- or value-dependent return types.
pub type ResultTypeFn = for<'a> fn(&BuiltinSemanticInput<'a>) -> PhpType;

/// Backend-neutral resolver for argument- or value-dependent effect summaries.
pub type EffectsFn = for<'a> fn(&BuiltinSemanticInput<'a>) -> Effects;

/// Describes how checker validation is provided for a builtin.
#[derive(Clone, Copy)]
pub enum BuiltinValidation {
    /// Run the registry-owned checker hook for validation and result inference.
    CheckerHook {
        /// Checker hook embedded in the shared semantic descriptor.
        check: crate::builtins::spec::CheckFn,
        /// Whether the hook controls argument inference order itself.
        lazy: bool,
    },
    /// Signature/arity validation is sufficient.
    SignatureOnly,
    /// Run one backend-neutral semantic validator after inferring arguments once.
    Shared(ValidateFn),
    /// Requires logical source alternatives to support the selected overloaded argument roles.
    MixedInputs(MixedInputsFn),
    /// Shares explicit cast identity with original-source evidence and full checker validation.
    ExplicitNumericCast(elephc_semantics::numeric_cast::NumericCastTarget),
    /// Preserves the original GMP integer source before native operand normalization.
    GmpIntegerCast,
}

/// Describes the single authoritative return-type resolver for a builtin.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum BuiltinResultType {
    /// Use the result recorded by the checker for this exact call site.
    Checked,
    /// Use the registry's declared `returns` type in checker and EIR.
    Declared,
    /// Resolve from normalized argument types and source constants in both consumers.
    Shared(ResultTypeFn),
}

/// Describes the single authoritative effect resolver for a builtin.
#[derive(Clone, Copy)]
pub enum BuiltinEffects {
    /// The builtin always has this precise conservative effect summary.
    Static(Effects),
    /// Resolve effects from normalized argument types and source constants.
    Shared(EffectsFn),
}

/// Describes ownership and argument-aliasing of the builtin result.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinResultOwnership {
    /// Scalar or otherwise non-refcounted result.
    NonHeap,
    /// Fresh caller-owned result that aliases no argument.
    Fresh,
    /// Borrowed result owned by runtime or persistent storage.
    Borrowed,
    /// Non-fresh result guaranteed not to alias an argument.
    Independent,
    /// Result may alias the listed zero-based argument positions.
    Aliases(&'static [usize]),
    /// Result may conservatively alias any argument storage.
    MayAliasArguments,
}

/// Explains whether and how a builtin participates in dynamic callable dispatch.
pub type CallableSourceFn = for<'a> fn(Option<&'a PhpType>) -> bool;

/// Explains whether and how a builtin participates in dynamic callable dispatch.
#[derive(Clone, Copy, Debug)]
pub enum BuiltinCallablePolicy {
    /// Direct, first-class, and runtime-known dynamic callable paths are supported.
    Dynamic(CallableSourceFn),
    /// Dynamic dispatch needs the full lowering context for object and numeric operator graphs.
    Prepared(CallableSourceFn),
    /// Only direct calls work; PHP forbids first-class and generic dynamic invocation.
    DirectOnly(&'static str),
    /// Dynamic dispatch eligibility is defined by the typed builtin target descriptor.
    DynamicRuntime(RuntimeFnId),
    /// Direct and first-class calls work, but runtime-selected names are unsupported.
    StaticOnly(&'static str),
}

/// Declares the backend-neutral implementation shape selected for a builtin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinTargetStrategy {
    /// Lower directly to one existing general-purpose EIR operation.
    EirPrimitive,
    /// Lower to a graph of reusable EIR operations and control flow.
    EirGraph,
    /// Lower through a typed runtime call whose ABI is resolved by the backend.
    RuntimeCall,
}

/// Declares which supported compiler targets implement the builtin semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinTargetSupport {
    /// The semantic strategy is valid on all five supported compiler targets.
    All,
    /// The builtin is valid on the three executable hosts but explicitly refused on iOS.
    HostOnly,
    /// The semantic strategy is valid on Linux AArch64 and Linux x86_64 only.
    Linux,
    /// The semantic strategy is valid on macOS AArch64 only.
    MacOs,
}

/// Runtime functions that a backend-neutral lowering may emit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinRuntimeFunctions {
    /// The lowering emits no `RuntimeFnId` operation.
    None,
    /// The lowering may emit one runtime function.
    One(RuntimeFnId),
}

/// The NUL-byte policy of a path-like argument is a neutral fact shared with the eval
/// interpreter, so it lives in `elephc-builtin-contract` (`BuiltinContract::path_arguments`).
pub use elephc_builtin_contract::{PathArgument, PathNulPolicy};

/// Returns whether an argument expression is a string literal that cannot contain a NUL byte.
fn is_nul_free_literal(expr: &Expr) -> bool {
    matches!(&expr.kind, crate::parser::ast::ExprKind::StringLiteral(text) if !text.contains('\0'))
}

/// Selects source-order argument preparation needed before semantic EIR lowering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinArgumentLowering {
    /// Use shared signature planning and ordinary source-order evaluation.
    Standard,
    /// Preserve concrete values and nullable types for runtime PHP parameter conversion.
    PreserveValues,
    /// Keep source storage without scalar binding or runtime-parser capture allocations.
    PreserveUncoerced,
    /// Preserve original numeric argument kinds only when a numeric domain guarantee applies.
    NumericParameters(elephc_semantics::numeric_domains::NumericOperator),
    /// Materialize every regular default through shared planning, including positional calls.
    MaterializeDefaults,
    /// Drop the unsupported statically-default count mode after shared planning.
    Count,
    /// Preserve date's literal-format specialization inputs.
    Date,
    /// Preserve JSON source storage and own any boxed string conversion through the call.
    JsonSource,
    /// Preserve getenv's nullable name until runtime selects lookup or enumeration.
    Getenv,
    /// Keep a nullable operand whose null changes the call's meaning boxed until the backend
    /// tests it at run time (`strtok()`'s `$token`, `version_compare()`'s `$operator`).
    ///
    /// Shared planning would convert a `?string` argument to a string, turning a null that
    /// is only known at run time into `""`. The operand's nullable type comes from the
    /// runtime target's `refine_first_class_callable_sig`, so direct calls and generated
    /// callable wrappers agree.
    PreserveNullable,
    /// Keep source-sensitive omitted PCNTL defaults absent after named/spread planning.
    PcntlPreserveOmitted,
    /// Keep omitted trailing defaults absent after named/spread planning, for a builtin whose
    /// PHP behaviour depends on whether an optional argument was passed at all (the CSV
    /// builtins raise the `$escape` deprecation only when `$escape` is omitted). A run-time
    /// spread, whose omitted arguments are unknown, binds as `Standard` instead.
    PreserveOmitted,
    /// Lower a statically known callback descriptor before its subject.
    PregReplaceCallback,
    /// Keep positional regex operands in raw source order.
    PositionalRegex,
    /// Preserve by-reference array storage while lowering user-comparator sorts.
    UserValueSort,
    /// Promote a packed by-reference array before reverse key sorting preserves its keys.
    ReverseKeySort,
    /// Promote a packed list before a sort or walk that observes its implicit integer keys.
    PreservePackedKeys,
    /// Promote the by-reference OpenSSL tag target before ordinary argument planning.
    OpensslEncrypt,
    /// Promote a typed `array_splice()` receiver whose `$replacement` changes the element type.
    ///
    /// PHP's `array_splice($a, 1, 1, ["x"])` on `$a = [1, 2, 3]` leaves a heterogeneous
    /// `[1, "x", 3]`. elephc types an indexed array at its payload slot, so that promotion has
    /// to happen to the receiver LOCAL before the call: the slot widens to `array<mixed>` and
    /// `__rt_array_to_mixed` re-boxes the live payloads. Only the argument lowering can see both
    /// the receiver and the replacement, which is why it is a registry-owned strategy rather
    /// than a per-argument rule.
    ArraySplice,
    /// Keep write-only output operands boxed so reading their place creates no payload lease.
    WriteOnlyMixedOutputs(&'static [usize]),
    /// Type an unannotated `xml_set_*_handler()` closure's parameters from the SAX event
    /// it receives, so the EIR closure signature matches what the checker hook validated.
    XmlHandlerSetter,
    /// Lower a bare-`array` argument through `array_values()` first, for a builtin that reads
    /// only its VALUES, in order.
    ///
    /// A declared `array` is `array<mixed>|array<mixed, mixed>`: boxed storage whose layout —
    /// packed or hash — is known only at run time. Builtins that never look at keys (`max`,
    /// `vsprintf`, `array_count_values`, ...) have typed `array<mixed>` paths and none for a boxed
    /// operand, so they either refused a bare array or read the cell as a raw array: `vsprintf`
    /// printed `0-0` for `["x", "y"]`. `array_values()` already dispatches on the runtime layout
    /// and yields an owned `array<mixed>` list, which is exactly what those paths take.
    ///
    /// `sole` limits it to a call where this is the ONLY argument — `max($a)`, not `max($a, $b)`,
    /// where the array itself is the value compared and its keys come back with it.
    BareArrayValues { arg: usize, sole: bool },
    /// Convert a weakly bound Stringable object while preserving the other union alternatives.
    /// Strict callers keep their original operand for the ordinary parameter diagnostic.
    /// The descriptor must retain the observable effects of user conversion callbacks.
    WeakStringUnion { arg: usize },
    /// Bind the receiver to its hidden internal-array-pointer cursor slot.
    ///
    /// PHP's `key`/`current`/`next`/`prev`/`reset`/`end` read and move a per-array
    /// cursor that has no place in elephc's array headers, so lowering resolves the
    /// receiver to a plain local and pairs it with a compiler-allocated cursor slot
    /// instead of passing the array alone.
    ArrayInternalPointer(ArrayPointerOp),
}

impl BuiltinArgumentLowering {
    /// Resolves profile-sensitive preparation before any source argument can be coerced.
    pub(crate) fn with_semantics(self, profile: elephc_semantics::SemanticProfile,
        source_mode: crate::source::SourceMode) -> Self {
        match self {
            Self::NumericParameters(operator) => {
                if crate::semantics::numeric::operator_rule(profile, source_mode, operator).is_some() {
                    Self::PreserveUncoerced
                } else { Self::Standard }
            }
            other => other,
        }
    }
}

/// One PHP internal-array-pointer operation, selected by the registry declaration.
///
/// Lowering reads this instead of matching on the PHP function name, so the six
/// builtins stay distinguishable through typed metadata all the way to EIR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrayPointerOp {
    /// `key($array)`: box the key under the cursor, or null when it is invalid.
    Key,
    /// `current($array)`: box the value under the cursor, or false when it is invalid.
    Current,
    /// `next(&$array)`: advance the cursor one position, then read it.
    Next,
    /// `prev(&$array)`: rewind the cursor one position, then read it.
    Prev,
    /// `reset(&$array)`: move the cursor to the first element, then read it.
    Reset,
    /// `end(&$array)`: move the cursor to the last element, then read it.
    End,
}

impl ArrayPointerOp {
    /// Returns the seek mode consumed by `__rt_array_ptr_seek`, or `None` for pure reads.
    ///
    /// `Key` and `Current` never move the cursor, so they have no seek mode; the other
    /// four map onto the `ARRAY_PTR_SEEK_*` constants owned by the runtime emitter.
    pub const fn seek_mode(self) -> Option<i64> {
        match self {
            ArrayPointerOp::Key | ArrayPointerOp::Current => None,
            ArrayPointerOp::Reset => Some(0),
            ArrayPointerOp::End => Some(1),
            ArrayPointerOp::Next => Some(2),
            ArrayPointerOp::Prev => Some(3),
        }
    }

    /// Returns whether the operation reports the cursor's key rather than its value.
    pub const fn reads_key(self) -> bool {
        matches!(self, ArrayPointerOp::Key)
    }
}

impl BuiltinRuntimeFunctions {
    /// Returns whether this semantic descriptor may emit the requested runtime function.
    pub fn contains(self, runtime_fn: RuntimeFnId) -> bool {
        match self {
            BuiltinRuntimeFunctions::None => false,
            BuiltinRuntimeFunctions::One(candidate) => candidate == runtime_fn,
        }
    }
}

/// One value produced by backend-neutral builtin EIR lowering.
#[derive(Debug, Clone, Copy)]
pub struct LoweredBuiltinValue {
    /// SSA value produced by the lowering.
    pub value: ValueId,
}

/// Error returned when checked builtin semantics cannot be represented in EIR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinLoweringError {
    message: String,
}

impl BuiltinLoweringError {
    /// Creates an explicit semantic-lowering error with user-facing context.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for BuiltinLoweringError {
    /// Formats the backend-neutral lowering diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Minimal EIR construction surface exposed to builtin semantic lowering.
pub trait BuiltinLoweringContext {
    /// Returns the immutable semantic identity of the compiled module.
    fn semantic_profile(&self) -> elephc_semantics::SemanticProfile;

    /// Identifies whether the operation implements a user builtin contract or trusted PHP code.
    fn source_mode(&self) -> crate::source::SourceMode;

    /// Identifies a prepared public builtin body or invocation rather than an ordinary source call.
    fn uses_prepared_builtin_semantics(&self) -> bool { false }

    /// Guards original numeric argument kinds through the full rooted EIR control-flow path.
    fn emit_numeric_domain_guard(
        &mut self, _operator: elephc_semantics::numeric_domains::NumericOperator, _operands: &[ValueId],
        _source_mode: crate::source::SourceMode, _span: Span,
    ) -> Result<(), BuiltinLoweringError> {
        Err(BuiltinLoweringError::new("numeric argument guards require a prepared builtin wrapper"))
    }

    /// Guards one original builtin key after normalized arguments have been evaluated and rooted.
    fn emit_array_key_guard(&mut self, _input: super::array_key_inputs::ArrayKeyInput,
        _operands: &[ValueId], _span: Span) -> Result<(), BuiltinLoweringError> {
        Err(BuiltinLoweringError::new("array key guards require a prepared builtin context"))
    }

    /// Lowers an operator graph over borrowed operands after argument evaluation has finished.
    fn emit_numeric_binary(
        &mut self, left: ValueId, operation: crate::parser::ast::BinOp, right: ValueId,
        source_mode: crate::source::SourceMode, span: Span,
    ) -> Result<LoweredBuiltinValue, BuiltinLoweringError>;

    /// Applies an explicit numeric cast after source-order argument evaluation and owner rooting.
    fn emit_numeric_cast(&mut self, _target: elephc_semantics::numeric_cast::NumericCastTarget,
        _value: ValueId, _base: Option<ValueId>, _source_mode: crate::source::SourceMode, _span: Span)
        -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
        Err(BuiltinLoweringError::new("checked numeric casts require a prepared builtin wrapper"))
    }

    /// Uses the full explicit scalar cast graph for a borrowed, already evaluated operand.
    fn emit_scalar_cast(&mut self, _target: &crate::parser::ast::CastType, _value: ValueId,
        _source_mode: crate::source::SourceMode, _span: Span) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
        Err(BuiltinLoweringError::new("scalar conversion requires a prepared builtin wrapper"))
    }

    /// Converts an evaluated settype operand before publishing it to its original reference binding.
    fn emit_settype_conversion(&mut self, _value: ValueId, _target: ValueId,
        _source_mode: crate::source::SourceMode, _span: Span) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
        Err(BuiltinLoweringError::new("checked settype requires a prepared builtin wrapper"))
    }

    /// Returns the current source path when the lowering owns a user-written call site.
    fn source_path(&self) -> Option<&str> {
        None
    }

    /// Returns the active PHP profile's `E_ALL` mask for profile-sensitive defaults.
    fn error_reporting_mask(&self) -> i64 {
        crate::php_version::PhpVersion::default().error_reporting_mask()
    }

    /// Returns the active PHP profile's `PHP_VERSION_ID` for profile-sensitive diagnostics.
    fn php_version_id(&self) -> i64 {
        i64::from(crate::php_version::PhpVersion::default().version_id())
    }

    /// Returns the text of an operand that is a plain string literal (`ConstStr`), if it is one.
    ///
    /// A literal path keeps its `ConstStr` definition: backend lowering of the file builtins
    /// reads it to pick the local-only or wrapper-aware code, and to settle link requirements.
    fn string_literal(&self, _value: ValueId) -> Option<String> {
        None
    }

    /// Marks an already emitted string value as borrowed from the operand it forwards.
    ///
    /// Guards such as `StrNulGuard` return their operand unchanged, so the result must not
    /// own a release of its own; the original operand keeps its owner and its cleanup.
    fn mark_value_borrowed(&mut self, _value: ValueId) {}

    /// Loads the caller-visible parameters from their current bindings for frame introspection.
    ///
    /// Synthetic callable wrappers have no PHP caller frame of their own, so the default is empty.
    fn current_frame_arguments(&mut self, _span: Span) -> Vec<ValueId> {
        Vec::new()
    }

    /// Returns the PHP type metadata attached to an existing SSA operand.
    fn value_php_type(&self, value: ValueId) -> PhpType;

    /// Returns a compile-time integer operand, when the callee's lowering can use it.
    fn constant_i64(&self, _value: ValueId) -> Option<i64> {
        None
    }

    /// Reports whether the compiled program declares the named internal class.
    ///
    /// Builtin hooks use this before selecting a prelude helper that only exists when
    /// the owning extension was detected.
    fn has_class(&self, _name: &str) -> bool {
        false
    }

    /// Reports whether the compiled program declares the named userland function.
    ///
    /// Builtin hooks use this before selecting a prelude helper that only exists when the
    /// owning extension was detected and its declarations survived reachability.
    fn has_function(&self, _name: &str) -> bool {
        false
    }

    /// Interns a class-name literal for EIR operations such as `ConstClassName`.
    fn intern_class_name(&mut self, value: &str) -> crate::ir::DataId;

    /// Interns an ordinary string literal for graph-based builtin lowering.
    fn intern_string(&mut self, value: &str) -> crate::ir::DataId;

    /// Emits one typed value-producing EIR operation with explicit effects and span.
    fn emit_value(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        php_type: PhpType,
        effects: Effects,
        span: Option<Span>,
    ) -> LoweredBuiltinValue;

    /// Emits one void EIR operation with explicit effects and source span.
    fn emit_void(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        effects: Effects,
        span: Option<Span>,
    );

    /// Emits one typed runtime operation whose symbol and ABI are backend-owned.
    fn emit_runtime_call(
        &mut self,
        target: RuntimeCallTarget,
        operands: Vec<ValueId>,
        php_type: PhpType,
        effects: Effects,
        span: Option<Span>,
    ) -> LoweredBuiltinValue;

    /// Emits a direct call to a PHP function declared by the program or an injected prelude.
    /// The name is canonical lowercase and visible operands already use callee representations.
    /// Lowering adds hidden backtrace metadata while preserving caller-owned operands.
    /// This composes builtins whose semantics live in prelude-declared PHP.
    fn emit_user_call(
        &mut self,
        name: &str,
        operands: Vec<ValueId>,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredBuiltinValue;

    /// Emits [`Self::emit_user_call`] for a lowering that created and owns `owned` (a subset
    /// of `operands`, such as `Mixed` boxes): they are parked in the unwind chain for the
    /// call, so a caught helper exception releases each exactly once, and released after
    /// the call returns. Operands not listed stay borrowed from the caller.
    fn emit_user_call_owning(
        &mut self,
        name: &str,
        operands: Vec<ValueId>,
        owned: &[ValueId],
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredBuiltinValue;

    /// Assigns `value` (typed `php_type`) to the PHP variable that `operand` was loaded
    /// from, with ordinary assignment ownership — PHP's write-only by-reference output
    /// semantics. Every variable storage kind is recognized (frame local, `static`,
    /// `global`, reference cell, extern global, eval scope); the store is routed by that
    /// kind. Returns false, emitting nothing, when the operand is not a variable load (a
    /// literal, a property read, or an omitted argument's materialized default).
    fn store_operand_local(
        &mut self,
        operand: ValueId,
        value: ValueId,
        php_type: PhpType,
        span: Option<Span>,
    ) -> bool;
}

/// Normalized builtin call consumed by backend-neutral EIR lowering.
pub struct NormalizedBuiltinCall<'a> {
    /// Immutable module guarantees retained through callable dispatch.
    pub semantic_profile: elephc_semantics::SemanticProfile,
    /// Contract source policy selected before evaluating this call's arguments.
    pub source_mode: crate::source::SourceMode,
    /// Canonical lower-case PHP builtin name.
    pub name: &'a str,
    /// EIR operands after shared named/positional/spread planning.
    pub operands: &'a [ValueId],
    /// Authoritative PHP result type resolved from the registry.
    pub result_type: &'a PhpType,
    /// Source span of the complete call expression.
    pub span: Span,
}

impl NormalizedBuiltinCall<'_> {
    /// Returns one required operand or a structured lowering error.
    pub fn operand(&self, index: usize) -> Result<ValueId, BuiltinLoweringError> {
        self.operands.get(index).copied().ok_or_else(|| {
            BuiltinLoweringError::new(format!(
                "{} lowering expected operand {} but received {} operands",
                self.name,
                index,
                self.operands.len(),
            ))
        })
    }
}

/// Backend-neutral EIR lowering hook for one normalized builtin call.
pub type BuiltinLowerFn = for<'a> fn(
    &mut dyn BuiltinLoweringContext,
    &NormalizedBuiltinCall<'a>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError>;

/// Selects the active lowering path for a registry-backed builtin.
#[derive(Clone, Copy)]
pub enum BuiltinLowering {
    /// Emit backend-neutral EIR through the registered semantic hook.
    Eir(BuiltinLowerFn),
    /// Emit the reusable PHP runtime-type predicate EIR primitive.
    TypePredicate(PhpTypePredicate),
    /// Emit one typed runtime operation using the call's normalized operands.
    Runtime(RuntimeCallTarget),
}

/// Complete shared semantic descriptor referenced by `BuiltinSpec`.
#[derive(Clone, Copy)]
pub struct BuiltinSemantics {
    /// Argument validation contract.
    pub validation: BuiltinValidation,
    /// Authoritative result-type contract.
    pub result_type: BuiltinResultType,
    /// Precise conservative effect contract.
    pub effects: BuiltinEffects,
    /// Result ownership and aliasing contract.
    pub result_ownership: BuiltinResultOwnership,
    /// Runtime/link requirements visible without inspecting a PHP function name.
    pub requirements: BuiltinRequirements,
    /// Backend-neutral implementation shape used after call normalization.
    pub target_strategy: BuiltinTargetStrategy,
    /// Explicit supported-target coverage contract.
    pub target_support: BuiltinTargetSupport,
    /// Runtime functions the backend-neutral lowering may emit.
    pub runtime_functions: BuiltinRuntimeFunctions,
    /// Original key inputs retained before array builtin normalization.
    pub array_key_input: Option<super::array_key_inputs::ArrayKeyInput>,
    /// Source-order argument preparation used before normalized semantic lowering.
    pub argument_lowering: BuiltinArgumentLowering,
    /// Callable availability contract.
    pub callable: BuiltinCallablePolicy,
    /// Backend-neutral lowering strategy.
    pub lowering: BuiltinLowering,
}

/// Embeds the registry checker contract into the shared semantic descriptor.
pub const fn with_registry_checker_contract(
    mut semantics: BuiltinSemantics,
    check: Option<crate::builtins::spec::CheckFn>,
    lazy: bool,
) -> BuiltinSemantics {
    if let Some(check) = check {
        semantics.validation = BuiltinValidation::CheckerHook { check, lazy };
        if matches!(semantics.result_type, BuiltinResultType::Declared) {
            semantics.result_type = BuiltinResultType::Checked;
        }
    }
    semantics
}

/// Overrides a target's fixed requirements with a source-dependent resolver.
pub const fn with_registry_requirement_resolver(
    mut semantics: BuiltinSemantics,
    resolver: Option<RequirementsFn>,
) -> BuiltinSemantics {
    if let Some(resolver) = resolver {
        semantics.requirements = BuiltinRequirements::Shared(resolver);
    }
    semantics
}

/// Overrides ordinary source-order argument lowering with a registry-owned strategy.
pub const fn with_argument_lowering(
    mut semantics: BuiltinSemantics,
    argument_lowering: BuiltinArgumentLowering,
) -> BuiltinSemantics {
    semantics.argument_lowering = argument_lowering;
    semantics
}

/// Associates a builtin with its original-key contract while preserving its existing runtime target.
pub const fn with_array_key_input(mut semantics: BuiltinSemantics,
    input: super::array_key_inputs::ArrayKeyInput) -> BuiltinSemantics {
    semantics.array_key_input = Some(input);
    if matches!(input, super::array_key_inputs::ArrayKeyInput::Value { .. }) {
        semantics.argument_lowering = BuiltinArgumentLowering::PreserveUncoerced;
        if matches!(semantics.runtime_functions, BuiltinRuntimeFunctions::One(RuntimeFnId::ArrayKeyExists)) {
            semantics.callable = BuiltinCallablePolicy::Prepared(callable_accepts_any_source);
        }
    }
    semantics
}

/// Builds the complete semantic descriptor for a fresh `Str -> Str` runtime transform.
pub const fn unary_string_runtime(
    target: RuntimeCallTarget,
    effects: Effects,
) -> BuiltinSemantics {
    BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Static(effects),
        result_ownership: BuiltinResultOwnership::Fresh,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::RuntimeCall,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        array_key_input: None,
        argument_lowering: BuiltinArgumentLowering::Standard,
        callable: BuiltinCallablePolicy::Dynamic(callable_accepts_string_coercible_source),
        lowering: BuiltinLowering::Runtime(target),
    }
}

/// Builds the complete shared descriptor for one typed builtin backend target.
pub const fn runtime_fn_semantics(target: RuntimeFnId) -> BuiltinSemantics {
    BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Static(target.effects()),
        result_ownership: target.result_ownership(),
        requirements: BuiltinRequirements::Static(target.requirements()),
        target_strategy: BuiltinTargetStrategy::RuntimeCall,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::One(target),
        array_key_input: None,
        argument_lowering: if target.uses_mbstring_runtime() {
            BuiltinArgumentLowering::PreserveValues
        } else { BuiltinArgumentLowering::Standard },
        callable: if target.runtime_callable_supported() {
            BuiltinCallablePolicy::DynamicRuntime(target)
        } else {
            BuiltinCallablePolicy::StaticOnly(
                "typed backend operation has no runtime-selected wrapper contract",
            )
        },
        lowering: BuiltinLowering::Runtime(RuntimeCallTarget::Function(target)),
    }
}

/// Builds EIR-graph semantics that forward raw operands to one typed runtime target.
///
/// The target keeps its argument ABI, effects, result ownership, requirements and dynamic
/// callable policy. Only the lowering route changes: no PHP builtin-call operand pins or
/// copies are materialized around a helper that only reads its arguments.
pub const fn eir_runtime_semantics(
    target: RuntimeFnId,
    lower: BuiltinLowerFn,
) -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(target);
    semantics.target_strategy = BuiltinTargetStrategy::EirGraph;
    semantics.lowering = BuiltinLowering::Eir(lower);
    semantics
}

/// Builds runtime-call semantics for a builtin that is explicitly unavailable on iOS.
pub const fn host_only_runtime_fn_semantics(target: RuntimeFnId) -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(target);
    semantics.target_support = BuiltinTargetSupport::HostOnly;
    semantics
}

/// Builds the shared descriptor for one typed PCNTL bridge operation.
pub const fn pcntl_semantics(target: crate::ir::PcntlRuntime) -> BuiltinSemantics {
    let target_support = match target.target_support() {
        crate::ir::PcntlTargetSupport::All => BuiltinTargetSupport::HostOnly,
        crate::ir::PcntlTargetSupport::Linux => BuiltinTargetSupport::Linux,
        crate::ir::PcntlTargetSupport::MacOs => BuiltinTargetSupport::MacOs,
    };
    BuiltinSemantics {
        validation: BuiltinValidation::Shared(validate_pcntl_scalar_arguments),
        result_type: BuiltinResultType::Declared,
        effects: match target {
            crate::ir::PcntlRuntime::StrError | crate::ir::PcntlRuntime::PosixStrError => {
                BuiltinEffects::Shared(pcntl_strerror_effects)
            }
            _ => BuiltinEffects::Static(target.effects()),
        },
        result_ownership: target.result_ownership(),
        requirements: BuiltinRequirements::Static(&[BuiltinRequirement::Bridge("elephc_pcntl")]),
        target_strategy: BuiltinTargetStrategy::RuntimeCall,
        target_support,
        runtime_functions: BuiltinRuntimeFunctions::None,
        array_key_input: None,
        argument_lowering: BuiltinArgumentLowering::Standard,
        callable: BuiltinCallablePolicy::StaticOnly(
            "PCNTL callbacks use a dedicated process-runtime ABI",
        ),
        lowering: BuiltinLowering::Runtime(RuntimeCallTarget::Pcntl(target)),
    }
}

/// Adds `MAY_THROW` to the strerror allocation when the operand can be a refused string.
///
/// The `int` parameter guard throws `TypeError` for non-numeric strings and for boxed arrays,
/// objects, resources and closures before the bridge runs, so a store before the call must stay
/// visible to a catch block. Only int-like operands keep the throw-free contract.
fn pcntl_strerror_effects(input: &BuiltinSemanticInput<'_>) -> Effects {
    let effects = crate::ir::PcntlRuntime::StrError.effects();
    if input.arg_types.iter().any(|ty| {
        matches!(ty.codegen_repr(), PhpType::Str | PhpType::Mixed | PhpType::Union(_))
    }) {
        return effects | Effects::MAY_THROW;
    }
    effects
}

/// Rejects values that the PCNTL scalar ABI cannot coerce through PHP integer semantics.
fn validate_pcntl_scalar_arguments(input: &BuiltinSemanticInput<'_>) -> Result<(), CompileError> {
    for (index, ty) in input.arg_types.iter().enumerate() {
        if !matches!(
            ty.codegen_repr(),
            PhpType::Int
                | PhpType::Bool
                | PhpType::Void
                | PhpType::Float
                | PhpType::TaggedScalar
                | PhpType::Str
                | PhpType::Mixed
                | PhpType::Union(_)
        ) {
            return Err(CompileError::new(
                input.span,
                &format!(
                    "{}() argument {} must be int-compatible",
                    input.name,
                    index + 1
                ),
            ));
        }
    }
    Ok(())
}

/// Builds the complete shared descriptor for one PHP internal-array-pointer builtin.
///
/// The six pointer builtins are lowered as a unit by
/// `BuiltinArgumentLowering::ArrayInternalPointer`, which resolves the receiver to a
/// plain local, pairs it with that local's hidden cursor slot, and emits the typed
/// `ArrayPtrSeek` / `ArrayPtrKey` / `ArrayPtrValue` runtime calls itself. Two
/// consequences are encoded here:
///
/// - `runtime_functions` stays `None`. The declared arity is one PHP argument, but the
///   emitted runtime calls carry two or three operands; publishing an inventory entry
///   would bind that one-argument arity onto the runtime signature and fail EIR
///   validation.
/// - `callable` is `StaticOnly`. A runtime-selected name has no receiver expression, so
///   there is no local to attach a cursor to.
pub const fn array_pointer_semantics(
    op: ArrayPointerOp,
    target: RuntimeFnId,
) -> BuiltinSemantics {
    BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Static(target.effects()),
        result_ownership: BuiltinResultOwnership::Fresh,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::RuntimeCall,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        array_key_input: None,
        argument_lowering: BuiltinArgumentLowering::ArrayInternalPointer(op),
        callable: BuiltinCallablePolicy::StaticOnly(
            "the internal array pointer needs a named array variable receiver",
        ),
        lowering: BuiltinLowering::Runtime(RuntimeCallTarget::Function(target)),
    }
}

/// Builds shared semantics for a PHP runtime-type predicate.
pub const fn type_predicate_semantics(predicate: PhpTypePredicate) -> BuiltinSemantics {
    BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Shared(type_predicate_effects),
        result_ownership: BuiltinResultOwnership::NonHeap,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirPrimitive,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        array_key_input: None,
        argument_lowering: BuiltinArgumentLowering::Standard,
        callable: BuiltinCallablePolicy::Dynamic(callable_accepts_any_source),
        lowering: BuiltinLowering::TypePredicate(predicate),
    }
}

/// Builds the shared descriptor for an internal compiler primitive lowered to one EIR operation.
///
/// Internal primitives are direct-call-only implementation details used by generated preludes.
/// Callers provide the conservative effect and ownership contracts because those differ between
/// pointer identities, fresh callable/object values, and constructor-invoking operations.
pub const fn internal_eir_semantics(
    lower: BuiltinLowerFn,
    effects: Effects,
    result_ownership: BuiltinResultOwnership,
) -> BuiltinSemantics {
    BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Static(effects),
        result_ownership,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirPrimitive,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        array_key_input: None,
        argument_lowering: BuiltinArgumentLowering::Standard,
        callable: BuiltinCallablePolicy::StaticOnly("internal compiler primitive"),
        lowering: BuiltinLowering::Eir(lower),
    }
}

/// Returns the conservative effect contract of a runtime type predicate.
fn type_predicate_effects(_input: &BuiltinSemanticInput<'_>) -> Effects {
    Op::TypePredicate.default_effects()
}

/// Accepts every source representation for a fully generic callable wrapper.
pub fn callable_accepts_any_source(_source: Option<&PhpType>) -> bool {
    true
}

/// Accepts the sources a `Str -> Str` transform's wrapper can coerce to its string parameter.
///
/// A bare `array` hands its callback boxed elements, so `array_map($name, $bare)` asks for a
/// wrapper over `mixed`. Refusing it took `strtoupper` out of the runtime case table and the call
/// died with "array_map callback string does not name a supported callable"; the wrapper's own
/// call to the transform converts the boxed element exactly as a direct call does.
pub fn callable_accepts_string_coercible_source(source: Option<&PhpType>) -> bool {
    source.is_none_or(|source| {
        matches!(source.codegen_repr(), PhpType::Str | PhpType::Mixed | PhpType::Union(_))
    })
}

/// Accepts the dynamic string-like sources supported by shared `strlen` validation.
pub fn callable_accepts_strlen_source(source: Option<&PhpType>) -> bool {
    source.is_none_or(|source| {
        matches!(
            source.codegen_repr(),
            PhpType::Mixed | PhpType::Str | PhpType::Union(_)
        )
    })
}

/// Lowers one registry builtin through its complete backend-neutral semantic descriptor.
pub fn lower_registry_call(
    ctx: &mut dyn BuiltinLoweringContext,
    def: &crate::builtins::registry::BuiltinDef,
    operands: &[ValueId],
    result_type: &PhpType,
    span: Span,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let source_mode = ctx.source_mode();
    lower_registry_call_with_source_mode(ctx, def, operands, result_type, span, source_mode)
}

/// Applies an explicit invocation contract without changing how argument expressions are lowered.
pub fn lower_registry_call_with_source_mode(
    ctx: &mut dyn BuiltinLoweringContext,
    def: &crate::builtins::registry::BuiltinDef,
    operands: &[ValueId], result_type: &PhpType, span: Span,
    source_mode: crate::source::SourceMode,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    // Every route to a registry builtin (direct call, first-class callable, `call_user_func`,
    // string callable) lowers through here, so the NUL-byte guard is declared once per builtin.
    let guarded_operands = guard_path_operands(ctx, def, operands, span);
    let operands: &[ValueId] = &guarded_operands;
    let arg_types = operands
        .iter()
        .map(|operand| ctx.value_php_type(*operand))
        .collect::<Vec<_>>();
    let semantic_input = BuiltinSemanticInput {
        semantic_profile: ctx.semantic_profile(),
        source_mode,
        name: def.name,
        args: &[],
        arg_types: &arg_types,
        span,
    };
    let effects = resolve_builtin_effects(def, &semantic_input);
    let resolved_result_type = match def.spec.semantics.result_type {
        BuiltinResultType::Checked => result_type.clone(),
        BuiltinResultType::Declared => def.return_type.clone(),
        BuiltinResultType::Shared(resolve) => resolve(&semantic_input),
    };
    let normalized = NormalizedBuiltinCall {
        semantic_profile: semantic_input.semantic_profile,
        source_mode,
        name: def.name,
        operands,
        result_type: &resolved_result_type,
        span,
    };
    if ctx.semantic_profile().contains(elephc_semantics::StrictFeature::ArrayKeys) {
        if let Some(input @ super::array_key_inputs::ArrayKeyInput::Value { .. }) = def.spec.semantics.array_key_input {
            ctx.emit_array_key_guard(input, operands, span)?;
        }
    }
    match def.spec.semantics.lowering {
        BuiltinLowering::Eir(lower) => lower(ctx, &normalized),
        BuiltinLowering::TypePredicate(predicate) => Ok(ctx.emit_value(
            Op::TypePredicate,
            vec![normalized.operand(0)?],
            Some(Immediate::TypePredicate(predicate)),
            resolved_result_type.clone(),
            Op::TypePredicate.default_effects(),
            Some(span),
        )),
        BuiltinLowering::Runtime(target) => Ok(ctx.emit_runtime_call(
            target,
            operands.to_vec(),
            resolved_result_type,
            effects,
            Some(span),
        )),
    }
}

/// Wraps each declared path argument of a registry call in a `StrNulGuard` (`Throw`) or a
/// `StrNulToEmpty` (`ReturnFalse`).
///
/// Only operands that are already `Str` are guarded: an int, a null or a `Stringable` object
/// keeps the conversion it has always had. The guard returns the operand itself (or the empty
/// string under `ReturnFalse` when a NUL is found), so the call below consumes the guarded value
/// while the original operand keeps its owner and its post-call release. The `ValueError` text
/// is built from the contract's function and parameter names, never retyped per builtin.
fn guard_path_operands(
    ctx: &mut dyn BuiltinLoweringContext,
    def: &crate::builtins::registry::BuiltinDef,
    operands: &[ValueId],
    span: Span,
) -> Vec<ValueId> {
    let mut guarded = operands.to_vec();
    for argument in def.spec.path_arguments() {
        let Some(&operand) = operands.get(argument.index) else {
            continue;
        };
        if ctx.value_php_type(operand).codegen_repr() != PhpType::Str {
            continue;
        }
        // A literal without a NUL byte cannot be refused: leave it untouched so the call keeps
        // seeing the `ConstStr` it specializes on, and pays nothing at run time.
        if ctx.string_literal(operand).is_some_and(|text| !text.contains('\0')) {
            continue;
        }
        let (op, immediate) = match argument.policy {
            PathNulPolicy::Throw => {
                let message = path_nul_message(ctx, def, argument);
                (Op::StrNulGuard, Some(Immediate::Data(ctx.intern_string(&message))))
            }
            PathNulPolicy::ReturnFalse => (Op::StrNulToEmpty, None),
        };
        let value = ctx.emit_value(
            op,
            vec![operand],
            immediate,
            PhpType::Str,
            op.default_effects(),
            Some(span),
        );
        ctx.mark_value_borrowed(value.value);
        guarded[argument.index] = value.value;
    }
    guarded
}

/// Builds php's `<fn>(): Argument #N ($param) must not contain any null bytes` text with the
/// neutral contract's builder, which the eval interpreter shares.
fn path_nul_message(
    ctx: &dyn BuiltinLoweringContext,
    def: &crate::builtins::registry::BuiltinDef,
    argument: &PathArgument,
) -> String {
    let contract: &elephc_builtin_contract::BuiltinContract = &def.spec;
    elephc_builtin_contract::path_nul_message(contract, argument, ctx.php_version_id())
}

/// Reports whether a declared path argument can make the call throw at run time.
///
/// A string literal without a NUL byte never does; anything that may hold a NUL (a variable,
/// an expression, an erased `mixed`) does. Without source arguments (the EIR re-resolution) the
/// operand types decide, and a non-string operand keeps its old conversion without a guard.
fn path_argument_may_throw(argument: &PathArgument, input: &BuiltinSemanticInput<'_>) -> bool {
    if argument.policy != PathNulPolicy::Throw {
        return false;
    }
    let positional = input.args.iter().all(|arg| {
        !matches!(
            arg.kind,
            crate::parser::ast::ExprKind::NamedArg { .. } | crate::parser::ast::ExprKind::Spread(_)
        )
    });
    if positional {
        if let Some(arg) = input.args.get(argument.index) {
            return !is_nul_free_literal(arg);
        }
    }
    input.arg_types.get(argument.index).is_none_or(|ty| {
        matches!(ty.codegen_repr(), PhpType::Str | PhpType::Mixed | PhpType::Union(_))
    })
}

/// Resolves a builtin's declared effects and adds weak float-to-int diagnostics.
pub fn resolve_builtin_effects(
    def: &crate::builtins::registry::BuiltinDef,
    input: &BuiltinSemanticInput<'_>,
) -> Effects {
    let mut effects = match def.spec.semantics.effects {
        BuiltinEffects::Static(effects) => effects,
        BuiltinEffects::Shared(resolve) => resolve(input),
    };
    effects |= comparison_boundary_effects(def, input);
    if input.semantic_profile.contains(elephc_semantics::StrictFeature::ArrayKeys)
        && def.spec.semantics.array_key_input.is_some() {
        effects |= Op::ThrowTypeError.default_effects();
    }
    let weak_float_int = def
        .params
        .iter()
        .zip(input.arg_types.iter())
        .enumerate()
        .any(|(index, ((_, expected), actual))| {
            php_type_accepts_int(expected)
                && (php_type_may_be_float(actual)
                    || input
                        .args
                        .get(index)
                        .is_some_and(|arg| !expr_is_definitely_non_float(arg)))
        });
    if weak_float_int {
        effects |= Effects::MAY_WARN | Effects::MAY_THROW;
    }
    // A path argument that may hold a NUL byte makes the call throw php's `ValueError`, so a
    // surrounding try/catch must not be pruned and operand pins must cover the call.
    if def
        .spec
        .path_arguments()
        .iter()
        .any(|argument| path_argument_may_throw(argument, input))
    {
        effects |= Effects::MAY_THROW | Effects::ALLOC_HEAP | Effects::WRITES_GLOBAL;
    }
    effects
}

/// Returns whether an optimizer expression is certainly unable to produce a float.
fn expr_is_definitely_non_float(expr: &Expr) -> bool {
    matches!(
        &expr.kind,
        crate::parser::ast::ExprKind::StringLiteral(_)
            | crate::parser::ast::ExprKind::IntLiteral(_)
            | crate::parser::ast::ExprKind::BoolLiteral(_)
            | crate::parser::ast::ExprKind::Null
    )
}

/// Returns whether a declared builtin parameter accepts an integer.
fn php_type_accepts_int(ty: &PhpType) -> bool {
    match ty {
        PhpType::Int => true,
        PhpType::Union(members) => members.iter().any(php_type_accepts_int),
        _ => false,
    }
}

/// Returns whether an inferred argument can reach weak integer coercion as a float.
fn php_type_may_be_float(ty: &PhpType) -> bool {
    match ty.codegen_repr() {
        PhpType::Float | PhpType::Mixed => true,
        PhpType::Union(members) => members.iter().any(php_type_may_be_float),
        _ => false,
    }
}

/// Returns neutral semantics for registry plumbing probes compiled only in tests.
#[cfg(test)]
pub(crate) const fn test_probe_semantics() -> BuiltinSemantics {
    BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Static(Effects::empty()),
        result_ownership: BuiltinResultOwnership::MayAliasArguments,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirGraph,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        array_key_input: None,
        argument_lowering: BuiltinArgumentLowering::Standard,
        callable: BuiltinCallablePolicy::StaticOnly("test-only registry probe"),
        lowering: BuiltinLowering::Eir(lower_test_probe),
    }
}

/// Returns test-only registry probe semantics with the requested ownership contract.
#[cfg(test)]
pub(crate) const fn test_probe_semantics_with_ownership(
    result_ownership: BuiltinResultOwnership,
) -> BuiltinSemantics {
    let mut semantics = test_probe_semantics();
    semantics.result_ownership = result_ownership;
    semantics
}

/// Returns test-only registry semantics that conservatively model by-reference mutation.
#[cfg(test)]
pub(crate) const fn test_probe_by_ref_semantics() -> BuiltinSemantics {
    let mut semantics = test_probe_semantics();
    semantics.effects = BuiltinEffects::Static(Effects::WRITES_HEAP);
    semantics
}

/// Rejects accidental lowering of a registry plumbing probe.
#[cfg(test)]
fn lower_test_probe(
    _ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    Err(BuiltinLoweringError::new(format!(
        "test-only builtin {} cannot be lowered",
        call.name,
    )))
}

impl BuiltinSemantics {
    /// Identifies reference operands whose successful runtime operation leaves an array.
    pub const fn preserves_array_reference(self, index: usize) -> bool {
        match self.lowering {
            BuiltinLowering::Runtime(RuntimeCallTarget::Function(target)) => match target {
                RuntimeFnId::ArrayMultisort => index < 2,
                RuntimeFnId::ArrayPop | RuntimeFnId::ArrayPush | RuntimeFnId::ArrayShift
                | RuntimeFnId::ArraySplice | RuntimeFnId::ArrayUnshift | RuntimeFnId::ArrayPtrSeek
                | RuntimeFnId::Arsort | RuntimeFnId::Asort | RuntimeFnId::Krsort
                | RuntimeFnId::Ksort | RuntimeFnId::Natcasesort | RuntimeFnId::Natsort
                | RuntimeFnId::Rsort | RuntimeFnId::Shuffle | RuntimeFnId::Sort
                | RuntimeFnId::Uasort | RuntimeFnId::Uksort | RuntimeFnId::Usort => index == 0,
                _ => false,
            },
            _ => false,
        }
    }
}
