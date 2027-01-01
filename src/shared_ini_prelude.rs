//! Purpose:
//! Builds shared Core/mbstring INI routing used by both CLI and web compatibility wrappers.
//!
//! Called from:
//! - The opcache, web, and version prelude declaration builders.
//!
//! Key details:
//! - Directive names derive from neutral catalogs; public declaration guards remain with each prelude.
//! - Extension filters use exact lowercase names, and combined enumeration sorts all keys.
//! - `memory_limit` uses the allocator ceiling and `error_reporting` uses the process diagnostic mask.
//! - `include_path` is the native directive behind `get_include_path()`; `ini_set()` and
//!   `ini_restore()` move it through the internal `__elephc_ini_set_include_path`.
//! - `max_execution_time` is the native directive behind `set_time_limit()`, read through
//!   `__elephc_ini_time_limit_get` and moved, with its CPU timer, through
//!   `__elephc_ini_time_limit_set`.
//! - `zend.assertions` and the `assert.*` directives are native too: read through
//!   `__elephc_ini_assert_get` and moved through `__elephc_ini_assert_set`, which runs php-src's
//!   handlers (bool parsing, deprecations, the `zend.assertions` refusal). They join
//!   `ini_get_all()` under Core (`zend.assertions`) and `standard` (`assert.*`).
//! - The `highlight.*` colours live in the runtime store `highlight_*()` reads, through
//!   `__elephc_ini_highlight_get` and `__elephc_ini_highlight_set`; they are Core directives.
//! - `browscap` is a `PHP_INI_SYSTEM` Core directive: its startup text is baked in, `ini_set()`
//!   refuses it and `ini_restore()` leaves it alone.
//!   For the memory limit, `ini_get()` answers the raw configured
//!   string from a hidden static store and `ini_set()` moves both that string and the live
//!   allocator ceiling (`_heap_limit`) through `__elephc_set_memory_limit`.

use crate::{parser::ast::{BinOp, CastType, CType, Expr, Stmt, StmtKind, TypeExpr}, synthetic_class::*};
use crate::codegen_support::runtime::REPORTING_TEXT_INVALIDATED;
use crate::synthetic_class::{e_index, s_break, s_for};
use elephc_builtin_contract::mbstring_abi::ini::{catalog, core, INI_GET, INI_SET, INI_RESTORE, INI_GET_ALL};

/// Publishes the live `display_errors` mode after a successful Core INI set.
///
/// The diagnostic writer reads `_rt_display_errors`, not the Core INI store, so an
/// `ini_set('display_errors', …)` that only moved the recorded string left every later
/// warning on the compile-time mode. This arm mirrors php's parser: `on`/`yes`/`true`/
/// `stdout` enable the output layer, `stderr` selects the diagnostic stream, a leading
/// decimal number selects the wrapping byte mode, and anything past `2` stays enabled.
fn display_errors_set_arm(call: Expr) -> Stmt {
    let text = e_var("__elephc_display_errors_text");
    let mode = e_var("__elephc_display_errors_mode");
    let on = ["on", "yes", "true", "stdout"].into_iter().map(|name| {
        e_binop(text.clone(), BinOp::StrictEq, e_str(name))
    }).reduce(|left, right| e_binop(left, BinOp::Or, right)).expect("display_errors modes");
    let index = e_var("__elephc_display_errors_index");
    let byte = e_var("__elephc_display_errors_byte");
    let numeric = vec![
        s_assign("__elephc_display_errors_text", e_call("ltrim", vec![text.clone()])),
        s_for(
            Some(s_assign("__elephc_display_errors_index", e_int(0))),
            Some(e_binop(index.clone(), BinOp::Lt, e_call("strlen", vec![text.clone()]))),
            Some(s_assign("__elephc_display_errors_index", e_binop(index.clone(), BinOp::Add, e_int(1)))),
            vec![
                s_assign("__elephc_display_errors_byte", e_index(text.clone(), index.clone())),
                s_if(
                    e_binop(e_binop(byte.clone(), BinOp::Lt, e_str("0")), BinOp::Or, e_binop(byte.clone(), BinOp::Gt, e_str("9"))),
                    vec![s_break(1)],
                    vec![],
                    None,
                ),
                s_assign("__elephc_display_errors_mode", e_binop(
                    e_binop(
                        e_binop(mode.clone(), BinOp::Mul, e_int(10)),
                        BinOp::Add,
                        e_cast(CastType::Int, byte.clone()),
                    ),
                    BinOp::BitAnd,
                    e_int(255),
                )),
            ],
        ),
        s_if(
            e_binop(mode.clone(), BinOp::Gt, e_int(2)),
            vec![s_assign("__elephc_display_errors_mode", e_int(1))],
            vec![],
            None,
        ),
    ];
    s_if(
        e_binop(e_var("option"), BinOp::StrictEq, e_str("display_errors")),
        vec![
            s_assign("__elephc_previous_display_errors", call),
            s_if(
                e_binop(e_var("__elephc_previous_display_errors"), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_assign("__elephc_display_errors_text", e_call("strtolower", vec![e_cast(CastType::String, e_var("value"))])),
                    s_assign("__elephc_display_errors_mode", e_int(0)),
                    s_if(
                        on,
                        vec![s_assign("__elephc_display_errors_mode", e_int(1))],
                        vec![(e_binop(text.clone(), BinOp::StrictEq, e_str("stderr")), vec![s_assign("__elephc_display_errors_mode", e_int(2))])],
                        Some(numeric),
                    ),
                    s_expr(e_call("__elephc_set_display_errors", vec![mode])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("__elephc_previous_display_errors")),
        ],
        vec![],
        None,
    )
}

/// Routes a known shared directive before the existing session/opcache fallback.
pub(crate) fn directive(operation: u32) -> Stmt {
    let condition = core::DIRECTIVES.iter().chain(catalog::DIRECTIVES.iter())
        .map(|entry| e_binop(e_var("option"), BinOp::StrictEq, e_str(entry.name)))
        .reduce(|left, right| e_binop(left, BinOp::Or, right)).expect("shared INI catalog");
    let value = if operation == INI_SET { e_cast(CastType::String, e_var("value")) } else { e_str("") };
    let call = e_call("__elephc_shared_ini", vec![e_int(i64::from(operation)), e_var("option"), value, e_bool(false)]);
    let body = match operation {
        INI_GET => vec![s_return(call)],
        INI_SET => vec![
            display_errors_set_arm(call.clone()),
            // Evaluate the set before syncing: the shared store must hold the new value
            // when `open_basedir_sync_arm` reads it back for the zip global.
            s_assign("__elephc_shared_ini_previous", call),
            error_log_basedir_warning(),
            open_basedir_sync_arm(),
            error_ini_sync_arm(),
            s_return(e_var("__elephc_shared_ini_previous")),
        ],
        INI_RESTORE => vec![s_expr(call), open_basedir_sync_arm(), error_ini_sync_arm(), s_return_void()],
        _ => unreachable!("single-directive INI operation"),
    };
    s_if(
        e_binop(e_var("option"), BinOp::StrictEq, e_str("error_reporting")),
        error_reporting_directive(operation),
        vec![
            (e_binop(e_var("option"), BinOp::StrictEq, e_str("include_path")), include_path_directive(operation)),
            (
                e_binop(e_var("option"), BinOp::StrictEq, e_str("max_execution_time")),
                time_limit_directive(operation),
            ),
            (option_is_one_of(&crate::codegen_support::ASSERT_DIRECTIVES), assertion_directive(operation)),
            (
                option_is_one_of(&crate::codegen_support::HIGHLIGHT_DIRECTIVES),
                highlight_directive(operation),
            ),
            (e_binop(e_var("option"), BinOp::StrictEq, e_str("browscap")), browscap_directive(operation)),
            (condition, body),
        ],
        None,
    )
}

/// Routes `include_path` to the native directive behind `get_include_path()`.
///
/// `ini_set()` goes through the internal setter, which stores a value holding a NUL byte as
/// php-src does, where `set_include_path()` throws. `ini_restore()` reinstalls the startup
/// value baked from `--ini` / `elephc.toml`.
fn include_path_directive(operation: u32) -> Vec<Stmt> {
    match operation {
        INI_GET => vec![s_return(e_call("get_include_path", vec![]))],
        INI_SET => vec![s_return(e_call(
            "__elephc_ini_set_include_path",
            vec![e_cast(CastType::String, e_var("value"))],
        ))],
        INI_RESTORE => vec![
            s_expr(e_call(
                "__elephc_ini_set_include_path",
                vec![e_str(&crate::codegen_support::startup_include_path())],
            )),
            s_return_void(),
        ],
        _ => unreachable!("single-directive INI operation"),
    }
}

/// Routes `max_execution_time` to the native directive behind `set_time_limit()`.
///
/// php-src's `OnUpdateTimeout` accepts every value, so `ini_set()` always answers the previous
/// text; `ini_restore()` reinstalls the startup value baked from `--ini` / `elephc.toml` and
/// rearms the timer with it.
fn time_limit_directive(operation: u32) -> Vec<Stmt> {
    match operation {
        INI_GET => vec![s_return(e_call("__elephc_ini_time_limit_get", vec![]))],
        INI_SET => vec![s_return(e_call(
            "__elephc_ini_time_limit_set",
            vec![e_cast(CastType::String, e_var("value"))],
        ))],
        INI_RESTORE => vec![
            s_expr(e_call(
                "__elephc_ini_time_limit_set",
                vec![e_str(&crate::codegen_support::startup_max_execution_time())],
            )),
            s_return_void(),
        ],
        _ => unreachable!("single-directive INI operation"),
    }
}

/// Routes `browscap`, which php-src registers `PHP_INI_SYSTEM` with no default: `ini_get()`
/// answers the startup text, `""` when none was given, `ini_set()` answers `false` without a
/// warning, and `ini_restore()` changes nothing.
fn browscap_directive(operation: u32) -> Vec<Stmt> {
    match operation {
        INI_GET => vec![s_return(e_str(&crate::codegen_support::startup_browscap_text().unwrap_or_default()))],
        INI_SET => vec![s_return(e_bool(false))],
        INI_RESTORE => vec![s_return_void()],
        _ => unreachable!("single-directive INI operation"),
    }
}

/// Returns the `ini_get_all()` row of `browscap`: its startup text, or `null` when none was
/// given, as both values, with `PHP_INI_SYSTEM` access.
fn browscap_row(details: bool) -> Expr {
    let value = || match crate::codegen_support::startup_browscap_text() {
        Some(text) => e_str(&text),
        None => e_null(),
    };
    if details {
        e_array_assoc(vec![
            (e_str("global_value"), value()),
            (e_str("local_value"), value()),
            (e_str("access"), e_int(4)),
        ])
    } else {
        value()
    }
}

/// Returns `$option`'s index in `ASSERT_DIRECTIVES`, for an option known to be one of them.
fn assertion_index() -> Expr {
    option_index(&crate::codegen_support::ASSERT_DIRECTIVES)
}

/// Returns `$option`'s index in `names`, for an option known to be one of them.
fn option_index(names: &[&str]) -> Expr {
    names
        .iter()
        .enumerate()
        .rev()
        .skip(1)
        .fold(e_int(names.len() as i64 - 1), |rest, (index, name)| {
            e_ternary(e_binop(e_var("option"), BinOp::StrictEq, e_str(name)), e_int(index as i64), rest)
        })
}

/// Returns the condition that `$option` is one of `names`.
fn option_is_one_of(names: &[&str]) -> Expr {
    crate::opcache_prelude::build::or_chain(
        names.iter().map(|name| e_binop(e_var("option"), BinOp::StrictEq, e_str(name))).collect(),
    )
}

/// Routes the `highlight.*` directives to the native store `highlight_*()` reads.
///
/// php-src registers them with no handler, so `ini_set()` stores any text and answers the one it
/// replaced. `ini_restore()` changes nothing: php's `zend_restore_ini_entry()` refuses an entry
/// with no handler at run time, and only the request's end puts the startup texts back.
fn highlight_directive(operation: u32) -> Vec<Stmt> {
    let index = || option_index(&crate::codegen_support::HIGHLIGHT_DIRECTIVES);
    match operation {
        INI_GET => vec![s_return(e_call("__elephc_ini_highlight_get", vec![index()]))],
        INI_SET => vec![s_return(e_call(
            "__elephc_ini_highlight_set",
            vec![index(), e_cast(CastType::String, e_var("value"))],
        ))],
        INI_RESTORE => vec![s_return_void()],
        _ => unreachable!("single-directive INI operation"),
    }
}

/// Assigns the `ini_get_all()` rows of the `highlight.*` directives into `result`: the startup
/// text as the global value, the live one as the local value, `PHP_INI_ALL` access.
fn highlight_rows(result: &str, details: bool) -> Vec<Stmt> {
    let startup = crate::codegen_support::startup_highlight_texts();
    crate::codegen_support::HIGHLIGHT_DIRECTIVES
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let local = e_call("__elephc_ini_highlight_get", vec![e_int(index as i64)]);
            let row = if details {
                e_array_assoc(vec![
                    (e_str("global_value"), e_str(&startup[index])),
                    (e_str("local_value"), local),
                    (e_str("access"), e_int(7)),
                ])
            } else {
                local
            };
            s_array_assign(result, e_str(name), row)
        })
        .collect()
}

/// Routes `zend.assertions` and the `assert.*` directives to their native store.
///
/// `ini_get()` answers an unset `assert.callback` as `""`, as php-src's `zend_ini_get_value()`
/// does; `ini_set()` answers false when `OnUpdateAssertions` refuses the value. `ini_restore()`
/// passes the index plus 8, which the runtime ignores for a directive the program never changed.
fn assertion_directive(operation: u32) -> Vec<Stmt> {
    match operation {
        INI_GET => vec![s_return(e_cast(
            CastType::String,
            e_call("__elephc_ini_assert_get", vec![assertion_index()]),
        ))],
        INI_SET => vec![
            s_assign(
                "__elephc_assert_previous",
                e_call(
                    "__elephc_ini_assert_set",
                    vec![assertion_index(), e_cast(CastType::String, e_var("value"))],
                ),
            ),
            s_if(
                e_binop(e_var("__elephc_assert_previous"), BinOp::StrictEq, e_bool(false)),
                vec![s_return(e_bool(false))],
                vec![],
                None,
            ),
            s_return(e_cast(CastType::String, e_var("__elephc_assert_previous"))),
        ],
        INI_RESTORE => vec![
            s_expr(e_call(
                "__elephc_ini_assert_set",
                vec![e_binop(assertion_index(), BinOp::Add, e_int(8)), e_str("")],
            )),
            s_return_void(),
        ],
        _ => unreachable!("single-directive INI operation"),
    }
}

/// Assigns the `ini_get_all()` rows of the assertion directives `indexes` into `result`: the
/// startup text as the global value, the live one as the local value, `PHP_INI_ALL` access.
fn assertion_rows(result: &str, details: bool, indexes: &[usize]) -> Vec<Stmt> {
    let startup = crate::codegen_support::startup_assertion_texts();
    indexes
        .iter()
        .map(|&index| {
            let local = e_call("__elephc_ini_assert_get", vec![e_int(index as i64)]);
            let row = if details {
                e_array_assoc(vec![
                    (e_str("global_value"), startup[index].as_deref().map_or_else(e_null, e_str)),
                    (e_str("local_value"), local),
                    (e_str("access"), e_int(7)),
                ])
            } else {
                local
            };
            s_array_assign(result, e_str(crate::codegen_support::ASSERT_DIRECTIVES[index]), row)
        })
        .collect()
}

/// The `assert.*` directives, which php-src registers under the `standard` module.
const STANDARD_ASSERTION_INDEXES: [usize; 5] = [1, 2, 3, 4, 5];

/// Answers `ini_get_all('standard')`: the `assert.*` rows, sorted by name.
fn standard_all(details: bool) -> Vec<Stmt> {
    let suffix = if details { "details" } else { "plain" };
    let result = format!("__elephc_standard_all_{suffix}");
    let mut body = vec![s_assign(&result, e_array(vec![]))];
    body.extend(assertion_rows(&result, details, &STANDARD_ASSERTION_INDEXES));
    body.push(s_expr(e_call("ksort", vec![e_var(&result)])));
    body.push(s_return(e_var(&result)));
    body
}

/// Routes the Core directive to the same severity mask used by diagnostics and error_reporting().
/// The raw INI spelling survives a set until a direct call changes the effective mask.
fn error_reporting_directive(operation: u32) -> Vec<Stmt> {
    let raw = "__elephc_ini_reporting_raw";
    let mut body = vec![
        s_global(raw),
        s_global(REPORTING_TEXT_INVALIDATED),
        s_assign("__elephc_reporting_text", e_ternary(
            e_var(REPORTING_TEXT_INVALIDATED),
            e_cast(CastType::String, e_call("error_reporting", vec![])),
            e_cast(CastType::String, e_var(raw)),
        )),
    ];
    match operation {
        INI_SET => {
            body.push(s_assign(raw, e_cast(CastType::String, e_var("value"))));
            body.push(s_expr(e_call("error_reporting", vec![e_cast(CastType::Int, e_var(raw))])));
            body.push(s_assign(REPORTING_TEXT_INVALIDATED, e_int(0)));
        }
        INI_RESTORE => {
            body.push(s_expr(e_call("error_reporting", vec![e_const("E_ALL")])));
            body.push(s_assign(raw, e_null()));
            body.push(s_assign(REPORTING_TEXT_INVALIDATED, e_int(0)));
            body.push(s_return_void());
            return body;
        }
        INI_GET => {}
        _ => unreachable!("single-directive INI operation"),
    }
    body.push(s_return(e_var("__elephc_reporting_text")));
    body
}

/// Raises php_check_open_basedir's warning when the store refused a runtime `error_log` path
/// outside `open_basedir` (`error_log` is `PHP_INI_ALL`, so that is its only refusal).
fn error_log_basedir_warning() -> Stmt {
    let roots = e_cast(CastType::String, e_call(
        "__elephc_shared_ini",
        vec![e_int(i64::from(INI_GET)), e_str("open_basedir"), e_str(""), e_bool(false)],
    ));
    let message = [
        e_str("ini_set(): open_basedir restriction in effect. File("),
        e_cast(CastType::String, e_var("value")),
        e_str(") is not within the allowed path(s): ("),
        roots,
        e_str(")"),
    ].into_iter().reduce(|left, right| e_binop(left, BinOp::Concat, right)).expect("message parts");
    s_if(
        e_binop(
            e_binop(e_var("option"), BinOp::StrictEq, e_str("error_log")),
            BinOp::And,
            e_binop(e_var("__elephc_shared_ini_previous"), BinOp::StrictEq, e_bool(false)),
        ),
        vec![s_expr(e_call("__elephc_builtin_warning", vec![message]))],
        vec![],
        None,
    )
}

/// Publishes the live `html_errors`, `log_errors` or `error_log` value after a set or a
/// restore, read back from the Core INI store so a refused change keeps the old copy.
///
/// The runtime error emitter reads its own copies, not the store, exactly as the diagnostic
/// writer does for `display_errors`. The two booleans follow php's `zend_ini_parse_bool`:
/// `on`/`yes`/`true` in any case, otherwise a nonzero leading integer.
fn error_ini_sync_arm() -> Stmt {
    let is = |name: &str| e_binop(e_var("option"), BinOp::StrictEq, e_str(name));
    let text = e_var("__elephc_error_ini_text");
    let lower = e_var("__elephc_error_ini_lower");
    let truthy = ["on", "yes", "true"].into_iter()
        .map(|name| e_binop(lower.clone(), BinOp::StrictEq, e_str(name)))
        .chain([e_binop(e_cast(CastType::Int, text.clone()), BinOp::NotEq, e_int(0))])
        .reduce(|left, right| e_binop(left, BinOp::Or, right)).expect("ini bool spellings");
    s_if(
        e_binop(e_binop(is("html_errors"), BinOp::Or, is("log_errors")), BinOp::Or, is("error_log")),
        vec![
            s_assign("__elephc_error_ini_text", e_cast(CastType::String, e_call(
                "__elephc_shared_ini",
                vec![e_int(i64::from(INI_GET)), e_var("option"), e_str(""), e_bool(false)],
            ))),
            s_if(
                is("error_log"),
                vec![s_expr(e_call("__elephc_set_error_ini", vec![e_int(2), e_int(0), text.clone()]))],
                vec![],
                Some(vec![
                    s_assign("__elephc_error_ini_lower", e_call("strtolower", vec![text.clone()])),
                    s_expr(e_call("__elephc_set_error_ini", vec![
                        e_ternary(is("html_errors"), e_int(0), e_int(1)),
                        e_ternary(truthy, e_int(1), e_int(0)),
                        e_str(""),
                    ])),
                ]),
            ),
        ],
        vec![],
        None,
    )
}

/// Mirrors the shared `open_basedir` store into the global the zip prelude reads.
///
/// The zip surface performs its own `open_basedir` checks, and it reads the reserved
/// `$__elephc_zip_open_basedir` global rather than the shared INI store (a zip-only program
/// does not link the INI helper block). `ini_set()` and `ini_restore()` therefore sync that
/// global after the shared store moves; reading it back also covers the configured startup
/// value that `ini_restore()` restores.
fn open_basedir_sync_arm() -> Stmt {
    s_if(
        e_binop(e_var("option"), BinOp::StrictEq, e_str("open_basedir")),
        vec![
            s_assign(
                "__elephc_zip_open_basedir",
                e_cast(
                    CastType::String,
                    e_call(
                        "__elephc_shared_ini",
                        vec![
                            e_int(i64::from(INI_GET)),
                            e_var("option"),
                            e_str(""),
                            e_bool(false),
                        ],
                    ),
                ),
            ),
        ],
        vec![],
        None,
    )
}

/// Returns the startup `memory_limit` text: the last `--ini memory_limit` override exactly as
/// it was spelled, or PHP's compiled default.
///
/// `ini_get()` reports the CONFIGURED string, not a normalized byte count, so the raw spelling
/// (for example `8M`, `-1`, or ` 12M `) has to survive into the injected state helper.
pub(crate) fn memory_limit_initial(overrides: &[(String, String)]) -> String {
    overrides
        .iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case("memory_limit"))
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| "128M".to_string())
}

/// Routes `ini_get('memory_limit')` before the OPcache/session fallbacks.
///
/// `memory_limit` is runtime state rather than a compiled-in report: `ini_set()` moves it, so
/// the answer comes from [`memory_limit_state_decls`]'s hidden static store.
pub(crate) fn memory_limit_get() -> Stmt {
    s_if(
        e_binop(e_var("option"), BinOp::StrictEq, e_str("memory_limit")),
        vec![s_return(e_call("__elephc_memory_limit_raw", vec![]))],
        vec![],
        None,
    )
}

/// Builds the hidden `memory_limit` state helpers used by `ini_get()`, `ini_set()`,
/// `ini_restore()`, and `ini_get_all()`.
///
/// `__elephc_memory_limit_raw(?string $value = null, bool $update = false)` keeps the runtime
/// string in a static local; `$update` distinguishes a read from a write so an empty string
/// (which `ini_set('memory_limit', '')` legitimately stores) is not mistaken for "read only".
/// `__elephc_memory_limit_startup()` and `__elephc_memory_limit_startup_bytes()` expose the
/// compile-time value so restore and `ini_get_all()` can report it without a second parse.
pub(crate) fn memory_limit_state_decls(initial: &str) -> Vec<Stmt> {
    // The startup ceiling is a compile-time constant. `-1` (and `0`) mean "unlimited", which the
    // fixed arena implements as its full capacity in the runtime setter.
    let startup_bytes = match crate::codegen_support::startup_memory_limit_value(initial) {
        Some(bytes) => i64::try_from(bytes).unwrap_or(i64::MAX),
        None => -1,
    };
    vec![
        Stmt::new(StmtKind::ExternGlobalDecl {
            name: REPORTING_TEXT_INVALIDATED.to_string(),
            c_type: CType::Int,
        }, crate::span::Span::synthetic()),
        function("__elephc_memory_limit_raw")
            .param_default("value", t_nullable(TypeExpr::Str), e_null())
            .param_default("update", TypeExpr::Bool, e_bool(false))
            .returns(TypeExpr::Str)
            .body(vec![
                s_static("raw", e_str(initial)),
                s_if(
                    e_var("update"),
                    vec![s_assign(
                        "raw",
                        e_cast(CastType::String, e_var("value")),
                    )],
                    vec![],
                    None,
                ),
                s_return(e_var("raw")),
            ])
            .build(),
        function("__elephc_memory_limit_startup")
            .returns(TypeExpr::Str)
            .returning(e_str(initial))
            .build(),
        function("__elephc_memory_limit_startup_bytes")
            .returns(TypeExpr::Int)
            .returning(e_int(startup_bytes))
            .build(),
    ]
}

/// Assigns `__elephc_ml_current` to php-src's `zend_memory_usage(true)` bucket.
///
/// The allocator reports whole 2 MiB chunks with a 2 MiB floor; `ini_set()` and
/// `ini_restore()` both compare a finite target against that rounded live footprint.
fn memory_limit_live_usage_stmts() -> Vec<Stmt> {
    vec![
        s_assign(
            "__elephc_ml_current",
            e_call("memory_get_usage", vec![]),
        ),
        s_if(
            e_binop(
                e_var("__elephc_ml_current"),
                BinOp::Lt,
                e_int(2_097_152),
            ),
            vec![s_assign("__elephc_ml_current", e_int(2_097_152))],
            vec![],
            Some(vec![s_assign(
                "__elephc_ml_current",
                e_binop(
                    e_call(
                        "intdiv",
                        vec![
                            e_binop(
                                e_var("__elephc_ml_current"),
                                BinOp::Add,
                                e_int(2_097_151),
                            ),
                            e_int(2_097_152),
                        ],
                    ),
                    BinOp::Mul,
                    e_int(2_097_152),
                ),
            )]),
        ),
    ]
}

/// Reinstalls the compile-time `memory_limit` text and ceiling, for `ini_restore()`.
///
/// The startup byte count is baked into the state helper, so restore does not need the runtime
/// quantity parser (which is injected only with the OPcache INI surface). A fixed arena smaller
/// than the compiled default refuses the startup value; the `-1` retry restores that arena's
/// actual ceiling, and the reported text changes only after the setter accepted a request.
pub(crate) fn memory_limit_restore() -> Stmt {
    let restore_message = e_binop(
        e_binop(
            e_binop(
                e_str("Failed to set memory limit to "),
                BinOp::Concat,
                e_var("__elephc_ml_restore_bytes"),
            ),
            BinOp::Concat,
            e_str(" bytes (Current memory usage is "),
        ),
        BinOp::Concat,
        e_binop(
            e_var("__elephc_ml_current"),
            BinOp::Concat,
            e_str(" bytes)"),
        ),
    );
    let mut body = vec![s_assign(
        "__elephc_ml_restore_bytes",
        e_call("__elephc_memory_limit_startup_bytes", vec![]),
    )];
    body.extend(memory_limit_live_usage_stmts());
    // php-src runs the directive's OnUpdateMemoryLimit handler during restore too: a finite
    // startup value below the rounded live footprint is refused, and both the ceiling and
    // the reported raw string stay at their current values.
    body.push(s_if(
        e_binop(
            e_binop(
                e_var("__elephc_ml_restore_bytes"),
                BinOp::StrictNotEq,
                e_neg(e_int(1)),
            ),
            BinOp::And,
            e_binop(
                e_var("__elephc_ml_restore_bytes"),
                BinOp::Lt,
                e_var("__elephc_ml_current"),
            ),
        ),
        vec![
            s_expr(e_call(
                "__elephc_builtin_warning",
                vec![restore_message],
            )),
            s_return_void(),
        ],
        vec![],
        None,
    ));
    body.push(s_assign(
        "__elephc_ml_restore_status",
        e_call(
            "__elephc_set_memory_limit",
            vec![e_var("__elephc_ml_restore_bytes")],
        ),
    ));
    body.push(s_if(
        e_binop(
            e_var("__elephc_ml_restore_status"),
            BinOp::StrictNotEq,
            e_int(0),
        ),
        vec![s_assign(
            "__elephc_ml_restore_status",
            e_call(
                "__elephc_set_memory_limit",
                vec![e_neg(e_int(1))],
            ),
        )],
        vec![],
        None,
    ));
    body.push(s_if(
        e_binop(
            e_var("__elephc_ml_restore_status"),
            BinOp::StrictEq,
            e_int(0),
        ),
        vec![s_expr(e_call(
            "__elephc_memory_limit_raw",
            vec![e_call("__elephc_memory_limit_startup", vec![]), e_bool(true)],
        ))],
        vec![],
        None,
    ));
    body.push(s_return_void());
    s_if(
        e_binop(e_var("option"), BinOp::StrictEq, e_str("memory_limit")),
        body,
        vec![],
        None,
    )
}

/// Handles `ini_set('memory_limit', $value)` with php-src's update-handler rules.
///
/// The value is parsed with the same `zend_ini_parse_quantity` mirror the `opcache.*` arms use;
/// `-1` means unlimited. A finite request below the current live heap usage is refused with
/// PHP's `Failed to set memory limit ...` warning and the previous value stays installed. A
/// finite request above the reserved arena is refused the same way: this runtime cannot grow
/// its reservation, so accepting it would make `ini_get()` report a ceiling the allocator will
/// not honor.
///
/// `ini_set()` returns the PREVIOUS raw string, read before the write.
pub(crate) fn memory_limit_set(web: bool) -> Stmt {
    let message = e_binop(
        e_binop(
            e_binop(
                e_str("Failed to set memory limit to "),
                BinOp::Concat,
                e_var("__elephc_ml_bytes"),
            ),
            BinOp::Concat,
            e_str(" bytes (Current memory usage is "),
        ),
        BinOp::Concat,
        e_binop(
            e_var("__elephc_ml_current"),
            BinOp::Concat,
            e_str(" bytes)"),
        ),
    );
    let warning = if web {
        s_expr(e_call(
            "__elephc_web_trigger_error",
            vec![message, e_const("E_WARNING")],
        ))
    } else {
        s_expr(e_call("__elephc_builtin_warning", vec![message]))
    };
    let arena_message = e_binop(
        e_binop(
            e_str("Failed to set memory limit to "),
            BinOp::Concat,
            e_var("__elephc_ml_bytes"),
        ),
        BinOp::Concat,
        e_str(
            " bytes (the runtime heap arena cannot grow; rebuild with a larger --heap-size)",
        ),
    );
    let arena_warning = if web {
        s_expr(e_call(
            "__elephc_web_trigger_error",
            vec![arena_message, e_const("E_WARNING")],
        ))
    } else {
        s_expr(e_call("__elephc_builtin_warning", vec![arena_message]))
    };
    let quantity_message = e_binop(
        e_str("Invalid \"memory_limit\" setting. "),
        BinOp::Concat,
        e_var("__elephc_ml_diag"),
    );
    let quantity_warning = if web {
        s_expr(e_call(
            "__elephc_web_trigger_error",
            vec![quantity_message, e_const("E_WARNING")],
        ))
    } else {
        s_expr(e_call("__elephc_builtin_warning", vec![quantity_message]))
    };
    s_if(
        e_binop(e_var("option"), BinOp::StrictEq, e_str("memory_limit")),
        vec![
            s_assign(
                "__elephc_ml_raw",
                e_cast(CastType::String, e_var("value")),
            ),
            s_assign(
                "__elephc_ml_result",
                e_call(
                    "__elephc_ini_uquantity",
                    vec![e_var("__elephc_ml_raw")],
                ),
            ),
            s_assign(
                "__elephc_ml_bytes",
                e_cast(
                    CastType::Int,
                    e_index(e_var("__elephc_ml_result"), e_int(0)),
                ),
            ),
            s_assign(
                "__elephc_ml_diag",
                e_cast(
                    CastType::String,
                    e_index(e_var("__elephc_ml_result"), e_int(1)),
                ),
            ),
            s_if(
                e_binop(
                    e_var("__elephc_ml_diag"),
                    BinOp::StrictNotEq,
                    e_str(""),
                ),
                vec![quantity_warning],
                vec![],
                None,
            ),
            // php-src compares against `zend_memory_usage(true)`, whose allocator reports
            // whole 2 MiB chunks. Round the live footprint the same way; the 2 MiB floor is
            // also why `0` and `1M` are refused at startup even when almost nothing is live.
            s_assign(
                "__elephc_ml_current",
                e_call("memory_get_usage", vec![]),
            ),
            s_if(
                e_binop(
                    e_var("__elephc_ml_current"),
                    BinOp::Lt,
                    e_int(2_097_152),
                ),
                vec![s_assign("__elephc_ml_current", e_int(2_097_152))],
                vec![],
                Some(vec![s_assign(
                    "__elephc_ml_current",
                    e_binop(
                        e_call(
                            "intdiv",
                            vec![
                                e_binop(
                                    e_var("__elephc_ml_current"),
                                    BinOp::Add,
                                    e_int(2_097_151),
                                ),
                                e_int(2_097_152),
                            ],
                        ),
                        BinOp::Mul,
                        e_int(2_097_152),
                    ),
                )]),
            ),
            // `-1` is the only unlimited spelling; every finite value must be at least the
            // current real usage.
            s_if(
                e_binop(
                    e_binop(
                        e_var("__elephc_ml_bytes"),
                        BinOp::StrictNotEq,
                        e_neg(e_int(1)),
                    ),
                    BinOp::And,
                    e_binop(
                        e_var("__elephc_ml_bytes"),
                        BinOp::Lt,
                        e_var("__elephc_ml_current"),
                    ),
                ),
                vec![warning, s_return(e_bool(false))],
                vec![],
                None,
            ),
            s_assign(
                "__elephc_ml_status",
                e_call(
                    "__elephc_set_memory_limit",
                    vec![e_var("__elephc_ml_bytes")],
                ),
            ),
            // The fixed arena cannot grow, so a finite request above `_heap_max` is refused
            // instead of being silently clamped behind an inflated `ini_get()` answer.
            s_if(
                e_binop(
                    e_var("__elephc_ml_status"),
                    BinOp::StrictNotEq,
                    e_int(0),
                ),
                vec![arena_warning, s_return(e_bool(false))],
                vec![],
                None,
            ),
            s_assign(
                "__elephc_ml_previous",
                e_call("__elephc_memory_limit_raw", vec![]),
            ),
            s_expr(e_call(
                "__elephc_memory_limit_raw",
                vec![e_var("__elephc_ml_raw"), e_bool(true)],
            )),
            s_return(e_var("__elephc_ml_previous")),
        ],
        vec![],
        None,
    )
}

/// Builds `ini_alter()`, php-src's alias of `ini_set()`, answered by the injected `ini_set()`.
pub(crate) fn alter_declaration() -> Stmt {
    function("ini_alter")
        .param("option", TypeExpr::Str)
        .param(
            "value",
            t_union(vec![TypeExpr::Str, TypeExpr::Int, TypeExpr::Float, TypeExpr::Bool, TypeExpr::Void]),
        )
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![s_return(e_call("ini_set", vec![e_var("option"), e_var("value")]))])
        .build()
}

/// Handles mbstring's explicit extension filter before legacy unknown-module diagnostics.
pub(crate) fn all_prefix() -> Vec<Stmt> {
    ["mbstring"].into_iter().map(|module| s_if(
        e_binop(e_var("extension"), BinOp::StrictEq, e_str(module)),
        vec![s_return(e_cast(CastType::Array, all(module, e_var("details"))))], vec![], None,
    )).collect()
}

/// Builds the same extension filtering and sorted enumeration around CLI or session-aware legacy rows.
pub(crate) fn all_declaration(web: bool) -> Stmt {
    let mut unsupported = e_binop(e_binop(e_var("extension"), BinOp::StrictNotEq, e_null()), BinOp::And,
        e_binop(e_var("extension"), BinOp::StrictNotEq, e_str("zend opcache")));
    unsupported = e_binop(unsupported, BinOp::And, e_binop(e_var("extension"), BinOp::StrictNotEq, e_str("core")));
    if web { unsupported = e_binop(unsupported, BinOp::And,
        e_binop(e_var("extension"), BinOp::StrictNotEq, e_str("session"))); }
    let legacy = |details| e_call(match (web, details) {
        (true, true) => "__elephc_ini_all_details", (true, false) => "__elephc_ini_all_plain",
        (false, true) => "__elephc_opcache_ini_all_details", (false, false) => "__elephc_opcache_ini_all_plain",
    }, if web { vec![e_var("extension")] } else { vec![] });
    let mut body = all_prefix();
    body.push(s_if(
        e_binop(e_var("extension"), BinOp::StrictEq, e_str("standard")),
        vec![s_if(e_var("details"), standard_all(true), vec![], None)]
            .into_iter()
            .chain(standard_all(false))
            .collect(),
        vec![],
        None,
    ));
    let message = e_binop(e_binop(e_str("ini_get_all(): Extension \""), BinOp::Concat,
        e_var("extension")), BinOp::Concat, e_str("\" cannot be found"));
    let warning = if web { e_call("__elephc_web_trigger_error", vec![message, e_const("E_WARNING")]) }
        else { e_call("fwrite", vec![e_const("STDERR"), e_binop(e_binop(e_str("Warning: "), BinOp::Concat, message),
            BinOp::Concat, e_str("\n"))]) };
    body.push(s_if(unsupported, vec![
        s_if(e_call("__elephc_ini_module_known", vec![e_var("extension")]), vec![s_return(e_array(vec![]))], vec![], None),
        s_expr(warning),
        s_return(e_bool(false)),
    ], vec![], None));
    body.push(s_if(e_var("details"), all_result(legacy(true), true), vec![], None));
    body.extend(all_result(legacy(false), false));
    function("ini_get_all")
        .param_default("extension", t_nullable(TypeExpr::Str), e_null())
        .param_default("details", TypeExpr::Bool, e_bool(true))
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(body).build()
}

/// Adds shared rows for null/Core enumeration and sorts the final combined result.
pub(crate) fn all_result(legacy: Expr, details: bool) -> Vec<Stmt> {
    let suffix = if details { "details" } else { "plain" };
    let result = format!("__elephc_shared_all_{suffix}");
    let mut body = vec![s_assign(&result, e_array(vec![]))];
    for (index, source) in [all("core", e_bool(details)), all("mbstring", e_bool(details)), legacy.clone()].into_iter().enumerate() {
        let key = format!("__elephc_shared_key_{suffix}_{index}");
        let value = format!("__elephc_shared_value_{suffix}_{index}");
        body.push(s_foreach(source, Some(&key), &value, vec![
            s_array_assign(&result, e_cast(CastType::String, e_var(&key)), e_var(&value)),
        ]));
    }
    // `memory_limit` is a Core directive whose local value moves at runtime, so it cannot come
    // from the static Core catalog. It joins only the null/Core filters, as in php-src.
    let memory_limit_row = if details {
        e_array_assoc(vec![
            (e_str("global_value"), e_call("__elephc_memory_limit_startup", vec![])),
            (e_str("local_value"), e_call("__elephc_memory_limit_raw", vec![])),
            (e_str("access"), e_int(7)),
        ])
    } else {
        e_call("__elephc_memory_limit_raw", vec![])
    };
    // `include_path` and `max_execution_time` move at runtime too, through native directives.
    let include_path = e_cast(CastType::String, e_call("get_include_path", vec![]));
    let include_path_row = if details {
        e_array_assoc(vec![
            (e_str("global_value"), e_str(&crate::codegen_support::startup_include_path())),
            (e_str("local_value"), include_path),
            (e_str("access"), e_int(7)),
        ])
    } else {
        include_path
    };
    let time_limit = e_call("__elephc_ini_time_limit_get", vec![]);
    let time_limit_row = if details {
        e_array_assoc(vec![
            (e_str("global_value"), e_str(&crate::codegen_support::startup_max_execution_time())),
            (e_str("local_value"), time_limit),
            (e_str("access"), e_int(7)),
        ])
    } else {
        time_limit
    };
    body.push(s_if(
        e_binop(
            e_binop(e_var("extension"), BinOp::StrictEq, e_null()),
            BinOp::Or,
            e_binop(e_var("extension"), BinOp::StrictEq, e_str("core")),
        ),
        vec![
            s_array_assign(&result, e_str("memory_limit"), memory_limit_row),
            s_array_assign(&result, e_str("include_path"), include_path_row),
            s_array_assign(&result, e_str("max_execution_time"), time_limit_row),
            s_array_assign(&result, e_str("browscap"), browscap_row(details)),
        ]
        .into_iter()
        // `zend.assertions` is a Core directive and the `assert.*` ones belong to `standard`;
        // the null and Core filters are both unfiltered, so both list all six.
        .chain(assertion_rows(&result, details, &[0]))
        .chain(assertion_rows(&result, details, &STANDARD_ASSERTION_INDEXES))
        // The `highlight.*` directives are Core directives as well.
        .chain(highlight_rows(&result, details))
        .collect(),
        vec![],
        None,
    ));
    body.push(s_expr(e_call("ksort", vec![e_var(&result)])));
    body.push(s_return(e_var(&result)));
    // PHP's Core module number is zero, so its explicit name also disables per-module filtering.
    vec![s_if(e_binop(e_binop(e_var("extension"), BinOp::StrictEq, e_null()), BinOp::Or,
        e_binop(e_var("extension"), BinOp::StrictEq, e_str("core"))), body, vec![], None), s_return(legacy)]
}

/// Forms one typed internal invocation without redeclaring metadata or exposing bridge operations publicly.
fn all(module: &str, details: Expr) -> Expr {
    e_call("__elephc_shared_ini", vec![e_int(i64::from(INI_GET_ALL)), e_str(module), e_str(""), details])
}
