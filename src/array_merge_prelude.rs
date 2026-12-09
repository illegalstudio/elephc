//! Purpose:
//! Injects target-independent elephc-PHP `array_merge()` helpers for gradual or associative
//! operands that the indexed-slot runtime helpers cannot represent.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness before type checking.
//!
//! Key details:
//! - The native lowering copies 8- or 16-byte slots out of INDEXED arrays. None of the six
//!   `__rt_array_merge*` helpers walks a hash, so none of them can honour PHP's key rules.
//! - Those rules are what makes the obvious shortcut wrong: `array_merge` renumbers integer keys
//!   but PRESERVES string keys, later winning. Reusing the gradual `array_chunk` trick
//!   (`array_merge(array_values($a), array_values($b))`) would silently drop every string key.
//! - Writing the rule in elephc-PHP needs no new runtime helper: `foreach` over a gradual value,
//!   `is_int` on the key, then an append or a keyed store. Fixed-arity wrappers cover common
//!   three-, five-, and six-array calls. Spread wrappers receive the outer array as an
//!   ordinary argument and flatten it themselves, avoiding the compiler's currently lossy
//!   variadic-parameter materialization. Concrete compatible packed arrays keep the native path.
//! - Built as AST, never parsed from PHP source.
//! - Verified against `php -n` over 196 array pairs (empty, list, sparse integer keys, string keys,
//!   colliding keys, numeric-string keys, nested arrays) in both spellings of the integer arm.

use crate::optimize::reachability::PreludeInventory;
use crate::parser::ast::{Expr, Program, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_array, e_bool, e_call, e_concat_all, e_int, e_new, e_not, e_post_inc, e_str, e_var, function,
    php_semantics_declarations, s_assign, s_bind_or_copy, s_dispatch_unless_any, s_expr, s_foreach, s_if,
    s_return, s_throw, t_array, t_mixed,
};

/// The operand check every helper runs before merging.
const REQUIRE_ARRAY_NAME: &str = "__elephc_array_merge_require_array";

/// The native two-list merge the two-operand helper opens with.
const PACKED_MERGE_NAME: &str = "__elephc_array_merge_packed";

/// Reserved function name used for gradual `array_merge()` calls.
pub(crate) const GRADUAL_ARRAY_MERGE_NAME: &str = "__elephc_array_merge_gradual";

/// Reserved helper name for gradual three-argument `array_merge()` calls.
pub(crate) const GRADUAL_ARRAY_MERGE_THREE_NAME: &str = "__elephc_array_merge_gradual_three";

/// Reserved helper name for gradual five-argument `array_merge()` calls.
pub(crate) const GRADUAL_ARRAY_MERGE_FIVE_NAME: &str = "__elephc_array_merge_gradual_five";

/// Reserved helper name for gradual six-argument `array_merge()` calls.
pub(crate) const GRADUAL_ARRAY_MERGE_SIX_NAME: &str = "__elephc_array_merge_gradual_six";

/// Reserved helper name for `array_merge($first, ...$rest)` calls.
pub(crate) const GRADUAL_ARRAY_MERGE_SPREAD_NAME: &str =
    "__elephc_array_merge_gradual_spread";

/// Reserved helper name for `array_merge(...$arrays)` calls.
pub(crate) const GRADUAL_ARRAY_MERGE_ONLY_SPREAD_NAME: &str =
    "__elephc_array_merge_gradual_only_spread";

/// Names the fixed-arity helpers give their parameters, in argument order.
const POSITION_NAMES: [&str; 6] = ["first", "second", "third", "fourth", "fifth", "sixth"];

/// Returns the gradual `array_merge()` helper declarations, built as AST.
pub(crate) fn declarations() -> Program {
    php_semantics_declarations(|| {
        vec![
            require_array(),
            fixed_arity(GRADUAL_ARRAY_MERGE_NAME, 2, false),
            fixed_arity(GRADUAL_ARRAY_MERGE_NAME, 2, true),
            fixed_arity(GRADUAL_ARRAY_MERGE_THREE_NAME, 3, false),
            fixed_arity(GRADUAL_ARRAY_MERGE_THREE_NAME, 3, true),
            fixed_arity(GRADUAL_ARRAY_MERGE_FIVE_NAME, 5, false),
            fixed_arity(GRADUAL_ARRAY_MERGE_FIVE_NAME, 5, true),
            fixed_arity(GRADUAL_ARRAY_MERGE_SIX_NAME, 6, false),
            fixed_arity(GRADUAL_ARRAY_MERGE_SIX_NAME, 6, true),
            first_and_spread(false),
            first_and_spread(true),
            only_spread(false),
            only_spread(true),
        ]
    })
}

/// `__elephc_array_merge_require_array(mixed $value, int $position): void`: php's `TypeError`
/// for a non-array operand, naming its position and its debug type.
fn require_array() -> Stmt {
    function(REQUIRE_ARRAY_NAME)
        .param("value", t_mixed())
        .param("position", TypeExpr::Int)
        .returns(TypeExpr::Void)
        .body(vec![s_if(
            e_not(e_call("is_array", vec![e_var("value")])),
            vec![s_throw(e_new(
                "TypeError",
                vec![e_concat_all(vec![
                    e_str("array_merge(): Argument #"),
                    e_var("position"),
                    e_str(" must be of type array, "),
                    e_call("get_debug_type", vec![e_var("value")]),
                    e_str(" given"),
                ])],
            ))],
            vec![],
            None,
        )])
        .build()
}

/// `__elephc_array_merge_require_array($<operand>, <position>);`
fn check_operand(operand: Expr, position: Expr) -> Stmt {
    s_expr(e_call(REQUIRE_ARRAY_NAME, vec![operand, position]))
}

/// `foreach ($<source> as $key => $value) { if (is_int($key)) { $merged[] = $value; } else {
/// $merged[$key] = $value; } }`: php's merge rule, renumbering integer keys and keeping string
/// keys (a later one wins). `byref` builds the `_refs` twin: each entry is bound by reference
/// (`$merged[] = &$<source>[$key]`) so a reference element stays one, as in php.
fn merge_into(source: &str, byref: bool) -> Stmt {
    s_foreach(
        e_var(source),
        Some("key"),
        "value",
        vec![s_if(
            e_call("is_int", vec![e_var("key")]),
            vec![s_bind_or_copy(byref, "merged", None, source, e_var("key"), e_var("value"))],
            vec![],
            Some(vec![s_bind_or_copy(
                byref,
                "merged",
                Some(e_var("key")),
                source,
                e_var("key"),
                e_var("value"),
            )]),
        )],
    )
}

/// `<name>(mixed $first, ..., mixed $<arity-th>): array`: checks every operand, then merges them
/// in order.
fn fixed_arity(name: &str, arity: usize, byref: bool) -> Stmt {
    let operands = &POSITION_NAMES[..arity];
    let refs_name = format!("{name}_refs");
    let name = if byref { refs_name.as_str() } else { name };
    let mut body: Vec<Stmt> = Vec::new();
    if arity == 2 && !byref {
        // Two packed lists merge natively; the helper answers null for everything else (hashes,
        // boxed slots holding a reference, lists of different layouts), which the loops below decide.
        body.push(s_assign(
            "packed",
            e_call(PACKED_MERGE_NAME, vec![e_var("first"), e_var("second")]),
        ));
        body.push(s_if(
            e_not(e_call("is_null", vec![e_var("packed")])),
            vec![s_return(e_var("packed"))],
            vec![],
            None,
        ));
    }
    body.extend(
        operands
            .iter()
            .zip(1..)
            .map(|(operand, position)| check_operand(e_var(operand), e_int(position))),
    );
    // An operand holding a reference hands the call to the `_refs` twin, which binds the entries.
    body.push(s_dispatch_unless_any(byref, operands, &refs_name, operands));
    body.push(s_assign("merged", e_array(vec![])));
    body.extend(operands.iter().map(|operand| merge_into(operand, byref)));
    body.push(s_return(e_var("merged")));
    operands
        .iter()
        .fold(function(name), |builder, operand| builder.param(operand, t_mixed()))
        .returns(t_array())
        .body(body)
        .build()
}

/// The loop over a spread operand's arrays: each is checked at its 1-based position, then merged.
fn merge_each_spread_array(spread: &str, byref: bool) -> Stmt {
    s_foreach(
        e_var(spread),
        None,
        "array",
        vec![
            s_expr(e_post_inc("position")),
            check_operand(e_var("array"), e_var("position")),
            merge_into("array", byref),
        ],
    )
}

/// The plain spread helper's hand-off to its `_refs` twin: `$refs = <first holds a reference>;
/// foreach ($<spread> as $array) { if (is_array($array)) { if (__elephc_array_has_refs($array)) {
/// $refs = true; } } } if ($refs) { return <twin>(<params>); }`. Same contract as
/// `s_dispatch_unless_any`: a spread whose arrays hold no reference never runs a binding.
fn spread_dispatch(first: Option<&str>, spread: &str, refs_name: &str, params: &[&str]) -> Vec<Stmt> {
    let initial = match first {
        Some(first) => e_call("__elephc_array_has_refs", vec![e_var(first)]),
        None => e_bool(false),
    };
    vec![
        s_assign("refs", initial),
        s_foreach(
            e_var(spread),
            None,
            "operand",
            vec![s_if(
                e_call("is_array", vec![e_var("operand")]),
                vec![s_if(
                    e_call("__elephc_array_has_refs", vec![e_var("operand")]),
                    vec![s_assign("refs", e_bool(true))],
                    vec![],
                    None,
                )],
                vec![],
                None,
            )],
        ),
        s_if(
            e_var("refs"),
            vec![s_return(e_call(refs_name, params.iter().map(|p| e_var(p)).collect()))],
            vec![],
            None,
        ),
    ]
}

/// `__elephc_array_merge_gradual_spread(mixed $first, mixed $rest): array`, for
/// `array_merge($first, ...$rest)`. `byref` builds the `_refs` twin.
fn first_and_spread(byref: bool) -> Stmt {
    let refs_name = format!("{GRADUAL_ARRAY_MERGE_SPREAD_NAME}_refs");
    let name = if byref { refs_name.as_str() } else { GRADUAL_ARRAY_MERGE_SPREAD_NAME };
    let mut body = vec![check_operand(e_var("first"), e_int(1))];
    if !byref {
        body.extend(spread_dispatch(Some("first"), "rest", &refs_name, &["first", "rest"]));
    }
    body.extend([
        s_assign("position", e_int(1)),
        s_assign("merged", e_array(vec![])),
        merge_into("first", byref),
        merge_each_spread_array("rest", byref),
        s_return(e_var("merged")),
    ]);
    function(name)
        .param("first", t_mixed())
        .param("rest", t_mixed())
        .returns(t_array())
        .body(body)
        .build()
}

/// `__elephc_array_merge_gradual_only_spread(mixed $arrays): array`, for
/// `array_merge(...$arrays)`. `byref` builds the `_refs` twin.
fn only_spread(byref: bool) -> Stmt {
    let refs_name = format!("{GRADUAL_ARRAY_MERGE_ONLY_SPREAD_NAME}_refs");
    let name = if byref { refs_name.as_str() } else { GRADUAL_ARRAY_MERGE_ONLY_SPREAD_NAME };
    let mut body = Vec::new();
    if !byref {
        body.extend(spread_dispatch(None, "arrays", &refs_name, &["arrays"]));
    }
    body.extend([
        s_assign("position", e_int(0)),
        s_assign("merged", e_array(vec![])),
        merge_each_spread_array("arrays", byref),
        s_return(e_var("merged")),
    ]);
    function(name).param("arrays", t_mixed()).returns(t_array()).body(body).build()
}

/// Prepends the gradual `array_merge()` prelude when the program references `array_merge`.
///
/// The reference test is the PHP name rather than the helper's, because the decision to route a
/// call here is made from inferred operand types during EIR lowering — long after injection.
/// `crate::filter_var_prelude` is injected on the same principle.
pub fn inject_if_used(program: Program, inventory: &mut PreludeInventory) -> Program {
    let usage = crate::ast_usage::collect(&program);
    if !usage.references("array_merge")
        && !usage.references(crate::ast_usage::SPREAD_RENUMBER_REFERENCE)
    {
        return program;
    }
    let mut combined = declarations();
    inventory.record_program("array_merge", &combined);
    // An unpacked call argument reaches the two-operand helper from EIR lowering only, so no AST
    // node names it; root it for every program that unpacks one.
    if usage.references(crate::ast_usage::SPREAD_RENUMBER_REFERENCE) {
        inventory.record_required_function("array_merge", GRADUAL_ARRAY_MERGE_NAME);
    }
    combined.extend(program);
    combined
}
