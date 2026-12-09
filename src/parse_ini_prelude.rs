//! Purpose:
//! Declares PHP's `parse_ini_file()` and `parse_ini_string()` as AST-built functions over the
//! `elephc_ini` bridge, which ports php-src's INI scanner and parser.
//!
//! Called from:
//! - `crate::pipeline::compile()` in the compat-prelude phase and again after autoload
//!   expansion, and the codegen test harness, as `password_prelude` is.
//!
//! Key details:
//! - The bridge owns the language: scanning, the grammar, typed values and syntax errors. This
//!   prelude owns what php's callbacks do with them: it replays the bridge's typed events into a
//!   PHP array (`php_simple_ini_parser_cb` and `php_ini_parser_cb_with_sections`), so no value
//!   is rendered to text and parsed back.
//! - Constants are PHP runtime state, so the bridge reports the constant names a value mentions
//!   and the prelude answers each through `defined()`/`constant()` before the final parse.
//! - `parse_ini_file()` reads through `file_get_contents()` with the include path, as php's
//!   include-style open does, and re-raises that read's diagnostics under its own name.
//! - Pay-for-use: injected only when the program names one of the functions, and never over a
//!   declaration of the same name the program makes itself.

use crate::parser::ast::{BinOp, CType, CastType, Program, Stmt, StmtKind, TypeExpr};
use crate::synthetic_class::{
    closure, e_array, e_binop, e_bool, e_call, e_cast, e_const, e_int, e_new_fq, e_not,
    e_null, e_null_coalesce, e_post_inc, e_str, e_ternary, e_var, extern_fn, function,
    php_semantics_declarations, s_array_assign, s_array_push, s_assign, s_continue, s_expr,
    s_for, s_foreach, s_if, s_return, s_throw, s_typed_assign, t_array, t_bool, t_int, t_mixed,
    t_ptr, t_union,
};

/// Prelude inventory group holding the declarations.
pub(crate) const GROUP: &str = "parse_ini";

/// The bridge every extern lives in.
const BRIDGE: &str = "elephc_ini";

/// The PHP functions this prelude declares.
pub(crate) const FUNCTIONS: &[&str] = &["parse_ini_file", "parse_ini_string"];

/// The shared builder both public functions end in.
const BUILD: &str = "__elephc_ini_build";

/// `array|false`, the declared result of both functions.
fn array_or_false() -> TypeExpr {
    t_union(vec![t_array(), t_bool()])
}

/// One extern of the bridge: its name, `param:type` pairs and return type, where the type letters
/// are `S` string, `I` integer, `F` float, `P` pointer and `V` void.
type ExternSpec = (&'static str, &'static str, char);

/// Every bridge entry the prelude calls.
const EXTERN_SPECS: &[ExternSpec] = &[
    ("elephc_ini_open", "input:S,len:I,mode:I,name:S,name_len:I,is_string:I", 'P'),
    ("elephc_ini_release", "handle:P", 'V'),
    ("elephc_ini_error_kind", "handle:P", 'I'),
    ("elephc_ini_error_message", "handle:P", 'S'),
    ("elephc_ini_constant_count", "handle:P", 'I'),
    ("elephc_ini_constant_name", "handle:P,index:I", 'S'),
    ("elephc_ini_constant_set", "handle:P,index:I,found:I,value:S,len:I", 'V'),
    ("elephc_ini_finish", "handle:P", 'V'),
    ("elephc_ini_event_count", "handle:P", 'I'),
    ("elephc_ini_event_kind", "handle:P,index:I", 'I'),
    ("elephc_ini_event_key", "handle:P,index:I", 'S'),
    ("elephc_ini_event_key_is_int", "handle:P,index:I", 'I'),
    ("elephc_ini_event_key_int", "handle:P,index:I", 'I'),
    ("elephc_ini_event_sub", "handle:P,index:I", 'S'),
    ("elephc_ini_event_value_type", "handle:P,index:I", 'I'),
    ("elephc_ini_event_value_str", "handle:P,index:I", 'S'),
    ("elephc_ini_event_value_int", "handle:P,index:I", 'I'),
    ("elephc_ini_event_value_float", "handle:P,index:I", 'F'),
    ("elephc_ini_event_value_bool", "handle:P,index:I", 'I'),
];

/// The C type a spec letter stands for.
fn c_type(letter: char) -> CType {
    match letter {
        'S' => CType::Str,
        'I' => CType::Int,
        'F' => CType::Float,
        'P' => CType::Ptr,
        _ => CType::Void,
    }
}

/// `elephc_ini_<name>($handle, $i)`, the typed accessor shape.
fn event(name: &str) -> crate::parser::ast::Expr {
    e_call(&format!("elephc_ini_event_{name}"), vec![e_var("h"), e_var("i")])
}

/// `$value = <accessor>` for one typed value kind.
fn value_branch(kind: i64, value: crate::parser::ast::Expr) -> (crate::parser::ast::Expr, Vec<Stmt>) {
    (
        e_binop(e_var("type"), BinOp::StrictEq, e_int(kind)),
        vec![s_assign("value", value)],
    )
}

/// `__elephc_ini_build(ptr $h, bool $sections): array|false`: replays the bridge's events.
fn build_function() -> Stmt {
    let resolve_constants = s_if(
        e_binop(e_var("count"), BinOp::Gt, e_int(0)),
        vec![
            s_for(
                Some(s_assign("i", e_int(0))),
                Some(e_binop(e_var("i"), BinOp::Lt, e_var("count"))),
                Some(s_expr(e_post_inc("i"))),
                vec![
                    s_assign("name", e_call("elephc_ini_constant_name", vec![e_var("h"), e_var("i")])),
                    s_if(
                        e_call("defined", vec![e_var("name")]),
                        vec![
                            s_assign("text", e_cast(CastType::String, e_call("constant", vec![e_var("name")]))),
                            s_expr(e_call(
                                "elephc_ini_constant_set",
                                vec![
                                    e_var("h"),
                                    e_var("i"),
                                    e_int(1),
                                    e_var("text"),
                                    e_call("strlen", vec![e_var("text")]),
                                ],
                            )),
                        ],
                        vec![],
                        None,
                    ),
                ],
            ),
            s_expr(e_call("elephc_ini_finish", vec![e_var("h")])),
        ],
        vec![],
        None,
    );

    // A section line starts a new array; with $sections the previous one is filed first.
    let on_section = s_if(
        e_var("sections"),
        vec![
            s_if(
                e_binop(e_var("section"), BinOp::StrictEq, e_null()),
                vec![s_assign("result", e_var("current"))],
                vec![],
                Some(vec![s_array_assign("result", e_var("section"), e_var("current"))]),
            ),
            s_assign("section", event("key")),
            s_assign("current", e_array(vec![])),
        ],
        vec![],
        None,
    );

    let decode_value = vec![
        s_assign("type", event("value_type")),
        s_typed_assign(t_mixed(), "value", e_null()),
        s_if(
            e_binop(e_var("type"), BinOp::StrictEq, e_int(0)),
            vec![s_assign("value", event("value_str"))],
            vec![
                value_branch(1, event("value_int")),
                value_branch(2, event("value_float")),
                value_branch(3, e_binop(event("value_bool"), BinOp::StrictEq, e_int(1))),
            ],
            None,
        ),
    ];

    // `name[...] = value`: the array under `name` grows by one element.
    let on_offset = vec![
        s_assign(
            "key",
            e_ternary(
                e_binop(event("key_is_int"), BinOp::StrictEq, e_int(1)),
                event("key_int"),
                event("key"),
            ),
        ),
        s_assign("list", e_null_coalesce(crate::synthetic_class::e_index(e_var("current"), e_var("key")), e_null())),
        s_if(
            e_not(e_call("is_array", vec![e_var("list")])),
            vec![s_assign("list", e_array(vec![]))],
            vec![],
            None,
        ),
        // Drop the slot's own share first so the append below does not copy the list.
        s_array_assign("current", e_var("key"), e_null()),
        s_if(
            e_binop(e_var("kind"), BinOp::StrictEq, e_int(2)),
            vec![s_array_push("list", e_var("value"))],
            vec![],
            Some(vec![s_array_assign("list", event("sub"), e_var("value"))]),
        ),
        s_array_assign("current", e_var("key"), e_var("list")),
    ];

    let mut per_event = vec![
        s_assign("kind", event("kind")),
        s_if(
            e_binop(e_var("kind"), BinOp::StrictEq, e_int(0)),
            vec![on_section, s_continue(1)],
            vec![],
            None,
        ),
    ];
    per_event.extend(decode_value);
    per_event.push(s_if(
        e_binop(e_var("kind"), BinOp::StrictEq, e_int(1)),
        vec![s_array_assign("current", event("key"), e_var("value"))],
        vec![],
        Some(on_offset),
    ));

    function(BUILD)
        .param("h", t_ptr())
        .param("sections", t_bool())
        .returns(array_or_false())
        .body(vec![
            s_if(
                e_binop(e_call("elephc_ini_error_kind", vec![e_var("h")]), BinOp::StrictNotEq, e_int(0)),
                vec![
                    s_assign("message", e_call("elephc_ini_error_message", vec![e_var("h")])),
                    s_expr(e_call("elephc_ini_release", vec![e_var("h")])),
                    s_expr(e_call("__elephc_builtin_warning", vec![e_var("message")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("count", e_call("elephc_ini_constant_count", vec![e_var("h")])),
            resolve_constants,
            s_assign("result", e_array(vec![])),
            s_assign("current", e_array(vec![])),
            s_typed_assign(t_mixed(), "section", e_null()),
            s_assign("events", e_call("elephc_ini_event_count", vec![e_var("h")])),
            s_for(
                Some(s_assign("i", e_int(0))),
                Some(e_binop(e_var("i"), BinOp::Lt, e_var("events"))),
                Some(s_expr(e_post_inc("i"))),
                per_event,
            ),
            s_expr(e_call("elephc_ini_release", vec![e_var("h")])),
            s_if(
                e_binop(e_var("section"), BinOp::StrictEq, e_null()),
                vec![s_return(e_var("current"))],
                vec![],
                None,
            ),
            s_array_assign("result", e_var("section"), e_var("current")),
            s_return(e_var("result")),
        ])
        .build()
}

/// `parse_ini_string(string $ini_string, bool $process_sections = false, int $scanner_mode = 0)`.
fn parse_ini_string() -> Stmt {
    function("parse_ini_string")
        .param("ini_string", TypeExpr::Str)
        .param_default("process_sections", t_bool(), e_bool(false))
        .param_default("scanner_mode", t_int(), e_const("INI_SCANNER_NORMAL"))
        .returns(array_or_false())
        .returning(e_call(
            BUILD,
            vec![
                e_call(
                    "elephc_ini_open",
                    vec![
                        e_var("ini_string"),
                        e_call("strlen", vec![e_var("ini_string")]),
                        e_var("scanner_mode"),
                        e_str(""),
                        e_int(0),
                        e_int(1),
                    ],
                ),
                e_var("process_sections"),
            ],
        ))
        .build()
}

/// `parse_ini_file(string $filename, bool $process_sections = false, int $scanner_mode = 0)`.
fn parse_ini_file() -> Stmt {
    let reason = e_ternary(
        e_binop(e_const("PHP_OS_FAMILY"), BinOp::StrictEq, e_str("Darwin")),
        e_str("Undefined error: 0"),
        e_str("Success"),
    );
    // The read's own diagnostics are collected, not raised, so the user's error handler is
    // called once, with the text php's `parse_ini_file()` would have produced.
    let collect = closure()
        .param("level", t_int())
        .param("message", TypeExpr::Str)
        .captures_ref("messages")
        .returns(t_bool())
        .body(vec![s_array_push("messages", e_var("message")), s_return(e_bool(true))])
        .build();
    function("parse_ini_file")
        .param("filename", TypeExpr::Str)
        .param_default("process_sections", t_bool(), e_bool(false))
        .param_default("scanner_mode", t_int(), e_const("INI_SCANNER_NORMAL"))
        .returns(array_or_false())
        .body(vec![
            s_if(
                e_binop(e_var("filename"), BinOp::StrictEq, e_str("")),
                vec![s_throw(e_new_fq(
                    "ValueError",
                    vec![e_str("parse_ini_file(): Argument #1 ($filename) cannot be empty")],
                ))],
                vec![],
                None,
            ),
            // A directory opens but is not a file php can scan: its include-style open refuses it.
            s_if(
                e_call("is_dir", vec![e_var("filename")]),
                vec![
                    s_expr(e_call(
                        "__elephc_builtin_warning",
                        vec![crate::synthetic_class::e_concat_all(vec![
                            e_str("parse_ini_file("),
                            e_var("filename"),
                            e_str("): Failed to open stream: "),
                            reason,
                        ])],
                    )),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("messages", e_array(vec![])),
            s_expr(e_call("set_error_handler", vec![collect])),
            s_assign("data", e_call("file_get_contents", vec![e_var("filename"), e_bool(true)])),
            s_expr(e_call("restore_error_handler", vec![])),
            s_foreach(
                e_var("messages"),
                None,
                "message",
                vec![s_expr(e_call(
                    "__elephc_builtin_warning",
                    vec![e_call(
                        "str_replace",
                        vec![e_str("file_get_contents("), e_str("parse_ini_file("), e_var("message")],
                    )],
                ))],
            ),
            s_if(
                e_binop(e_var("data"), BinOp::StrictEq, e_bool(false)),
                vec![s_return(e_bool(false))],
                vec![],
                None,
            ),
            s_return(e_call(
                BUILD,
                vec![
                    e_call(
                        "elephc_ini_open",
                        vec![
                            e_var("data"),
                            e_call("strlen", vec![e_var("data")]),
                            e_var("scanner_mode"),
                            e_var("filename"),
                            e_call("strlen", vec![e_var("filename")]),
                            e_int(0),
                        ],
                    ),
                    e_var("process_sections"),
                ],
            )),
        ])
        .build()
}

/// The extern block, the shared builder and both public functions.
fn function_declarations() -> Vec<Stmt> {
    let mut declarations: Vec<Stmt> = EXTERN_SPECS
        .iter()
        .map(|(name, params, returns)| {
            let mut declared = extern_fn(name, BRIDGE);
            for pair in params.split(',') {
                let (param, letter) = pair.split_once(':').expect("spec pairs are name:type");
                declared = declared.param(param, c_type(letter.chars().next().expect("a type letter")));
            }
            declared.returns(c_type(*returns)).build()
        })
        .collect();
    declarations.push(build_function());
    declarations.push(parse_ini_string());
    declarations.push(parse_ini_file());
    declarations
}

/// Returns the declarations to inject.
pub(crate) fn declarations() -> Program {
    php_semantics_declarations(function_declarations)
}

/// Returns whether a top-level, namespace-less, guarded or synthetic statement declares the
/// function `name`.
fn program_declares_function(program: &[Stmt], name: &str) -> bool {
    program.iter().any(|stmt| match &stmt.kind {
        StmtKind::FunctionDecl { name: declared, .. } => declared.eq_ignore_ascii_case(name),
        StmtKind::NamespaceBlock { name: None, body }
        | StmtKind::Synthetic(body)
        | StmtKind::IncludeOnceGuard { body, .. } => program_declares_function(body, name),
        _ => false,
    })
}

/// Prepends the INI declarations when the program names one of the functions and declares
/// none of them itself.
pub fn inject_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    let used = crate::prelude_prune::usage::collect(&program);
    let names_function = FUNCTIONS.iter().any(|name| {
        crate::opcache_prelude::detect::program_references(&program, name)
            || used.literals.contains(&crate::names::php_symbol_key(name))
    });
    if !names_function
        || FUNCTIONS
            .iter()
            .any(|name| program_declares_function(&program, name))
    {
        return program;
    }
    let mut combined = declarations();
    inventory.record_program(GROUP, &combined);
    combined.extend(program);
    combined
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The surface is fixed: the bridge externs, the builder, then the two public functions.
    #[test]
    fn declares_the_bridge_externs_and_the_three_functions() {
        let mut externs = 0;
        let mut functions = Vec::new();
        for stmt in declarations() {
            match stmt.kind {
                StmtKind::ExternFunctionDecl { library, .. } => {
                    assert_eq!(library.as_deref(), Some(BRIDGE));
                    externs += 1;
                }
                StmtKind::FunctionDecl { name, .. } => functions.push(name),
                _ => {}
            }
        }
        assert_eq!(externs, EXTERN_SPECS.len());
        functions.sort();
        assert_eq!(functions, vec![BUILD, "parse_ini_file", "parse_ini_string"]);
    }
}
