//! Builtin call semantics value types shared by `ir`, `types` and `builtins`.
//! Extracted from the root crate (split step 8) so `elephc-ir` can depend on
//! `elephc-core` instead of on `builtins`/`types`.

use elephc_chopper::syntax::parser::ast::{AttributeGroup, Expr, TypeExpr};
use crate::value_model::PhpType;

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


/// Explicit runtime or linker requirement declared by builtin semantics.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinRequirement {
    /// Link a bridge/static library on demand.
    Bridge(&'static str),
    /// Link a bridge only so its PHP extension is reported as loaded.
    ///
    /// The call itself may lower natively, so this alone never enables the bridge's
    /// runtime lifecycle; EIR feature discovery adds that when a bridge call survives.
    BridgeIdentity(&'static str),
    /// Link a target-neutral system library on demand.
    SystemLibrary(&'static str),
    /// Link a macOS-only system library while Linux resolves the API from libc.
    MacOsLibrary(&'static str),
    /// Enable a named runtime feature collected from the final EIR module.
    RuntimeFeature(&'static str),
}

/// Source-level inputs used to resolve conditional runtime and linker requirements.
pub struct BuiltinRequirementInput<'a> {
    /// Source-order argument expressions after common call normalization.
    pub args: &'a [Expr],
}

/// Resolver for argument-dependent runtime and linker requirements.
pub type RequirementsFn = for<'a> fn(&BuiltinRequirementInput<'a>) -> Vec<BuiltinRequirement>;

/// Declares fixed or source-dependent runtime and linker requirements.
#[derive(Clone, Copy)]
pub enum BuiltinRequirements {
    /// Requirements that apply to every call of the builtin.
    Static(&'static [BuiltinRequirement]),
    /// Requirements selected from normalized source arguments.
    Shared(RequirementsFn),
}


/// named arguments, callable aliases, and mutation semantics.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionSig {
    pub params: Vec<(String, PhpType)>,
    pub param_type_exprs: Vec<Option<TypeExpr>>,
    pub param_attributes: Vec<Vec<AttributeGroup>>,
    pub defaults: Vec<Option<Expr>>,
    pub return_type: PhpType,
    pub declared_return: bool,
    /// `true` when declared with `function &f()` / `fn &()` — the function returns a
    /// reference (alias) to the returned lvalue rather than a copy.
    pub by_ref_return: bool,
    pub ref_params: Vec<bool>,
    pub declared_params: Vec<bool>,
    pub variadic: Option<String>,
    /// `Some(message)` if the declaration carried PHP 8.4 `#[\Deprecated]`.
    /// `Some("")` indicates the attribute was present without an explicit
    /// reason. `None` means the function/method is not deprecated.
    pub deprecation: Option<String>,
    /// `true` when the SOURCE body contained `yield` / `yield from`, recorded before any
    /// optimization runs.
    ///
    /// This is PHP's own definition of a generator function and the only sound one: it is
    /// syntactic, it includes an unreachable `yield`, and it is fixed at declaration. Two things
    /// that look like substitutes are not:
    ///
    /// - Scanning the body at LOWERING time answers `false` once a pass has pruned the last
    ///   `yield`, which is what made a folded generator compile to a plain function returning
    ///   null and hang its `foreach` (issue #673).
    /// - `return_type == Generator` conflates a generator with a FACTORY —
    ///   `function f(): Generator { return inner(); }` declares and returns a `Generator`
    ///   without being one. Treating it as a generator turns its `return` into
    ///   `Generator::getReturn()` and its `foreach` yields nothing.
    ///
    /// Always `false` for builtins, externs and synthesized signatures.
    pub is_generator: bool,
}

/// Variadic name carried by the placeholder signature of a callable parameter whose
/// callbacks disagree (see [`FunctionSig::opaque_callable`]).
const OPAQUE_CALLABLE_MARKER: &str = "\0opaque-callable";

impl FunctionSig {
    /// Builds the placeholder recorded for a callable parameter that can receive callbacks of
    /// different shapes, or callbacks the compiler cannot see.
    pub fn opaque_callable() -> Self {
        Self {
            params: Vec::new(),
            param_type_exprs: Vec::new(),
            param_attributes: Vec::new(),
            defaults: Vec::new(),
            return_type: PhpType::Mixed,
            declared_return: false,
            by_ref_return: false,
            ref_params: Vec::new(),
            declared_params: Vec::new(),
            variadic: Some(OPAQUE_CALLABLE_MARKER.to_string()),
            deprecation: None,
            is_generator: false,
        }
    }

    /// Returns whether this is the [`Self::opaque_callable`] placeholder.
    pub fn is_opaque_callable(&self) -> bool {
        self.variadic.as_deref() == Some(OPAQUE_CALLABLE_MARKER)
    }

    /// Returns whether two callback signatures describe the same invocation contract, so a
    /// callable parameter that receives both can keep one typed signature.
    pub fn same_callback_contract(&self, other: &Self) -> bool {
        self.params.len() == other.params.len()
            && self
                .params
                .iter()
                .zip(&other.params)
                .all(|((_, left), (_, right))| left == right)
            && self.ref_params == other.ref_params
            && self.declared_params == other.declared_params
            && self.defaults.len() == other.defaults.len()
            && self
                .defaults
                .iter()
                .zip(&other.defaults)
                .all(|(left, right)| left.is_some() == right.is_some())
            && self.variadic.is_some() == other.variadic.is_some()
            && self.return_type == other.return_type
            && self.by_ref_return == other.by_ref_return
            && self.is_generator == other.is_generator
    }

    /// Returns whether the CALLEE's frame owns a reference to by-value parameter `index`.
    pub fn param_is_callee_owned(&self, index: usize) -> bool {
        self.params.get(index).is_some_and(|(_, php_type)| {
            Self::parameter_needs_owned_shadow(
                php_type, self.ref_params.get(index).copied().unwrap_or(false),
            )
        })
    }

    /// Returns whether forwarding this parameter by value produces an independent result owner.
    pub fn returned_parameter_has_independent_owner(&self, index: usize) -> bool {
        let callable_cannot_alias_return = self.params.get(index).is_some_and(|(_, php_type)| {
            php_type.codegen_repr() == PhpType::Callable
                && !matches!(
                    self.return_type.codegen_repr(),
                    PhpType::Callable | PhpType::Mixed | PhpType::Union(_)
                )
        });
        self.param_is_callee_owned(index)
            || callable_cannot_alias_return
            || (!self.by_ref_return
                && self.return_type.codegen_repr() == PhpType::Mixed
                && self.params.get(index).is_some_and(|(_, php_type)| {
                    matches!(
                        php_type.codegen_repr(),
                        PhpType::Callable | PhpType::Object(_)
                    )
                }))
            || (!self.by_ref_return
                && self.ref_params.get(index).copied().unwrap_or(false)
                && self.params.get(index).is_some_and(|(_, php_type)| {
                    php_type.needs_lifetime_tracking()
                }))
    }

    /// Shares the user-call ownership boundary between caller cleanup, lowering, and inlining.
    pub fn parameter_needs_owned_shadow(php_type: &PhpType, by_ref: bool) -> bool {
        !by_ref && matches!(
            php_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed
        )
    }
}

/// If the signature is variadic, excludes the variadic slot from the count so that
/// named arguments address only the caller-visible parameters.
pub fn regular_param_count(sig: &FunctionSig) -> usize {
    let physical = if sig.variadic.is_some() {
        sig.params.len().saturating_sub(1)
    } else {
        sig.params.len()
    };
    physical.saturating_sub(usize::from(crate::func_args::sig_has_hidden_argc_param(sig)))
}

/// Returns the positional minimum through the last required caller-visible parameter.
/// Earlier defaults do not permit omitting a later required slot; hidden collectors never count.
pub fn required_param_count(sig: &FunctionSig) -> usize {
    (0..regular_param_count(sig))
        .rfind(|index| sig.defaults.get(*index).and_then(Option::as_ref).is_none())
        .map_or(0, |index| index + 1)
}

/// Finds the variadic collector slot by name rather than assuming it is last, so the
/// helpers below cannot disagree about which slot they describe.
pub fn variadic_param_index(sig: &FunctionSig) -> Option<usize> {
    let variadic_name = sig.variadic.as_ref()?;
    sig.params
        .iter()
        .position(|(name, _)| name == variadic_name)
}

/// Returns whether the collector's STORAGE can physically hold a NAMED tail entry.
pub fn variadic_storage_accepts_named_entries(sig: &FunctionSig) -> bool {
    let Some(index) = variadic_param_index(sig) else {
        return false;
    };
    match &sig.params[index].1 {
        PhpType::Array(elem) => elem.codegen_repr() == PhpType::Mixed,
        PhpType::Iterable => true,
        _ => false,
    }
}

/// Returns whether `sig` uses the binary-safe caller-owned string result ABI.
pub fn is_string_return_signature(sig: &FunctionSig) -> bool {
    sig.return_type == PhpType::Str
        && sig.variadic.is_none()
        && !sig.by_ref_return
        && !sig.ref_params.iter().any(|by_ref| *by_ref)
}

/// Retypes a variadic collector's last parameter to `array<mixed>` for callable wrappers.
pub fn callable_wrapper_sig(sig: &FunctionSig) -> FunctionSig {
    let Some(variadic_name) = sig.variadic.as_ref() else {
        return sig.clone();
    };

    let mut wrapper_sig = sig.clone();
    if let Some((name, ty)) = wrapper_sig.params.last_mut() {
        if name == variadic_name {
            if !matches!(ty, PhpType::Array(_)) {
                *ty = PhpType::Array(Box::new(PhpType::Mixed));
            }
            return wrapper_sig;
        }
    }

    let variadic_index = wrapper_sig.params.len();
    let variadic_type_expr = if wrapper_sig.param_type_exprs.len() > variadic_index {
        wrapper_sig.param_type_exprs.remove(variadic_index)
    } else {
        None
    };
    let variadic_attributes = if wrapper_sig.param_attributes.len() > variadic_index {
        wrapper_sig.param_attributes.remove(variadic_index)
    } else {
        Vec::new()
    };
    let variadic_ref = if wrapper_sig.ref_params.len() > variadic_index {
        wrapper_sig.ref_params.remove(variadic_index)
    } else {
        false
    };
    let variadic_declared = if wrapper_sig.declared_params.len() > variadic_index {
        wrapper_sig.declared_params.remove(variadic_index)
    } else {
        false
    };

    wrapper_sig.params.push((
        variadic_name.clone(),
        PhpType::Array(Box::new(PhpType::Mixed)),
    ));
    wrapper_sig.defaults.push(None);
    wrapper_sig.ref_params.push(variadic_ref);
    wrapper_sig.declared_params.push(variadic_declared);
    wrapper_sig.param_type_exprs.push(variadic_type_expr);
    wrapper_sig.param_attributes.push(variadic_attributes);
    wrapper_sig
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

/// Constructs a signature with all parameters required (no defaults).
pub fn sig_fixed(params: &[&str]) -> FunctionSig {
    sig_make(params, vec![None; params.len()], None)
}

/// Constructs a signature with some trailing parameters optional.
pub fn sig_optional(params: &[&str], required: usize, optional_defaults: Vec<Expr>) -> FunctionSig {
    let mut defaults = vec![None; required];
    defaults.extend(optional_defaults.into_iter().map(Some));
    while defaults.len() < params.len() {
        defaults.push(None);
    }
    sig_make(params, defaults, None)
}

/// Constructs a variadic signature — trailing param collects excess arguments as an array.
pub fn sig_variadic(regular_params: &[&str], variadic_name: &str) -> FunctionSig {
    let mut params = regular_params.to_vec();
    params.push(variadic_name);
    let mut defaults = vec![None; regular_params.len()];
    defaults.push(Some(Expr::new(
        elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteral(Vec::new()),
        elephc_chopper::syntax::span::Span::dummy(),
    )));
    sig_make(&params, defaults, Some(variadic_name))
}

/// Low-level `FunctionSig` constructor from raw parts (params become `Mixed`).
pub fn sig_make(params: &[&str], defaults: Vec<Option<Expr>>, variadic: Option<&str>) -> FunctionSig {
    FunctionSig {
        params: params
            .iter()
            .map(|name| ((*name).to_string(), PhpType::Mixed))
            .collect(),
        param_type_exprs: vec![None; params.len()],
        param_attributes: vec![Vec::new(); params.len()],
        defaults,
        return_type: PhpType::Mixed,
        declared_return: false,
        by_ref_return: false,
        ref_params: vec![false; params.len()],
        declared_params: vec![false; params.len()],
        variadic: variadic.map(str::to_string),
        deprecation: None,
        is_generator: false,
    }
}

/// Constructs an `i64` literal expression for use in default parameter values.
pub fn sig_int_lit(value: i64) -> Expr {
    Expr::new(
        elephc_chopper::syntax::parser::ast::ExprKind::IntLiteral(value),
        elephc_chopper::syntax::span::Span::dummy(),
    )
}

/// Sets the result type on a compiler-resident language-construct signature.
fn sig_with_return_type(mut signature: FunctionSig, return_type: PhpType) -> FunctionSig {
    signature.return_type = return_type;
    signature
}

/// Returns call signatures for compiler-resident language constructs.
pub fn compiler_resident_builtin_call_sig(name: &str) -> Option<FunctionSig> {
    match name {
        "eval" => Some(sig_fixed(&["code"])),
        "empty" => Some(sig_with_return_type(sig_fixed(&["value"]), PhpType::Bool)),
        "isset" => Some(sig_with_return_type(
            sig_variadic(&["var"], "vars"),
            PhpType::Bool,
        )),
        "unset" => Some(sig_with_return_type(
            sig_variadic(&["var"], "vars"),
            PhpType::Void,
        )),
        "exit" | "die" => Some(sig_with_return_type(
            sig_optional(&["status"], 0, vec![sig_int_lit(0)]),
            PhpType::Void,
        )),
        "buffer_new" => Some(sig_fixed(&["length"])),
        _ => None,
    }
}

/// Looks up a builtin function's canonical call signature.
///
/// Consults the installed builtin-registry hook first, then the explicitly
/// enumerated compiler-resident language constructs.
pub fn builtin_call_sig(name: &str) -> Option<FunctionSig> {
    crate::hooks::builtin_function_sig::get()(name)
        .or_else(|| compiler_resident_builtin_call_sig(name))
}
