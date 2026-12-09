//! Purpose:
//! Collects all `BuiltinSpec` entries submitted via `builtin!` into a lazy registry,
//! and exposes lookup helpers used by the catalog, type checker, EIR, and documentation.
//!
//! Called from:
//! - `crate::types::checker::builtins::catalog` for name-based lookup.
//! - `crate::ir::runtime_call` for typed runtime-function contracts.
//!
//! Key details:
//! - Registry is initialized once at first access via a `OnceLock`; subsequent calls
//!   are read-only and lock-free.
//! - Lookup is case-insensitive to match PHP's builtin name semantics.
//! - Duplicate builtin names panic at registry initialization time (link-time guard).

use crate::fast_hash::FastMap as HashMap;
use std::sync::OnceLock;

use crate::builtins::convert::{default_spec_to_expr, type_spec_to_php};
use crate::builtins::spec::BuiltinSpec;
use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::{callable_wrapper_sig, FunctionSig, PhpType};
use elephc_builtin_contract::{
    aot_support, contracts, BackendImplementation, BackendSupport, RuntimeBuiltinId,
};

/// The rich runtime form of a PHP builtin function descriptor.
///
/// Built from a `BuiltinSpec` by the registry at first access. The spec's static
/// `TypeSpec`/`DefaultSpec` fields are converted into `PhpType`/`Expr` via `convert.rs`.
/// The variadic parameter (if any) is appended to `params`/`defaults`/`ref_params`.
pub struct BuiltinDef {
    /// The canonical PHP function name (case-preserved, no leading backslash).
    pub name: &'static str,
    /// The PHP-level parameter list: `(name, type)` pairs in source order.
    /// Includes the variadic parameter (if any) appended as the last entry.
    pub params: Vec<(String, PhpType)>,
    /// Default values in the same order as `params`.
    /// `None` = required; `Some(expr)` = optional with that default.
    /// The variadic parameter always carries `Some(ArrayLiteral([]))`.
    pub defaults: Vec<Option<Expr>>,
    /// Per-parameter by-reference flag, in the same order as `params`.
    /// The variadic parameter uses the shared contract's passing mode.
    pub ref_params: Vec<bool>,
    /// Name of the variadic parameter, if any.
    pub variadic: Option<String>,
    /// The PHP-level return type, derived from the spec's `TypeSpec` via `type_spec_to_php`.
    pub return_type: PhpType,
    /// Whether this function returns by reference.
    pub by_ref_return: bool,
    /// Reference back to the original static `BuiltinSpec` for hooks and metadata.
    pub spec: &'static BuiltinSpec,
}

/// Global lazy registry: ASCII-lowercase-keyed map from builtin name to `BuiltinDef`.
static REGISTRY: OnceLock<HashMap<String, BuiltinDef>> = OnceLock::new();

/// Typed runtime IDs joined to canonical AOT builtin names.
static RUNTIME_BUILTIN_REGISTRY: OnceLock<HashMap<RuntimeBuiltinId, &'static str>> =
    OnceLock::new();

/// Builds the registry by iterating all `BuiltinSpec`s collected by `inventory`.
///
/// Panics immediately if two specs register the same name (case-insensitive comparison),
/// so duplicate registrations are caught at program startup.
fn build_registry() -> HashMap<String, BuiltinDef> {
    let mut map: HashMap<String, BuiltinDef> = HashMap::default();
    for spec in inventory::iter::<BuiltinSpec> {
        let key = spec.name.to_ascii_lowercase();
        if map.contains_key(&key) {
            panic!(
                "duplicate builtin name registered in inventory: \"{}\"",
                spec.name
            );
        }

        // Convert the fixed parameter list.
        let param_count = spec.params.len();
        let variadic_count = if spec.variadic.is_some() { 1 } else { 0 };
        let total = param_count + variadic_count;

        let mut params: Vec<(String, PhpType)> = Vec::with_capacity(total);
        let mut defaults: Vec<Option<Expr>> = Vec::with_capacity(total);
        let mut ref_params: Vec<bool> = Vec::with_capacity(total);

        for p in spec.params {
            let ty = if matches!(spec.semantics.argument_lowering,
                crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues)
            {
                crate::builtins::convert::type_spec_to_php_preserving_null(&p.ty)
            } else { type_spec_to_php(&p.ty) };
            params.push((p.name.to_string(), ty));
            defaults.push(p.default.as_ref().map(default_spec_to_expr));
            ref_params.push(p.by_ref);
        }

        // Append the variadic parameter with an empty-array default, matching the
        // convention used by the legacy `variadic()` helper in `src/types/signatures.rs`.
        if let Some(variadic) = spec.variadic {
            params.push((variadic.to_string(), PhpType::Mixed));
            defaults.push(Some(Expr::new(
                ExprKind::ArrayLiteral(Vec::new()),
                Span::dummy(),
            )));
            ref_params.push(spec.variadic_by_ref);
        }

        let def = BuiltinDef {
            name: spec.name,
            params,
            defaults,
            ref_params,
            variadic: spec.variadic.map(str::to_string),
            return_type: type_spec_to_php(&spec.returns),
            by_ref_return: spec.by_ref_return,
            spec,
        };
        map.insert(key, def);
    }
    validate_shared_aot_coverage(&map);
    map
}

/// Proves every shared contract has exactly its declared compiler implementation route.
fn validate_shared_aot_coverage(map: &HashMap<String, BuiltinDef>) {
    let mut violations = Vec::new();
    for contract in contracts() {
        let registered = map.contains_key(contract.name);
        match aot_support(contract) {
            BackendSupport::Implemented(BackendImplementation::Registry) if !registered => {
                violations.push(format!(
                    "shared builtin contract {} requires an AOT registry binding",
                    contract.name
                ));
            }
            BackendSupport::Implemented(BackendImplementation::Registry) => {}
            BackendSupport::Implemented(_) | BackendSupport::Unsupported(_) if registered => {
                violations.push(format!(
                    "shared builtin contract {} must not have an AOT registry binding",
                    contract.name
                ));
            }
            BackendSupport::Implemented(_) | BackendSupport::Unsupported(_) => {}
        }
    }
    // Every violation at once: a registry edited from two directions breaks in several places.
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

/// Returns the global registry, initializing it on first call.
///
/// The registry is built exactly once (via `OnceLock`); all subsequent accesses
/// are read-only and lock-free.
fn registry() -> &'static HashMap<String, BuiltinDef> {
    REGISTRY.get_or_init(build_registry)
}

/// Returns the prelude functions a builtin's runtime callable wrapper calls directly.
///
/// A wrapper may only be emitted when those callees are declared in the lowered module:
/// retaining the prelude is what makes the helper exist, and a program that only builds the
/// callable name at run time never injects it.
pub fn dynamic_wrapper_prelude_callees(name: &str) -> &'static [&'static str] {
    match crate::names::php_symbol_key(name.trim_start_matches('\\')).as_str() {
        "array_rand" => &[crate::random_prelude::ARRAY_RAND_HELPER],
        key => crate::builtins::proc::dynamic_wrapper_helpers(key),
    }
}

/// Returns every compiler prelude function a builtin's callable wrapper may call directly: the
/// runtime-selected wrapper callees, and the XML and GMP helpers their lowerings forward to.
///
/// A wrapper can only be built when all of them are declared, which happens when the program
/// calls the builtin or names it as a literal where a declared `callable` keeps the string.
pub fn callable_wrapper_prelude_helpers(name: &str) -> Vec<&'static str> {
    let key = crate::names::php_symbol_key(name.trim_start_matches('\\'));
    let mut helpers = dynamic_wrapper_prelude_callees(&key).to_vec();
    helpers.extend_from_slice(crate::builtins::xml::prelude_helpers_for(&key));
    helpers.extend(crate::builtins::gmp::prelude_helpers_for(&key));
    helpers
}

/// Returns whether a builtin links nothing beyond its own wrapper: no bridge, system or macOS
/// library and no runtime feature, as resolved for a call with no static arguments.
pub fn builtin_requirements_are_empty(def: &BuiltinDef) -> bool {
    match def.spec.semantics.requirements {
        crate::builtins::semantics::BuiltinRequirements::Static(requirements) => requirements.is_empty(),
        crate::builtins::semantics::BuiltinRequirements::Shared(resolve) => {
            resolve(&crate::builtins::semantics::BuiltinRequirementInput { args: &[] }).is_empty()
        }
    }
}

/// Looks up a PHP builtin by name, using case-insensitive matching.
///
/// Returns `None` if the name is not registered in the inventory.
pub fn lookup(name: &str) -> Option<&'static BuiltinDef> {
    let lower = name.to_ascii_lowercase();
    registry().get(&lower)
}

/// Whether parameter `index` of `def` is a by-value array operand of an array builtin.
///
/// The catalog types some array parameters `mixed` (`array_search()`'s haystack), so a parameter
/// php names as an array operand of an Array-area builtin counts too. An `iterable` argument
/// there is accepted and checked when the call runs.
///
/// `argc` is the written argument count: `min()` and `max()` take an array only as their single
/// argument (`min($values)`); with more arguments each operand is an ordinary value.
pub fn is_array_only_arg(def: &BuiltinDef, index: usize, argc: usize) -> bool {
    contract_has_array_only_arg(def.spec, index, argc)
}

/// [`is_array_only_arg`] over the shared contract alone, which also covers the prelude-provided
/// builtins the registry has no definition for.
pub fn contract_has_array_only_arg(
    contract: &elephc_builtin_contract::BuiltinContract,
    index: usize,
    argc: usize,
) -> bool {
    if matches!(contract.name, "min" | "max") {
        return index == 0 && argc == 1;
    }
    let names_array = |name: &str| {
        contract.area == elephc_builtin_contract::Area::Array
            && matches!(name, "array" | "array1" | "array2" | "arrays" | "haystack" | "keys" | "values")
    };
    match contract.params.get(index) {
        Some(param) => {
            !param.by_ref
                && (matches!(param.ty, elephc_builtin_contract::TypeSpec::Array) || names_array(param.name))
        }
        // A position past the fixed parameters belongs to the variadic one (`array_merge(...$arrays)`).
        None => contract
            .variadic
            .is_some_and(|variadic| !contract.variadic_by_ref && names_array(variadic)),
    }
}

/// Returns PHP's `Function NAME() is deprecated since V[, REASON]` for a registry builtin
/// whose contract deprecation is active under the selected PHP profile.
///
/// Direct calls raise it while lowering the call, and the callable wrapper raises it for
/// every dynamic call form, so both read the message from here.
pub(crate) fn active_deprecation_message(
    def: &BuiltinDef,
    profile: crate::php_version::PhpVersion,
) -> Option<String> {
    let deprecation = def.spec.deprecation?;
    if !deprecation.is_active_for(profile) {
        return None;
    }
    deprecation.function_message(def.name)
}

/// Returns the link libraries the eval runtime bridge needs, sorted and without duplicates.
///
/// An eval host registers the callable wrapper of every builtin in
/// `elephc_builtin_contract::eval_runtime_bridge_names()`, and each wrapper references the
/// bridge entry points its builtin calls. The usage scan sees only the calls the program
/// itself writes, so the host links these libraries because eval is linked. A
/// source-dependent resolver is asked with an empty argument list, the conservative branch
/// it already answers for a non-literal argument.
pub fn eval_runtime_bridge_libraries() -> Vec<&'static str> {
    let mut libraries = Vec::new();
    for name in elephc_builtin_contract::eval_runtime_bridge_names() {
        let Some(def) = lookup(name) else {
            continue;
        };
        let requirements = match def.spec.semantics.requirements {
            crate::builtins::semantics::BuiltinRequirements::Static(requirements) => {
                requirements.to_vec()
            }
            crate::builtins::semantics::BuiltinRequirements::Shared(resolve) => {
                resolve(&crate::builtins::semantics::BuiltinRequirementInput { args: &[] })
            }
        };
        for requirement in requirements {
            match requirement {
                crate::builtins::semantics::BuiltinRequirement::Bridge(library)
                | crate::builtins::semantics::BuiltinRequirement::BridgeIdentity(library)
                | crate::builtins::semantics::BuiltinRequirement::SystemLibrary(library) => {
                    libraries.push(library);
                }
                crate::builtins::semantics::BuiltinRequirement::MacOsLibrary(_)
                | crate::builtins::semantics::BuiltinRequirement::RuntimeFeature(_) => {}
            }
        }
    }
    libraries.sort_unstable();
    libraries.dedup();
    libraries
}

/// Looks up the AOT binding for a boxed-runtime builtin without PHP-name dispatch.
///
/// The map is derived from the same shared contract ID used by Magician. Implemented
/// registry contracts must have exactly one binding; unsupported contracts have none.
pub fn lookup_runtime_builtin(id: RuntimeBuiltinId) -> &'static BuiltinDef {
    let name = runtime_builtin_registry()
        .get(&id)
        .copied()
        .unwrap_or_else(|| panic!("runtime builtin ID {} has no AOT binding", id.as_u32()));
    lookup(name).expect("runtime builtin registry must point to an AOT binding")
}

/// Enumerates runtime identities with validated AOT bindings in stable ABI order.
/// Engine operations whose frontend adapters are explicitly unsupported remain unavailable.
pub fn runtime_builtin_ids() -> impl Iterator<Item = RuntimeBuiltinId> {
    let registry = runtime_builtin_registry();
    RuntimeBuiltinId::ALL.into_iter().filter(move |id| registry.contains_key(id))
}

/// Enumerates typed AOT bindings whose eval adapters are also available for boxed dispatch.
pub fn eval_runtime_builtin_ids() -> impl Iterator<Item = RuntimeBuiltinId> {
    runtime_builtin_ids().filter(|id| {
        let contract = elephc_builtin_contract::lookup_id(id.builtin_id()).expect("validated runtime contract");
        matches!(elephc_builtin_contract::eval_support(contract), BackendSupport::Implemented(_))
    })
}

/// Builds the typed runtime-to-AOT join from shared contract identities.
fn runtime_builtin_registry() -> &'static HashMap<RuntimeBuiltinId, &'static str> {
    RUNTIME_BUILTIN_REGISTRY.get_or_init(|| {
        let mut by_runtime_id = HashMap::with_capacity_and_hasher(RuntimeBuiltinId::ALL.len(), Default::default());
        for def in registry().values() {
            let Some(runtime_id) = def.spec.runtime_builtin_id() else {
                continue;
            };
            assert!(
                by_runtime_id.insert(runtime_id, def.name).is_none(),
                "duplicate AOT binding for runtime builtin ID {}",
                runtime_id.as_u32()
            );
        }
        for runtime_id in RuntimeBuiltinId::ALL {
            let contract = elephc_builtin_contract::lookup_id(runtime_id.builtin_id())
                .expect("runtime builtin must have a shared contract");
            let expected = matches!(aot_support(contract),
                BackendSupport::Implemented(BackendImplementation::Registry));
            assert_eq!(
                by_runtime_id.contains_key(&runtime_id), expected,
                "runtime builtin ID {} must agree with its declared AOT support",
                runtime_id.as_u32(),
            );
        }
        by_runtime_id
    })
}

/// Returns `true` if the given name is a known PHP builtin.
pub fn is_supported(name: &str) -> bool {
    lookup(name).is_some()
}

/// Returns an iterator over all registered canonical builtin names in sorted order.
///
/// Names are returned in stable lexicographic order (sorted by `&'static str`)
/// with case-preserved spelling (i.e., as originally supplied to `builtin!`).
/// Sorting ensures deterministic assembly layout across compiler builds.
/// Used primarily from test and documentation-generation contexts.
#[allow(dead_code)]
pub fn names() -> impl Iterator<Item = &'static str> {
    let mut sorted: Vec<&str> = registry().values().map(|def| def.name).collect();
    sorted.sort_unstable();
    sorted.into_iter()
}

/// Derives a `FunctionSig` for the named builtin from the registry.
///
/// The returned signature uses the following registry-to-`FunctionSig` field mapping:
///
/// | `FunctionSig` field   | Source                                         |
/// |------------------------|------------------------------------------------|
/// | `params`               | `BuiltinDef.params` (typed via `TypeSpec`)    |
/// | `defaults`             | `BuiltinDef.defaults` (via `DefaultSpec`)     |
/// | `return_type`          | Shared checker/EIR result resolver, otherwise `TypeSpec` |
/// | `declared_return`      | `false` for a direct builtin signature          |
/// | `by_ref_return`        | `BuiltinDef.by_ref_return` (from spec)        |
/// | `ref_params`           | `BuiltinDef.ref_params` (from spec)           |
/// | `declared_params`      | `vec![false; N]` for registry-derived params  |
/// | `variadic`             | `BuiltinDef.variadic` (from spec)             |
/// | `deprecation`          | `spec.deprecation` mapped to `Option<String>` |
///
/// Returns `None` if the builtin is not registered.
pub fn function_sig(name: &str) -> Option<FunctionSig> {
    let def = lookup(name)?;
    // A neutral PHP array declaration does not distinguish indexed arrays from
    // hashes. When checker and EIR share result typing, callable signatures must
    // consume that same resolver instead of inventing an indexed payload shape.
    // Checker-hook builtins retain their existing checker-facing signature here.
    let return_type = match (def.spec.semantics.validation, def.spec.semantics.result_type) {
        (
            crate::builtins::semantics::BuiltinValidation::Shared(_),
            crate::builtins::semantics::BuiltinResultType::Shared(resolve),
        ) => {
            let arg_types = def.params.iter().map(|(_, ty)| ty.clone()).collect::<Vec<_>>();
            resolve(&crate::builtins::semantics::BuiltinSemanticInput {
                name: def.name,
                args: &[],
                arg_types: &arg_types,
                span: crate::span::Span::dummy(),
            })
        }
        _ => def.return_type.clone(),
    };
    Some(FunctionSig { decl_line: 0,
        params: def.params.clone(),
        param_type_exprs: vec![None; def.params.len()],
        param_attributes: vec![Vec::new(); def.params.len()],
        defaults: def.defaults.clone(),
        return_type,
        declared_return: false,
        by_ref_return: def.by_ref_return,
        ref_params: def.ref_params.clone(),
        declared_params: vec![false; def.params.len()],
        variadic: def.variadic.clone(),
        deprecation: def.spec.deprecation.map(|deprecation| deprecation.message.to_string()),
        is_generator: false,
    })
}

/// Returns the fixed argument positions that may contain callable descriptors.
pub fn callback_parameter_indices(definition: &BuiltinDef) -> Vec<usize> {
    let callback_names = definition.spec.callback_parameter_names();
    definition
        .params
        .iter()
        .enumerate()
        .filter_map(|(index, (name, ty))| {
            (callback_names.contains(&name.as_str()) || php_type_may_be_callable(ty))
                .then_some(index)
        })
        .collect()
}

/// Returns whether a PHP type can carry a callable descriptor.
fn php_type_may_be_callable(ty: &PhpType) -> bool {
    match ty {
        PhpType::Callable => true,
        PhpType::Union(types) => types.iter().any(php_type_may_be_callable),
        _ => false,
    }
}

/// Derives a first-class-callable `FunctionSig` for the named builtin.
///
/// Applies `callable_wrapper_sig` to the base `function_sig`, upgrading the
/// variadic parameter (if any) to `Array<Mixed>` as required for first-class use.
/// This reuses the shared `callable_wrapper_sig` helper in
/// `src/types/signatures.rs` rather than rebuilding callable normalization.
///
/// Sets `declared_return: true` on the resulting signature. First-class
/// callable sigs have a known, declared return type (they are typed wrappers, not
/// type-erased callables), so `declared_return` must be `true`.
///
/// Returns `None` if the builtin is not registered.
pub fn first_class_callable_sig(name: &str) -> Option<FunctionSig> {
    let def = lookup(name)?;
    if matches!(
        def.spec.semantics.callable,
        crate::builtins::semantics::BuiltinCallablePolicy::DirectOnly(_)
    ) {
        return None;
    }
    let sig = function_sig(def.name)?;
    let mut fcc_sig = callable_wrapper_sig(&sig);
    truncate_callable_sig_to_enforced_arity(def, &mut fcc_sig);
    refine_first_class_callable_sig(def, &mut fcc_sig);
    fcc_sig.declared_return = true;
    // Mark params declared for reflection hasType, but keep by-ref params
    // undeclared: their registry type is Mixed by generality, and a declared
    // Mixed by-ref param would make the checker demand boxed storage from
    // every argument variable (regressing e.g. `sort(...)` on plain arrays).
    fcc_sig.declared_params = (0..fcc_sig.params.len())
        .map(|index| !fcc_sig.ref_params.get(index).copied().unwrap_or(false))
        .collect();
    Some(fcc_sig)
}

/// Drops declared parameters the builtin's enforced arity contract refuses to accept.
///
/// A contract may declare PHP's full parameter list while capping `max_args` below it; how
/// `str_replace()`/`str_ireplace()` document `$count` without supporting it. A direct call is
/// rejected by that cap, but a callable wrapper materializes one operand per signature
/// parameter, so the uncapped signature hands the typed backend an operand it has no lowering
/// for (`str_replace expected 3 args, got 4`). Keeping the callable ABI at the accepted prefix
/// makes the descriptor signature, the wrapper body and the direct call describe one arity.
///
/// Variadic builtins are left alone: their cap counts ARGUMENTS, not parameters, and truncating
/// would delete the variadic tail the wrapper collects (`array_map`, `array_diff`, …).
fn truncate_callable_sig_to_enforced_arity(def: &BuiltinDef, sig: &mut FunctionSig) {
    if sig.variadic.is_some() {
        return;
    }
    let Some(max) = enforced_arity_bounds_for_def(def).1 else {
        return;
    };
    if sig.params.len() <= max {
        return;
    }
    sig.params.truncate(max);
    sig.param_type_exprs.truncate(max);
    sig.param_attributes.truncate(max);
    sig.defaults.truncate(max);
    sig.ref_params.truncate(max);
    sig.declared_params.truncate(max);
}

/// Returns `sig` cut to the parameters `name`'s enforced arity accepts, or `None` when the
/// builtin is unknown or accepts every declared parameter.
///
/// A named call fills every parameter of the signature it is planned against, defaults
/// included, so planning one against the uncapped signature hands the typed backend the
/// same surplus operand a callable wrapper would (`str_replace(search: ..., replace: ...,
/// subject: ...)` lowered `$count`, `hash(algo: ..., data: ...)` lowered `$options`). The
/// direct named call therefore uses the accepted prefix too.
pub fn sig_within_enforced_arity(name: &str, sig: &FunctionSig) -> Option<FunctionSig> {
    let def = lookup(name.trim_start_matches('\\'))?;
    let mut accepted = sig.clone();
    truncate_callable_sig_to_enforced_arity(def, &mut accepted);
    (accepted.params.len() < sig.params.len()).then_some(accepted)
}

/// Returns PHP's diagnostic for a builtin that forbids first-class invocation.
pub fn first_class_callable_rejection(name: &str) -> Option<&'static str> {
    let definition = lookup(name)?;
    match definition.spec.semantics.callable {
        crate::builtins::semantics::BuiltinCallablePolicy::DirectOnly(reason) => Some(reason),
        _ => None,
    }
}

/// Applies first-class-callable refinements that are broader in the direct builtin spec.
fn refine_first_class_callable_sig(def: &BuiltinDef, sig: &mut FunctionSig) {
    if let crate::builtins::semantics::BuiltinLowering::Runtime(
        crate::ir::RuntimeCallTarget::Function(target),
    ) = def.spec.semantics.lowering
    {
        target.refine_first_class_callable_sig(sig);
    }
}

/// Returns the minimum and maximum arity for the named builtin.
///
/// - `min`: count of parameters with no default (i.e., required).
/// - `max`: `None` for variadic functions, `Some(n)` for fixed-arity functions
///   where `n` is the total parameter count including optional ones.
///
/// Returns `None` if the builtin is not registered.
#[cfg(test)]
pub fn arity_bounds(name: &str) -> Option<(usize, Option<usize>)> {
    let def = lookup(name)?;
    Some(arity_bounds_for_def(def))
}

/// Derives declared arity bounds from one already-resolved registry definition.
fn arity_bounds_for_def(def: &BuiltinDef) -> (usize, Option<usize>) {
    let min = def.defaults.iter().filter(|d| d.is_none()).count();
    let max = if def.variadic.is_some() {
        None
    } else {
        Some(def.params.len())
    };
    (min, max)
}

/// Returns the arity bounds enforced by semantic checking and typed EIR calls.
pub fn enforced_arity_bounds(name: &str) -> Option<(usize, Option<usize>)> {
    let def = lookup(name)?;
    Some(enforced_arity_bounds_for_def(def))
}

/// Derives the semantic arity contract from one already-resolved definition.
fn enforced_arity_bounds_for_def(def: &BuiltinDef) -> (usize, Option<usize>) {
    let (declared_min, declared_max) = arity_bounds_for_def(def);
    (
        def.spec.min_args.unwrap_or(declared_min),
        def.spec.max_args.map_or(declared_max, Some),
    )
}

/// Returns the arity contract for a typed runtime function without PHP-name lookup.
///
/// Multiple aliases may share one runtime ID. Their normalized call contracts must
/// agree; a mismatch is a registry invariant violation rather than a backend choice.
///
/// The reverse table is built once per process: the registry is immutable, while the
/// validator asks this question for every typed runtime call, so a per-call walk of the
/// whole registry made validation quadratic in the program size.
pub fn runtime_fn_arity_bounds(
    runtime_fn: crate::ir::RuntimeFnId,
) -> Option<(usize, Option<usize>)> {
    static TABLE: std::sync::OnceLock<crate::fast_hash::FastMap<
        crate::ir::RuntimeFnId,
        (usize, Option<usize>),
    >> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut bounds: crate::fast_hash::FastMap<
            crate::ir::RuntimeFnId,
            (usize, Option<usize>),
        > = crate::fast_hash::FastMap::default();
        for def in registry().values() {
            #[cfg(test)]
            RUNTIME_ARITY_ROWS_EXAMINED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let crate::builtins::semantics::BuiltinRuntimeFunctions::One(runtime_fn) =
                def.spec.semantics.runtime_functions
            else {
                continue;
            };
            let computed = enforced_arity_bounds_for_def(def);
            match bounds.get(&runtime_fn) {
                Some(previous) => assert_eq!(
                    *previous, computed,
                    "runtime function {} has aliases with incompatible arity contracts",
                    runtime_fn.as_eir(),
                ),
                None => {
                    bounds.insert(runtime_fn, computed);
                }
            }
        }
        bounds
    });
    table.get(&runtime_fn).copied()
}

#[cfg(test)]
/// Registry rows the one-time arity reverse table has examined in this process.
pub(crate) static RUNTIME_ARITY_ROWS_EXAMINED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Validates the argument count for a named builtin and returns a standard arity error on mismatch.
///
/// Uses the registry's enforced arity contract and compares it against
/// `arg_count`. Returns `Ok(())` when the count is in range. Returns a `CompileError`
/// with `span` and a message matching the dominant legacy `"<name>() takes …"` phrasing:
///
/// - `min == max == 0`: `"<name>() takes no arguments"`
/// - `min == max == 1`: `"<name>() takes exactly 1 argument"` (singular)
/// - `min == max > 1`: `"<name>() takes exactly N arguments"` (plural)
/// - `max == None` (variadic), `min == 1`: `"<name>() takes at least 1 argument"` (singular)
/// - `max == None` (variadic), `min > 1`: `"<name>() takes at least N arguments"` (plural)
/// - `max == Some(M)`, `min == 0`, `M == 1`: `"<name>() takes at most 1 argument"` (singular)
/// - `max == Some(M)`, `min == 0`, `M > 1`: `"<name>() takes at most M arguments"` (plural)
/// - `max == Some(M)`, `min < M`, `M == min + 1`: `"<name>() takes N or M arguments"` (e.g., `"substr() takes 2 or 3 arguments"`)
/// - `max == Some(M)`, `min < M`, `M > min + 1`: `"<name>() takes N to M arguments"` (e.g., `"str_pad() takes 2 to 4 arguments"`)
///
/// Returns `Ok(())` without error if `name` is not registered (unknown builtins are handled
/// upstream by the catalog / type checker, which provides its own unknown-name diagnostic).
///
/// When the registered spec carries a `max_args` override, that value caps the maximum
/// accepted argument count for this check only. `function_sig`, `arity_bounds`, and the
/// parity gate keep the full param-derived bounds, so the override never affects argument
/// normalization or the registry/legacy signature parity comparison.
pub fn check_arity(name: &str, arg_count: usize, span: Span) -> Result<(), CompileError> {
    // Param-derived bounds, identical to what the parity gate compares against.
    // `min` is the count of required params; `param_max` is the declared maximum.
    let (min, max) = match enforced_arity_bounds(name) {
        Some(bounds) => bounds,
        None => return Ok(()),
    };

    let in_range = match max {
        None => arg_count >= min,
        Some(m) => arg_count >= min && arg_count <= m,
    };

    if in_range {
        return Ok(());
    }

    // PHP names the received count only in its `expects at most` wording. Keep that form for
    // `phpinfo()`, whose argument check is user-visible in the migration corpus, while the
    // rest of the catalog keeps elephc's established "takes …" diagnostics.
    if name == "phpinfo" && max == Some(1) && arg_count > 1 {
        return Err(CompileError::new(
            span,
            &format!("phpinfo() expects at most 1 argument, {arg_count} given"),
        ));
    }

    // Use a custom verbatim message if the spec provides one; otherwise derive
    // the standard "<name>() takes …" phrasing from the enforced arity bounds.
    if let Some(msg) = lookup(name).and_then(|def| def.spec.arity_error) {
        return Err(CompileError::new(span, msg));
    }

    let msg = match (min, max) {
        (0, Some(0)) => format!("{}() takes no arguments", name),
        (n, Some(m)) if n == m && n == 1 => {
            format!("{}() takes exactly 1 argument", name)
        }
        (n, Some(m)) if n == m => {
            format!("{}() takes exactly {} arguments", name, n)
        }
        (n, None) if n == 1 => format!("{}() takes at least 1 argument", name),
        (n, None) => format!("{}() takes at least {} arguments", name, n),
        (0, Some(1)) => format!("{}() takes at most 1 argument", name),
        (0, Some(m)) => format!("{}() takes at most {} arguments", name, m),
        // Consecutive two-value range: use "N or M" to match PHP's natural phrasing
        // (e.g. "substr() takes 2 or 3 arguments", "substr_replace() takes 3 or 4 arguments").
        (n, Some(m)) if m == n + 1 => format!("{}() takes {} or {} arguments", name, n, m),
        (n, Some(m)) => format!("{}() takes {} to {} arguments", name, n, m),
    };

    Err(CompileError::new(span, &msg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::spec::DefaultSpec;

    /// The arity reverse table is built once per process: the validator asks it for every
    /// typed runtime call, and a per-call walk of the whole registry made validation quadratic
    /// in the program size.
    #[test]
    fn runtime_arity_bounds_reads_the_registry_once() {
        use std::sync::atomic::Ordering::Relaxed;
        let _ = runtime_fn_arity_bounds(crate::ir::RuntimeFnId::Fwrite);
        let before = RUNTIME_ARITY_ROWS_EXAMINED.load(Relaxed);
        assert!(before > 0, "the arity table was never built");
        for _ in 0..50 {
            let _ = runtime_fn_arity_bounds(crate::ir::RuntimeFnId::Fwrite);
            let _ = runtime_fn_arity_bounds(crate::ir::RuntimeFnId::Levenshtein);
        }
        assert_eq!(
            RUNTIME_ARITY_ROWS_EXAMINED.load(Relaxed),
            before,
            "later lookups rebuilt the arity table instead of reading it"
        );
    }

    /// Verifies callback slots come from structural contract metadata, not parameter position.
    #[test]
    fn callback_parameter_indices_follow_contract_metadata() {
        assert_eq!(
            callback_parameter_indices(lookup("array_map").expect("array_map builtin")),
            vec![0]
        );
        assert_eq!(
            callback_parameter_indices(lookup("usort").expect("usort builtin")),
            vec![1]
        );
        assert_eq!(
            callback_parameter_indices(lookup("pcntl_signal").expect("pcntl_signal builtin")),
            vec![1]
        );
        assert!(callback_parameter_indices(lookup("strlen").expect("strlen builtin")).is_empty());
    }

    // Register a registry-specific probe so tests do not depend solely on the
    // spec-module probe (which lives in a different cfg(test) module).
    builtin! {
        name: "__registry_probe_opt",
        area: Types,
        params: [a: Int, b: Str = DefaultSpec::Null],
        returns: Bool,
        semantics: crate::builtins::semantics::test_probe_semantics(),
        summary: "registry arity probe",
        internal: true,
    }

    builtin! {
        name: "__registry_probe_owned",
        area: Types,
        params: [],
        returns: Mixed,
        semantics: crate::builtins::semantics::test_probe_semantics_with_ownership(
            crate::builtins::semantics::BuiltinResultOwnership::Fresh,
        ),
        summary: "registry owned-result probe",
        internal: true,
    }

    builtin! {
        name: "__registry_probe_independent",
        area: Types,
        params: [value: Str],
        returns: Str,
        semantics: crate::builtins::semantics::test_probe_semantics_with_ownership(
            crate::builtins::semantics::BuiltinResultOwnership::Independent,
        ),
        summary: "registry independent-result probe",
        internal: true,
    }

    builtin! {
        name: "__registry_probe_variadic",
        area: Types,
        params: [fmt: Str],
        variadic: "__registry_values",
        returns: Str,
        semantics: crate::builtins::semantics::test_probe_semantics(),
        summary: "registry variadic probe",
        internal: true,
    }

    // Probe whose `max_args` (2) is smaller than its declared param count (3, since
    // `c` is optional). Used to verify the override caps `check_arity` without
    // affecting `function_sig`'s full param count.
    builtin! {
        name: "__registry_probe_capped",
        area: Types,
        params: [a: Int, b: Int, c: Int = DefaultSpec::Int(0)],
        max_args: 2,
        returns: Int,
        semantics: crate::builtins::semantics::test_probe_semantics(),
        summary: "registry capped-arity probe",
        internal: true,
    }

    builtin! {
        name: "__registry_probe_raised_min",
        area: Types,
        params: [],
        variadic: "__registry_arrays",
        min_args: 2,
        returns: Mixed,
        semantics: crate::builtins::semantics::test_probe_semantics(),
        summary: "registry raised-min probe",
        internal: true,
    }

    builtin! {
        name: "__registry_probe_arity_error",
        area: Types,
        params: [algo: Str, flags: Int = DefaultSpec::Int(0)],
        min_args: 1,
        max_args: 1,
        arity_error: "custom arity error message for probe",
        returns: Mixed,
        semantics: crate::builtins::semantics::test_probe_semantics(),
        summary: "registry arity_error probe",
        internal: true,
    }

    builtin! {
        name: "__registry_probe_byref",
        area: Types,
        params: [ref target: Mixed, value: Int],
        returns: Mixed,
        semantics: crate::builtins::semantics::test_probe_by_ref_semantics(),
        summary: "registry by-ref param probe",
        internal: true,
    }

    /// Verifies the registry derives FunctionSig arity/return for a registered builtin.
    #[test]
    fn registry_derives_signature() {
        // assumes a `substr`-shaped probe is registered in this build
        let sig = function_sig("__macro_probe").expect("probe registered");
        assert_eq!(sig.params.len(), 1);
        assert_eq!(sig.return_type, crate::types::PhpType::Int);
    }

    /// Verifies `lookup` returns a `BuiltinDef` for a registered builtin.
    #[test]
    fn lookup_finds_registered_builtin() {
        let def = lookup("__macro_probe").expect("probe must be in registry");
        assert_eq!(def.name, "__macro_probe");
    }

    /// Verifies case-insensitive lookup works (PHP builtin name semantics).
    #[test]
    fn lookup_is_case_insensitive() {
        assert!(lookup("__MACRO_PROBE").is_some());
        assert!(lookup("__Macro_Probe").is_some());
    }

    /// Verifies fresh-result ownership metadata is available through case-insensitive lookup.
    #[test]
    fn fresh_result_storage_metadata_is_queryable() {
        assert!(matches!(
            lookup("__REGISTRY_PROBE_OWNED").unwrap().spec.semantics.result_ownership,
            crate::builtins::semantics::BuiltinResultOwnership::Fresh
        ));
    }

    /// Verifies fresh and explicitly independent results both reject argument aliasing.
    #[test]
    fn independent_result_storage_metadata_is_queryable() {
        let independent = |name| {
            lookup(name).is_some_and(|def| {
                matches!(
                    def.spec.semantics.result_ownership,
                    crate::builtins::semantics::BuiltinResultOwnership::Fresh
                        | crate::builtins::semantics::BuiltinResultOwnership::Independent
                        | crate::builtins::semantics::BuiltinResultOwnership::NonHeap
                )
            })
        };
        assert!(independent("__REGISTRY_PROBE_OWNED"));
        assert!(independent("__registry_probe_independent"));
        assert!(independent("htmlspecialchars"));
        assert!(independent("htmlentities"));
        assert!(independent("implode"));
        assert!(independent("rawurldecode"));
        assert!(independent("gettype"));
        assert!(!independent("__registry_probe_opt"));
        assert!(!independent("__not_a_real_builtin_xyz"));
    }

    /// Verifies `is_supported` returns true for registered builtins.
    #[test]
    fn is_supported_returns_true_for_known_builtin() {
        assert!(is_supported("__macro_probe"));
    }

    /// Verifies `is_supported` returns false for unknown names.
    #[test]
    fn is_supported_returns_false_for_unknown() {
        assert!(!is_supported("__not_a_real_builtin_xyz"));
    }

    /// Verifies `names()` includes the probe builtin.
    #[test]
    fn names_includes_registered_builtin() {
        let all: Vec<&str> = names().collect();
        assert!(
            all.contains(&"__macro_probe"),
            "names() must yield all registered builtins"
        );
    }

    /// Verifies `names()` returns builtin names in sorted order for determinism.
    #[test]
    fn names_returns_sorted_order() {
        let names_vec: Vec<&str> = names().collect();
        let mut sorted_vec = names_vec.clone();
        sorted_vec.sort();
        assert_eq!(
            names_vec, sorted_vec,
            "names() must return sorted order for deterministic assembly layout"
        );
    }

    /// Verifies the derived arity error mirrors the legacy "<name>() takes …" messages.
    #[test]
    fn arity_messages_match_legacy() {
        // probe: exactly 1 arg
        let err = check_arity("__macro_probe", 2, crate::span::Span::dummy()).unwrap_err();
        assert!(err.message.contains("__macro_probe() takes exactly 1 argument"));
    }

    /// Verifies the `max_args` override caps `check_arity` (here to 2, below the
    /// 3-param declared signature) while `function_sig` still reports the full
    /// param count. The override must affect only arity validation, never the
    /// derived signature consumed by argument normalization and the parity gate.
    #[test]
    fn max_args_caps_check_arity_but_not_function_sig() {
        // __registry_probe_capped: params [a, b, c=0], max_args=2.
        // Calling with 3 args exceeds the capped max → arity error.
        let err = check_arity("__registry_probe_capped", 3, crate::span::Span::dummy())
            .expect_err("3 args must exceed the max_args=2 cap");
        assert!(
            err.message
                .contains("__registry_probe_capped() takes exactly 2 arguments"),
            "capped arity error mismatch: {}",
            err.message,
        );
        // function_sig is unaffected by the override: it reports all 3 params.
        let sig = function_sig("__registry_probe_capped").expect("probe registered");
        assert_eq!(
            sig.params.len(),
            3,
            "function_sig must report the full param count, ignoring max_args",
        );
        // A call within the cap (2 args) is accepted.
        assert!(check_arity("__registry_probe_capped", 2, crate::span::Span::dummy()).is_ok());
    }

    /// Verifies `sig_within_enforced_arity` hands a named call the accepted parameter
    /// prefix of a capped builtin (2 of the probe's 3) and reports nothing to cut for a
    /// builtin whose arity is its declared parameter list, or for an unknown name.
    #[test]
    fn sig_within_enforced_arity_cuts_only_capped_builtins() {
        // __registry_probe_capped: params [a, b, c=0], max_args=2.
        let sig = function_sig("__registry_probe_capped").expect("probe registered");
        let accepted = sig_within_enforced_arity("\\__registry_probe_capped", &sig)
            .expect("the cap is below the declared parameter count");
        assert_eq!(accepted.params.len(), 2);
        assert_eq!(accepted.defaults.len(), 2);
        let strlen = function_sig("strlen").expect("strlen registered");
        assert!(sig_within_enforced_arity("strlen", &strlen).is_none());
        assert!(sig_within_enforced_arity("__no_such_builtin", &sig).is_none());
    }

    /// Verifies `min_args` raises the enforced minimum above the param-derived count,
    /// and `arity_error` overrides the standard message. Both affect ONLY `check_arity`;
    /// `function_sig` keeps the full param-derived shape unaffected.
    #[test]
    fn min_args_and_arity_error_affect_only_check_arity() {
        // __registry_probe_raised_min: variadic (min=0 param-derived), min_args=2.
        // Calling with 1 arg is below the raised minimum → arity error.
        let err = check_arity("__registry_probe_raised_min", 1, crate::span::Span::dummy())
            .expect_err("1 arg must be below the raised min_args=2");
        assert!(
            err.message.contains("__registry_probe_raised_min() takes at least 2 arguments"),
            "raised-min error mismatch: {}",
            err.message,
        );
        // 2 args passes.
        assert!(check_arity("__registry_probe_raised_min", 2, crate::span::Span::dummy()).is_ok());
        // function_sig is unaffected: variadic, 1 param (the variadic param).
        let sig = function_sig("__registry_probe_raised_min").expect("probe registered");
        assert!(sig.variadic.is_some(), "function_sig must show variadic unchanged");

        // __registry_probe_arity_error: params [algo, flags=0], min_args=1, max_args=1.
        // Calling with 0 args → arity error using the custom message.
        let err = check_arity("__registry_probe_arity_error", 0, crate::span::Span::dummy())
            .expect_err("0 args must trigger the custom arity error");
        assert_eq!(
            err.message, "custom arity error message for probe",
            "arity_error message mismatch: {}",
            err.message,
        );
        // Calling with 2 args also triggers the custom error (exceeds max_args=1).
        let err = check_arity("__registry_probe_arity_error", 2, crate::span::Span::dummy())
            .expect_err("2 args must exceed max_args=1");
        assert_eq!(
            err.message, "custom arity error message for probe",
            "arity_error must be used for all mismatches: {}",
            err.message,
        );
        // 1 arg is in range.
        assert!(check_arity("__registry_probe_arity_error", 1, crate::span::Span::dummy()).is_ok());
        // function_sig is unaffected: 2 params (algo + flags).
        let sig = function_sig("__registry_probe_arity_error").expect("probe registered");
        assert_eq!(sig.params.len(), 2, "function_sig must report 2 params unchanged");
    }

    /// Verifies arity_bounds for a fixed-arity builtin with one optional param.
    #[test]
    fn arity_bounds_fixed_with_optional() {
        // __registry_probe_opt: params [a: Int, b: Str = Null], variadic: None
        // min = 1 (a is required), max = Some(2)
        let (min, max) = arity_bounds("__registry_probe_opt").expect("probe registered");
        assert_eq!(min, 1, "one required param");
        assert_eq!(max, Some(2), "two params total, not variadic");
    }

    /// Verifies arity_bounds for a variadic builtin returns None as max.
    #[test]
    fn arity_bounds_variadic() {
        // __registry_probe_variadic: fixed [fmt: Str], variadic: "__registry_values"
        // min = 1 (fmt required), max = None
        let (min, max) = arity_bounds("__registry_probe_variadic").expect("probe registered");
        assert_eq!(min, 1, "one required fixed param");
        assert_eq!(max, None, "variadic → unbounded max");
    }

    /// Verifies `function_sig` fields match the expected FunctionSig layout.
    #[test]
    fn function_sig_fields_match_layout() {
        let sig = function_sig("__registry_probe_opt").expect("probe registered");
        assert_eq!(sig.params.len(), 2);
        assert!(!sig.declared_return, "declared_return must be false for builtins");
        assert_eq!(sig.declared_params, vec![false, false]);
        assert_eq!(sig.ref_params, vec![false, false]);
        assert!(sig.variadic.is_none());
        assert!(sig.deprecation.is_none());
        assert_eq!(sig.return_type, PhpType::Bool);
    }

    /// Direct and first-class signatures preserve their concrete introspection array layouts.
    #[test]
    fn introspection_signatures_preserve_array_shapes() {
        for (name, expected) in [
            ("debug_backtrace", PhpType::Array(Box::new(PhpType::Mixed))),
            ("get_class_vars", PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            }),
            // A class the compiled world does not know is answered by the eval bridge, whose
            // result is a Mixed cell holding the same list of strings php returns.
            ("get_class_methods", PhpType::Array(Box::new(PhpType::Mixed))),
        ] {
            assert_eq!(function_sig(name).unwrap().return_type, expected, "{name}");
            assert_eq!(first_class_callable_sig(name).unwrap().return_type, expected, "{name}");
        }
    }

    /// Verifies `first_class_callable_sig` applies the variadic-upgrade for variadic builtins.
    #[test]
    fn first_class_callable_sig_upgrades_variadic() {
        let sig = first_class_callable_sig("__registry_probe_variadic")
            .expect("probe registered");
        // After callable_wrapper_sig, the variadic param type becomes Array<Mixed>.
        let variadic_name = sig.variadic.as_deref().expect("variadic name preserved");
        let var_param = sig.params.iter().find(|(n, _)| n == variadic_name);
        let (_, var_ty) = var_param.expect("variadic param must be in params");
        assert_eq!(*var_ty, PhpType::Array(Box::new(PhpType::Mixed)));
    }

    /// Verifies `function_sig` returns None for an unknown builtin.
    #[test]
    fn function_sig_returns_none_for_unknown() {
        assert!(function_sig("__nonexistent_builtin_xyz").is_none());
    }

    /// Callable wrappers expose only the accepted prefix of a capped builtin declaration.
    ///
    /// `str_replace` and `str_ireplace` accept php's fourth, by-reference `$count` on a DIRECT
    /// call (the count prelude serves both), so their cap is the whole declaration and so is
    /// their callable's arity (php: four parameters). The cap loop below keeps the prefix check.
    #[test]
    fn first_class_callable_sig_stops_at_the_enforced_arity_cap() {
        for (name, cap) in [("str_replace", 4), ("str_ireplace", 4)] {
            assert_eq!(function_sig(name).unwrap().params.len(), 4, "{name} declaration");
            assert_eq!(enforced_arity_bounds(name), Some((3, Some(cap))), "{name} cap");
            let sig = first_class_callable_sig(name).expect("callable signature");
            assert_eq!(sig.params.len(), cap, "{name} callable arity");
            assert!(sig.variadic.is_none());
            for field in [
                sig.defaults.len(), sig.ref_params.len(), sig.declared_params.len(),
                sig.param_type_exprs.len(), sig.param_attributes.len(),
            ] {
                assert_eq!(field, cap, "{name} parameter metadata stays aligned");
            }
            assert!(sig.defaults[..3].iter().all(Option::is_none), "{name} prefix is required");
        }
    }

    /// A variadic builtin keeps its collector, even when its contract caps argument count.
    #[test]
    fn first_class_callable_sig_keeps_capped_variadic_tails() {
        for name in ["array_map", "array_diff", "array_merge"] {
            let sig = first_class_callable_sig(name).expect("callable signature");
            let variadic = sig.variadic.as_deref().expect("variadic collector preserved");
            assert!(sig.params.iter().any(|(name, _)| name == variadic));
        }
    }

    /// Backend-specific callable prefixes keep declaration annotations aligned too.
    #[test]
    fn runtime_callable_prefix_keeps_all_parameter_metadata_aligned() {
        for (name, target, count) in [
            ("count", crate::ir::RuntimeFnId::Count, 1),
            ("array_chunk", crate::ir::RuntimeFnId::ArrayChunk, 2),
        ] {
            let mut sig = first_class_callable_sig(name).expect("callable signature");
            target.refine_runtime_callable_wrapper_sig(&mut sig);
            for length in [
                sig.params.len(), sig.defaults.len(), sig.ref_params.len(),
                sig.declared_params.len(), sig.param_type_exprs.len(), sig.param_attributes.len(),
            ] {
                assert_eq!(length, count, "{name} runtime parameter metadata");
            }
        }
    }

    /// Verifies `arity_bounds` returns None for an unknown builtin.
    #[test]
    fn arity_bounds_returns_none_for_unknown() {
        assert!(arity_bounds("__nonexistent_builtin_xyz").is_none());
    }

    /// Verifies the `ref` param marker sets `ParamSpec.by_ref`, so the derived
    /// `FunctionSig.ref_params` reports the first param as by-reference and the rest not.
    #[test]
    fn ref_marker_sets_ref_params() {
        let sig = function_sig("__registry_probe_byref").expect("probe registered");
        assert_eq!(sig.ref_params, vec![true, false]);
        // Param names/defaults unaffected by the marker.
        assert_eq!(sig.params.len(), 2);
        assert_eq!(sig.params[0].0, "target");
        assert_eq!(sig.params[1].0, "value");
    }

    /// Verifies registry signatures preserve by-reference passing for variadic outputs.
    #[test]
    fn variadic_ref_marker_sets_ref_params() {
        let sig = function_sig("sscanf").expect("sscanf registered");
        assert_eq!(sig.variadic.as_deref(), Some("vars"));
        assert_eq!(sig.ref_params, vec![false, false, true]);
    }

    /// Verifies every registry runtime function has a complete central descriptor and logical ABI.
    #[test]
    fn every_runtime_lowering_has_a_logical_signature() {
        for name in names() {
            let def = lookup(name).expect("iterated registry name must resolve");
            if let crate::builtins::semantics::BuiltinLowering::Runtime(target) =
                def.spec.semantics.lowering
            {
                assert!(
                    target.signature().is_some(),
                    "{} runtime target {} has no logical signature",
                    name,
                    target.as_eir(),
                );
            }
            if let crate::builtins::semantics::BuiltinRuntimeFunctions::One(runtime_fn) =
                def.spec.semantics.runtime_functions
            {
                let target = crate::ir::RuntimeCallTarget::Function(runtime_fn);
                let descriptor = runtime_fn.descriptor();
                assert!(
                    target.signature().is_some(),
                    "{} may emit {} without a logical signature",
                    name,
                    target.as_eir(),
                );
                assert_eq!(descriptor.id, runtime_fn);
                assert_eq!(descriptor.eir_name, target.as_eir());
                assert_eq!(descriptor.logical_signature, target.signature());
                assert_eq!(descriptor.effects, runtime_fn.effects());
                assert_eq!(descriptor.result_ownership, runtime_fn.result_ownership());
                assert_eq!(descriptor.requirements, runtime_fn.requirements());
                assert_eq!(descriptor.monitoring, runtime_fn.monitoring_policy());
                assert_eq!(
                    descriptor.backend_mapping,
                    crate::ir::RuntimeFnBackendMapping::TargetAwareEmitter,
                );
                assert_eq!(
                    descriptor.target_support,
                    crate::ir::RuntimeFnTargetSupport::AllSupported,
                );
                let bridge_backed = descriptor.requirements.iter().any(|requirement| {
                    matches!(
                        requirement,
                        crate::builtins::semantics::BuiltinRequirement::Bridge(_)
                    )
                });
                let io_effects = crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::BLOCKING_IO.bits()
                        | crate::ir::Effects::NETWORK_IO.bits(),
                );
                if bridge_backed || descriptor.effects.intersects(io_effects) {
                    assert!(
                        descriptor.monitoring.is_reviewed(),
                        "{} runtime target {} needs an explicit monitoring policy",
                        name,
                        descriptor.eir_name,
                    );
                }
                if descriptor.effects.intersects(io_effects) {
                    assert!(
                        descriptor.monitoring.is_evented(),
                        "{} runtime target {} declares I/O effects without evented monitoring",
                        name,
                        descriptor.eir_name,
                    );
                }
                if descriptor
                    .effects
                    .contains(crate::ir::Effects::NETWORK_IO)
                {
                    assert!(
                        matches!(
                            descriptor.monitoring,
                            elephc_monitoring_contract::MonitoringPolicy::Io {
                                kind: elephc_monitoring_contract::IoKind::Network,
                                ..
                            }
                        ),
                        "{} runtime target {} must classify network effects as network events",
                        name,
                        descriptor.eir_name,
                    );
                }
                if descriptor
                    .effects
                    .contains(crate::ir::Effects::BLOCKING_IO)
                {
                    assert!(
                        matches!(
                            descriptor.monitoring,
                            elephc_monitoring_contract::MonitoringPolicy::Io {
                                wait: elephc_monitoring_contract::WaitPolicy::Measured,
                                ..
                            }
                        ),
                        "{} runtime target {} must measure declared blocking I/O",
                        name,
                        descriptor.eir_name,
                    );
                }
            }
        }
    }

    /// Verifies callable wrapper ABI refinements come from typed runtime descriptors.
    #[test]
    fn runtime_descriptors_refine_callable_wrapper_signatures() {
        let mut count = callable_wrapper_sig(&function_sig("count").expect("count signature"));
        crate::ir::RuntimeFnId::Count.refine_runtime_callable_wrapper_sig(&mut count);
        assert_eq!(count.params.len(), 1);

        for (name, target) in [
            ("array_sum", crate::ir::RuntimeFnId::ArraySum),
            ("array_product", crate::ir::RuntimeFnId::ArrayProduct),
        ] {
            let mut sig = callable_wrapper_sig(&function_sig(name).expect("array arithmetic signature"));
            target.refine_runtime_callable_wrapper_sig(&mut sig);
            assert_eq!(sig.params[0].1, PhpType::php_array(), "{name}");
            assert_eq!(sig.return_type, PhpType::Mixed, "{name}");
        }

        let mut clamp = callable_wrapper_sig(&function_sig("clamp").expect("clamp signature"));
        crate::ir::RuntimeFnId::Clamp.refine_runtime_callable_wrapper_sig(&mut clamp);
        assert!(clamp.params.iter().all(|(_, ty)| *ty == PhpType::Int));
        assert_eq!(clamp.return_type, PhpType::Int);

        let mut sort = callable_wrapper_sig(&function_sig("sort").expect("sort signature"));
        crate::ir::RuntimeFnId::Sort.refine_runtime_callable_wrapper_sig(&mut sort);
        assert_eq!(sort.params[0].1, PhpType::Array(Box::new(PhpType::Int)));
    }

    /// The `array_reverse()` and `array_slice()` wrappers keep their `$preserve_keys` parameter:
    /// the boxed lowering honors a runtime flag, so dropping it would silently renumber keys.
    #[test]
    fn preserve_keys_wrappers_keep_the_flag_parameter() {
        for (name, target, count) in [
            ("array_reverse", crate::ir::RuntimeFnId::ArrayReverse, 2),
            ("array_slice", crate::ir::RuntimeFnId::ArraySlice, 4),
        ] {
            let mut sig = callable_wrapper_sig(&function_sig(name).expect("callable signature"));
            target.refine_runtime_callable_wrapper_sig(&mut sig);
            assert_eq!(sig.params.len(), count, "{name} keeps every parameter");
            assert_eq!(
                sig.params.last().map(|(param, ty)| (param.as_str(), ty.clone())),
                Some(("preserve_keys", PhpType::Bool)),
                "{name}"
            );
            assert_eq!(sig.defaults.len(), count, "{name} parameter metadata stays aligned");
        }
        let mut slice = callable_wrapper_sig(&function_sig("array_slice").expect("slice signature"));
        crate::ir::RuntimeFnId::ArraySlice.refine_runtime_callable_wrapper_sig(&mut slice);
        assert_eq!(slice.return_type, PhpType::php_array());
    }

    /// Verifies source-order argument strategies are registry metadata rather than name dispatch.
    #[test]
    fn specialized_argument_lowering_is_registry_owned() {
        use crate::builtins::semantics::BuiltinArgumentLowering;
        for (name, expected) in [
            ("count", BuiltinArgumentLowering::Count),
            (
                "html_entity_decode",
                BuiltinArgumentLowering::HtmlEntityDecode,
            ),
            ("date", BuiltinArgumentLowering::Date),
            ("json_decode", BuiltinArgumentLowering::JsonSource),
            ("json_validate", BuiltinArgumentLowering::JsonSource),
            ("getenv", BuiltinArgumentLowering::Getenv),
            // The mbstring engine takes null operands itself, so no operand-nullability lowering.
            ("mb_strtolower", BuiltinArgumentLowering::PreserveValues),
            ("mb_strtoupper", BuiltinArgumentLowering::PreserveValues),
            ("strtok", BuiltinArgumentLowering::PreserveNullable),
            ("http_build_query", BuiltinArgumentLowering::PreserveNullable),
            ("version_compare", BuiltinArgumentLowering::PreserveNullable),
            ("pcntl_exec", BuiltinArgumentLowering::PcntlPreserveOmitted),
            ("pcntl_signal", BuiltinArgumentLowering::PcntlPreserveOmitted),
            ("pcntl_wait", BuiltinArgumentLowering::PcntlPreserveOmitted),
            ("pcntl_waitpid", BuiltinArgumentLowering::PcntlPreserveOmitted),
            ("pcntl_waitid", BuiltinArgumentLowering::PcntlPreserveOmitted),
            ("pcntl_sigprocmask", BuiltinArgumentLowering::PcntlPreserveOmitted),
            ("pcntl_sigwaitinfo", BuiltinArgumentLowering::PcntlPreserveOmitted),
            ("pcntl_sigtimedwait", BuiltinArgumentLowering::PcntlPreserveOmitted),
            ("str_getcsv", BuiltinArgumentLowering::PreserveOmitted),
            ("fgetcsv", BuiltinArgumentLowering::PreserveOmitted),
            ("fputcsv", BuiltinArgumentLowering::PreserveOmitted),
            (
                "preg_replace_callback",
                BuiltinArgumentLowering::PregReplaceCallback,
            ),
            ("preg_match", BuiltinArgumentLowering::PositionalRegex),
            ("preg_split", BuiltinArgumentLowering::PositionalRegex),
            ("usort", BuiltinArgumentLowering::UserValueSort),
            ("uasort", BuiltinArgumentLowering::UserValueSort),
        ] {
            let def = lookup(name).expect("specialized builtin must be registered");
            assert_eq!(def.spec.semantics.argument_lowering, expected, "{name}");
        }
        assert_eq!(
            lookup("strlen")
                .expect("strlen must be registered")
                .spec
                .semantics
                .argument_lowering,
            BuiltinArgumentLowering::Standard,
        );
    }

    /// Verifies checker hooks can retain a representation-safe result resolver for EIR lowering.
    ///
    /// `array_pop` is the witness: `preg_split` used to be, until its EIR result began following
    /// the checker's type vetted by `checked_result_type_fits_operands` instead.
    #[test]
    fn checker_hook_preserves_shared_eir_result_metadata() {
        assert!(matches!(
            lookup("array_pop")
                .expect("array_pop must be registered")
                .spec
                .semantics
                .result_type,
            crate::builtins::semantics::BuiltinResultType::Shared(_)
        ));
    }

    /// Verifies typed runtime lowering derives count's visible arity from registry semantics.
    ///
    /// `count()` now declares PHP's optional `$mode`, so the bounds are `1..=2`; the backend
    /// still accepts a single operand because a statically-zero mode is pruned during lowering.
    #[test]
    fn count_runtime_function_arity_comes_from_registry_semantics() {
        assert_eq!(
            runtime_fn_arity_bounds(crate::ir::RuntimeFnId::Count),
            Some((1, Some(2))),
        );
    }

    /// Verifies every backend-neutral type predicate supports runtime string dispatch.
    #[test]
    fn type_predicates_support_dynamic_callable_wrappers() {
        for name in [
            "is_array",
            "is_bool",
            "is_double",
            "is_float",
            "is_int",
            "is_integer",
            "is_iterable",
            "is_long",
            "is_object",
            "is_real",
            "is_resource",
            "is_scalar",
            "is_string",
        ] {
            let def = lookup(name).expect("type predicate must be registered");
            assert!(
                matches!(
                    def.spec.semantics.callable,
                    crate::builtins::semantics::BuiltinCallablePolicy::Dynamic(_)
                ),
                "{name} must support runtime string dispatch",
            );
        }
    }

    /// Verifies synthetic array-returning runtime calls retain concrete array metadata.
    ///
    /// The element type is what matters: a fallback that widened to `Mixed` would make the
    /// backend read 8-byte slots as boxed cells. A builtin that can also FAIL carries its
    /// false arm here as well, because the EIR fallback and the checker's declared type must
    /// agree — where they disagree the program miscompiles instead of failing to build.
    #[test]
    fn array_runtime_fallbacks_preserve_backend_container_layout() {
        let string_array = PhpType::Array(Box::new(PhpType::Str));
        for target in [
            crate::ir::RuntimeFnId::Explode,
            crate::ir::RuntimeFnId::Glob,
            crate::ir::RuntimeFnId::Scandir,
            crate::ir::RuntimeFnId::SplClasses,
        ] {
            assert_eq!(
                target.fallback_result_type(&[], &PhpType::Mixed),
                string_array,
                "{} must remain a concrete string array",
                target.as_eir(),
            );
        }
        // `file()` answers `false` for a read it could not perform, which is the only way a
        // caller can tell a missing file from an empty one.
        for target in [crate::ir::RuntimeFnId::File, crate::ir::RuntimeFnId::Fgetcsv] {
            assert_eq!(
                target.fallback_result_type(&[], &PhpType::Mixed),
                PhpType::Union(vec![string_array.clone(), PhpType::False]),
                "{} must keep its string-array element type AND its false arm",
                target.as_eir(),
            );
        }
    }

    /// Verifies runtime IDs have exactly the canonical binding required by their support contract.
    #[test]
    fn runtime_builtin_ids_join_to_aot_contracts() {
        for runtime_id in RuntimeBuiltinId::ALL {
            let contract = elephc_builtin_contract::lookup_id(runtime_id.builtin_id()).unwrap();
            if !matches!(aot_support(contract), BackendSupport::Implemented(BackendImplementation::Registry)) {
                assert!(lookup(contract.name).is_none(), "{} must remain unavailable", contract.name);
                assert!(!runtime_builtin_ids().any(|id| id == runtime_id));
                continue;
            }
            let def = lookup_runtime_builtin(runtime_id);
            assert_eq!(def.spec.id(), runtime_id.builtin_id());
            assert_eq!(def.spec.runtime_builtin_id(), Some(runtime_id));
        }
    }
    /// Verifies direct and first-class mbstring signatures retain nullable encoding storage.
    #[test]
    fn mbstring_signatures_preserve_nullable_encodings() {
        for id in runtime_builtin_ids().filter(|id| id.is_mbstring()) {
            let contract = elephc_builtin_contract::lookup_id(id.builtin_id()).unwrap();
            let definition = lookup(contract.name).unwrap();
            let callable = first_class_callable_sig(contract.name).unwrap();
            for (index, parameter) in contract.params.iter().enumerate() {
                if let elephc_builtin_contract::TypeSpec::Nullable(inner) = parameter.ty {
                    let expected = PhpType::Union(vec![type_spec_to_php(inner), PhpType::Void]);
                    assert_eq!(definition.params[index].1, expected, "{} ${}", contract.name, parameter.name);
                    assert_eq!(callable.params[index].1, expected, "{} ${}", contract.name, parameter.name);
                }
            }
        }
    }

    /// Verifies neutral mbstring union results reach declarations, callables, and EIR fallbacks.
    #[test]
    fn mbstring_union_results_remain_shared() {
        for (name, expected) in [
            ("mb_ord", PhpType::Union(vec![PhpType::Int, PhpType::False])),
            ("mb_chr", PhpType::Union(vec![PhpType::Str, PhpType::False])),
            ("mb_internal_encoding", PhpType::Union(vec![PhpType::Str, PhpType::Bool])),
            ("mb_regex_encoding", PhpType::Union(vec![PhpType::Str, PhpType::Bool])),
        ] {
            let definition = lookup(name).unwrap();
            assert_eq!(definition.return_type, expected, "{name}");
            assert_eq!(first_class_callable_sig(name).unwrap().return_type, expected, "{name}");
            let operation = definition.spec.runtime_builtin_id().unwrap();
            let target = match operation {
                RuntimeBuiltinId::MbOrd => crate::ir::RuntimeFnId::MbOrd,
                RuntimeBuiltinId::MbChr => crate::ir::RuntimeFnId::MbChr,
                RuntimeBuiltinId::MbInternalEncoding => crate::ir::RuntimeFnId::MbInternalEncoding,
                RuntimeBuiltinId::MbRegexEncoding => crate::ir::RuntimeFnId::MbRegexEncoding,
                _ => unreachable!(),
            };
            assert_eq!(target.fallback_result_type(&[], &definition.return_type), expected, "{name}");
        }
    }

}
