//! Purpose:
//! Scans the program for compile-time constants used by lowering and codegen.
//! Seeds the constant map with builtin and user-defined constant values.
//!
//! Called from:
//! - `crate::ir_lower::program` through `crate::codegen::collect_constants`.
//!
//! Key details:
//! - The scan must not evaluate PHP side effects; it only recognizes declarations and literal `define()` calls.
//! - The `--web` catch-all `try` around the top level is transparent to the scan.
//! - AST tail sinking keeps the statements `stmt_declares_scanned_constant` names singular, so
//!   an optimized top level still holds them.

use std::collections::HashMap;

use elephc_builtin_contract::{lookup_constant, ConstValue};

use elephc_core::platform::{Platform, Target};
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, Program, Stmt, StmtKind};
use elephc_core::iconv_constants::{iconv_impl, ICONV_VERSION};
use elephc_core::pcntl_constants::pcntl_int_constants;
use elephc_core::predefined_constants::{literal_of, php_type_of, registered_constants};
use elephc_core::value_model::PhpType;

/// Seeds the constant map with built-in PHP constants and user-defined constants.
///
/// Every builtin constant comes from the shared catalog (`elephc_builtin_contract::constants()`,
/// read through `types::predefined_constants`): fixed values are materialized as literals
/// straight from their contract, while the TARGET- AND PROFILE-DEPENDENT ones
/// (`ConstValue::TargetDependent`: `PHP_OS`, the `PHP_VERSION*` / `PHP_SAPI` version surface,
/// `DIRECTORY_SEPARATOR`, `E_ALL`, the platform-specific `FNM_*` flags,
/// `ICONV_IMPL` / `ICONV_VERSION`)
/// are computed here under their catalogued names. The version surface reads the compilation's
/// `--php-version` profile and `--web` mode from the codegen thread-local pair
/// (`compile_php_version` / `compile_is_web_sapi`) rather than from a parameter, because this
/// function sits under `ir_lower::lower` which does not carry the profile. See
/// `web_prelude::PhpVersion::version_string` for the version rule and `web_prelude::sapi_name`
/// for the SAPI mapping. `every_target_dependent_constant_is_computed` pins this function
/// against the catalog so no such name can be left without a value.
///
/// User constants come from `const` declarations and `define()` calls discovered by
/// `collect_constant_decls`; a builtin name always wins over a user declaration of it.
pub fn collect_constants(
    program: &Program,
    target: Target,
) -> HashMap<String, (ExprKind, PhpType)> {
    let target_platform = target.platform;
    let mut constants = HashMap::new();
    for constant in registered_constants() {
        let value = elephc_builtin_contract::core_environment_constant(
            constant.name, target.platform == Platform::MacOS,
        ).unwrap_or(constant.value);
        if let Some(literal) = literal_of(value) {
            constants.insert(
                constant.name.to_string(),
                (literal, php_type_of(value)),
            );
        }
    }
    // The runtime materializer replaces this metadata slot at every observable fetch.
    constants.insert("PHP_BINARY".to_string(), (ExprKind::StringLiteral(String::new()), PhpType::Str));
    let php_version = elephc_core::compile_context::compile_php_version();
    let (fnm_noescape, fnm_pathname) = match target_platform {
        Platform::MacOS => (1, 2),
        Platform::Linux => (2, 1),
        Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
    };
    let str_const = |value: String| (ExprKind::StringLiteral(value), PhpType::Str);
    let int_const = |value: i64| (ExprKind::IntLiteral(value), PhpType::Int);
    let computed = [
        ("PHP_OS", str_const(target_platform.php_os_name().to_string())),
        ("PHP_OS_FAMILY", str_const(target_platform.php_os_family_name().to_string())),
        ("PHP_VERSION", str_const(php_version.version_string().to_string())),
        ("PHP_VERSION_ID", int_const(i64::from(php_version.version_id()))),
        ("PHP_MAJOR_VERSION", int_const(i64::from(php_version.major()))),
        ("PHP_MINOR_VERSION", int_const(i64::from(php_version.minor()))),
        ("PHP_RELEASE_VERSION", int_const(i64::from(php_version.release()))),
        ("PHP_EXTRA_VERSION", str_const(php_version.extra_version().to_string())),
        ("E_ALL", int_const(php_version.error_reporting_mask())),
        (
            "PHP_SAPI",
            str_const(
                elephc_preludes::web_prelude::sapi_name(elephc_core::compile_context::compile_is_web_sapi())
                    .to_string(),
            ),
        ),
        ("DIRECTORY_SEPARATOR", str_const(std::path::MAIN_SEPARATOR.to_string())),
        ("MSG_EAGAIN", int_const(if target_platform == Platform::MacOS { 35 } else { 11 })),
        ("MSG_ENOMSG", int_const(if target_platform == Platform::MacOS { 91 } else { 42 })),
        // C `char` is unsigned only on Linux AArch64; Apple's arm64 ABI keeps it signed.
        ("CHAR_MAX", int_const(if target_platform == Platform::Linux && target.arch == elephc_core::platform::Arch::AArch64 { 255 } else { 127 })),
        ("FNM_NOESCAPE", int_const(fnm_noescape)),
        ("FNM_PATHNAME", int_const(fnm_pathname)),
        ("CODESET", int_const(match target_platform { Platform::MacOS => 0, Platform::Linux => 14, Platform::Windows => panic!("Windows target is not yet supported (see issue #379)") })),
        ("LC_ALL", int_const(i64::from(target_platform.lc_all()))),
        ("LC_COLLATE", int_const(match target_platform { Platform::MacOS => 1, Platform::Linux => 3, Platform::Windows => panic!("Windows target is not yet supported (see issue #379)") })),
        ("LC_CTYPE", int_const(i64::from(target_platform.lc_ctype()))),
        ("LC_MESSAGES", int_const(match target_platform { Platform::MacOS => 6, Platform::Linux => 5, Platform::Windows => panic!("Windows target is not yet supported (see issue #379)") })),
        ("LC_MONETARY", int_const(match target_platform { Platform::MacOS => 3, Platform::Linux => 4, Platform::Windows => panic!("Windows target is not yet supported (see issue #379)") })),
        ("LC_NUMERIC", int_const(match target_platform { Platform::MacOS => 4, Platform::Linux => 1, Platform::Windows => panic!("Windows target is not yet supported (see issue #379)") })),
        ("LC_TIME", int_const(match target_platform { Platform::MacOS => 5, Platform::Linux => 2, Platform::Windows => panic!("Windows target is not yet supported (see issue #379)") })),
        ("ICONV_IMPL", str_const(iconv_impl(target_platform == Platform::MacOS).to_string())),
        ("ICONV_VERSION", str_const(ICONV_VERSION.to_string())),
    ];
    for (name, value) in computed {
        debug_assert!(
            matches!(
                lookup_constant(name).map(|constant| constant.value),
                Some(ConstValue::TargetDependent(_))
            ),
            "{name} is computed by prescan but the catalog does not mark it TargetDependent"
        );
        constants.insert(name.to_string(), value);
    }
    for (name, value) in pcntl_int_constants(target) {
        constants.insert(
            (*name).to_string(),
            (ExprKind::IntLiteral(*value), PhpType::Int),
        );
    }
    collect_constant_decls(program, &mut constants);
    fold_const_ref_values(&mut constants);
    constants
}

/// Replaces `ConstRef` leaves in constant value expressions with the literal they name.
///
/// A user constant may alias another constant — `use const NAN as PHP_NAN; const NAN =
/// PHP_NAN;` — and the alias survives name resolution as a `ConstRef`. Consumers that
/// materialize a constant's value expression directly (`get_defined_constants()`,
/// `defined()`, `constant()`) only understand literals, so an unresolved alias there was a
/// hard codegen error even though the declaration is legal PHP.
///
/// Folding happens after every declaration is registered, so aliases resolve regardless of
/// declaration order. A reference cycle (`const A = B; const B = A;`) leaves the leaf in
/// place, which keeps the previous (diagnostic) behaviour instead of looping.
fn fold_const_ref_values(constants: &mut HashMap<String, (ExprKind, PhpType)>) {
    let snapshot = constants.clone();
    let folded = constants
        .iter()
        .filter_map(|(name, (value, _))| {
            let mut visiting = vec![name.clone()];
            let resolved = fold_constant_refs(value, &snapshot, &mut visiting);
            (resolved != *value).then(|| (name.clone(), resolved))
        })
        .collect::<Vec<_>>();
    for (name, value) in folded {
        let ty = constant_expr_type(&value);
        constants.insert(name, (value, ty));
    }
}

/// Recursively resolves `ConstRef` leaves, including inside negations and array literals.
fn fold_constant_refs(
    value: &ExprKind,
    table: &HashMap<String, (ExprKind, PhpType)>,
    visiting: &mut Vec<String>,
) -> ExprKind {
    match value {
        ExprKind::ConstRef(name) => {
            let key = name.as_str().to_string();
            // `PHP_BINARY` must stay a REFERENCE: its metadata slot is a compile-time
            // placeholder that the runtime materializer replaces at every observable fetch,
            // so folding it here would freeze an alias such as `const P = PHP_BINARY;` to
            // the placeholder instead of the running program's path.
            if elephc_builtin_contract::canonical_constant_name(name.as_str()) == "PHP_BINARY" {
                return value.clone();
            }
            if visiting.iter().any(|seen| seen == &key) {
                return value.clone();
            }
            let Some((target, _)) = table.get(&key) else {
                return value.clone();
            };
            visiting.push(key);
            let resolved = fold_constant_refs(target, table, visiting);
            visiting.pop();
            resolved
        }
        ExprKind::Negate(inner) => {
            ExprKind::Negate(Box::new(Expr::new(
                fold_constant_refs(&inner.kind, table, visiting),
                inner.span,
            )))
        }
        ExprKind::ArrayLiteral(items) => ExprKind::ArrayLiteral(
            items
                .iter()
                .map(|item| {
                    Expr::new(fold_constant_refs(&item.kind, table, visiting), item.span)
                })
                .collect(),
        ),
        ExprKind::ArrayLiteralAssoc(items) => ExprKind::ArrayLiteralAssoc(
            items
                .iter()
                .map(|(key, value)| {
                    (
                        Expr::new(fold_constant_refs(&key.kind, table, visiting), key.span),
                        Expr::new(fold_constant_refs(&value.kind, table, visiting), value.span),
                    )
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// Recursively scans statements for user-defined constant declarations.
///
/// Visits `const` declarations and `define()` function calls, inserting each
/// constant's name, expression, and inferred type into `constants`. Skips nested
/// functions/classes; only processes statement bodies at the top level and within
/// `IncludeOnceGuard`, synthetic bodies, or the `--web` catch-all `try`.
fn collect_constant_decls(
    stmts: &[Stmt],
    constants: &mut HashMap<String, (ExprKind, PhpType)>,
) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::ConstDecl { name, value } => {
                // A user constant whose initializer names an already-known constant keeps that
                // constant's value: `const X = MT_RAND_PHP;` then reads as the literal `1`
                // instead of re-evaluating the (deprecated) read at every use.
                //
                // Folding only feeds this READ map: the declaration statement still lowers its
                // original `ConstRef(MT_RAND_PHP)` and fires the one deprecation there, and an
                // alias chain (`const X = Y;` where `Y = MT_RAND_PHP`) inherits the folded
                // value without re-deprecating. Runtime-materialized observables such as
                // `PHP_BINARY` are excluded below because their value is not known yet.
                let resolved = match &value.kind {
                    // `PHP_BINARY` is only a placeholder until the runtime materializer
                    // resolves it per fetch; folding an alias to that placeholder would
                    // replace the executable path with an empty string.
                    ExprKind::ConstRef(reference)
                        if reference.as_str().trim_start_matches('\\') != "PHP_BINARY" =>
                    {
                        constants
                            .get(reference.as_str().trim_start_matches('\\'))
                            .cloned()
                            .unwrap_or_else(|| {
                                (value.kind.clone(), constant_expr_type(&value.kind))
                            })
                    }
                    _ => (value.kind.clone(), constant_expr_type(&value.kind)),
                };
                constants.entry(name.clone()).or_insert(resolved);
            }
            StmtKind::ExprStmt(_) => {
                if let Some((const_name, value)) = literal_define(stmt) {
                    constants.entry(const_name.to_string()).or_insert((
                        value.kind.clone(),
                        constant_expr_type(&value.kind),
                    ));
                }
            }
            StmtKind::IncludeOnceGuard { body, .. } | StmtKind::Synthetic(body) => {
                collect_constant_decls(body, constants);
            }
            // `--web` runs the whole top level inside this catch-all, which must not hide its
            // `define()` calls: they stay top-level statements, exactly as without `--web`.
            StmtKind::Try { try_body, catches, .. }
                if catches.iter().any(|clause| elephc_preludes::web_prelude::answers_uncaught(&clause.body)) =>
            {
                collect_constant_decls(try_body, constants);
            }
            _ => {}
        }
    }
}

/// Returns the name and value of a `define("NAME", value)` statement the scan registers.
fn literal_define(stmt: &Stmt) -> Option<(&str, &Expr)> {
    let StmtKind::ExprStmt(expr) = &stmt.kind else { return None };
    let ExprKind::FunctionCall { name, args } = &expr.kind else { return None };
    if name.as_str() != "define" || args.len() != 2 {
        return None;
    }
    let ExprKind::StringLiteral(const_name) = &args[0].kind else { return None };
    Some((const_name, &args[1]))
}

/// Returns whether `stmt` declares a constant the scan reads only where it stands.
///
/// A `const` declaration or a literal `define()` call is registered at the top level and in
/// the bodies the scan enters. A pass that moves one into an `if` branch, as AST tail sinking
/// would, hides it: reads in functions then lower without its value or type.
pub fn stmt_declares_scanned_constant(stmt: &Stmt) -> bool {
    matches!(stmt.kind, StmtKind::ConstDecl { .. }) || literal_define(stmt).is_some()
}

/// Infers the `PhpType` for a constant expression from its `ExprKind` variant.
///
/// Returns `PhpType::Int` as a fallback for unsupported expression kinds.
/// Does not evaluate the expression; only maps literal variants to their types.
fn constant_expr_type(kind: &ExprKind) -> PhpType {
    match kind {
        ExprKind::IntLiteral(_) => PhpType::Int,
        ExprKind::FloatLiteral(_) => PhpType::Float,
        ExprKind::StringLiteral(_) => PhpType::Str,
        ExprKind::BoolLiteral(_) => PhpType::Bool,
        ExprKind::Null => PhpType::Void,
        _ => PhpType::Int,
    }
}


