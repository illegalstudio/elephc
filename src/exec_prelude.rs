//! Purpose:
//! Injects PHP's `exec`, `system` and `passthru` as elephc-PHP declarations over the host's
//! process runtime functions.
//!
//! Called from:
//! - `crate::pipeline::compile()`, the codegen test harness, and the error-test harness.
//!
//! Key details:
//! - The three are `PreludeProvided` shared contracts: the declaration below is the
//!   implementation, so `$output` and `$result_code` are ordinary by-reference parameters
//!   (an undefined, null or non-array `$output` is replaced by an array, like
//!   `zend_try_array_init()`), exactly as `parse_str`'s `$result`.
//! - The command runs through `__elephc_exec`, the host runtime's captured shell run (a
//!   `popen()` read, so the `--web` application wrapper and the sandbox spawn refusal apply
//!   exactly as for `shell_exec()`). The raw wait status comes from
//!   `__elephc_shell_exec_status`, which the same runtime helper leaves behind.
//! - The captured text is split into lines here; output is written with `echo`, so it goes
//!   through the output layer and `ob_start()` captures it.
//! - Trailing whitespace is php's `isspace()` set; a command that is the empty string
//!   throws `ValueError` before anything is spawned.

use crate::parser::ast::{BinOp, Program, TypeExpr};
use crate::synthetic_class::{
    e_array, e_binop, e_bool, e_call, e_index, e_int, e_ternary, e_new_fq, e_null, e_str, e_var, function, s_assign,
    s_array_push, s_echo, s_if, s_return, s_throw, s_while, t_nullable,
};

/// The characters PHP's `isspace()` trims from the end of a line.
const TRAILING_SPACE: &str = " \t\n\r\x0b\x0c";

/// Builds `rtrim($line, <isspace set>)` as an assignment into `$target`.
fn strip_into(target: &str) -> crate::parser::ast::Stmt {
    s_assign(target, e_call("rtrim", vec![e_var("line"), e_str(TRAILING_SPACE)]))
}

/// `if ($command === '') throw new ValueError("<name>(): Argument #1 ($command) must not be empty");`
fn empty_command_guard(name: &str) -> crate::parser::ast::Stmt {
    s_if(
        e_binop(e_var("command"), BinOp::StrictEq, e_str("")),
        vec![s_throw(e_new_fq(
            "ValueError",
            vec![e_str(&format!("{name}(): Argument #1 ($command) must not be empty"))],
        ))],
        vec![],
        None,
    )
}

/// `$raw = __elephc_exec($command);` followed by the wait status stored in `$result_code`.
fn run_command() -> Vec<crate::parser::ast::Stmt> {
    // The raw wait status is php's exit code (the status divided by 256) whenever the child
    // exited normally.
    vec![
        s_assign("raw", e_call("__elephc_exec", vec![e_var("command")])),
        s_assign("status", e_call("__elephc_shell_exec_status", vec![])),
        // -1 is the status of a command that could not be started: php returns false.
        s_if(
            e_binop(e_var("status"), BinOp::StrictEq, e_int(-1)),
            vec![s_return(e_bool(false))],
            vec![],
            None,
        ),
        s_if(
            e_binop(
                e_binop(e_var("status"), BinOp::Mod, e_int(256)),
                BinOp::StrictEq,
                e_int(0),
            ),
            vec![s_assign("status", e_call("intdiv", vec![e_var("status"), e_int(256)]))],
            vec![],
            None,
        ),
        s_assign("result_code", e_var("status")),
    ]
}

/// Splits `$raw` into `$parts` and counts the real lines in `$count`: a trailing newline does
/// not start another (empty) line.
fn split_lines() -> Vec<crate::parser::ast::Stmt> {
    vec![
        s_assign("parts", e_call("explode", vec![e_str("\n"), e_var("raw")])),
        s_assign("count", e_call("count", vec![e_var("parts")])),
        s_if(
            e_binop(
                e_index(e_var("parts"), e_binop(e_var("count"), BinOp::Sub, e_int(1))),
                BinOp::StrictEq,
                e_str(""),
            ),
            vec![s_assign("count", e_binop(e_var("count"), BinOp::Sub, e_int(1)))],
            vec![],
            None,
        ),
    ]
}

/// `$i = 0; while ($i < $count) { $line = $parts[$i]; ...body; $i = $i + 1; }`
fn each_line(mut body: Vec<crate::parser::ast::Stmt>) -> Vec<crate::parser::ast::Stmt> {
    let mut loop_body = vec![s_assign("line", e_index(e_var("parts"), e_var("i")))];
    loop_body.append(&mut body);
    loop_body.push(s_assign("i", e_binop(e_var("i"), BinOp::Add, e_int(1))));
    vec![
        s_assign("i", e_int(0)),
        s_while(e_binop(e_var("i"), BinOp::Lt, e_var("count")), loop_body),
    ]
}

/// Returns the public `exec`, `system` and `passthru` declarations.
pub(crate) fn exec_declarations() -> Program {
    let result_code = |builder: crate::synthetic_class::FunctionBuilder| {
        builder.param_by_ref_default("result_code", None, e_int(0))
    };

    let mut exec_body = vec![empty_command_guard("exec")];
    exec_body.extend(run_command());
    exec_body.push(s_assign(
        "lines",
        e_ternary(e_call("is_array", vec![e_var("output")]), e_var("output"), e_array(vec![])),
    ));
    exec_body.push(s_assign("last", e_str("")));
    exec_body.extend(split_lines());
    exec_body.extend(each_line(vec![
        strip_into("line"),
        s_array_push("lines", e_var("line")),
        s_assign("last", e_var("line")),
    ]));
    exec_body.push(s_assign("output", e_var("lines")));
    exec_body.push(s_return(e_var("last")));

    let mut system_body = vec![empty_command_guard("system")];
    system_body.extend(run_command());
    system_body.push(s_echo(e_var("raw")));
    system_body.push(s_assign("last", e_str("")));
    system_body.extend(split_lines());
    system_body.extend(each_line(vec![strip_into("last")]));
    system_body.push(s_return(e_var("last")));

    let mut passthru_body = vec![empty_command_guard("passthru")];
    passthru_body.extend(run_command());
    passthru_body.push(s_echo(e_var("raw")));
    passthru_body.push(s_return(e_null()));

    let union = |first: TypeExpr| crate::synthetic_class::t_union(vec![first, TypeExpr::False]);
    vec![
        result_code(
            function("exec")
                .param("command", TypeExpr::Str)
                .param_by_ref_default("output", None, e_array(vec![])),
        )
        .returns(union(TypeExpr::Str))
        .body(exec_body)
        .build(),
        result_code(function("system").param("command", TypeExpr::Str))
            .returns(union(TypeExpr::Str))
            .body(system_body)
            .build(),
        result_code(function("passthru").param("command", TypeExpr::Str))
            .returns(t_nullable(TypeExpr::Bool))
            .body(passthru_body)
            .build(),
    ]
}

/// Prepends each of the three functions the program references.
pub fn inject_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    let usage = crate::prelude_prune::usage::collect(&program);
    let wanted: Vec<&str> = ["exec", "system", "passthru"]
        .into_iter()
        .filter(|name| usage.references(name) || usage.literals.contains(*name))
        .collect();
    if wanted.is_empty() {
        return program;
    }
    let mut declarations = Vec::new();
    for declaration in exec_declarations() {
        let crate::parser::ast::StmtKind::FunctionDecl { name, .. } = &declaration.kind else {
            continue;
        };
        if wanted.iter().any(|wanted| wanted.eq_ignore_ascii_case(name)) {
            inventory.record_program(name, std::slice::from_ref(&declaration));
            declarations.push(declaration);
        }
    }
    declarations.extend(program);
    declarations
}
