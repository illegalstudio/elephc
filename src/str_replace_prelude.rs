//! Purpose:
//! Builds the PHP forms of `str_replace()`/`str_ireplace()`/`strtr()` the native string-only
//! helpers cannot serve: array operands, the by-reference `$count`, and non-string `strtr()` pairs.
//!
//! Called from:
//! - `crate::pipeline::compile()`, the codegen test harness, and the error-test harness.
//! - `crate::ir_lower::expr::str_replace_forms`, which routes such a call to a helper here.
//!
//! Key details:
//! - The `*_STRING` helpers serve a subject that cannot be an array and return `string`; the
//!   `*_ANY` helpers walk an array subject, keys kept, and return `mixed`.
//! - php counts search by search, each later search running over the text the earlier ones
//!   produced, which is `substr_count()` of a needle over the current text before replacing it.
//!   An empty search is skipped.
//! - An array `$search` takes an array `$replace` in order, not by key; an exhausted `$replace`
//!   replaces with `""`, and a string `$replace` serves every search.
//! - A nested array in an array subject converts to "Array" with a warning, as in php.
//! - `__rt_strtr_hash` reads a replacement slot as a string, so scalar values are converted
//!   with `(string)` into a copy of the pairs before the native call. Objects and arrays are
//!   converted at each match instead, and a single pair goes through `str_replace()`, as in php.
//! - Built as AST, never parsed from PHP source.

use crate::parser::ast::{BinOp, CastType, Expr, ExprKind, Program, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_array, e_array_assoc, e_binop, e_bool, e_call, e_cast, e_index, e_int, e_new, e_null,
    e_null_coalesce, e_post_inc, e_str, e_ternary, e_var, function, internal_declarations,
    s_array_assign, s_array_push, s_assign, s_break, s_continue, s_expr, s_foreach, s_if, s_return, s_throw,
    s_while, t_mixed,
};

/// `str_replace()` over a subject that cannot be an array.
pub(crate) const REPLACE_STRING: &str = "__elephc_str_replace_string";
/// `str_replace()` over a subject that may be an array.
pub(crate) const REPLACE_ANY: &str = "__elephc_str_replace_any";
/// `str_ireplace()` over a subject that cannot be an array.
pub(crate) const IREPLACE_STRING: &str = "__elephc_str_ireplace_string";
/// `str_ireplace()` over a subject that may be an array.
pub(crate) const IREPLACE_ANY: &str = "__elephc_str_ireplace_any";

/// `str_replace()` through a run-time spread, which cannot bind `$count` by reference.
pub(crate) const REPLACE_SPREAD: &str = "__elephc_str_replace_spread";
/// `str_ireplace()` through a run-time spread.
pub(crate) const IREPLACE_SPREAD: &str = "__elephc_str_ireplace_spread";
/// The default of the spread helpers' `$count`, which no caller passes.
const NO_COUNT: &str = "\0__elephc_no_count";
/// `strtr()` through a run-time spread, in either of its shapes.
pub(crate) const STRTR_SPREAD: &str = "__elephc_strtr_spread";

/// Returns the helper a `str_replace()`/`str_ireplace()` call whose `$count` is a property or an
/// array element is renamed to, or `None` for any other call.
///
/// The helper takes `$count` by reference, which writes such a place in php's evaluation order.
/// A variable or dynamic property stays with the builtin and is assigned after the call by
/// `crate::ir_lower::expr::str_replace_forms`. So does a call php would refuse (unknown or
/// repeated name, missing or surplus argument, a `$count` that is not a place), whose
/// diagnostics then name the public function.
pub(crate) fn counted_call_helper(name: &str, args: &[Expr]) -> Option<&'static str> {
    let helper = if name.eq_ignore_ascii_case("str_replace") {
        REPLACE_ANY
    } else if name.eq_ignore_ascii_case("str_ireplace") {
        IREPLACE_ANY
    } else {
        return None;
    };
    const PARAMETERS: [&str; 4] = ["search", "replace", "subject", "count"];
    if args.len() > PARAMETERS.len() {
        return None;
    }
    let mut bound = [false; 4];
    let mut counted = false;
    for (position, arg) in args.iter().enumerate() {
        let (slot, value) = match &arg.kind {
            ExprKind::Spread(_) => return None,
            ExprKind::NamedArg { name, value } => (
                PARAMETERS.iter().position(|parameter| parameter == name)?,
                value.as_ref(),
            ),
            _ => (position, arg),
        };
        if std::mem::replace(&mut bound[slot], true) {
            return None;
        }
        if slot == 3 {
            counted = matches!(
                value.kind,
                ExprKind::PropertyAccess { .. }
                    | ExprKind::StaticPropertyAccess { .. }
                    | ExprKind::ArrayAccess { .. }
            );
        }
    }
    (counted && bound[..3].iter().all(|filled| *filled)).then_some(helper)
}

/// Returns the builtin a replacement helper stands for, for diagnostics.
pub(crate) fn public_name(helper: &str) -> Option<&'static str> {
    match helper {
        REPLACE_ANY => Some("str_replace"),
        IREPLACE_ANY => Some("str_ireplace"),
        _ => None,
    }
}

/// The two-argument `strtr()` over pair values that are not statically strings.
pub(crate) const STRTR_PAIRS: &str = "__elephc_strtr_pairs";

/// The `strtr()` pass over pairs that hold objects or arrays.
const STRTR_MATCH_PAIRS: &str = "__elephc_strtr_match_pairs";

/// Returns the helpers lowering may call for the builtin `key` (a canonical lowercase name).
pub(crate) fn helpers_for(key: &str) -> &'static [&'static str] {
    match key {
        "str_replace" => &[REPLACE_STRING, REPLACE_ANY, REPLACE_SPREAD],
        "str_ireplace" => &[IREPLACE_STRING, IREPLACE_ANY, IREPLACE_SPREAD],
        "strtr" => &[STRTR_PAIRS, STRTR_MATCH_PAIRS, STRTR_SPREAD],
        _ => &[],
    }
}

/// Returns the helper declarations of both builtins.
pub(crate) fn declarations() -> Program {
    internal_declarations(|| {
        vec![
            string_helper("str_replace", REPLACE_STRING, false),
            any_helper("str_replace", REPLACE_STRING, REPLACE_ANY),
            string_helper("str_ireplace", IREPLACE_STRING, true),
            any_helper("str_ireplace", IREPLACE_STRING, IREPLACE_ANY),
            spread_helper("str_replace", REPLACE_ANY, REPLACE_SPREAD),
            spread_helper("str_ireplace", IREPLACE_ANY, IREPLACE_SPREAD),
            strtr_spread_helper(),
            strtr_pairs_helper(),
            strtr_match_pairs_helper(),
        ]
    })
}

/// Prepends the helpers when the program names `str_replace()`, `str_ireplace()` or `strtr()`.
pub fn inject_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    let usage = crate::prelude_prune::usage::collect(&program);
    let named = ["str_replace", "str_ireplace", "strtr"]
        .iter()
        .any(|name| usage.references(name) || usage.literals.contains(*name));
    if !named {
        return program;
    }
    let mut combined = declarations();
    inventory.record_program("str_replace", &combined);
    combined.extend(program);
    combined
}

/// Builds the helper a run-time spread calls, over an `*_ANY` helper.
///
/// An unpacked element cannot be bound as the by-reference `$count`, so a fourth argument is
/// refused rather than silently left unwritten.
fn spread_helper(builtin: &str, any_name: &str, name: &str) -> Stmt {
    function(name)
        .param("search", t_mixed())
        .param("replace", t_mixed())
        .param("subject", t_mixed())
        .param_default("count", t_mixed(), e_str(NO_COUNT))
        .body(vec![
            s_if(
                e_binop(e_var("count"), BinOp::StrictNotEq, e_str(NO_COUNT)),
                vec![s_throw(e_new(
                    "Error",
                    vec![e_str(&format!(
                        "{builtin}(): Argument #4 ($count) cannot be passed through argument unpacking"
                    ))],
                ))],
                vec![],
                None,
            ),
            s_return(e_call(
                any_name,
                vec![e_var("search"), e_var("replace"), e_var("subject")],
            )),
        ])
        .build()
}

/// Builds `fn(string $string, mixed $from, mixed $to = null): string`.
fn strtr_spread_helper() -> Stmt {
    function(STRTR_SPREAD)
        .param("string", TypeExpr::Str)
        .param("from", t_mixed())
        .param_default("to", t_mixed(), e_null())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_var("to"), BinOp::StrictEq, e_null()),
                vec![s_return(e_call(STRTR_PAIRS, vec![e_var("string"), e_var("from")]))],
                vec![],
                None,
            ),
            s_if(
                e_call("is_array", vec![e_var("from")]),
                vec![s_throw(e_new(
                    "TypeError",
                    vec![e_str("strtr(): Argument #2 ($from) must be of type string, array given")],
                ))],
                vec![],
                None,
            ),
            s_return(e_call(
                "strtr",
                vec![e_var("string"), as_string("from"), as_string("to")],
            )),
        ])
        .build()
}

/// Builds `fn(string $string, mixed $from): string`.
fn strtr_pairs_helper() -> Stmt {
    function(STRTR_PAIRS)
        .param("string", TypeExpr::Str)
        .param("from", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(
                    e_call("is_array", vec![e_var("from")]),
                    BinOp::StrictEq,
                    e_bool(false),
                ),
                vec![s_throw(e_new(
                    "TypeError",
                    vec![e_str("strtr(): Argument #2 ($from) must be of type array, string given")],
                ))],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("string"), BinOp::StrictEq, e_str("")),
                vec![s_return(e_str(""))],
                vec![],
                None,
            ),
            // A local array copy: reachability cannot otherwise rule out that iterating `$from`
            // calls an iterator method, which would keep every such method in the program.
            s_assign("map", e_cast(CastType::Array, e_var("from"))),
            // php replaces a single pair as `str_replace()` does, converting its value once
            // whether or not the key occurs.
            s_if(
                e_binop(e_call("count", vec![e_var("map")]), BinOp::StrictEq, e_int(1)),
                vec![s_foreach(
                    e_var("map"),
                    Some("key"),
                    "value",
                    vec![
                        s_assign("needle", as_string("key")),
                        s_if(
                            e_binop(e_var("needle"), BinOp::StrictEq, e_str("")),
                            vec![s_return(e_var("string"))],
                            vec![],
                            None,
                        ),
                        s_assign("with", as_string("value")),
                        s_return(e_call(
                            "str_replace",
                            vec![e_var("needle"), e_var("with"), e_var("string")],
                        )),
                    ],
                )],
                vec![],
                None,
            ),
            // php converts an object or an array value at each match, and only then.
            s_foreach(
                e_var("map"),
                None,
                "candidate",
                vec![s_if(
                    e_binop(
                        e_call("is_object", vec![e_var("candidate")]),
                        BinOp::Or,
                        e_call("is_array", vec![e_var("candidate")]),
                    ),
                    vec![s_return(e_call(STRTR_MATCH_PAIRS, vec![e_var("string"), e_var("from")]))],
                    vec![],
                    None,
                )],
            ),
            // Seeded so the array is typed as a hash of strings, which is what the native pair
            // path reads; `strtr()` ignores an empty key.
            s_assign("pairs", e_array_assoc(vec![(e_str(""), e_str(""))])),
            s_foreach(
                e_var("map"),
                Some("key"),
                "value",
                vec![s_array_assign("pairs", e_var("key"), as_string("value"))],
            ),
            s_return(e_call("strtr", vec![e_var("string"), e_var("pairs")])),
        ])
        .build()
}

/// `substr($string, $start, $at - $start)`: the bytes no key matched.
fn unmatched_run() -> Expr {
    e_call(
        "substr",
        vec![
            e_var("string"),
            e_var("start"),
            e_binop(e_var("at"), BinOp::Sub, e_var("start")),
        ],
    )
}

/// Builds the longest-match-first pass that converts a value at each match.
///
/// The key lengths are collected once, so each position probes one hash entry per distinct
/// length rather than scanning every pair.
fn strtr_match_pairs_helper() -> Stmt {
    let substr_part = e_call("substr", vec![e_var("string"), e_var("at"), e_var("size")]);
    let try_size = vec![
        s_if(
            e_call("array_key_exists", vec![e_var("size"), e_var("sizes")]),
            vec![
                s_assign("part", substr_part),
                s_if(
                    e_call("array_key_exists", vec![e_var("part"), e_var("map")]),
                    vec![
                        s_if(
                            e_binop(e_var("at"), BinOp::Gt, e_var("start")),
                            vec![s_array_push("parts", unmatched_run())],
                            vec![],
                            None,
                        ),
                        s_array_push(
                            "parts",
                            e_cast(CastType::String, e_index(e_var("map"), e_var("part"))),
                        ),
                        s_assign("at", e_binop(e_var("at"), BinOp::Add, e_var("size"))),
                        s_assign("start", e_var("at")),
                        s_assign("matched", e_bool(true)),
                        s_break(1),
                    ],
                    vec![],
                    None,
                ),
            ],
            vec![],
            None,
        ),
        s_assign("size", e_binop(e_var("size"), BinOp::Sub, e_int(1))),
    ];
    function(STRTR_MATCH_PAIRS)
        .param("string", TypeExpr::Str)
        .param("from", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("map", e_cast(CastType::Array, e_var("from"))),
            s_assign("sizes", e_array_assoc(vec![(e_int(0), e_bool(false))])),
            s_assign("longest", e_int(0)),
            s_foreach(
                e_var("map"),
                Some("key"),
                "value",
                vec![
                    s_assign("size", e_call("strlen", vec![as_string("key")])),
                    s_if(
                        e_binop(e_var("size"), BinOp::Gt, e_int(0)),
                        vec![s_array_assign("sizes", e_var("size"), e_bool(true))],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("size"), BinOp::Gt, e_var("longest")),
                        vec![s_assign("longest", e_var("size"))],
                        vec![],
                        None,
                    ),
                ],
            ),
            s_assign("parts", e_array(vec![e_str("")])),
            s_assign("start", e_int(0)),
            s_assign("at", e_int(0)),
            s_assign("length", e_call("strlen", vec![e_var("string")])),
            s_while(
                e_binop(e_var("at"), BinOp::Lt, e_var("length")),
                vec![
                    s_assign("matched", e_bool(false)),
                    s_assign("size", e_binop(e_var("length"), BinOp::Sub, e_var("at"))),
                    s_if(
                        e_binop(e_var("size"), BinOp::Gt, e_var("longest")),
                        vec![s_assign("size", e_var("longest"))],
                        vec![],
                        None,
                    ),
                    s_while(e_binop(e_var("size"), BinOp::Gt, e_int(0)), try_size),
                    s_if(
                        e_binop(e_var("matched"), BinOp::StrictEq, e_bool(false)),
                        vec![s_assign("at", e_binop(e_var("at"), BinOp::Add, e_int(1)))],
                        vec![],
                        None,
                    ),
                ],
            ),
            s_if(
                e_binop(e_var("at"), BinOp::Gt, e_var("start")),
                vec![s_array_push("parts", unmatched_run())],
                vec![],
                None,
            ),
            s_return(e_call("implode", vec![e_str(""), e_var("parts")])),
        ])
        .build()
}

/// Converts each operand that is not an array to a string, once, and refuses an array `$replace`
/// for a string `$search`, in the order php parses its arguments.
fn operand_prologue(builtin: &str) -> Vec<Stmt> {
    let not_array = |name: &str| {
        e_binop(e_call("is_array", vec![e_var(name)]), BinOp::StrictEq, e_bool(false))
    };
    // A copy, not a reassignment: the parameter keeps the type the caller gave it.
    let convert = |local: &str, name: &str| {
        s_assign(local, e_ternary(e_call("is_array", vec![e_var(name)]), e_var(name), as_string(name)))
    };
    vec![
        convert("searched", "search"),
        s_if(
            e_binop(not_array("search"), BinOp::And, e_call("is_array", vec![e_var("replace")])),
            vec![s_throw(e_new(
                "TypeError",
                vec![e_str(&format!(
                    "{builtin}(): Argument #2 ($replace) must be of type string when argument #1 ($search) is a string"
                ))],
            ))],
            vec![],
            None,
        ),
        convert("replaced", "replace"),
    ]
}

/// Prepends [`operand_prologue`] to a replacement helper's body.
fn with_prologue(builtin: &str, body: Vec<Stmt>) -> Vec<Stmt> {
    let mut statements = operand_prologue(builtin);
    statements.extend(body);
    statements
}

/// `(array) $name`, iterated so that reachability sees an array and no iterator protocol.
fn as_array(name: &str) -> Expr {
    e_cast(CastType::Array, e_var(name))
}

/// `(string) $name`.
fn as_string(name: &str) -> Expr {
    e_cast(CastType::String, e_var(name))
}

/// `$count += substr_count($text, $needle); $text = str_replace($needle, <with>, $text);`
///
/// The case-insensitive twin counts over the lowercased text and needle and replaces through
/// `str_ireplace()`.
fn count_then_replace(builtin: &str, with: Expr, insensitive: bool) -> Vec<Stmt> {
    let lowered = |name: &str| {
        if insensitive {
            e_call("strtolower", vec![e_var(name)])
        } else {
            e_var(name)
        }
    };
    vec![
        s_assign(
            "count",
            e_binop(
                e_var("count"),
                BinOp::Add,
                e_call("substr_count", vec![lowered("text"), lowered("needle")]),
            ),
        ),
        s_assign("text", e_call(builtin, vec![e_var("needle"), with, e_var("text")])),
    ]
}

/// Builds `fn(mixed $search, mixed $replace, string $subject, &$count = null): string`.
fn string_helper(builtin: &str, name: &str, insensitive: bool) -> Stmt {
    let mut single = vec![
        s_assign("needle", as_string("searched")),
        s_if(
            e_binop(e_var("needle"), BinOp::StrictEq, e_str("")),
            vec![s_return(e_var("text"))],
            vec![],
            None,
        ),
    ];
    single.extend(count_then_replace(builtin, as_string("replaced"), insensitive));
    single.push(s_return(e_var("text")));
    // php stops converting as soon as the text is empty.
    let mut each = vec![
        s_if(
            e_binop(e_var("text"), BinOp::StrictEq, e_str("")),
            vec![s_break(1)],
            vec![],
            None,
        ),
        s_assign("needle", as_string("candidate")),
        s_assign(
            "with",
            e_ternary(
                e_binop(e_var("replacements"), BinOp::StrictEq, e_null()),
                as_string("replaced"),
                e_cast(
                    CastType::String,
                    e_null_coalesce(e_index(e_var("replacements"), e_var("position")), e_str("")),
                ),
            ),
        ),
        s_expr(e_post_inc("position")),
        s_if(
            e_binop(e_var("needle"), BinOp::StrictEq, e_str("")),
            vec![s_continue(1)],
            vec![],
            None,
        ),
    ];
    each.extend(count_then_replace(builtin, e_var("with"), insensitive));
    function(name)
        .param("search", t_mixed())
        .param("replace", t_mixed())
        .param("subject", TypeExpr::Str)
        .param_by_ref_default("count", Some(t_mixed()), e_null())
        .returns(TypeExpr::Str)
        .body(with_prologue(builtin, vec![
            s_assign("count", e_int(0)),
            s_assign("text", e_var("subject")),
            s_if(
                e_binop(
                    e_call("is_array", vec![e_var("searched")]),
                    BinOp::StrictEq,
                    e_bool(false),
                ),
                single,
                vec![],
                None,
            ),
            s_assign(
                "replacements",
                e_ternary(
                    e_call("is_array", vec![e_var("replaced")]),
                    e_call("array_values", vec![e_var("replaced")]),
                    e_null(),
                ),
            ),
            s_if(
                e_binop(e_var("text"), BinOp::StrictEq, e_str("")),
                vec![s_return(e_str(""))],
                vec![],
                None,
            ),
            s_assign("position", e_int(0)),
            s_foreach(as_array("searched"), None, "candidate", each),
            s_return(e_var("text")),
        ]))
        .build()
}

/// Builds `fn(mixed $search, mixed $replace, mixed $subject, &$count = null): mixed`.
fn any_helper(builtin: &str, string_name: &str, name: &str) -> Stmt {
    let replace_entry = |subject: Expr, count: &str| {
        e_call(
            string_name,
            vec![e_var("searched"), e_var("replaced"), subject, e_var(count)],
        )
    };
    function(name)
        .param("search", t_mixed())
        .param("replace", t_mixed())
        .param("subject", t_mixed())
        .param_by_ref_default("count", Some(t_mixed()), e_null())
        .body(with_prologue(builtin, vec![
            s_assign("count", e_int(0)),
            s_if(
                e_call("is_array", vec![e_var("subject")]),
                vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(
                        as_array("subject"),
                        Some("key"),
                        "item",
                        vec![
                            s_assign("entry_count", e_int(0)),
                            s_array_assign(
                                "out",
                                e_var("key"),
                                replace_entry(as_string("item"), "entry_count"),
                            ),
                            s_assign(
                                "count",
                                e_binop(e_var("count"), BinOp::Add, e_var("entry_count")),
                            ),
                        ],
                    ),
                    s_return(e_var("out")),
                ],
                vec![],
                None,
            ),
            s_return(replace_entry(as_string("subject"), "count")),
        ]))
        .build()
}
