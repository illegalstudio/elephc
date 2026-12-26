//! Purpose:
//! Injects the compiled helpers interpreted `eval()` code needs for what only compiled code can
//! construct: the `Fiber` that runs an evaluated callable, and the `Generator` that drives the
//! body of an evaluated generator function.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness via `inject_if_used`, before
//!   name resolution.
//!
//! Key details:
//! - Pay-for-use: injected only when an `eval()` is left to the interpreter.
//! - `new Fiber()` takes a compiled callable, so the helper wraps the evaluated callable in a
//!   compiled closure. Fiber switching then works as it does in compiled code.
//! - The generator driver is an ordinary compiled generator over such a fiber: the evaluated
//!   body suspends with a message for each `yield`, so PHP's generator rules come with it.
//! - Built as AST, never parsed from PHP source.

use crate::parser::ast::{BinOp, Expr, ExprKind, Program, Stmt, StmtKind, TypeExpr};
use crate::synthetic_class::{
    e_binop, e_bool, e_call, e_index, e_int, e_method_call, e_new_fq, e_not, e_null, e_static_call,
    e_str, e_ternary, e_var, function, internal_declarations, s_assign, s_expr, s_if, s_return,
    s_try, s_while, t_array, t_mixed,
};

/// Name of the helper Magician calls for `new Fiber()` in evaluated code.
const FIBER_HELPER: &str = "__elephc_eval_fiber";
/// Name of the helper Magician calls for `Fiber::getCurrent()` in evaluated code.
const CURRENT_FIBER_HELPER: &str = "__elephc_eval_current_fiber";
/// Suspends a generator body with one yield or delegation message.
const YIELD_HELPER: &str = "__elephc_eval_yield";
/// Name of the helper Magician calls for a method of a `Fiber` in evaluated code.
const FIBER_METHOD_HELPER: &str = "__elephc_eval_fiber_method";

/// Name of the driver Magician calls for a generator function in evaluated code.
const GENERATOR_HELPER: &str = "__elephc_eval_generator";

/// Name of the helper Magician calls for a method of a `Generator` in evaluated code.
const GENERATOR_METHOD_HELPER: &str = "__elephc_eval_generator_method";

/// Name of the typed forwarder behind `Generator::throw()`.
const GENERATOR_THROW_HELPER: &str = "__elephc_eval_generator_throw";

/// Name of the typed forwarder that gives the driver's `yield from` a `Generator` operand.
const DELEGATE_HELPER: &str = "__elephc_eval_delegate";

/// Name of the flag that tells a starting wrapper its one argument holds named arguments. It is
/// kept apart from the arguments, so no value a caller passes can raise it.
const NAMED_START_HELPER: &str = "__elephc_eval_fiber_named";

/// Name of the typed forwarder behind `Fiber::throw()`.
const FIBER_THROW_HELPER: &str = "__elephc_eval_fiber_throw";

/// Every helper this prelude declares, the ones Magician calls and their typed forwarders.
const HELPERS: [&str; 10] = [
    NAMED_START_HELPER,
    CURRENT_FIBER_HELPER,
    YIELD_HELPER,
    FIBER_HELPER,
    FIBER_METHOD_HELPER,
    FIBER_THROW_HELPER,
    GENERATOR_HELPER,
    DELEGATE_HELPER,
    GENERATOR_METHOD_HELPER,
    GENERATOR_THROW_HELPER,
];

/// Returns whether `name` is one of the eval helpers, which lowering emits only for a module
/// that really runs the interpreter: an `eval()` compiled ahead of time never calls them.
pub(crate) fn is_helper(name: &str) -> bool {
    HELPERS.contains(&name)
}

/// Prepends the eval helpers when the program leaves an `eval()` to the interpreter.
///
/// `eval_elsewhere` says a file the autoload pass loads later does.
pub fn inject_if_used(
    program: Program,
    eval_elsewhere: bool,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        if !eval_elsewhere && !crate::opcache_prelude::detect::program_has_bridge_eval(&program) {
            return program;
        }
        let mut combined = declarations();
        inventory.record_program("eval", &combined);
        for helper in HELPERS {
            inventory.record_required_function("eval", helper);
        }
        combined.extend(program);
        combined
    })
}

/// Builds `function __elephc_eval_fiber(mixed $callback): Fiber` and
/// `function __elephc_eval_fiber_method(Fiber $fiber, string $method, array $args): mixed`.
fn declarations() -> Program {
    internal_declarations(|| {
        let forward = Expr::new(
            ExprKind::Closure {
                params: Vec::new(),
                param_attributes: Vec::new(),
                variadic: Some("args".to_string()),
                variadic_by_ref: false,
                variadic_type: Some(t_mixed()),
                return_type: Some(t_mixed()),
                body: vec![
                    // Named arguments of `start()` arrive as one array, since the runtime's `start()`
                    // only takes positional ones.
                    s_if(
                        e_call(NAMED_START_HELPER, vec![e_bool(false)]),
                        vec![s_return(e_call(
                            "call_user_func_array",
                            vec![e_var("callback"), e_index(e_var("args"), e_int(0))],
                        ))],
                        vec![],
                        None,
                    ),
                    s_return(e_call("call_user_func_array", vec![e_var("callback"), e_var("args")])),
                ],
                is_arrow: false,
                is_static: false,
                by_ref_return: false,
                captures: vec!["callback".to_string()],
                capture_refs: Vec::new(),
            },
            crate::span::Span::dummy(),
        );
        vec![function(FIBER_HELPER)
            .param("callback", t_mixed())
            .returns(TypeExpr::Named(crate::names::Name::unqualified("Fiber")))
            .body(vec![s_return(e_new_fq("Fiber", vec![forward]))])
            .build(),
            current_fiber_helper(),
            named_start_helper(),
            yield_helper(),
            throw_helper(),
            method_helper(),
            delegate_helper(),
            generator_helper(),
            generator_throw_helper(),
            generator_method_helper()]
    })
}

/// Builds the dispatcher that runs one method of a `Fiber` with already counted arguments.
///
/// `start()` forwards its arguments; Magician checks the method name and argument count first.
fn method_helper() -> Stmt {
    let call = |method: &str, args: Vec<Expr>| e_method_call(e_var("fiber"), method, args);
    let first = || e_index(e_var("args"), e_int(0));
    let when = |method: &str, body: Stmt| {
        s_if(
            e_binop(e_var("method"), BinOp::StrictEq, e_str(method)),
            vec![body],
            vec![],
            None,
        )
    };
    // `start()` is variadic at the runtime boundary, so each count is spelled out.
    let start = |count: i64| {
        s_return(call("start", (0..count).map(|at| e_index(e_var("args"), e_int(at))).collect()))
    };
    let counted = |count: i64| {
        s_if(
            e_binop(e_call("count", vec![e_var("args")]), BinOp::StrictEq, e_int(count)),
            vec![start(count)],
            vec![],
            None,
        )
    };
    let mut starts: Vec<Stmt> = (0..7).map(counted).collect();
    starts.push(start(7));
    // A started fiber must not leave the flag raised: its `start()` only throws.
    let named_start = vec![
        s_if(
            e_not(call("isStarted", vec![])),
            vec![s_expr(e_call(NAMED_START_HELPER, vec![e_bool(true)]))],
            vec![],
            None,
        ),
        s_return(call("start", vec![e_var("args")])),
    ];
    let mut body = vec![
        s_if(e_binop(e_var("method"), BinOp::StrictEq, e_str("startnamed")), named_start, vec![], None),
        s_if(
            e_binop(e_var("method"), BinOp::StrictEq, e_str("start")),
            starts,
            vec![],
            None,
        ),
        when("resume", s_return(call("resume", vec![e_ternary(
            e_call("count", vec![e_var("args")]),
            first(),
            e_null(),
        )]))),
        // `Fiber::throw()` lowers from a Throwable-typed operand.
        when("throw", s_return(e_call(FIBER_THROW_HELPER, vec![e_var("fiber"), first()]))),
    ];
    for query in ["getReturn", "isStarted", "isSuspended", "isRunning"] {
        body.push(when(&query.to_ascii_lowercase(), s_return(call(query, vec![]))));
    }
    body.push(s_return(call("isTerminated", vec![])));
    function(FIBER_METHOD_HELPER)
        .param("fiber", TypeExpr::Named(crate::names::Name::unqualified("Fiber")))
        .param("method", TypeExpr::Str)
        .param("args", t_array())
        .returns(t_mixed())
        .body(body)
        .build()
}

/// Builds `function __elephc_eval_fiber_named(bool $pending): bool`, which sets the named-start
/// flag and returns what it held.
fn named_start_helper() -> Stmt {
    let stored = Stmt::new(
        StmtKind::StaticVar { name: "flag".to_string(), init: e_bool(false) },
        crate::span::Span::dummy(),
    );
    function(NAMED_START_HELPER)
        .param("pending", TypeExpr::Bool)
        .returns(TypeExpr::Bool)
        .body(vec![
            stored,
            s_assign("was", e_var("flag")),
            s_assign("flag", e_var("pending")),
            s_return(e_var("was")),
        ])
        .build()
}

/// Builds `function __elephc_eval_current_fiber(): mixed`.
fn current_fiber_helper() -> Stmt {
    function(CURRENT_FIBER_HELPER)
        .returns(t_mixed())
        .body(vec![s_return(e_static_call("Fiber", "getCurrent", vec![]))])
        .build()
}

/// Builds `function __elephc_eval_yield(mixed $message): mixed`.
fn yield_helper() -> Stmt {
    function(YIELD_HELPER)
        .param("message", t_mixed())
        .returns(t_mixed())
        .body(vec![s_return(e_call("__elephc_fiber_yield", vec![e_var("message")]))])
        .build()
}

/// Builds `function __elephc_eval_fiber_throw(Fiber $fiber, Throwable $exception): mixed`.
fn throw_helper() -> Stmt {
    let named = |name: &str| TypeExpr::Named(crate::names::Name::unqualified(name));
    function(FIBER_THROW_HELPER)
        .param("fiber", named("Fiber"))
        .param("exception", named("Throwable"))
        .returns(t_mixed())
        .body(vec![s_return(e_method_call(e_var("fiber"), "throw", vec![e_var("exception")]))])
        .build()
}

/// Builds `function __elephc_eval_delegate(Generator $source): Generator`.
fn delegate_helper() -> Stmt {
    let generator = || TypeExpr::Named(crate::names::Name::unqualified("Generator"));
    function(DELEGATE_HELPER)
        .param("source", generator())
        .returns(generator())
        .body(vec![s_return(e_var("source"))])
        .build()
}

/// Builds `function __elephc_eval_generator(mixed $body): Generator`.
///
/// Each suspension of the body is a message: a pair to yield, or a source to delegate to. The
/// body's own `Fiber::suspend()` never reaches the driver.
fn generator_helper() -> Stmt {
    let expr = |kind: ExprKind| Expr::new(kind, crate::span::Span::dummy());
    let part = |at: i64| e_index(e_var("message"), e_int(at));
    // What is sent in or thrown in while suspended here goes back into the body.
    let relay = |suspension: Expr| {
        vec![
            s_assign("failed", e_bool(false)),
            s_assign("sent", e_null()),
            s_try(
                vec![s_assign("sent", suspension)],
                vec![(
                    vec!["Throwable"],
                    Some("failure"),
                    vec![
                        s_assign("failed", e_bool(true)),
                        s_assign(
                            "message",
                            e_call(FIBER_THROW_HELPER, vec![e_var("fiber"), e_var("failure")]),
                        ),
                    ],
                )],
                None,
            ),
            s_if(
                e_not(e_var("failed")),
                vec![s_assign("message", e_method_call(e_var("fiber"), "resume", vec![e_var("sent")]))],
                vec![],
                None,
            ),
        ]
    };
    let explicit_key = vec![
        s_assign("key", part(2)),
        s_if(
            e_binop(
                e_binop(e_not(part(4)), BinOp::And, e_call("is_int", vec![e_var("key")])),
                BinOp::And,
                e_binop(e_var("key"), BinOp::GtEq, e_var("next")),
            ),
            vec![s_assign("next", e_binop(e_var("key"), BinOp::Add, e_int(1)))],
            vec![],
            None,
        ),
    ];
    let automatic_key = vec![
        s_assign("key", e_var("next")),
        s_assign("next", e_binop(e_var("next"), BinOp::Add, e_int(1))),
    ];
    let mut pair = vec![s_if(part(1), explicit_key, vec![], Some(automatic_key))];
    pair.extend(relay(expr(ExprKind::Yield {
        key: Some(Box::new(e_var("key"))),
        value: Some(Box::new(part(3))),
    })));
    let delegation = relay(expr(ExprKind::YieldFrom(Box::new(e_call(
        DELEGATE_HELPER,
        vec![part(1)],
    )))));
    function(GENERATOR_HELPER)
        .param("body", t_mixed())
        .returns(TypeExpr::Named(crate::names::Name::unqualified("Generator")))
        .body(vec![
            s_assign("fiber", e_call(FIBER_HELPER, vec![e_var("body")])),
            // PHP runs a generator body on its caller's stack, so this Fiber is not to be seen.
            s_expr(e_call("__elephc_fiber_hide", vec![e_var("fiber")])),
            s_assign("next", e_int(0)),
            s_assign("message", e_method_call(e_var("fiber"), "start", vec![])),
            s_while(
                e_not(e_method_call(e_var("fiber"), "isTerminated", vec![])),
                vec![s_if(e_binop(part(0), BinOp::StrictEq, e_str("\0yield")), pair, vec![], Some(delegation))],
            ),
            s_return(e_method_call(e_var("fiber"), "getReturn", vec![])),
        ])
        .build()
}

/// Builds `function __elephc_eval_generator_throw(Generator $generator, Throwable $exception)`.
fn generator_throw_helper() -> Stmt {
    let named = |name: &str| TypeExpr::Named(crate::names::Name::unqualified(name));
    function(GENERATOR_THROW_HELPER)
        .param("generator", named("Generator"))
        .param("exception", named("Throwable"))
        .returns(t_mixed())
        .body(vec![s_return(e_method_call(e_var("generator"), "throw", vec![e_var("exception")]))])
        .build()
}

/// Builds the dispatcher that runs one method of a `Generator`; Magician checks the method name
/// and argument count first.
fn generator_method_helper() -> Stmt {
    let call = |method: &str, args: Vec<Expr>| e_method_call(e_var("generator"), method, args);
    let when = |method: &str, body: Vec<Stmt>| {
        s_if(e_binop(e_var("method"), BinOp::StrictEq, e_str(method)), body, vec![], None)
    };
    // `send()` and `throw()` answer what `current()` then would, `null` past the last yield.
    let current = |method: &str| {
        vec![
            s_if(e_not(call(method, vec![])), vec![s_return(e_null())], vec![], None),
        ]
    };
    let advanced = |step: Stmt| {
        let mut body = vec![step];
        body.extend(current("valid"));
        body.push(s_return(call("current", vec![])));
        body
    };
    let mut body = vec![
        when("send", advanced(s_expr(call("send", vec![e_var("value")])))),
        when("throw", advanced(s_expr(e_call(
            GENERATOR_THROW_HELPER,
            vec![e_var("generator"), e_var("value")],
        )))),
    ];
    for effect in ["next", "rewind"] {
        body.push(when(effect, vec![s_expr(call(effect, vec![])), s_return(e_null())]));
    }
    // Only compiled `foreach` can refuse a finished generator before rewinding it.
    let traverse = Stmt::new(
        StmtKind::Foreach {
            array: e_var("generator"),
            key_var: None,
            value_var: "value".to_string(),
            value_by_ref: false,
            body: vec![Stmt::new(StmtKind::Break(1), crate::span::Span::dummy())],
        },
        crate::span::Span::dummy(),
    );
    body.push(when("traverse", vec![traverse, s_return(e_null())]));
    body.push(when("valid", vec![s_return(call("valid", vec![]))]));
    for query in ["current", "key"] {
        let mut answer = current("valid");
        answer.push(s_return(call(query, vec![])));
        body.push(when(query, answer));
    }
    body.push(s_return(call("getReturn", vec![])));
    function(GENERATOR_METHOD_HELPER)
        .param("generator", TypeExpr::Named(crate::names::Name::unqualified("Generator")))
        .param("method", TypeExpr::Str)
        .param("value", t_mixed())
        .returns(t_mixed())
        .body(body)
        .build()
}
