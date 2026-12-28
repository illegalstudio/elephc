//! Purpose:
//! Defines the normalized call-argument plan shared by checker and codegen.
//! Records source values, regular slots, variadic entries, spread bounds checks, and planner errors.
//!
//! Called from:
//! - `crate::types::call_args::planner`
//!
//! Key details:
//! - Plan data must retain enough span and source-index information to produce PHP-compatible diagnostics and evaluation order.

use crate::names::Name;
use crate::parser::ast::{BinOp, Expr, ExprKind};
use crate::span::Span;

/// Normalized call-argument plan used by both the type checker and codegen.
///
/// Retains source-order args, resolved regular/variadic slots, spread bounds checks,
/// and any planner errors. Enough span and source-index data is kept to produce
/// PHP-compatible diagnostics while preserving evaluation order.
pub(crate) struct CallArgPlan {
    /// Policy used for the original key expansion and every later projection.
    pub(super) semantic_profile: elephc_semantics::SemanticProfile,
    pub(crate) source_args: Vec<Expr>,
    pub(super) source_origins: Vec<super::static_spread::ExpandedArgOrigin>,
    pub(crate) regular_args: Vec<PlannedRegularArg>,
    pub(crate) variadic_args: Vec<PlannedVariadicArg>,
    pub(crate) source_values: Vec<PlannedSourceValue>,
    pub(crate) spread_bounds_checks: Vec<SpreadBoundsCheck>,
    pub(crate) first_named_pos: Option<usize>,
    pub(crate) prefix_has_dynamic_named_spread: bool,
    pub(super) passthrough_args: Option<Vec<Expr>>,
    pub(super) regular_param_count: usize,
}

/// A resolved regular (non-variadic) parameter slot in the plan.
#[derive(Clone)]
pub(crate) enum PlannedRegularArg {
    Source {
        source_index: usize,
        expr: Expr,
    },
    SpreadElement {
        spread_expr: Expr,
        spread_span: Span,
        element_idx: usize,
        prefix_element_idx: usize,
        param_name: Option<String>,
        prefer_named_key: bool,
        default: Option<Expr>,
        guaranteed_present: bool,
    },
    Default(Expr),
}

/// A resolved variadic argument entry collected from positional or named call-site values.
#[derive(Clone)]
pub(crate) struct PlannedVariadicArg {
    pub(crate) source_index: usize,
    pub(crate) key: Option<String>,
    pub(crate) expr: Expr,
}

/// A call-site argument projected into the parameter space, tracking which
/// source argument it came from and which parameter slot it fills.
#[derive(Clone)]
pub(crate) enum PlannedSourceValue {
    Regular {
        source_index: usize,
        param_idx: usize,
        expr: Expr,
    },
    Variadic {
        source_index: usize,
        key: Option<String>,
        expr: Expr,
    },
}

/// Records the minimum and optional maximum number of elements a spread argument
/// must contain to satisfy the parameter slots it feeds. When the maximum is
/// imposed by a later named argument, keeps that parameter name for runtime
/// overwrite diagnostics.
#[derive(Clone)]
pub(crate) struct SpreadBoundsCheck {
    pub(crate) min_len: usize,
    pub(crate) max_len: Option<usize>,
    pub(crate) max_len_param_name: Option<String>,
}

/// Errors from `plan_call_args` when call-site arguments cannot be mapped to the signature.
#[derive(Debug)]
pub(crate) enum CallArgPlanError {
    UnknownNamed {
        span: Span,
        name: String,
    },
    Duplicate {
        span: Span,
        param_idx: usize,
        name: String,
    },
    PositionalAfterNamed {
        span: Span,
    },
    PositionalAfterSpread {
        span: Span,
    },
    /// A statically known unpack supplies a positional entry after a named one, which php
    /// rejects with "Cannot use positional argument after named argument during unpacking".
    PositionalAfterNamedUnpack {
        span: Span,
    },
    SpreadAfterNamed {
        span: Span,
    },
    MissingRequired {
        span: Span,
        param_idx: usize,
    },
}

impl CallArgPlan {
    /// Projects caller reference source indices, excluding defaults and unpacked values.
    pub(crate) fn reference_source_indices(&self, sig: &crate::types::FunctionSig) -> Vec<usize> {
        let variadic = sig.variadic.as_ref().and_then(|name|
            sig.params.iter().position(|(parameter, _)| parameter == name));
        let by_ref = |position: Option<usize>| position
            .and_then(|index| sig.ref_params.get(index)).copied().unwrap_or(false);
        let direct = |index: usize| self.source_origins.get(index).is_some_and(|origin|
            *origin == super::static_spread::ExpandedArgOrigin::Source)
            && self.source_args.get(index).is_some_and(|arg| !matches!(arg.kind, ExprKind::Spread(_)));
        if let Some(args) = &self.passthrough_args {
            return args.iter().enumerate().take_while(|(_, arg)| !matches!(arg.kind, ExprKind::Spread(_)))
                .filter(|(index, _)| direct(*index) && by_ref(
                    if *index < self.regular_param_count { Some(*index) } else { variadic }))
                .map(|(index, _)| index).collect();
        }
        self.source_values.iter().filter(|value| direct(value.source_index())
            && by_ref(value.param_idx().or(variadic))).map(PlannedSourceValue::source_index).collect()
    }

    /// Projects a fixed source/default expression only when no dynamic unpack can replace it.
    pub(crate) fn known_regular_argument<'a>(&'a self, signature: &'a crate::types::FunctionSig,
        parameter_index: usize) -> Option<&'a Expr> {
        if parameter_index >= self.regular_param_count { return None; }
        if let Some(arguments) = &self.passthrough_args {
            if arguments.iter().take(parameter_index + 1).any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
                return None;
            }
            return arguments.get(parameter_index)
                .or_else(|| signature.defaults.get(parameter_index)?.as_ref());
        }
        match self.regular_args.get(parameter_index) {
            Some(PlannedRegularArg::Source { expr, .. } | PlannedRegularArg::Default(expr)) => Some(expr),
            Some(PlannedRegularArg::SpreadElement { .. }) => None,
            None if self.prefix_has_dynamic_named_spread => None,
            None => signature.defaults.get(parameter_index)?.as_ref(),
        }
    }

    /// Retains unpack provenance when literal expansion makes a value look like caller storage.
    pub(crate) fn regular_argument_is_unpacked(&self, parameter_index: usize) -> bool {
        let from_unpack = |source_index: usize| {
            self.source_origins.get(source_index).is_some_and(|origin|
                *origin != super::static_spread::ExpandedArgOrigin::Source)
        };
        if self.passthrough_args.is_some() {
            return self.source_args.iter().enumerate().take(parameter_index + 1)
                .any(|(index, arg)| matches!(arg.kind, ExprKind::Spread(_))
                    || (index == parameter_index && from_unpack(index)));
        }
        match self.regular_args.get(parameter_index) {
            Some(PlannedRegularArg::Source { source_index, .. }) => from_unpack(*source_index),
            Some(PlannedRegularArg::SpreadElement { .. }) => true,
            _ => false,
        }
    }

    /// Detects too-short positional plans without replacing dynamic unpack bounds checks.
    pub(crate) fn statically_missing_positionals(
        &self, sig: &crate::types::FunctionSig,
    ) -> Option<(usize, usize)> {
        let args = self.passthrough_args.as_ref()?;
        let provided = if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
            super::static_spread::expand_planned_positional_spreads(args, self.semantic_profile)?.len()
        } else { args.len() };
        let required = super::matching::required_param_count(sig);
        (provided < required).then_some((provided, required))
    }

    /// Marks defaults that may be evaluated, retaining uncertainty from dynamic unpack lengths.
    pub(crate) fn possible_default_argument_mask(&self, sig: &crate::types::FunctionSig) -> Vec<bool> {
        if let Some(args) = &self.passthrough_args {
            let supplied = super::static_spread::expand_planned_positional_spreads(args, self.semantic_profile)
                .map(|values| values.len())
                .unwrap_or_else(|| args.iter()
                    .position(|arg| matches!(arg.kind, ExprKind::Spread(_)))
                    .unwrap_or(args.len()));
            return (0..self.regular_param_count)
                .map(|index| index >= supplied && sig.defaults.get(index).is_some_and(Option::is_some))
                .collect();
        }
        self.regular_args.iter().map(|arg| matches!(arg,
            PlannedRegularArg::Default(_)
                | PlannedRegularArg::SpreadElement { default: Some(_), guaranteed_present: false, .. }
        )).collect()
    }

    /// Marks normalized regular slots supplied by a declaration default, not by caller storage.
    pub(crate) fn default_argument_mask(&self) -> Vec<bool> {
        self.regular_args.iter()
            .map(|arg| matches!(arg, PlannedRegularArg::Default(_)))
            .collect()
    }

    /// Marks normalized values projected from a dynamic spread into regular parameter slots.
    ///
    /// The checker uses this provenance to permit runtime descriptor unboxing only for values
    /// that lowering will actually extract from a spread container. A direct `Mixed` argument
    /// must not gain the same exception merely because its normalized expression has that type.
    pub(crate) fn descriptor_projection_mask(&self) -> Vec<bool> {
        if let Some(args) = &self.passthrough_args {
            let first_spread = args
                .iter()
                .position(|arg| matches!(arg.kind, ExprKind::Spread(_)));
            return (0..self.regular_param_count)
                .map(|param_idx| first_spread.is_some_and(|spread_idx| param_idx >= spread_idx))
                .collect();
        }

        self.regular_args
            .iter()
            .map(|arg| matches!(arg, PlannedRegularArg::SpreadElement { .. }))
            .chain(self.variadic_args.iter().map(|_| false))
            .collect()
    }

    /// Returns the expression the call site passed for a regular parameter.
    ///
    /// `None` for a synthesized default, for a value still inside a spread, and for a
    /// passthrough plan's parameter at or after its first spread.
    pub(crate) fn source_arg_for_param(&self, parameter_index: usize) -> Option<&Expr> {
        if let Some(args) = &self.passthrough_args {
            let arg = args.get(parameter_index)?;
            let spread_before = args[..=parameter_index]
                .iter()
                .any(|arg| matches!(arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. }));
            return (!spread_before).then_some(arg);
        }
        match self.regular_args.get(parameter_index)? {
            PlannedRegularArg::Source { expr, .. } => Some(expr),
            PlannedRegularArg::SpreadElement { .. } | PlannedRegularArg::Default(_) => None,
        }
    }

    /// Returns the values the variadic collector receives, or may receive, in source order.
    ///
    /// The length of a dynamic spread is unknown here, so the spread and every positional value
    /// after it count even when the spread starts at a regular parameter. An entry collected
    /// under a string key keeps its `NamedArg` wrapper.
    pub(crate) fn possible_variadic_args(&self) -> Vec<Expr> {
        if let Some(args) = &self.passthrough_args {
            let first_collected = args
                .iter()
                .position(|arg| matches!(arg.kind, ExprKind::Spread(_)))
                .unwrap_or(args.len())
                .min(self.regular_param_count);
            return args.iter().skip(first_collected).cloned().collect();
        }
        let regular_count = self.normalized_regular_arg_count();
        self.normalized_args().split_off(regular_count)
    }

    /// Returns `true` if any source argument used the spread (`...`) operator.
    pub(crate) fn has_spread_args(&self) -> bool {
        self.source_args
            .iter()
            .any(|arg| matches!(arg.kind, ExprKind::Spread(_)))
    }

    /// Returns how many leading `normalized_args()` entries are the regular parameters in order.
    ///
    /// Passthrough arguments keep their source order, so none of them is tied to a parameter.
    pub(crate) fn normalized_regular_arg_count(&self) -> usize {
        if self.passthrough_args.is_some() {
            0
        } else {
            self.regular_args.len()
        }
    }

    /// Returns a flat list of expressions in parameter order suitable for codegen
    /// materialization. Preserves spread expressions for static-array spreads that
    /// were resolved in place; applies default guards for optional slots when the
    /// spread may not have provided those elements.
    pub(crate) fn normalized_args(&self) -> Vec<Expr> {
        if let Some(args) = &self.passthrough_args {
            return args.clone();
        }

        let mut args = Vec::new();
        for arg in &self.regular_args {
            args.push(match arg {
                PlannedRegularArg::Source { expr, .. } => expr.clone(),
                PlannedRegularArg::SpreadElement {
                    spread_expr,
                    spread_span,
                    element_idx,
                    param_name,
                    prefer_named_key,
                    default,
                    guaranteed_present,
                    ..
                } => {
                    if let Some(default) = default {
                        if *guaranteed_present {
                            spread_element_expr(
                                spread_expr,
                                *element_idx,
                                param_name.as_deref(),
                                *prefer_named_key,
                                *spread_span,
                            )
                        } else {
                            spread_element_or_default_expr(
                                spread_expr,
                                *element_idx,
                                param_name.as_deref(),
                                *prefer_named_key,
                                default.clone(),
                                *spread_span,
                            )
                        }
                    } else {
                        spread_element_expr(
                            spread_expr,
                            *element_idx,
                            param_name.as_deref(),
                            *prefer_named_key,
                            *spread_span,
                        )
                    }
                }
                PlannedRegularArg::Default(default) => default.clone(),
            });
        }

        for arg in &self.variadic_args {
            if let Some(key) = &arg.key {
                args.push(Expr::new(
                    ExprKind::NamedArg {
                        name: key.clone(),
                        value: Box::new(arg.expr.clone()),
                    },
                    arg.expr.span,
                ));
            } else {
                args.push(arg.expr.clone());
            }
        }
        args
    }

    /// Returns the leading positional-only prefix as either a bare spread expression
    /// (when there is exactly one prefix element that is a spread) or an array literal
    /// of all prefix elements. Used to reconstruct the leading positional arguments
    /// when forwarding calls with named parameters.
    pub(crate) fn positional_prefix_expr(&self, call_span: Span) -> Option<Expr> {
        let first_named_pos = self.first_named_pos?;
        let prefix_args = self.source_args[..first_named_pos].to_vec();
        let prefix_span = prefix_args.first().map(|arg| arg.span).unwrap_or(call_span);
        if let [arg] = prefix_args.as_slice() {
            if let ExprKind::Spread(inner) = &arg.kind {
                return Some((**inner).clone());
            }
        }
        Some(Expr::new(ExprKind::ArrayLiteral(prefix_args), prefix_span))
    }
}

impl PlannedSourceValue {
    /// The position of this value's source argument in the original call-site argument list.
    pub(crate) fn source_index(&self) -> usize {
        match self {
            PlannedSourceValue::Regular { source_index, .. }
            | PlannedSourceValue::Variadic { source_index, .. } => *source_index,
        }
    }

    /// The parameter index this value fills, or `None` for variadic entries.
    pub(crate) fn param_idx(&self) -> Option<usize> {
        match self {
            PlannedSourceValue::Regular { param_idx, .. } => Some(*param_idx),
            PlannedSourceValue::Variadic { .. } => None,
        }
    }

    /// The string key for variadic named entries, or `None` for positional variadic entries.
    pub(crate) fn key(&self) -> Option<&str> {
        match self {
            PlannedSourceValue::Regular { .. } => None,
            PlannedSourceValue::Variadic { key, .. } => key.as_deref(),
        }
    }

    /// The expression from the source argument for this planned value.
    pub(crate) fn expr(&self) -> &Expr {
        match self {
            PlannedSourceValue::Regular { expr, .. }
            | PlannedSourceValue::Variadic { expr, .. } => expr,
        }
    }
}

/// Emits an `ArrayAccess` expression to extract `spread_expr[element_idx]` using
/// a numeric index. When `prefer_named_key` is `true` and `param_name` is present,
/// uses the parameter name as the string key instead of the numeric index.
/// Used to materialize a single element from a spread array.
fn spread_element_expr(
    spread_expr: &Expr,
    element_idx: usize,
    param_name: Option<&str>,
    prefer_named_key: bool,
    span: Span,
) -> Expr {
    let index = if prefer_named_key {
        if let Some(param_name) = param_name {
            Expr::new(ExprKind::StringLiteral(param_name.to_string()), span)
        } else {
            Expr::new(ExprKind::IntLiteral(element_idx as i64), span)
        }
    } else {
        Expr::new(ExprKind::IntLiteral(element_idx as i64), span)
    };
    Expr::new(
        ExprKind::ArrayAccess {
            array: Box::new(spread_expr.clone()),
            index: Box::new(index),
        },
        span,
    )
}

/// Emits a ternary that selects `spread_expr[element_idx]` if the spread is
/// long enough, otherwise falls back to `default_expr`. The bounds check
/// uses `array_key_exists` when a named key is available, or `count() > element_idx`
/// for numeric keys. This handles optional spread elements that may or may not
/// be present at a given position.
fn spread_element_or_default_expr(
    spread_expr: &Expr,
    element_idx: usize,
    param_name: Option<&str>,
    prefer_named_key: bool,
    default_expr: Expr,
    span: Span,
) -> Expr {
    let condition = if prefer_named_key {
        if let Some(param_name) = param_name {
            Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified("array_key_exists"),
                    args: vec![
                        Expr::new(ExprKind::StringLiteral(param_name.to_string()), span),
                        spread_expr.clone(),
                    ],
                },
                span,
            )
        } else {
            spread_len_gt_expr(spread_expr, element_idx, span)
        }
    } else {
        spread_len_gt_expr(spread_expr, element_idx, span)
    };
    Expr::new(
        ExprKind::Ternary {
            condition: Box::new(condition),
            then_expr: Box::new(spread_element_expr(
                spread_expr,
                element_idx,
                param_name,
                prefer_named_key,
                span,
            )),
            else_expr: Box::new(default_expr),
        },
        span,
    )
}

/// Emits `count($spread_expr) > element_idx` as a `BinaryOp` expression.
fn spread_len_gt_expr(spread_expr: &Expr, element_idx: usize, span: Span) -> Expr {
    Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(spread_len_expr(spread_expr, span)),
            op: BinOp::Gt,
            right: Box::new(Expr::new(ExprKind::IntLiteral(element_idx as i64), span)),
        },
        span,
    )
}

/// Emits `count($spread_expr)` as a function call expression.
fn spread_len_expr(spread_expr: &Expr, span: Span) -> Expr {
    Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("count"),
            args: vec![spread_expr.clone()],
        },
        span,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{FunctionSig, PhpType};

    /// Implements the `sig_with_defaults` operation for this module.
    fn sig_with_defaults(defaults: Vec<Option<Expr>>) -> FunctionSig {
        let params = ["a", "b", "c"]
            .iter()
            .map(|name| ((*name).to_string(), PhpType::Int))
            .collect();
        FunctionSig {
            params,
            param_type_exprs: vec![None; 3],
            param_attributes: Vec::new(),
            defaults,
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false; 3],
            declared_params: vec![true; 3],
            variadic: None,
            deprecation: None,
            is_generator: false,
        }
    }

    /// Implements the `spread_then_named_c` operation for this module.
    fn spread_then_named_c() -> Vec<Expr> {
        vec![
            Expr::new(ExprKind::Spread(Box::new(Expr::var("args"))), Span::dummy()),
            Expr::new(
                ExprKind::NamedArg {
                    name: "c".to_string(),
                    value: Box::new(Expr::int_lit(30)),
                },
                Span::dummy(),
            ),
        ]
    }

    /// Default provenance is positional metadata, even when caller literals equal declaration defaults.
    #[test]
    fn default_argument_mask_distinguishes_supplied_literals() {
        let sig = sig_with_defaults(vec![
            Some(Expr::int_lit(1)), Some(Expr::int_lit(2)), Some(Expr::int_lit(3)),
        ]);
        let named = |name: &str, value| Expr::new(
            ExprKind::NamedArg { name: name.to_string(), value: Box::new(Expr::int_lit(value)) },
            Span::dummy(),
        );
        let plan = super::super::planner::plan_call_args(
            &sig, &[named("b", 2)], Span::dummy(), false, true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        ).expect("omitted defaults should be planned");
        assert_eq!(plan.default_argument_mask(), vec![true, false, true]);
        let explicit = super::super::planner::plan_call_args(
            &sig, &[named("b", 2), named("a", 1), named("c", 3)], Span::dummy(), false, true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        ).expect("explicit equal literals should remain source arguments");
        assert_eq!(explicit.default_argument_mask(), vec![false, false, false]);
    }

    /// Static positional shortage detection leaves named plans and unknown unpack lengths alone.
    #[test]
    fn positional_shortage_distinguishes_static_and_dynamic_unpacks() {
        let sig = sig_with_defaults(vec![None, None, Some(Expr::int_lit(3))]);
        let check = |args: &[Expr]| super::super::planner::plan_call_args(
            &sig, args, Span::dummy(), false, true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        ).unwrap().statically_missing_positionals(&sig);
        assert_eq!(check(&[]), Some((0, 2)));
        assert_eq!(check(&[Expr::int_lit(1)]), Some((1, 2)));
        assert_eq!(check(&[Expr::int_lit(1), Expr::int_lit(2)]), None);
        let empty = Expr::new(ExprKind::Spread(Box::new(Expr::new(
            ExprKind::ArrayLiteral(Vec::new()), Span::dummy(),
        ))), Span::dummy());
        assert_eq!(check(&[empty]), Some((0, 2)));
        let dynamic = Expr::new(ExprKind::Spread(Box::new(Expr::var("args"))), Span::dummy());
        assert_eq!(check(&[dynamic]), None);
    }

    /// Leading defaults cannot lower positional arity below the last required visible slot.
    #[test]
    fn positional_shortage_includes_defaults_before_required() {
        let mut sig = sig_with_defaults(vec![Some(Expr::int_lit(1)), None, Some(Expr::int_lit(3))]);
        let plan = super::super::planner::plan_call_args(
            &sig, &[Expr::int_lit(4)], Span::dummy(), false, true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        ).unwrap();
        assert_eq!(plan.statically_missing_positionals(&sig), Some((1, 2)));
        sig.params.push((crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
            PhpType::Array(Box::new(PhpType::Mixed))));
        sig.defaults.push(None);
        sig.variadic = Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string());
        assert_eq!(super::super::matching::required_param_count(&sig), 2);
    }

    /// Possible defaults respect explicit, named, static-unpack and dynamic-prefix provenance.
    #[test]
    fn possible_defaults_cover_omitted_slots_without_marking_supplied_values() {
        let sig = sig_with_defaults(vec![Some(Expr::int_lit(1)); 3]);
        let spread = |value| Expr::new(ExprKind::Spread(Box::new(value)), Span::dummy());
        let named = Expr::new(ExprKind::NamedArg {
            name: "b".into(), value: Box::new(Expr::int_lit(2)),
        }, Span::dummy());
        for (args, expected) in [
            (vec![], vec![true, true, true]),
            (vec![Expr::int_lit(1), Expr::int_lit(2)], vec![false, false, true]),
            (vec![spread(Expr::new(ExprKind::ArrayLiteral(vec![Expr::int_lit(1)]), Span::dummy()))], vec![false, true, true]),
            (vec![named], vec![true, false, true]),
            (vec![Expr::int_lit(1), spread(Expr::var("args"))], vec![false, true, true]),
        ] {
            let plan = super::super::planner::plan_call_args(&sig, &args, Span::dummy(), false, true, elephc_semantics::SemanticProfile::PERMISSIVE)
                .expect("valid arguments");
            assert_eq!(plan.possible_default_argument_mask(&sig), expected);
        }
        let required_tail = sig_with_defaults(vec![Some(Expr::int_lit(1)), None, None]);
        let guaranteed = super::super::planner::plan_call_args(
            &required_tail, &spread_then_named_c(), Span::dummy(), false, true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        ).unwrap();
        assert_eq!(guaranteed.possible_default_argument_mask(&required_tail), vec![false; 3]);
        let optional_middle = sig_with_defaults(vec![None, Some(Expr::int_lit(2)), None]);
        let uncertain = super::super::planner::plan_call_args(
            &optional_middle, &spread_then_named_c(), Span::dummy(), false, true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        ).unwrap();
        assert_eq!(uncertain.possible_default_argument_mask(&optional_middle), vec![false, true, false]);
    }

    /// Implements the `normalized_args_skip_default_guard_when_spread_check_guarantees_slot`
    /// operation for this module.
    #[test]
    fn normalized_args_skip_default_guard_when_spread_check_guarantees_slot() {
        let sig = sig_with_defaults(vec![Some(Expr::int_lit(1)), None, None]);
        let plan = super::super::planner::plan_call_args(
            &sig,
            &spread_then_named_c(),
            Span::dummy(),
            false,
            true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        )
        .expect("planner should accept spread before named argument");

        assert_eq!(plan.spread_bounds_checks[0].min_len, 2);
        let normalized = plan.normalized_args();
        assert!(matches!(&normalized[0].kind, ExprKind::ArrayAccess { .. }));
    }

    /// Implements the `normalized_args_keep_default_guard_when_spread_may_skip_optional_slot`
    /// operation for this module.
    #[test]
    fn normalized_args_keep_default_guard_when_spread_may_skip_optional_slot() {
        let sig = sig_with_defaults(vec![None, Some(Expr::int_lit(2)), None]);
        let plan = super::super::planner::plan_call_args(
            &sig,
            &spread_then_named_c(),
            Span::dummy(),
            false,
            true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        )
        .expect("planner should accept spread before named argument");

        assert_eq!(plan.spread_bounds_checks[0].min_len, 1);
        let normalized = plan.normalized_args();
        assert!(matches!(&normalized[1].kind, ExprKind::Ternary { .. }));
    }

    /// Positional passthrough keeps descriptor provenance in parameter space.
    #[test]
    fn descriptor_projection_mask_marks_only_slots_fed_by_positional_spread() {
        let sig = sig_with_defaults(vec![None, None, None]);
        let spread = Expr::new(
            ExprKind::Spread(Box::new(Expr::var("args"))),
            Span::dummy(),
        );
        let plan = super::super::planner::plan_call_args(
            &sig,
            &[Expr::int_lit(1), spread],
            Span::dummy(),
            false,
            true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        )
        .expect("positional spread should remain a passthrough source");

        assert_eq!(plan.descriptor_projection_mask(), vec![false, true, true]);
    }

    /// The collector sees the values past the regular slots, and a dynamic spread wherever it
    /// starts.
    #[test]
    fn possible_variadic_args_start_at_the_tail_or_at_a_dynamic_spread() {
        let mut sig = sig_with_defaults(vec![None, None, None]);
        sig.variadic = Some("c".to_string());
        let spread = Expr::new(ExprKind::Spread(Box::new(Expr::var("args"))), Span::dummy());
        let named = Expr::new(
            ExprKind::NamedArg { name: "extra".into(), value: Box::new(Expr::int_lit(9)) },
            Span::dummy(),
        );
        let ints = |count: i64| (1..=count).map(Expr::int_lit).collect::<Vec<_>>();
        let collected = |args: &[Expr]| {
            super::super::planner::plan_call_args(&sig, args, Span::dummy(), false, true,
                elephc_semantics::SemanticProfile::PERMISSIVE)
                .expect("valid arguments")
                .possible_variadic_args()
        };
        assert!(collected(&ints(2)).is_empty());
        assert_eq!(collected(&ints(4)), vec![Expr::int_lit(3), Expr::int_lit(4)]);
        assert_eq!(collected(&[Expr::int_lit(1), spread.clone()]), vec![spread]);
        let keyed = collected(&[Expr::int_lit(1), Expr::int_lit(2), named]);
        assert!(matches!(keyed.as_slice(), [Expr { kind: ExprKind::NamedArg { .. }, .. }]));
    }

    /// A direct unknown value never inherits descriptor-spread provenance.
    #[test]
    fn descriptor_projection_mask_does_not_mark_direct_values() {
        let sig = sig_with_defaults(vec![None, None, None]);
        let plan = super::super::planner::plan_call_args(
            &sig,
            &[Expr::var("first"), Expr::var("second")],
            Span::dummy(),
            false,
            true,
            elephc_semantics::SemanticProfile::PERMISSIVE,
        )
        .expect("direct positional values should remain passthrough sources");

        assert_eq!(plan.descriptor_projection_mask(), vec![false, false, false]);
    }

    /// An expanded associative unpack remains an unpack, not a written positional after one.
    #[test]
    fn static_assoc_positionals_after_indexed_unpack_keep_source_origin() {
        use elephc_semantics::SemanticProfile;
        let sig = sig_with_defaults(vec![None, None, Some(Expr::int_lit(3))]);
        let span = Span::dummy();
        let indexed = Expr::new(ExprKind::Spread(Box::new(Expr::new(
            ExprKind::ArrayLiteral(vec![Expr::int_lit(20)]), span,
        ))), span);
        let assoc = Expr::new(ExprKind::Spread(Box::new(Expr::new(
            ExprKind::ArrayLiteralAssoc(vec![(Expr::string_lit("0"), Expr::int_lit(10))]), span,
        ))), span);
        let plan = super::super::planner::plan_call_args(&sig, &[indexed.clone(), assoc],
            span, false, false, SemanticProfile::PERMISSIVE).unwrap();
        assert!(plan.has_spread_args());
        assert!(plan.source_origins == vec![super::super::static_spread::ExpandedArgOrigin::Source,
            super::super::static_spread::ExpandedArgOrigin::StaticAssocPositional]);
        assert!(super::super::planner::plan_call_args(&sig, &[indexed, Expr::int_lit(10)],
            span, false, false, SemanticProfile::PERMISSIVE).is_err());
    }

}
