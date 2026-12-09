//! Purpose:
//! Validates schema validation declarations for the checker.
//! Turns parsed declarations into canonical metadata and rejects invalid contracts before code generation.
//!
//! Called from:
//! - `crate::types::checker::schema`
//!
//! Key details:
//! - Declaration metadata must align with name resolution, inheritance flattening, and runtime/codegen expectations.

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Attribute, ClassMethod, Expr, ExprKind, StmtKind, TypeExpr, Visibility};
use crate::types::{FunctionSig, PhpType};

use super::super::Checker;

/// Builds a `FunctionSig` from a parsed class method, resolving parameter and return type
/// annotations through the checker. Untyped by-reference parameters use canonical `Mixed`
/// storage; other parameters without hints use a declared default's syntactic type when present,
/// matching free-function signature construction, and otherwise default to `PhpType::Int`.
/// Untyped by-value parameters of a method with no body (an interface or abstract declaration)
/// are `mixed`: a bodyless declaration has no call sites to refine the `int` seed from.
/// Validates that each declared parameter's default value is compatible with its resolved type.
/// Infers return type from a concrete method body when no return annotation is present. A
/// bodyless untyped interface or abstract method returns gradual `Mixed` because its implementor
/// may return any PHP value.
pub(crate) fn build_method_sig(
    checker: &Checker,
    method: &ClassMethod,
    declaring_type: &str,
) -> Result<FunctionSig, CompileError> {
    let method_key = php_symbol_key(&method.name);
    let params: Vec<(String, PhpType)> = method
        .params
        .iter()
        .enumerate()
        .map(|(i, (n, type_ann, default, is_ref))| {
            // User hydration hooks receive a PHP array with arbitrary integer/string
            // keys. Use its boxed declaration contract, including for untyped hooks.
            // Synthetic SPL hooks retain their explicit raw Array(Mixed) ABI.
            if method_key == "__unserialize" && i == 0 && method.span.line != 0 {
                return Ok((n.clone(), PhpType::php_array()));
            }
            let ty = match type_ann {
                Some(type_ann) => crate::types::checker::Checker::callable_param_storage(
                    checker.resolve_declared_param_storage_hint(
                        type_ann,
                        method.span,
                        &format!("Method parameter ${}", n),
                        *is_ref,
                    )?,
                    &method.body,
                    n,
                ),
                None if *is_ref => PhpType::Mixed,
                // Constructor calls are checked after method bodies, so an untyped
                // constructor parameter cannot rely on call-site specialization while the
                // body runs. PHP's untyped parameter is `mixed`; `$f->new(...)` in ext/ffi's
                // `addr_in_lval.phpt` depends on that runtime dispatch.
                None if method_key == "__construct" => PhpType::Mixed,
                None if !method.has_body => PhpType::Mixed,
                // An empty `[]` default says nothing about what callers pass: typed
                // `array<never>`, Twig's `setPaths($paths = [])` could not narrow
                // `if (!is_array($paths)) { $paths = [$paths]; }` and handed `array<never>` to
                // `addPath(string)`.
                None => match default.as_ref().map(super::super::infer_expr_type_syntactic) {
                    Some(PhpType::Array(element)) if *element == PhpType::Never => PhpType::Mixed,
                    // A `null` default says nothing about what callers pass either, and `Void`
                    // is absorbed by every later union: a method no compiled code calls kept its
                    // `$timezone = null` as `Void`, the forwarded `Void` argument was skipped,
                    // and Twig's `convertDate($date, $timezone = null)`, refined only by
                    // `modifyDate()`'s `false`, checked `new DateTimeZone($timezone)` against
                    // `false`. The `Int` seed is the unrefined one: `mixed` unless a call refines it.
                    Some(PhpType::Void) => PhpType::Int,
                    Some(ty) => ty,
                    None => PhpType::Int,
                },
            };
            Ok((n.clone(), ty))
        })
        .collect::<Result<Vec<_>, CompileError>>()?;
    let defaults: Vec<Option<Expr>> = method.params.iter().map(|(_, _, d, _)| d.clone()).collect();
    let mut ref_params: Vec<bool> = method.params.iter().map(|(_, _, _, r)| *r).collect();
    for ((param_name, type_ann, default, _), (_, resolved_ty)) in
        method.params.iter().zip(params.iter())
    {
        if type_ann.is_some() {
            checker.validate_schema_parameter_default_type(
                resolved_ty,
                default.as_ref(),
                method.span,
                &format!("Method parameter ${}", param_name),
            )?;
        }
    }
    let return_type = match method.return_type.as_ref() {
        Some(type_ann) => checker.resolve_method_return_type_hint(
            type_ann,
            declaring_type,
            method.span,
            &format!("Method '{}'", method.name),
        )?,
        None if !method.has_body => PhpType::Mixed,
        None => super::super::infer_return_type_syntactic(&method.body),
    };
    if method.variadic.is_some() {
        ref_params.push(method.variadic_by_ref);
    }
    let mut sig = Checker::callable_wrapper_sig(&FunctionSig { decl_line: method.span.line,
        params,
        param_type_exprs: method
            .params
            .iter()
            .map(|(_, type_ann, _, _)| type_ann.clone())
            .chain(method.variadic.iter().map(|_| method.variadic_type.clone()))
            .collect(),
        param_attributes: method.param_attributes.clone(),
        defaults,
        return_type,
        declared_return: method.return_type.is_some(),
        by_ref_return: method.by_ref_return
            && !crate::types::checker::yield_validation::body_contains_yield(&method.body),
        ref_params,
        declared_params: method
            .params
            .iter()
            .map(|(_, type_ann, _, _)| type_ann.is_some())
            .chain(
                method
                    .variadic
                    .iter()
                    .map(|_| method.variadic_type.is_some()),
            )
            .collect(),
        variadic: method.variadic.clone(),
        deprecation: extract_deprecation(&method.attributes),
        // Generator-ness is syntactic and must survive DCE removing an unreachable yield.
        is_generator: crate::types::checker::yield_validation::body_contains_yield(&method.body),
    });
    // A declared element type on the variadic (`int ...$xs`) constrains every collected argument.
    // `callable_wrapper_sig` defaults the variadic container to `array<mixed>`; refine it to the
    // declared element type so call validation enforces it.
    if !method.variadic_by_ref {
        if let Some(variadic_type) = &method.variadic_type {
            let elem_ty = checker.resolve_declared_param_type_hint(
                variadic_type,
                method.span,
                &format!(
                    "Method variadic parameter ${}",
                    method.variadic.as_deref().unwrap_or_default()
                ),
            )?;
            if let Some((_, ty)) = sig.params.last_mut() {
                *ty = PhpType::Array(Box::new(elem_ty));
            }
        }
    }
    if checker.internal_class_decls.contains(declaring_type)
        || checker
            .classes
            .get(declaring_type)
            .is_some_and(|info| info.is_internal)
    {
        crate::fileinfo_prelude::abi::widen_method_params(
            declaring_type,
            &method.name,
            &mut sig.params,
        );
    }
    Ok(sig)
}

/// Returns `Some(reason)` when the attribute list contains a `#[\Deprecated]`
/// marker, with `reason` set to the attribute's first string argument (or an
/// empty string if absent). Match is case-insensitive on the last segment of
/// the attribute name.
pub(crate) fn extract_deprecation(groups: &[crate::parser::ast::AttributeGroup]) -> Option<String> {
    for group in groups {
        for attr in &group.attributes {
            if !matches_global_builtin_attribute(attr, "Deprecated") {
                continue;
            }
            let reason = attr.args.iter().find_map(|expr| match &expr.kind {
                ExprKind::StringLiteral(s) => Some(s.clone()),
                _ => None,
            });
            return Some(reason.unwrap_or_default());
        }
    }
    None
}

/// Returns `true` if `attr` is a global builtin attribute matching `builtin` by name.
/// Fully-qualified names must match exactly (case-insensitive); unqualified names
/// match the last segment case-insensitively. Used to detect `#[\Deprecated]` and similar.
pub(crate) fn matches_global_builtin_attribute(attr: &Attribute, builtin: &str) -> bool {
    let name = attr.name.as_canonical();
    if attr.name.is_fully_qualified() {
        return name.eq_ignore_ascii_case(builtin);
    }
    attr.name.is_unqualified() && name.eq_ignore_ascii_case(builtin)
}

/// Builds a mapping from constructor parameter index to property name for each parameter.
/// For each parameter, searches constructor body for `PropertyAssign` statements where
/// the right-hand side is a Variable with the same name as the parameter; if found,
/// returns `Some(property_name)`, otherwise `None`. Returns empty vec if no constructor.
pub(crate) fn build_constructor_param_map(methods: &[ClassMethod]) -> Vec<Option<String>> {
    let mut param_to_prop = Vec::new();
    if let Some(constructor) = methods
        .iter()
        .find(|m| php_symbol_key(&m.name) == "__construct")
    {
        param_to_prop = constructor
            .params
            .iter()
            .map(|(pname, _, _, _)| {
                for stmt in &constructor.body {
                    if let StmtKind::PropertyAssign {
                        property, value, ..
                    } = &stmt.kind
                    {
                        if let ExprKind::Variable(vn) = &value.kind {
                            if vn == pname {
                                return Some(property.clone());
                            }
                        }
                    }
                }
                None
            })
            .collect();
    }
    param_to_prop
}

/// Returns a numeric rank for visibility levels: `private=0`, `protected=1`, `public=2`.
/// Used to enforce that overriding methods are not less visible than the parent method.
pub(crate) fn visibility_rank(visibility: &Visibility) -> u8 {
    match visibility {
        Visibility::Private => 0,
        Visibility::Protected => 1,
        Visibility::Public => 2,
    }
}

/// The parameter shape a signature's SOURCE declared, with generated slots removed.
///
/// `crate::func_args` appends hidden slots (the surplus-argument collector, and the actual-count
/// parameter that accompanies a source variadic) to every frame it captures, and it captures all
/// of them as soon as the program contains an `eval()` or a backtrace call. Those slots are not
/// declared parameters, so comparing them against a compiler-injected parent signature, which
/// can never carry one, would report a difference the source never wrote.
pub(crate) struct SourceVisibleShape {
    pub(crate) param_count: usize,
    pub(crate) param_names: Vec<String>,
    pub(crate) param_types: Vec<PhpType>,
    pub(crate) declared_params: Vec<bool>,
    ref_params: Vec<bool>,
    has_defaults: Vec<bool>,
    variadic: Option<String>,
}

impl SourceVisibleShape {
    /// Projects `sig` onto the parameters its source declared.
    pub(crate) fn of(sig: &FunctionSig) -> Self {
        let generated: Vec<bool> = sig
            .params
            .iter()
            .map(|(name, _)| {
                name == crate::func_args::HIDDEN_ARGS_PARAM
                    || name == crate::func_args::HIDDEN_ARGC_PARAM
            })
            .collect();
        let keep = |index: usize| !generated.get(index).copied().unwrap_or(false);
        Self {
            param_count: generated.iter().filter(|hidden| !**hidden).count(),
            param_names: sig
                .params
                .iter()
                .enumerate()
                .filter(|(index, _)| keep(*index))
                .map(|(_, (name, _))| name.clone())
                .collect(),
            param_types: sig
                .params
                .iter()
                .enumerate()
                .filter(|(index, _)| keep(*index))
                .map(|(_, (_, ty))| ty.clone())
                .collect(),
            declared_params: sig
                .declared_params
                .iter()
                .enumerate()
                .filter(|(index, _)| keep(*index))
                .map(|(_, declared)| *declared)
                .collect(),
            ref_params: sig
                .ref_params
                .iter()
                .enumerate()
                .filter(|(index, _)| keep(*index))
                .map(|(_, by_ref)| *by_ref)
                .collect(),
            has_defaults: sig
                .defaults
                .iter()
                .enumerate()
                .filter(|(index, _)| keep(*index))
                .map(|(_, default)| default.is_some())
                .collect(),
            variadic: sig
                .variadic
                .clone()
                .filter(|variadic| variadic != crate::func_args::HIDDEN_ARGS_PARAM),
        }
    }

    /// Returns the last required source position, including earlier optional positions.
    ///
    /// A variadic parameter is never required, even without a default, which is why the shape
    /// keeps the variadic name rather than folding it into the default flags.
    fn required_param_count(&self) -> usize {
        self.has_defaults
            .iter()
            .take(self.regular_param_count())
            .rposition(|has_default| !has_default)
            .map_or(0, |index| index + 1)
    }

    /// Returns whether this shape only appends optional parameters to `inherited`.
    ///
    /// Neither side may be variadic: the appended positions must each carry a default so a
    /// caller compiled against `inherited` can leave all of them out. The inherited positions
    /// themselves are compared afterwards, by the ordinary exact checks over `truncated()`.
    fn appends_optional_parameters(&self, inherited: &Self) -> bool {
        self.param_count > inherited.param_count
            && self.variadic.is_none()
            && inherited.variadic.is_none()
            && self.has_defaults.iter().skip(inherited.param_count).all(|default| *default)
    }

    /// Keeps only the first `count` source positions, for comparing an inherited prefix.
    fn truncated(mut self, count: usize) -> Self {
        self.param_count = self.param_count.min(count);
        self.param_names.truncate(count);
        self.param_types.truncate(count);
        self.declared_params.truncate(count);
        self.ref_params.truncate(count);
        self.has_defaults.truncate(count);
        self
    }

    /// Accepts calls admitted by `required`, permitting extra optional parameters and defaults.
    fn widens_parameter_shape(&self, required: &Self) -> bool {
        (self.param_count >= required.param_count || self.variadic.is_some())
            && self.required_param_count() <= required.required_param_count()
            && (0..self.param_count.max(required.param_count)).all(|index| {
                self.parameter_at(index).zip(required.parameter_at(index))
                    .is_none_or(|((_, actual_ref), (_, required_ref))| actual_ref == required_ref)
            })
            && self.has_defaults.iter().enumerate().skip(required.regular_param_count())
                .all(|(index, default)| *default
                    || (self.variadic.is_some() && index + 1 == self.param_count))
            && (required.variadic.is_none() || self.variadic.is_some())
    }

    /// Counts scalar parameters before a source variadic's repeatable element contract.
    pub(crate) fn regular_param_count(&self) -> usize {
        self.param_count.saturating_sub(usize::from(self.variadic.is_some()))
    }

    /// Resolves one source argument position, extending variadics by their element type.
    pub(crate) fn parameter_at(&self, position: usize) -> Option<(&PhpType, bool)> {
        let regular = self.regular_param_count();
        let index = if position < regular { position }
            else if self.variadic.is_some() { regular } else { return None; };
        let ty = if self.declared_params.get(index).copied().unwrap_or(false) {
            self.param_types.get(index)?
        } else { &PhpType::Mixed };
        let ty = if index == regular && self.variadic.is_some() {
            match ty { PhpType::Array(element) => element.as_ref(), _ => ty }
        } else { ty };
        Some((ty, self.ref_params.get(index).copied().unwrap_or(false)))
    }
}

/// How far an implementation may widen the caller-visible parameter shape it replaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ParameterWidening {
    /// The parameter shape must match exactly (static methods, combined interface parents).
    Exact,
    /// The inherited positions must match exactly; trailing optional parameters may follow.
    ///
    /// Instance overrides and interface implementations admit this because every caller
    /// compiled against the narrower contract reaches the implementation through an EIR adapter
    /// that supplies the omitted defaults: a retired class-vtable slot
    /// (`ClassInfo::narrowed_vtable_slots`) or a per-class interface method-table entry.
    TrailingOptional,
    /// PHP's full call-shape widening, admitted only for final enums, which have no override
    /// family whose vtable callers could disagree on the argument count.
    CallShape,
}

/// Returns whether `child_sig` widens `parent_sig` by appending optional parameters only.
///
/// This is the shape `ParameterWidening::TrailingOptional` admits, and the shape for which an
/// instance override retires the inherited vtable slot in favour of a wider one.
pub(crate) fn appends_optional_parameters(child_sig: &FunctionSig, parent_sig: &FunctionSig) -> bool {
    SourceVisibleShape::of(child_sig).appends_optional_parameters(&SourceVisibleShape::of(parent_sig))
}

/// Returns the parameter widening an override or implementation of `method` may apply.
///
/// Magic methods keep their exact shape: the runtime and PHP itself fix their arity.
pub(crate) fn method_parameter_widening(method: &str, is_static: bool) -> ParameterWidening {
    if is_static || method.starts_with("__") {
        ParameterWidening::Exact
    } else {
        ParameterWidening::TrailingOptional
    }
}

/// Validates that `child_sig` is compatible with `parent_sig` for override purposes.
/// Checks parameter shape and rejects a declared type where the source parent accepts any value.
/// Reports errors with `context` and `kind` (e.g., "overriding method") in the message.
///
/// `compare_generated_abi` is true only when both signatures originate in PHP source. Compiler-
/// injected contracts are synthesized after the `func_args` pass and can never carry its hidden
/// collector or actual-count parameter, so comparing those slots against such a contract would
/// report an ABI difference the source never declared.
/// `widening` selects which caller-visible parameter shapes the child may widen to.
pub(crate) fn validate_signature_compatibility(
    span: crate::span::Span,
    owner_name: &str,
    method_name: &str,
    child_sig: &FunctionSig,
    parent_sig: &FunctionSig,
    kind: &str,
    context: &str,
    compare_generated_abi: bool,
    widening: ParameterWidening,
) -> Result<(), CompileError> {
    let child = SourceVisibleShape::of(child_sig);
    let parent = SourceVisibleShape::of(parent_sig);
    // An appended optional tail is bridged by an EIR adapter that calls the child through its
    // own signature, so the child's generated `func_args` slots never meet the parent's callers.
    // The adapter can only forward what the parent's caller passed, though, and that caller
    // fills the parent's omitted defaults itself: a counting child behind an optional inherited
    // prefix would then see those defaults as passed arguments, so it keeps the exact rule
    // unless the parent's ABI carries the actual argument count too.
    let appends_optional = widening == ParameterWidening::TrailingOptional
        && child.appends_optional_parameters(&parent)
        && !(crate::func_args::sig_collects_surplus_args(child_sig)
            && !crate::func_args::sig_collects_surplus_args(parent_sig)
            && parent.has_defaults.iter().any(|default| *default));
    // The hidden variadic that collects surplus positional arguments for
    // `func_num_args()`/`func_get_args()`/`func_get_arg()` is a real ABI parameter, so an
    // inherited signature that does not carry it cannot dispatch to a body that does.
    // Report that directly instead of the generic parameter-count mismatch, which names a
    // parameter the source never wrote.
    if compare_generated_abi && widening != ParameterWidening::CallShape && !appends_optional
        && (crate::func_args::sig_collects_surplus_args(child_sig)
            != crate::func_args::sig_collects_surplus_args(parent_sig)
            || crate::func_args::sig_has_hidden_argc_param(child_sig)
                != crate::func_args::sig_has_hidden_argc_param(parent_sig))
    {
        return Err(CompileError::new(
            span,
            &format!(
                "Runtime argument introspection is not supported in {}::{} when {} {}: the inherited signature cannot be widened to collect surplus arguments",
                owner_name, method_name, context, kind
            ),
        ));
    }

    if widening == ParameterWidening::CallShape {
        return if child.widens_parameter_shape(&parent) { Ok(()) } else {
            Err(CompileError::new(span, &format!(
                "Incompatible parameter shape when {context} {kind}: {owner_name}::{method_name}",
            )))
        };
    }

    let child = if appends_optional { child.truncated(parent.param_count) } else { child };
    let child_source_variadic = child.variadic.is_some();
    let parent_source_variadic = parent.variadic.is_some();
    let child_fixed_count = child.param_count.saturating_sub(usize::from(child_source_variadic));
    let parent_fixed_count = parent.param_count.saturating_sub(usize::from(parent_source_variadic));
    // php also accepts an override that appends optional parameters or a variadic past the
    // inherited positions (the branch's widening, which Symfony overrides rely on); only a
    // child that drops a fixed position or the parent's variadic changes the count.
    let branch_widening_rejects = (!child_source_variadic && child_fixed_count < parent_fixed_count)
        || (parent_source_variadic && !child_source_variadic);
    if child.param_count != parent.param_count && branch_widening_rejects {
        return Err(CompileError::new(
            span,
            &format!(
                "Cannot change parameter count when {} {}: {}::{}",
                context, kind, owner_name, method_name
            ),
        ));
    }

    for parent_index in 0..parent_fixed_count {
        let parent_ref = parent.ref_params.get(parent_index).copied().unwrap_or(false);
        let child_ref_index = if parent_index < child_fixed_count {
            parent_index
        } else {
            child_fixed_count
        };
        let child_ref = child.ref_params.get(child_ref_index).copied().unwrap_or(false);
        if parent_ref != child_ref {
            return Err(CompileError::new(
                span,
                &format!(
                    "Cannot change pass-by-reference parameters when {} {}: {}::{}",
                    context, kind, owner_name, method_name
                ),
            ));
        }
    }
    if parent_source_variadic {
        let parent_ref = parent.ref_params.get(parent_fixed_count).copied().unwrap_or(false);
        let child_ref = child.ref_params.get(child_fixed_count).copied().unwrap_or(false);
        if parent_ref != child_ref {
            return Err(CompileError::new(
                span,
                &format!(
                    "Cannot change pass-by-reference parameters when {} {}: {}::{}",
                    context, kind, owner_name, method_name
                ),
            ));
        }
    }

    if compare_generated_abi {
        for (index, (&parent_declared, &child_declared)) in parent
            .declared_params
            .iter()
            .zip(&child.declared_params)
            .enumerate()
        {
            if !parent_declared && child_declared && child.param_types[index] != PhpType::Mixed {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "Cannot narrow untyped parameter ${} when {} {}: {}::{}",
                        child.param_names[index], context, kind, owner_name, method_name
                    ),
                ));
            }
        }
    }

    let child_required = required_param_count(child_sig);
    let parent_required = required_param_count(parent_sig);
    if child_required > parent_required {
        // A required parameter past the inherited positions changes the parameter count; one
        // inside them turns an inherited optional parameter into a required one.
        let what = if child_required > parent_fixed_count {
            "parameter count"
        } else {
            "optional parameter layout"
        };
        return Err(CompileError::new(
            span,
            &format!(
                "Cannot change {} when {} {}: {}::{}",
                what, context, kind, owner_name, method_name
            ),
        ));
    }

    for child_index in parent_fixed_count..child_fixed_count {
        if child_sig
            .defaults
            .get(child_index)
            .map_or(true, |default| default.is_none())
        {
            return Err(CompileError::new(
                span,
                &format!(
                    "Cannot add required parameters when {} {}: {}::{}",
                    context, kind, owner_name, method_name
                ),
            ));
        }
    }

    Ok(())
}

/// Returns `true` if `actual` is a compatible declared return type for `expected`.
/// Allows `PhpType::Never` (unreachable) as a wildcard match. Otherwise delegates to
/// `checker.type_accepts(expected, actual)` for standard subtype checking.
pub(crate) fn declared_return_type_compatible(
    checker: &Checker,
    expected: &PhpType,
    actual: &PhpType,
) -> bool {
    matches!(actual, PhpType::Never) || checker.type_accepts(expected, actual)
}

/// Checks source-call compatibility for an abstract trait contract without requiring equal frames.
/// Extra optional parameters and optional replacements of required parameters widen the contract.
pub(crate) fn validate_abstract_trait_signature(
    checker: &Checker, span: crate::span::Span, owner: &str, method: &str,
    actual: &FunctionSig, required: &FunctionSig,
) -> Result<(), CompileError> {
    let actual = SourceVisibleShape::of(&with_by_ref_variadic_element(checker, span, actual)?);
    let required = SourceVisibleShape::of(&with_by_ref_variadic_element(checker, span, required)?);
    if !actual.widens_parameter_shape(&required) {
        return Err(CompileError::new(span, &format!(
            "Incompatible parameter shape when implementing trait method: {owner}::{method}",
        )));
    }
    for index in 0..actual.param_count.max(required.param_count) {
        let Some(((actual_ty, _), (required_ty, _))) =
            actual.parameter_at(index).zip(required.parameter_at(index)) else { continue; };
        if !super::class_constants::strict_type_accepts(checker, actual_ty, required_ty, false) {
            return Err(CompileError::new(span, &format!(
                "Cannot narrow parameter ${} when implementing trait method: {owner}::{method}",
                actual.param_names[index.min(actual.param_count - 1)],
            )));
        }
    }
    Ok(())
}

/// `build_method_sig` leaves a by-reference variadic as `array<mixed>`, its reference storage,
/// so its declared element type (`int &...$xs`) would compare as `mixed`. Returns `sig` with that
/// slot refined to the declared element type, for comparison only.
fn with_by_ref_variadic_element(
    checker: &Checker, span: crate::span::Span, sig: &FunctionSig,
) -> Result<FunctionSig, CompileError> {
    let mut sig = sig.clone();
    let Some(variadic) = sig.variadic.clone() else { return Ok(sig); };
    let Some(index) = sig.params.iter().position(|(name, _)| *name == variadic) else {
        return Ok(sig);
    };
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return Ok(sig);
    }
    let Some(Some(hint)) = sig.param_type_exprs.get(index).cloned() else { return Ok(sig); };
    let element = checker.resolve_declared_param_type_hint(
        &hint, span, &format!("Method variadic parameter ${variadic}"),
    )?;
    sig.params[index].1 = PhpType::Array(Box::new(element));
    Ok(sig)
}

/// Returns true for PDO's internal SQLSTATE-aware widening of `Exception::getCode()`.
pub(crate) fn is_pdo_exception_get_code_contract(
    class_name: &str,
    method_name: &str,
    return_type: &PhpType,
) -> bool {
    let PhpType::Union(types) = return_type else {
        return false;
    };
    class_name.trim_start_matches('\\') == "PDOException"
        && php_symbol_key(method_name) == "getcode"
        && types.len() == 2
        && types.contains(&PhpType::Str)
        && types.contains(&PhpType::Int)
}

/// Checks a preserved late-static parent/interface return against a child declaration.
///
/// A concrete class name cannot replace `static`: that would become unsound for further
/// subclasses. `never` remains a valid covariant narrowing, while compound returns are
/// compared after binding only their `static` members to the current receiver.
pub(crate) fn late_static_return_compatible(
    checker: &Checker,
    expected: Option<&TypeExpr>,
    actual: Option<&TypeExpr>,
    actual_resolved: &PhpType,
    receiver_type: &str,
    span: crate::span::Span,
) -> Result<Option<bool>, CompileError> {
    let Some(expected) = expected else {
        return Ok(None);
    };
    if matches!(actual_resolved, PhpType::Never) {
        return Ok(Some(true));
    }
    if checker.enums.contains_key(receiver_type) {
        // Enums cannot be subclassed, so their lexical self type is also their late-static type.
        let expected = checker.resolve_late_static_return_type_hint(expected, receiver_type, span)?;
        return Ok(Some(declared_return_type_compatible(checker, &expected, actual_resolved)));
    }
    let Some(actual) = actual.filter(|return_type| return_type.contains_late_static()) else {
        return Ok(Some(false));
    };
    let expected =
        checker.resolve_late_static_return_type_hint(expected, receiver_type, span)?;
    let actual = checker.resolve_late_static_return_type_hint(actual, receiver_type, span)?;
    Ok(Some(declared_return_type_compatible(
        checker, &expected, &actual,
    )))
}

/// Returns whether a class-like symbol was declared in PHP source.
///
/// Unknown owners stay strict. Only a symbol proven compiler-injected may suppress comparison of
/// the generated `func_args` ABI slots.
pub(super) fn declaration_is_source(checker: &Checker, owner: &str) -> bool {
    checker
        .classes
        .get(owner)
        .map(|info| info.declaration_span != crate::span::Span::dummy())
        .or_else(|| {
            checker
                .interfaces
                .get(owner)
                .map(|info| info.declaration_span != crate::span::Span::dummy())
        })
        .unwrap_or(true)
}

/// Returns whether the contract `owner` records for `method_key` was written in PHP source.
///
/// An abstract class that leaves an interface method unimplemented records itself as the
/// declaring class of a copy of the interface's signature. That copy is only as "source" as the
/// interface it came from: `func_args` widens every source family member with the hidden
/// collector, but never a compiler-injected interface such as `IteratorAggregate`, so comparing a
/// subclass body against the copy would refuse an override PHP accepts.
pub(super) fn method_contract_is_source(
    checker: &Checker,
    owner: &str,
    method_key: &str,
    is_static: bool,
) -> bool {
    if !declaration_is_source(checker, owner) {
        return false;
    }
    let Some(info) = checker.classes.get(owner) else {
        // An INTERFACE recorded as the declaring owner (an abstract class that leaves the
        // contract unimplemented) is only as "source" as the interface that really declares the
        // method: `interface TransportInterface extends \Stringable` declares no `__toString`,
        // `Stringable` does, and a compiler-injected one is never widened by `func_args`
        // (symfony/mailer's `NullTransport::__toString()`).
        if let Some(interface) = checker.interfaces.get(owner) {
            let (methods, declaring) = if is_static {
                (&interface.static_methods, &interface.static_method_declaring_interfaces)
            } else {
                (&interface.methods, &interface.method_declaring_interfaces)
            };
            if methods.contains_key(method_key) {
                let declaring = declaring.get(method_key).map(String::as_str).unwrap_or(owner);
                return declaration_is_source(checker, declaring);
            }
        }
        return true;
    };
    if info
        .method_decls
        .iter()
        .any(|method| method.is_static == is_static && php_symbol_key(&method.name) == method_key)
    {
        return true;
    }
    let mut contract_found = false;
    for interface_name in &info.interfaces {
        let Some(interface) = checker.interfaces.get(interface_name) else {
            continue;
        };
        let (methods, declaring) = if is_static {
            (&interface.static_methods, &interface.static_method_declaring_interfaces)
        } else {
            (&interface.methods, &interface.method_declaring_interfaces)
        };
        if !methods.contains_key(method_key) {
            continue;
        }
        contract_found = true;
        let declaring = declaring.get(method_key).unwrap_or(interface_name);
        if declaration_is_source(checker, declaring) {
            return true;
        }
    }
    !contract_found
}

/// Validates that `method` can override `parent_sig` in class `class_name`.
/// Builds the child signature via `build_method_sig`, skips validation for `__construct`,
/// checks signature compatibility, and ensures the child does not remove a declared
/// return type when the parent has one or make it incompatible.
pub(crate) fn validate_override_signature(
    checker: &Checker,
    class: &crate::types::traits::FlattenedClass,
    method: &ClassMethod,
    parent_sig: &FunctionSig,
    parent_late_static_return: Option<&TypeExpr>,
    is_static: bool,
    parent_declaration_is_source: bool,
    parent_abi_is_source: bool,
) -> Result<(), CompileError> {
    let kind = if is_static { "static method" } else { "method" };
    let class_name = class.name.as_str();
    let child_sig = build_method_sig(checker, method, class_name)?;
    if php_symbol_key(&method.name) == "__construct" {
        return Ok(());
    }
    validate_signature_compatibility(
        method.span,
        class_name,
        &method.name,
        &child_sig,
        parent_sig,
        kind,
        "overriding",
        parent_abi_is_source && method.span.line != 0,
        method_parameter_widening(&method.name, is_static),
    )?;
    // A builtin parent's return type is TENTATIVE in php: overriding it with an incompatible one
    // (or none) is a deprecation, silenced by `#[\ReturnTypeWillChange]`, never a compile error.
    // Carbon's `createFromFormat(): ?static` over `DateTime::createFromFormat(): DateTime|false`
    // was refused, and Carbon, CarbonImmutable and every class built on them went to the
    // interpreter.
    if !parent_declaration_is_source {
        return Ok(());
    }
    // PHP exempts `__toString` from the must-repeat-the-parent-return-type rule.
    if parent_sig.declared_return && !child_sig.declared_return && method.name != "__toString" {
        return Err(CompileError::new(
            method.span,
            &format!(
                "Cannot override {} {}::{} without declaring a compatible return type (parent returns {})",
                kind, class_name, method.name, parent_sig.return_type
            ),
        ));
    }
    let late_static_compatible = late_static_return_compatible(
        checker,
        parent_late_static_return,
        method.return_type.as_ref(),
        &child_sig.return_type,
        class_name,
        method.span,
    )?;
    // PHP's `__toString` may omit its return type even when an ancestor declares one.
    let omits_to_string_return = method.name == "__toString"
        && matches!(child_sig.return_type, PhpType::Void);
    // SimpleXMLElement::count() carries a tentative return type, so an internal subclass may
    // replace it under `#[ReturnTypeWillChange]` exactly as php-src's own fixtures do.
    let tentative_simplexml_count = class
        .extends
        .as_deref()
        .is_some_and(|parent| parent.trim_start_matches('\\').eq_ignore_ascii_case("SimpleXMLElement"))
        && method.name.eq_ignore_ascii_case("count")
        && method.attributes.iter().any(|group| {
            group.attributes.iter().any(|attribute| {
                attribute.name.as_str().trim_start_matches('\\')
                    .eq_ignore_ascii_case("ReturnTypeWillChange")
            })
        });
    let return_compatible = omits_to_string_return
        || tentative_simplexml_count
        || is_pdo_exception_get_code_contract(
            class_name,
            &method.name,
            &child_sig.return_type,
        ) || late_static_compatible.unwrap_or_else(|| {
        declared_return_type_compatible(
            checker,
            &parent_sig.return_type,
            &child_sig.return_type,
        ) || covariant_self_return_compatible(
            checker,
            class_name,
            class.extends.as_deref(),
            &class.implements,
            parent_sig,
            &child_sig,
        )
    });
    if parent_sig.declared_return && !return_compatible {
        return Err(CompileError::new(
            method.span,
            &format!(
                "Cannot override {} {}::{} with incompatible return type {} (parent returns {})",
                kind, class_name, method.name, child_sig.return_type, parent_sig.return_type
            ),
        ));
    }
    Ok(())
}

/// Returns true when a child method may return the child class itself against a wider parent return.
///
/// Covers PHP covariant returns (`parent::w(): Base` overridden as `w(): static` / `w(): Child`)
/// while the child is mid-construction — `type_accepts` cannot see the subclass edge yet because
/// `checker.classes` lacks the child, but the parent class is already registered.
fn covariant_self_return_compatible(
    checker: &Checker,
    class_name: &str,
    extends: Option<&str>,
    implements: &[String],
    parent_sig: &FunctionSig,
    child_sig: &FunctionSig,
) -> bool {
    match (&parent_sig.return_type, &child_sig.return_type) {
        (PhpType::Object(expected_name), PhpType::Object(actual_name))
            if actual_name == class_name =>
        {
            if expected_name == class_name {
                return true;
            }
            if let Some(parent) = extends {
                if parent == expected_name
                    || checker.is_subclass_of(parent, expected_name)
                    || checker.class_implements_interface(parent, expected_name)
                {
                    return true;
                }
            }
            implements.iter().any(|iface| {
                iface == expected_name
                    || checker.interface_extends_interface(iface, expected_name)
            })
        }
        _ => false,
    }
}

/// Counts how many parameters in `sig` are required (have no default).
/// The variadic parameter, if present, is never considered required even if it has no default.
pub(crate) fn required_param_count(sig: &FunctionSig) -> usize {
    sig.defaults
        .iter()
        .enumerate()
        .filter(|(idx, default)| {
            if sig.variadic.is_some() && *idx + 1 == sig.defaults.len() {
                return false;
            }
            default.is_none()
        })
        .count()
}
