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
/// Validates that each declared parameter's default value is compatible with its resolved type.
/// Infers return type from method body when no return annotation is present.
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
                Some(type_ann) => checker.resolve_declared_param_storage_hint(
                    type_ann,
                    method.span,
                    &format!("Method parameter ${}", n),
                    *is_ref,
                )?,
                None if *is_ref => PhpType::Mixed,
                // Constructor calls are checked after method bodies, so an untyped
                // constructor parameter cannot rely on call-site specialization while the
                // body runs. PHP's untyped parameter is `mixed`; `$f->new(...)` in ext/ffi's
                // `addr_in_lval.phpt` depends on that runtime dispatch.
                None if method_key == "__construct" => PhpType::Mixed,
                None => default
                    .as_ref()
                    .map(super::super::infer_expr_type_syntactic)
                    .unwrap_or(PhpType::Int),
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
        None => super::super::infer_return_type_syntactic(&method.body),
    };
    if method.variadic.is_some() {
        ref_params.push(method.variadic_by_ref);
    }
    let mut sig = Checker::callable_wrapper_sig(&FunctionSig {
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
        by_ref_return: method.by_ref_return,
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

    /// Returns whether every inherited optional position is still optional here.
    ///
    /// Required positions may gain a default; an optional one may never lose it, because a
    /// caller compiled against `inherited` can already omit it.
    fn keeps_inherited_defaults(&self, inherited: &Self) -> bool {
        inherited.has_defaults.iter().zip(&self.has_defaults)
            .all(|(inherited, own)| *own || !*inherited)
    }

    /// Returns whether this shape gives a default to a parameter `inherited` requires, while
    /// keeping every inherited default. Positions appended after `inherited` are ignored.
    fn makes_inherited_parameters_optional(&self, inherited: &Self) -> bool {
        self.keeps_inherited_defaults(inherited)
            && inherited.has_defaults.iter().zip(&self.has_defaults)
                .any(|(inherited, own)| *own && !*inherited)
    }

    /// Returns the first newly optional declared parameter that rejects part of the type
    /// `inherited` declares for it (`int $a = 3` over `string $a`, `int|string` over `mixed`).
    fn narrowed_optional_parameter(&self, inherited: &Self) -> Option<usize> {
        (0..self.has_defaults.len().min(inherited.has_defaults.len())).find(|&index| {
            self.has_defaults[index]
                && !inherited.has_defaults[index]
                && self.declared_params[index]
                && inherited.declared_params[index]
                && drops_declared_type(&self.param_types[index], &inherited.param_types[index])
        })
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

/// Returns whether declaring `own` over an inherited `required` drops some accepted type.
///
/// Compares scalar, null and `mixed` members exactly as PHP's parameter contravariance does. A
/// compound or class member is only refused by an `own` made of scalars: relating two classes
/// here could reject valid code, because the class under construction is not registered yet.
fn drops_declared_type(own: &PhpType, required: &PhpType) -> bool {
    /// Flattens a union into its members; any other type is its own single member.
    fn members(ty: &PhpType) -> Vec<&PhpType> {
        match ty {
            PhpType::Union(types) => types.iter().flat_map(members).collect(),
            _ => vec![ty],
        }
    }
    let is_scalar = |ty: &PhpType| matches!(
        ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False | PhpType::Void
    );
    let own = members(own);
    if own.contains(&&PhpType::Mixed) {
        return false;
    }
    members(required).into_iter().any(|member| match member {
        PhpType::Mixed => true,
        PhpType::False => !own.iter().any(|ty| matches!(ty, PhpType::False | PhpType::Bool)),
        member if is_scalar(member) => !own.contains(&member),
        _ => own.iter().all(|ty| is_scalar(ty)),
    })
}

/// How far an implementation may widen the caller-visible parameter shape it replaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ParameterWidening {
    /// No adapter can bridge the two frames (static methods, magic methods), so the parameter
    /// count must match, and a required parameter may become optional only where the caller's
    /// frame is unchanged (`optional_parameters_share_abi`).
    Exact,
    /// Required parameters may become optional, and trailing optional parameters may follow.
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

/// Returns whether `child_sig` widens `parent_sig` by appending optional parameters.
///
/// `ParameterWidening::TrailingOptional` admits this shape, and an instance override with it
/// retires the inherited vtable slot in favour of a wider one.
pub(crate) fn appends_optional_parameters(child_sig: &FunctionSig, parent_sig: &FunctionSig) -> bool {
    SourceVisibleShape::of(child_sig).appends_optional_parameters(&SourceVisibleShape::of(parent_sig))
}

/// Returns whether `child_sig` gives a default to a parameter `parent_sig` requires.
pub(crate) fn makes_inherited_parameters_optional(
    child_sig: &FunctionSig, parent_sig: &FunctionSig,
) -> bool {
    SourceVisibleShape::of(child_sig)
        .makes_inherited_parameters_optional(&SourceVisibleShape::of(parent_sig))
}

/// Returns whether a caller compiled against `parent_sig` can enter `child_sig` directly even
/// though `child_sig` makes some of the inherited parameters optional.
///
/// The caller always passes those parameters, so the defaults are never needed; only the frame
/// has to agree. Each newly optional parameter must have the same settled storage on both
/// sides (an undeclared one takes its storage from the default or from call sites, unless it is
/// already `Mixed`), and the generated `func_args` slots must be the same: a surplus collector
/// starts with the actual argument count only when the signature has optional parameters.
pub(crate) fn optional_parameters_share_abi(
    child_sig: &FunctionSig, parent_sig: &FunctionSig,
) -> bool {
    use crate::func_args::{
        sig_collects_optional_arg_count, sig_collects_surplus_args, sig_has_hidden_argc_param,
    };
    let child = SourceVisibleShape::of(child_sig);
    let parent = SourceVisibleShape::of(parent_sig);
    child.param_count == parent.param_count
        && sig_collects_surplus_args(child_sig) == sig_collects_surplus_args(parent_sig)
        && sig_collects_optional_arg_count(child_sig) == sig_collects_optional_arg_count(parent_sig)
        && sig_has_hidden_argc_param(child_sig) == sig_has_hidden_argc_param(parent_sig)
        && (0..child.has_defaults.len().min(parent.has_defaults.len()))
            .filter(|&index| child.has_defaults[index] != parent.has_defaults[index])
            .all(|index| {
                let storage = child.param_types[index].codegen_repr();
                storage == parent.param_types[index].codegen_repr()
                    && (storage == PhpType::Mixed
                        || (child.declared_params[index] && parent.declared_params[index]))
            })
}

/// Returns the parameter widening an override or implementation of `method` may apply.
///
/// Magic methods keep their parameter count: the runtime and PHP itself fix their arity.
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
    let makes_optional = child.makes_inherited_parameters_optional(&parent);
    let appends_optional = widening == ParameterWidening::TrailingOptional
        && child.appends_optional_parameters(&parent);
    // An appended optional tail, or an inherited parameter that became optional, is bridged by
    // an EIR adapter that calls the child through its own signature, so the child's generated
    // `func_args` slots never meet the parent's callers.
    // The adapter can only forward what the parent's caller passed, though, and that caller
    // fills the parent's omitted defaults itself: a counting child behind an optional inherited
    // prefix would then see those defaults as passed arguments, so it keeps the exact rule
    // unless the parent's ABI carries the actual argument count too.
    // Source variadics are never bridged across a difference in generated slots.
    let bridges_generated_abi = widening == ParameterWidening::TrailingOptional
        && (appends_optional || (makes_optional && parent.variadic.is_none()))
        && !(crate::func_args::sig_collects_surplus_args(child_sig)
            && !crate::func_args::sig_collects_surplus_args(parent_sig)
            && parent.has_defaults.iter().any(|default| *default));
    // The hidden variadic that collects surplus positional arguments for
    // `func_num_args()`/`func_get_args()`/`func_get_arg()` is a real ABI parameter, so an
    // inherited signature that does not carry it cannot dispatch to a body that does.
    // Report that directly instead of the generic parameter-count mismatch, which names a
    // parameter the source never wrote.
    if compare_generated_abi && widening != ParameterWidening::CallShape && !bridges_generated_abi
        && (crate::func_args::sig_collects_surplus_args(child_sig)
            != crate::func_args::sig_collects_surplus_args(parent_sig)
            || crate::func_args::sig_has_hidden_argc_param(child_sig)
                != crate::func_args::sig_has_hidden_argc_param(parent_sig))
    {
        return Err(CompileError::new(
            span,
            &format!(
                "func_num_args()/func_get_args()/func_get_arg() are not supported in {}::{} when {} {}: the inherited signature cannot be widened to collect surplus arguments",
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
    if child.param_count != parent.param_count {
        return Err(CompileError::new(
            span,
            &format!(
                "Cannot change parameter count when {} {}: {}::{}",
                context, kind, owner_name, method_name
            ),
        ));
    }

    if child.ref_params != parent.ref_params {
        return Err(CompileError::new(
            span,
            &format!(
                "Cannot change pass-by-reference parameters when {} {}: {}::{}",
                context, kind, owner_name, method_name
            ),
        ));
    }

    if compare_generated_abi {
        for (index, (&parent_declared, &child_declared)) in parent
            .declared_params
            .iter()
            .zip(&child.declared_params)
            .enumerate()
        {
            // A collector is compared by its element, so `mixed ...$xs` may replace `...$xs`.
            if !parent_declared && child_declared
                && child.parameter_at(index).is_some_and(|(ty, _)| *ty != PhpType::Mixed)
            {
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

    // PHP lets a required parameter become optional, never the reverse. Without an adapter the
    // caller must be able to enter the child's frame as it is.
    let same_layout = child.has_defaults == parent.has_defaults;
    let admits_defaults = makes_optional
        && (widening == ParameterWidening::TrailingOptional
            || optional_parameters_share_abi(child_sig, parent_sig));
    if !same_layout && !admits_defaults {
        return Err(CompileError::new(
            span,
            &format!(
                "Cannot change optional parameter layout when {} {}: {}::{}",
                context, kind, owner_name, method_name
            ),
        ));
    }

    // A bridged parameter is converted from the parent's storage, so a type that does not accept
    // everything the parent accepts would misread the caller's value instead of failing.
    if let Some(index) = child.narrowed_optional_parameter(&parent) {
        return Err(CompileError::new(
            span,
            &format!(
                "Cannot narrow parameter ${} from {} to {} when {} {}: {}::{}",
                child.param_names[index], parent.param_types[index], child.param_types[index],
                context, kind, owner_name, method_name
            ),
        ));
    }

    // PHP lets the collector be renamed: only its presence is part of the shape. Whether its
    // element type still accepts the inherited one is decided once every class is registered,
    // by `classes::validate_variadic_contracts`.
    if child.variadic.is_some() != parent.variadic.is_some() {
        return Err(CompileError::new(
            span,
            &format!(
                "Cannot change variadic parameter shape when {} {}: {}::{}",
                context, kind, owner_name, method_name
            ),
        ));
    }

    if child.required_param_count() > parent.required_param_count() {
        return Err(CompileError::new(
            span,
            &format!(
                "Cannot change required parameter count when {} {}: {}::{}",
                context, kind, owner_name, method_name
            ),
        ));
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

/// How a child's declared collector element relates to the one its contract declares.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum VariadicElement {
    /// It accepts every inherited value, in storage the child can read or an adapter converts.
    Accepts,
    /// It accepts every inherited value, but one shared `array<mixed>` storage is preferable.
    PrefersSharedStorage,
    /// It accepts every inherited value, but reads elements the caller stores differently, as
    /// `object` does with a `Closure` descriptor.
    NeedsSharedStorage,
    /// It refuses a value the contract admits.
    Narrows,
}

/// Compares the child's declared collector element with the parent's.
///
/// `Accepts` when either signature is not variadic. An undeclared element is `mixed`. Class
/// metadata must be complete, because an object element is compared through the class hierarchy.
pub(super) fn compare_variadic_element(
    checker: &Checker, span: crate::span::Span, child: &FunctionSig, parent: &FunctionSig,
) -> Result<VariadicElement, CompileError> {
    // Caller cells are always stored as `mixed`, whatever element the collector declares.
    let by_ref = child.params.iter().zip(&child.ref_params)
        .any(|((name, _), by_ref)| *by_ref && child.variadic.as_ref() == Some(name));
    let child = SourceVisibleShape::of(&with_by_ref_variadic_element(checker, span, child)?);
    let parent = SourceVisibleShape::of(&with_by_ref_variadic_element(checker, span, parent)?);
    if child.variadic.is_none() || parent.variadic.is_none() { return Ok(VariadicElement::Accepts); }
    let Some(((actual, _), (required, _))) = child.parameter_at(child.regular_param_count())
        .zip(parent.parameter_at(parent.regular_param_count()))
    else { return Ok(VariadicElement::Accepts); };
    Ok(if !super::class_constants::strict_type_accepts(checker, actual, required, false) {
        VariadicElement::Narrows
    } else if by_ref || required.reference_payload_compatible(actual) {
        VariadicElement::Accepts
    } else if actual.codegen_repr() != PhpType::Mixed {
        VariadicElement::NeedsSharedStorage
    } else if required.codegen_repr() == PhpType::Callable {
        VariadicElement::PrefersSharedStorage
    } else {
        VariadicElement::Accepts
    })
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
pub(crate) fn declaration_is_source(checker: &Checker, owner: &str) -> bool {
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
        parent_declaration_is_source && method.span.line != 0,
        method_parameter_widening(&method.name, is_static),
    )?;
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
