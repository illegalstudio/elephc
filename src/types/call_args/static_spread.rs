//! Purpose:
//! Expands static spread-array arguments into positional / named argument forms.
//! Recognizes PHP array-unpack entries that can be resolved at compile time before planning.
//!
//! Called from:
//! - `crate::types::call_args::planner`
//!
//! Key details:
//! - String keys become named arguments, numeric keys remain positional, and duplicate static keys follow PHP last-wins behavior.

use std::collections::HashSet;

use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;

/// Tracks whether a spread element came from the original source, a statically-known
/// associative positional element, a statically-known named element, or a positional
/// element that was part of a static tail after `...unpack_named`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpandedArgOrigin {
    Source,
    StaticAssocPositional,
    StaticAssocNamed,
    StaticTailPositional,
}

/// The result of expanding static spread arrays from the call site.
///
/// `args` contains the flattened list of positional/named expressions;
/// `origins` parallels `args` and marks where each element came from.
pub(crate) struct ExpandedStaticSpreadArgs {
    pub(crate) args: Vec<Expr>,
    pub(crate) origins: Vec<ExpandedArgOrigin>,
}

/// Returns `true` if `args` contains any `NamedArg` expressions or spread
/// expressions that expand to a static associative array with named keys.
pub(crate) fn has_named_args(args: &[Expr]) -> bool {
    args.iter().any(|arg| match &arg.kind {
        ExprKind::NamedArg { .. } => true,
        ExprKind::Spread(inner) => static_assoc_spread_has_named_args(inner),
        _ => false,
    })
}

/// Expands each `...$array` spread in `args` that refers to a static associative
/// array literal into separate `NamedArg` or positional expressions; returns the
/// flattened list. Indexed and non-static spreads are left as-is so runtime
/// arity guards and named-unpack tail planning still see their source nodes.
pub(crate) fn expand_static_assoc_spread_args(args: &[Expr]) -> Vec<Expr> {
    expand_static_assoc_spread_args_with_origins(args).args
}

/// Like `expand_static_assoc_spread_args` but also returns an `origins` vector
/// parallel to the expanded arguments, marking where each element originated.
pub(crate) fn expand_static_assoc_spread_args_with_origins(
    args: &[Expr],
) -> ExpandedStaticSpreadArgs {
    let mut expanded_args = Vec::with_capacity(args.len());
    let mut origins = Vec::with_capacity(args.len());

    for arg in args {
        if let ExprKind::Spread(inner) = &arg.kind {
            if let Some(mut spread_args) = expand_static_spread(inner, arg.span) {
                for (arg, origin) in spread_args.drain(..) {
                    expanded_args.push(arg);
                    origins.push(origin);
                }
                continue;
            }
        }
        expanded_args.push(arg.clone());
        origins.push(ExpandedArgOrigin::Source);
    }

    ExpandedStaticSpreadArgs {
        args: expanded_args,
        origins,
    }
}

/// Rejects a statically known unpack that supplies a positional entry after a named one.
///
/// php walks each unpacked array in order and throws "Cannot use positional argument after named
/// argument during unpacking" at the first integer key that follows a string key IN THAT ARRAY
/// (`...["a" => "x", 1 => 2]`). A later, separate unpack may still supply positional values:
/// `f(...["a" => 10], ...[20])` binds `20` to the next parameter. The expansion below hoists
/// positional entries ahead of named ones, so this has to run on the source order first; without
/// it the call bound `$a` by name and `2` to the next free slot. Only literal keys are judged.
/// Projects a planned positional call into values for builtin signature checking.
/// Only fully static indexed unpacks are flattened; callers must validate source
/// ordering first. General planning retains spread nodes for runtime arity guards.
pub(crate) fn expand_planned_positional_spreads(args: &[Expr]) -> Option<Vec<Expr>> {
    if has_named_args(args) || !args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        return None;
    }
    let mut expanded = Vec::new();
    for arg in args {
        if let ExprKind::Spread(inner) = &arg.kind {
            let ExprKind::ArrayLiteral(items) = &inner.kind else {
                return None;
            };
            if items.iter().any(|item| matches!(item.kind, ExprKind::Spread(_))) {
                return None;
            }
            expanded.extend(items.iter().cloned());
        } else {
            expanded.push(arg.clone());
        }
    }
    Some(expanded)
}

/// Combines a planned by-value indexed-unpack tail without changing named-key semantics.
/// Callers supply storage knowledge and must validate source ordering before projection.
/// Literal elements are flattened, but dynamic sources remain evaluated exactly once.
pub(crate) fn coalesce_planned_indexed_spreads(
    args: &[Expr],
    is_indexed: impl FnMut(&Expr) -> bool,
) -> Option<Vec<Expr>> {
    coalesce_planned_indexed_spreads_with_prefix(args, usize::MAX, is_indexed)
}

/// Includes surplus fixed arguments in a by-value variadic unpack without changing source order.
pub(crate) fn coalesce_planned_indexed_spreads_with_prefix(
    args: &[Expr],
    regular_param_count: usize,
    mut is_indexed: impl FnMut(&Expr) -> bool,
) -> Option<Vec<Expr>> {
    if has_named_args(args) {
        return None;
    }
    let first = args.iter().position(|arg| matches!(arg.kind, ExprKind::Spread(_)))?;
    let prefix = first.min(regular_param_count);
    if args.len() - first < 2 && prefix == first {
        return None;
    }
    let mut items = args[prefix..first].to_vec();
    for arg in &args[first..] {
        let ExprKind::Spread(inner) = &arg.kind else { return None };
        if !is_indexed(inner) {
            return None;
        }
        if let ExprKind::ArrayLiteral(elements) = &inner.kind {
            items.extend(elements.iter().cloned());
        } else {
            items.push(arg.clone());
        }
    }
    let span = args[first].span;
    let tail = if items.len() == 1 && matches!(items[0].kind, ExprKind::Spread(_)) {
        items.pop().unwrap()
    } else {
        Expr::new(ExprKind::Spread(Box::new(
            Expr::new(ExprKind::ArrayLiteral(items), span),
        )), span)
    };
    let mut projected = args[..prefix].to_vec();
    projected.push(tail);
    Some(projected)
}

/// Returns `true` if `expr` is an `ArrayLiteralAssoc` and any of its keys
/// resolve to a named (string) key in PHP array-unpack semantics.
///
/// A literal that mixes keys with a nested spread (`ExprKind::ArrayLiteralMixed`) contributes
/// its nested source's keys, which are unknowable here. Answering "yes, this may carry named
/// arguments" is the safe direction: every caller treats `true` as "decline the static shortcut
/// and keep the call dynamic".
fn static_assoc_spread_has_named_args(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ArrayLiteralMixed(_) => true,
        ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter().any(|(key, _)| {
            matches!(static_assoc_spread_key(key), Some(StaticAssocSpreadKey::Named(_)))
        }),
        _ => false,
    }
}

/// If `expr` is a static associative array literal, returns its key/value pairs
/// as expanded `NamedArg` and positional expressions. Otherwise returns `None`.
fn expand_static_spread(
    expr: &Expr,
    spread_span: Span,
) -> Option<Vec<(Expr, ExpandedArgOrigin)>> {
    match &expr.kind {
        ExprKind::ArrayLiteralAssoc(pairs) => expand_static_assoc_spread(pairs, spread_span),
        _ => None,
    }
}

/// Converts an associative array literal's pairs into a flat list of expressions.
/// String keys become `NamedArg` expressions with `ExpandedArgOrigin::StaticAssocNamed`;
/// integer-like keys become positional expressions with `ExpandedArgOrigin::StaticAssocPositional`.
/// Duplicate named keys follow PHP last-wins semantics. A duplicate normalized positional key
/// keeps the whole spread opaque so array construction can evaluate every overwritten value
/// before the runtime binder observes the collapsed array.
fn expand_static_assoc_spread(
    pairs: &[(Expr, Expr)],
    spread_span: Span,
) -> Option<Vec<(Expr, ExpandedArgOrigin)>> {
    let mut positional_args = Vec::new();
    let mut positional_keys = HashSet::new();
    let mut named_args: Vec<(String, Expr)> = Vec::new();
    for (key, value) in pairs {
        match static_assoc_spread_key(key)? {
            StaticAssocSpreadKey::Positional(key) => {
                if !positional_keys.insert(key) {
                    return None;
                }
                positional_args.push((
                    Expr::new(value.kind.clone(), spread_span),
                    ExpandedArgOrigin::StaticAssocPositional,
                ));
            }
            StaticAssocSpreadKey::Named(name) => {
                if let Some((_, existing_value)) = named_args
                    .iter_mut()
                    .find(|(existing_name, _)| existing_name == &name)
                {
                    *existing_value = value.clone();
                } else {
                    named_args.push((name, value.clone()));
                }
            }
        }
    }
    let mut args = positional_args;
    args.extend(named_args.into_iter().map(|(name, value)| {
        (
            Expr::new(
                ExprKind::NamedArg {
                    name,
                    value: Box::new(value),
                },
                spread_span,
            ),
            ExpandedArgOrigin::StaticAssocNamed,
        )
    }));
    Some(args)
}

/// Expands a static mixed array literal (`[...$a, k => v, w]`, `ExprKind::ArrayLiteralMixed`)
/// into call arguments: integer-keyed entries become positional arguments in the array's
/// iteration order and string keys become named arguments, matching how unpacking that array
/// would bind at run time.
///
/// Returns `None` when the literal is not fully static or when any key repeats: a repeated key
/// must stay a runtime spread so array construction still evaluates the overwritten value
/// expression (PHP keeps the last value of a duplicate key but runs every entry).
pub(crate) fn expand_static_mixed_spread(expr: &Expr, spread_span: Span) -> Option<Vec<Expr>> {
    let ExprKind::ArrayLiteralMixed(entries) = &expr.kind else {
        return None;
    };
    let mut next_int_key: i64 = 0;
    let mut positional: Vec<(i64, Expr)> = Vec::new();
    let mut named: Vec<(String, Expr)> = Vec::new();
    for entry in entries {
        match entry {
            crate::parser::ast::ArrayEntry::Value(value) => {
                positional.push((next_int_key, value.clone()));
                next_int_key += 1;
            }
            crate::parser::ast::ArrayEntry::Keyed(key, value) => {
                push_mixed_spread_entry(
                    key, value, &mut next_int_key, &mut positional, &mut named,
                )?;
            }
            crate::parser::ast::ArrayEntry::Spread(source) => {
                // The parser can wrap a parenthesized spread source in a nested `Spread`.
                let mut source = source;
                while let ExprKind::Spread(inner) = &source.kind {
                    source = inner;
                }
                match &source.kind {
                    ExprKind::ArrayLiteral(items) => {
                        for item in items {
                            positional.push((next_int_key, item.clone()));
                            next_int_key += 1;
                        }
                    }
                    ExprKind::ArrayLiteralAssoc(pairs) => {
                        // PHP builds the nested literal first — a repeated key replaces the
                        // earlier value but keeps its insertion slot — and then renumbers every
                        // integer key sequentially when unpacking it into the outer array, so
                        // `[...[5 => 7], 0 => 9]` builds `[0 => 9]` and unpacks as `9`, not `7, 9`.
                        let mut built: Vec<(StaticAssocSpreadKey, Expr)> = Vec::new();
                        for (key, value) in pairs {
                            let key = static_assoc_spread_key(key)?;
                            if let Some((_, existing)) =
                                built.iter_mut().find(|(existing_key, _)| *existing_key == key)
                            {
                                *existing = value.clone();
                            } else {
                                built.push((key, value.clone()));
                            }
                        }
                        for (key, value) in built {
                            match key {
                                StaticAssocSpreadKey::Positional(_) => {
                                    positional.push((next_int_key, value));
                                    next_int_key += 1;
                                }
                                StaticAssocSpreadKey::Named(name) => {
                                    if named.iter().any(|(existing, _)| *existing == name) {
                                        return None;
                                    }
                                    named.push((name, value));
                                }
                            }
                        }
                    }
                    _ => return None,
                }
            }
            crate::parser::ast::ArrayEntry::Reference(_)
            | crate::parser::ast::ArrayEntry::KeyReference(..) => return None,
        }
    }
    // Unpacking binds integer-keyed entries positionally in the array's ITERATION order (the
    // order of first insertion), not in key order: `[1 => 11, 0 => 22]` unpacks as `11, 22`.
    // `positional` already holds that order; only repeated keys were declined above.
    let mut args: Vec<Expr> =
        positional.into_iter().map(|(_, value)| value).collect();
    args.extend(named.into_iter().map(|(name, value)| {
        Expr::new(
            ExprKind::NamedArg {
                name,
                value: Box::new(value),
            },
            spread_span,
        )
    }));
    Some(args)
}

/// Folds one keyed entry of a static mixed literal into the positional/named accumulators,
/// applying PHP array-construction key rules: integer keys keep their slot (and bump the next
/// free slot past it), string keys name the entry, and any repeated key declines the static
/// expansion so the runtime array still evaluates every entry.
fn push_mixed_spread_entry(
    key: &Expr,
    value: &Expr,
    next_int_key: &mut i64,
    positional: &mut Vec<(i64, Expr)>,
    named: &mut Vec<(String, Expr)>,
) -> Option<()> {
    match static_assoc_spread_key(key)? {
        StaticAssocSpreadKey::Positional(key) => {
            if key < 0 || positional.iter().any(|(existing, _)| *existing == key) {
                return None;
            }
            positional.push((key, value.clone()));
            if key >= *next_int_key {
                *next_int_key = key + 1;
            }
            Some(())
        }
        StaticAssocSpreadKey::Named(name) => {
            if named.iter().any(|(existing, _)| existing == &name) {
                return None;
            }
            named.push((name, value.clone()));
            Some(())
        }
    }
}

/// Classifies a single array literal key as either a positional (integer-like)
/// key or a named (string) key according to PHP array-unpack semantics.
#[derive(Clone, PartialEq, Eq)]
enum StaticAssocSpreadKey {
    Positional(i64),
    Named(String),
}

/// Returns `Some(StaticAssocSpreadKey::Positional)` for integer-like literal keys,
/// `Some(StaticAssocSpreadKey::Named(name))` for non-integer string literals,
/// or `None` if the key is not a statically resolvable literal.
fn static_assoc_spread_key(key: &Expr) -> Option<StaticAssocSpreadKey> {
    match &key.kind {
        ExprKind::IntLiteral(value) => Some(StaticAssocSpreadKey::Positional(*value)),
        ExprKind::BoolLiteral(value) => {
            Some(StaticAssocSpreadKey::Positional(i64::from(*value)))
        }
        ExprKind::FloatLiteral(value) => {
            Some(StaticAssocSpreadKey::Positional(*value as i64))
        }
        ExprKind::StringLiteral(value) if crate::types::is_php_integer_array_key(value) => {
            Some(StaticAssocSpreadKey::Positional(value.parse().ok()?))
        }
        ExprKind::StringLiteral(value) => Some(StaticAssocSpreadKey::Named(value.clone())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an indexed literal unpack without hiding its source spread node.
    fn indexed_spread(items: Vec<Expr>) -> Expr {
        Expr::new(
            ExprKind::Spread(Box::new(Expr::new(
                ExprKind::ArrayLiteral(items),
                Span::dummy(),
            ))),
            Span::dummy(),
        )
    }

    /// Variadic projection keeps the fixed prefix and evaluates surplus sources before the unpack.
    #[test]
    fn coalesced_indexed_spreads_include_variadic_positionals() {
        let tail = Expr::new(ExprKind::Spread(Box::new(Expr::var("rest"))), Span::dummy());
        let args = vec![Expr::var("x"), Expr::var("y"), tail.clone()];
        let projected = coalesce_planned_indexed_spreads_with_prefix(&args, 1, |_| true).unwrap();
        assert_eq!(projected[0], args[0]);
        assert_eq!(projected[1], indexed_spread(vec![args[1].clone(), tail]));
        assert_eq!(args.len(), 3);
        assert!(coalesce_planned_indexed_spreads_with_prefix(&args, 1, |_| false).is_none());
        assert!(coalesce_planned_indexed_spreads_with_prefix(&args, 2, |_| true).is_none());
    }

    /// Literal unpacks remain visible to the runtime required-argument guard.
    #[test]
    fn indexed_spread_preserves_runtime_arity_shape() {
        let arg = indexed_spread(vec![Expr::int_lit(10)]);
        let expanded = expand_static_assoc_spread_args_with_origins(&[arg.clone()]);
        assert_eq!(expanded.args, vec![arg]);
        assert!(expanded.origins == vec![ExpandedArgOrigin::Source]);
    }

    /// Empty static unpacks disappear without evaluating or cloning a dynamic source twice.
    #[test]
    fn coalesced_indexed_spreads_preserve_dynamic_source() {
        let dynamic = Expr::new(ExprKind::Spread(Box::new(Expr::var("names"))), Span::dummy());
        let args = [indexed_spread(Vec::new()), dynamic.clone(), indexed_spread(Vec::new())];
        assert_eq!(coalesce_planned_indexed_spreads(&args, |_| true), Some(vec![dynamic]));
        assert_eq!(args.len(), 3, "the source planner input is unchanged");
    }

    /// Named-key sources and positional-after-unpack shapes are not merged as indexed arrays.
    #[test]
    fn coalesced_indexed_spreads_reject_nonindexed_or_invalid_tails() {
        let dynamic = Expr::new(ExprKind::Spread(Box::new(Expr::var("names"))), Span::dummy());
        assert!(coalesce_planned_indexed_spreads(
            &[indexed_spread(Vec::new()), dynamic.clone()], |_| false,
        ).is_none());
        assert!(coalesce_planned_indexed_spreads(&[dynamic, Expr::int_lit(1)], |_| true).is_none());
    }

    /// Builtin signature projection counts unpacked values instead of containers.
    #[test]
    fn planned_positional_spreads_count_values_not_containers() {
        let expanded = expand_planned_positional_spreads(&[
            indexed_spread(Vec::new()),
            indexed_spread(vec![Expr::int_lit(10)]),
            indexed_spread(vec![Expr::int_lit(20)]),
        ]).expect("all indexed unpacks are static");
        assert_eq!(
            expanded,
            vec![Expr::int_lit(10), Expr::int_lit(20)],
        );
    }

    /// A dynamic unpack leaves the entire argument list for runtime materialization.
    #[test]
    fn planned_positional_spreads_do_not_partially_expand_dynamic_calls() {
        let dynamic = Expr::new(
            ExprKind::Spread(Box::new(Expr::var("remaining"))),
            Span::dummy(),
        );
        assert!(expand_planned_positional_spreads(&[
            indexed_spread(vec![Expr::int_lit(10)]),
            dynamic,
        ]).is_none());
    }

    /// A positional unpack after named unpacking must reach the planner's tail path.
    #[test]
    fn indexed_spread_after_named_unpack_preserves_tail_origin() {
        let named = Expr::new(
            ExprKind::Spread(Box::new(Expr::new(
                ExprKind::ArrayLiteralAssoc(vec![(Expr::string_lit("a"), Expr::int_lit(10))]),
                Span::dummy(),
            ))),
            Span::dummy(),
        );
        let tail = indexed_spread(vec![Expr::int_lit(20)]);
        let expanded = expand_static_assoc_spread_args_with_origins(&[named, tail.clone()]);
        assert!(matches!(expanded.args[0].kind, ExprKind::NamedArg { .. }));
        assert_eq!(expanded.args[1], tail);
        assert!(expanded.origins == vec![
            ExpandedArgOrigin::StaticAssocNamed,
            ExpandedArgOrigin::Source,
        ]);
        assert!(expand_planned_positional_spreads(&expanded.args).is_none());
    }

    /// An unpacked literal that itself contains a spread stays one dynamic argument.
    ///
    /// The parser files such a literal as `ExprKind::ArrayLiteralMixed`, which has no static
    /// expansion: the nested source decides which keys exist, so the whole unpack keeps its
    /// original node and its single evaluation.
    #[test]
    fn nested_assoc_spread_keeps_the_whole_unpack_dynamic() {
        let arg = Expr::new(
            ExprKind::Spread(Box::new(Expr::new(
                ExprKind::ArrayLiteralMixed(vec![
                    crate::parser::ast::ArrayEntry::Keyed(Expr::string_lit("a"), Expr::int_lit(10)),
                    crate::parser::ast::ArrayEntry::Spread(Expr::new(
                        ExprKind::Spread(Box::new(Expr::var("extra"))),
                        Span::dummy(),
                    )),
                ]),
                Span::dummy(),
            ))),
            Span::dummy(),
        );
        let expanded = expand_static_assoc_spread_args_with_origins(&[arg.clone()]);
        assert_eq!(expanded.args, vec![arg.clone()]);
        assert!(expanded.origins == vec![ExpandedArgOrigin::Source]);
        // The nested source can supply named keys, so the static named-argument shortcut declines.
        assert!(has_named_args(&[arg.clone()]));
        assert!(expand_planned_positional_spreads(&[arg.clone()]).is_none());
        assert!(coalesce_planned_indexed_spreads(&[arg.clone(), arg], |_| true).is_none());
    }

    /// Duplicate PHP-normalized positional keys retain the original spread for runtime collapse.
    #[test]
    fn duplicate_normalized_positional_keys_keep_source_array_evaluation() {
        let arg = Expr::new(
            ExprKind::Spread(Box::new(Expr::new(
                ExprKind::ArrayLiteralAssoc(vec![
                    (Expr::int_lit(0), Expr::int_lit(1)),
                    (
                        Expr::new(ExprKind::BoolLiteral(false), Span::dummy()),
                        Expr::int_lit(2),
                    ),
                    (Expr::string_lit("0"), Expr::int_lit(3)),
                ]),
                Span::dummy(),
            ))),
            Span::dummy(),
        );
        let expanded = expand_static_assoc_spread_args_with_origins(&[arg.clone()]);
        assert_eq!(expanded.args, vec![arg]);
        assert!(expanded.origins == vec![ExpandedArgOrigin::Source]);
    }
}
