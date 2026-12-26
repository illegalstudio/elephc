//! Purpose:
//! Injects the compiled helper behind `Throwable::getTrace()`, which reads the frames back from
//! the trace text a Throwable records when it is created.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness via `inject_if_used`, before
//!   name resolution.
//!
//! Key details:
//! - Pay-for-use: injected only when the program names `getTrace`.
//! - Frames carry `file`, `line`, `function`, `class` and `type`, without `args`: PHP's shape
//!   under `zend.exception_ignore_args`, and the shape evaluated code returns.
//! - Built as AST, never parsed from PHP source.

use crate::parser::ast::{BinOp, CastType, Program, Stmt};
use crate::synthetic_class::{
    e_array, e_binop, e_call, e_cast, e_index, e_int, e_post_inc, e_str, e_var, function,
    internal_declarations, s_array_assign, s_array_push, s_assign, s_break, s_continue, s_expr,
    s_for, s_foreach, s_if, s_return, t_array,
};
use crate::parser::ast::TypeExpr;

/// Name of the helper the built-in `getTrace()` bodies call with the recorded trace text.
pub(crate) const TRACE_HELPER: &str = "__elephc_throwable_trace";

/// Prepends the trace reader when the program calls, or names, `getTrace`.
pub fn inject_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        let usage = crate::prelude_prune::usage::collect(&program);
        if !usage.methods.contains("gettrace") {
            return program;
        }
        let mut combined = internal_declarations(|| vec![reader()]);
        inventory.record_program("throwable-trace", &combined);
        inventory.record_required_function("throwable-trace", TRACE_HELPER);
        combined.extend(program);
        combined
    })
}

/// Builds `function __elephc_throwable_trace(string $text): array`.
fn reader() -> Stmt {
    function(TRACE_HELPER)
        .param("text", TypeExpr::Str)
        .returns(t_array())
        .body(vec![
            s_assign("frames", e_array(vec![])),
            s_foreach(
                e_call("explode", vec![e_str("\n"), e_var("text")]),
                None,
                "line",
                frame_body(),
            ),
            s_return(e_var("frames")),
        ])
        .build()
}

/// Reads one line of the trace, appending a frame when the line starts the next numbered one.
fn frame_body() -> Vec<Stmt> {
    let skip_when = |condition| s_if(condition, vec![s_continue(1)], vec![], None);
    let missing = |name: &str| e_binop(e_var(name), BinOp::StrictEq, crate::synthetic_class::e_bool(false));
    let tail = |name: &str, from| e_call("substr", vec![e_var(name), from]);
    let head = |name: &str, length| e_call("substr", vec![e_var(name), e_int(0), length]);
    let after = |name: &str, step: i64| e_binop(e_var(name), BinOp::Add, e_int(step));
    let set = |key: &str, value| s_array_assign("frame", e_str(key), value);
    vec![
        // Only the next number starts a frame: a string argument may span lines.
        s_assign(
            "prefix",
            e_binop(
                e_binop(e_str("#"), BinOp::Concat, e_call("count", vec![e_var("frames")])),
                BinOp::Concat,
                e_str(" "),
            ),
        ),
        skip_when(e_binop(
            e_call("strncmp", vec![
                e_var("line"),
                e_var("prefix"),
                e_call("strlen", vec![e_var("prefix")]),
            ]),
            BinOp::StrictNotEq,
            e_int(0),
        )),
        s_assign("body", tail("line", e_call("strlen", vec![e_var("prefix")]))),
        s_assign("frame", e_array(vec![])),
        s_if(
            e_binop(
                e_call("strncmp", vec![e_var("body"), e_str("[internal function]: "), e_int(21)]),
                BinOp::StrictEq,
                e_int(0),
            ),
            vec![s_assign("call", tail("body", e_int(21)))],
            vec![],
            Some(vec![
                s_assign("at", e_call("strpos", vec![e_var("body"), e_str("): ")])),
                // The closing `{main}` line has no location.
                skip_when(missing("at")),
                s_assign("location", head("body", e_var("at"))),
                s_assign("call", tail("body", after("at", 3))),
                s_assign("open", e_call("strrpos", vec![e_var("location"), e_str("(")])),
                skip_when(missing("open")),
                set("file", head("location", e_var("open"))),
                set("line", e_cast(CastType::Int, tail("location", after("open", 1)))),
            ]),
        ),
        // The argument list opens past the braces of a closure name.
        s_assign("depth", e_int(0)),
        s_assign("end", e_int(-1)),
        s_for(
            Some(s_assign("i", e_int(0))),
            Some(e_binop(e_var("i"), BinOp::Lt, e_call("strlen", vec![e_var("call")]))),
            Some(s_expr(e_post_inc("i"))),
            vec![
                s_assign("c", e_index(e_var("call"), e_var("i"))),
                s_if(
                    e_binop(e_var("c"), BinOp::StrictEq, e_str("{")),
                    vec![s_expr(e_post_inc("depth"))],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(
                        e_binop(e_var("c"), BinOp::StrictEq, e_str("}")),
                        BinOp::And,
                        e_binop(e_var("depth"), BinOp::Gt, e_int(0)),
                    ),
                    vec![s_assign("depth", after("depth", -1))],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(
                        e_binop(e_var("c"), BinOp::StrictEq, e_str("(")),
                        BinOp::And,
                        e_binop(e_var("depth"), BinOp::StrictEq, e_int(0)),
                    ),
                    vec![s_assign("end", e_var("i")), s_break(1)],
                    vec![],
                    None,
                ),
            ],
        ),
        skip_when(e_binop(e_var("end"), BinOp::Lt, e_int(0))),
        s_assign("name", head("call", e_var("end"))),
        // A closure name may itself contain `::` or `->`, so only the text before it is split.
        s_assign("brace", e_call("strpos", vec![e_var("name"), e_str("{")])),
        s_assign("scope", e_var("name")),
        s_if(
            e_binop(e_var("brace"), BinOp::StrictNotEq, crate::synthetic_class::e_bool(false)),
            vec![s_assign("scope", head("name", e_var("brace")))],
            vec![],
            None,
        ),
        s_assign("type", e_str("->")),
        s_assign("split", e_call("strrpos", vec![e_var("scope"), e_str("->")])),
        s_if(
            missing("split"),
            vec![
                s_assign("type", e_str("::")),
                s_assign("split", e_call("strrpos", vec![e_var("scope"), e_str("::")])),
            ],
            vec![],
            None,
        ),
        s_if(
            missing("split"),
            vec![set("function", e_var("name"))],
            vec![],
            Some(vec![
                set("function", tail("name", after("split", 2))),
                set("class", head("name", e_var("split"))),
                set("type", e_var("type")),
            ]),
        ),
        s_array_push("frames", e_var("frame")),
    ]
}
