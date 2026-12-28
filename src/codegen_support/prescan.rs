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

use std::collections::{HashMap, HashSet};

use elephc_builtin_contract::{lookup_constant, ConstValue};

use crate::codegen_support::platform::{Platform, Target};
use crate::parser::ast::{Expr, ExprKind, Program, Stmt, StmtKind};
use crate::types::iconv_constants::{iconv_impl, ICONV_VERSION};
use crate::types::pcntl_constants::pcntl_int_constants;
use crate::types::predefined_constants::{literal_of, php_type_of, registered_constants};
use crate::types::PhpType;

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
pub(crate) fn collect_constants(
    program: &Program,
    target: Target,
) -> (HashMap<String, (ExprKind, PhpType)>, HashMap<String, Vec<PhpType>>) {
    // Conditional-position define types recorded by the walk below; cleared per call so two
    // scans in one thread never share state.
    CONDITIONAL_CONSTANT_TYPES.with(|slot| slot.borrow_mut().clear());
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
    let php_version = crate::codegen_support::compile_php_version();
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
                crate::web_prelude::sapi_name(crate::codegen_support::compile_is_web_sapi())
                    .to_string(),
            ),
        ),
        ("DIRECTORY_SEPARATOR", str_const(std::path::MAIN_SEPARATOR.to_string())),
        ("MSG_EAGAIN", int_const(if target_platform == Platform::MacOS { 35 } else { 11 })),
        ("MSG_ENOMSG", int_const(if target_platform == Platform::MacOS { 91 } else { 42 })),
        // C `char` is unsigned only on Linux AArch64; Apple's arm64 ABI keeps it signed.
        ("CHAR_MAX", int_const(if target_platform == Platform::Linux && target.arch == crate::codegen_support::platform::Arch::AArch64 { 255 } else { 127 })),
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
    let mut identities = constants.keys().map(|name| elephc_builtin_contract::constant_definition_key(name)).collect();
    collect_constant_decls(program, &mut constants, &mut identities);
    fold_const_ref_values(&mut constants);
    // A name with a conditional define may also have unconditional declarations (a later
    // `const`, an earlier top-level define): whichever wins the runtime guard sets the flag
    // with ITS type, so every read-map declaration of a conditionally-defined name joins the
    // recorded types — otherwise the fetch would load the slot with the wrong type.
    CONDITIONAL_CONSTANT_TYPES.with(|slot| {
        let mut types = slot.borrow_mut();
        for (name, (_, ty)) in &constants {
            let key = elephc_builtin_contract::constant_definition_key(name);
            if let Some(entry) = types.get_mut(&key) {
                if !entry.contains(ty) {
                    entry.push(ty.clone());
                }
            }
        }
    });
    let conditional_types = CONDITIONAL_CONSTANT_TYPES.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
    (constants, conditional_types)
}

thread_local! {
    /// Types of constants whose only scanned `define()` sits in a position that may not run
    /// (a ternary arm, a short-circuit right side, a match arm, a loop update, ...), keyed by
    /// definition key. Every declaration of the name registers its value type (deduplicated):
    /// when the declarations disagree, the runtime flag tag decides which type a read loads.
    /// Lowering arbitrates reads of these names at runtime through the `define()` flag
    /// instead of folding a value for a constant that may never exist.
    /// Internal to [`collect_constants`]; body-position defines the scan cannot see are
    /// recorded at lowering time through `ir_lower::program_eval::record_conditional_constant`.
    static CONDITIONAL_CONSTANT_TYPES: std::cell::RefCell<HashMap<String, Vec<PhpType>>> =
        std::cell::RefCell::new(HashMap::new());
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
    identities: &mut HashSet<String>,
) {
    for stmt in stmts {
        // A `define()` nested inside another expression (`var_dump(define("X", 1))`,
        // `$a = define(...)`) runs when this statement runs, so the read map must see it
        // in source order too — otherwise a later `const` of the same name folds reads to
        // its own value while the runtime guard keeps the define's.
        collect_nested_defines_stmt(stmt, constants, identities, false);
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
                insert_constant_once(constants, identities, name, &resolved.0);
            }
            StmtKind::ExprStmt(_) => {
                if let Some((const_name, value)) = literal_define(stmt) {
                    insert_constant_once(constants, identities, const_name, &value.kind);
                }
            }
            StmtKind::IncludeOnceGuard { body, .. } | StmtKind::Synthetic(body) => {
                collect_constant_decls(body, constants, identities);
            }
            // `--web` runs the whole top level inside this catch-all, which must not hide its
            // `define()` calls: they stay top-level statements, exactly as without `--web`.
            StmtKind::Try { try_body, catches, .. }
                if catches.iter().any(|clause| crate::web_prelude::answers_uncaught(&clause.body)) =>
            {
                collect_constant_decls(try_body, constants, identities);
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
pub(crate) fn stmt_declares_scanned_constant(stmt: &Stmt) -> bool {
    matches!(stmt.kind, StmtKind::ConstDecl { .. }) || literal_define(stmt).is_some()
}

/// Keeps the first registration identity while preserving its original inventory spelling.
fn insert_constant_once(
    constants: &mut HashMap<String, (ExprKind, PhpType)>,
    identities: &mut HashSet<String>,
    name: &str,
    value: &ExprKind,
) {
    let key = elephc_builtin_contract::constant_definition_key(name);
    if !identities.insert(key) {
        return;
    }
    constants.insert(name.to_string(), (value.clone(), constant_expr_type(value)));
}


/// Walks one statement's own expressions and branch bodies for nested literal `define()` calls.
///
/// Function and closure bodies stay out of the walk (their defines are a pre-existing
/// divergence class the checker already refuses on fetch). Branch bodies are walked with
/// `conditional` raised: a define inside a branch that may not run claims the definition
/// identity and its value type without joining the read map, so reads arbitrate at runtime
/// through the `define()` flag instead of folding a phantom. Conditions and assigned values
/// run with the statement and keep the caller's flag.
///
/// `conditional` marks expressions that run only when an outer branch takes them (a loop
/// update, an elseif condition, a branch body, ...). A define there may never run, so it
/// claims the definition identity without joining the read map and reads stay on the runtime
/// slot.
fn collect_nested_defines_stmt(
    stmt: &Stmt,
    constants: &mut HashMap<String, (ExprKind, PhpType)>,
    identities: &mut HashSet<String>,
    conditional: bool,
) {
    use StmtKind::*;
    match &stmt.kind {
        ExprStmt(expr) | Echo(expr) | Throw(expr) => {
            collect_nested_defines_expr(expr, constants, identities, conditional)
        }
        Assign { value, .. }
        | RefAssign { source: value, .. }
        | ArrayPush { value, .. }
        | TypedAssign { value, .. }
        | ListUnpack { value, .. }
        | StaticVar { init: value, .. }
        | ConstDecl { value, .. }
        | Return(Some(value)) => collect_nested_defines_expr(value, constants, identities, conditional),
        ArrayAssign { index, value, .. } => {
            collect_nested_defines_expr(index, constants, identities, conditional);
            collect_nested_defines_expr(value, constants, identities, conditional);
        }
        NestedArrayAssign { target, value } => {
            collect_nested_defines_expr(target, constants, identities, conditional);
            collect_nested_defines_expr(value, constants, identities, conditional);
        }
        If { condition, then_body, elseif_clauses, else_body } => {
            collect_nested_defines_expr(condition, constants, identities, conditional);
            // Mirror lowering: a provably-true literal condition always runs its then body.
            let then_conditional = conditional || const_truthiness(&condition.kind) != Some(true);
            for stmt in then_body {
                collect_nested_defines_stmt(stmt, constants, identities, then_conditional);
            }
            for (elseif_condition, elseif_body) in elseif_clauses {
                // An elseif clause runs only when every earlier condition failed.
                collect_nested_defines_expr(elseif_condition, constants, identities, true);
                for stmt in elseif_body {
                    collect_nested_defines_stmt(stmt, constants, identities, true);
                }
            }
            if let Some(else_body) = else_body {
                // Mirror lowering: with no elseif clause and a provably-false literal
                // condition, the else body always runs.
                let else_conditional = conditional
                    || !(elseif_clauses.is_empty() && const_truthiness(&condition.kind) == Some(false));
                for stmt in else_body {
                    collect_nested_defines_stmt(stmt, constants, identities, else_conditional);
                }
            }
        }
        While { condition, body } => {
            collect_nested_defines_expr(condition, constants, identities, conditional);
            // The body runs only while the condition holds.
            for stmt in body {
                collect_nested_defines_stmt(stmt, constants, identities, true);
            }
        }
        DoWhile { body, condition } => {
            // The body runs at least once when the statement is reached.
            for stmt in body {
                collect_nested_defines_stmt(stmt, constants, identities, conditional);
            }
            collect_nested_defines_expr(condition, constants, identities, conditional)
        }
        For { init, condition, update, body } => {
            if let Some(init) = init {
                collect_nested_defines_stmt(init, constants, identities, conditional);
            }
            if let Some(condition) = condition {
                collect_nested_defines_expr(condition, constants, identities, conditional);
            }
            if let Some(update) = update {
                // The update runs only after an iteration ran.
                collect_nested_defines_stmt(update, constants, identities, true);
            }
            // The body runs only after the condition held at least once.
            for stmt in body {
                collect_nested_defines_stmt(stmt, constants, identities, true);
            }
        }
        Foreach { array, body, .. } => {
            collect_nested_defines_expr(array, constants, identities, conditional);
            // The body runs only for an iterated element.
            for stmt in body {
                collect_nested_defines_stmt(stmt, constants, identities, true);
            }
        }
        Switch { subject, cases, default } => {
            collect_nested_defines_expr(subject, constants, identities, conditional);
            for (index, (conditions, body)) in cases.iter().enumerate() {
                for condition in conditions {
                    // A case condition runs only when no earlier case matched; the first
                    // case's conditions always run when the switch is reached.
                    let case_conditional = conditional || index > 0;
                    collect_nested_defines_expr(condition, constants, identities, case_conditional);
                }
                // A case body runs only when its case matched.
                for stmt in body {
                    collect_nested_defines_stmt(stmt, constants, identities, true);
                }
            }
            if let Some(default_body) = default {
                // The default body runs only when no case matched.
                for stmt in default_body {
                    collect_nested_defines_stmt(stmt, constants, identities, true);
                }
            }
        }
        Try { try_body, catches, finally_body } => {
            // The --web catch-all wraps the whole top level: its body is top-level code and
            // an abnormal exit ends the request, so its defines fold unconditionally. An
            // ordinary try body is a may-not-run position — an exception thrown before a
            // define skips it while execution continues after the catch — so its defines
            // are conditional exactly like branch bodies. A catch body only runs on a
            // throw; the finally body always runs, so it inherits the surrounding
            // conditionality.
            let body_conditional = conditional
                || !catches
                    .iter()
                    .any(|clause| crate::web_prelude::answers_uncaught(&clause.body));
            for stmt in try_body {
                collect_nested_defines_stmt(stmt, constants, identities, body_conditional);
            }
            for catch in catches {
                for stmt in &catch.body {
                    collect_nested_defines_stmt(stmt, constants, identities, true);
                }
            }
            if let Some(finally_body) = finally_body {
                for stmt in finally_body {
                    collect_nested_defines_stmt(stmt, constants, identities, conditional);
                }
            }
        }
        Include { path, .. } => collect_nested_defines_expr(path, constants, identities, conditional),
        PropertyAssign { object, value, .. } | PropertyArrayPush { object, value, .. } => {
            collect_nested_defines_expr(object, constants, identities, conditional);
            collect_nested_defines_expr(value, constants, identities, conditional);
        }
        PropertyArrayAssign { object, index, value, .. } => {
            collect_nested_defines_expr(object, constants, identities, conditional);
            collect_nested_defines_expr(index, constants, identities, conditional);
            collect_nested_defines_expr(value, constants, identities, conditional);
        }
        StaticPropertyAssign { value, .. } | StaticPropertyArrayPush { value, .. } => {
            collect_nested_defines_expr(value, constants, identities, conditional)
        }
        StaticPropertyArrayAssign { index, value, .. } => {
            collect_nested_defines_expr(index, constants, identities, conditional);
            collect_nested_defines_expr(value, constants, identities, conditional);
        }
        _ => {}
    }
}

/// Records one nested `define("NAME", value)` call found in an expression tree.
///
/// A foldable value in a position that always runs joins the read map like a top-level
/// define. Anything else — a runtime-evaluated value, or any define in a position that runs
/// only when an outer branch takes it (a ternary arm, a short-circuit right side, a match
/// arm, nullsafe arguments, a loop update, ...) — only claims the definition identity, so a
/// later `const` or `define()` of the same name still warns and keeps the first value while
/// reads take the runtime slot and the runtime guard arbitrates. A define in a branch that
/// never runs therefore never folds a phantom value.
///
/// `conditional` marks expressions that run only when an outer branch takes them.
fn collect_nested_defines_expr(
    expr: &Expr,
    constants: &mut HashMap<String, (ExprKind, PhpType)>,
    identities: &mut HashSet<String>,
    conditional: bool,
) {
    match &expr.kind {
        ExprKind::FunctionCall { name, args } => {
            if crate::names::php_symbol_key(name.as_str().trim_start_matches('\\')) == "define"
                && args.len() == 2
            {
                if let ExprKind::StringLiteral(const_name) = &args[0].kind {
                    let key = elephc_builtin_contract::constant_definition_key(const_name);
                    if !conditional && foldable_constant_expr(&args[1].kind) {
                        insert_constant_once(constants, identities, const_name, &args[1].kind);
                    } else {
                        // A runtime-evaluated value, or any define in a position that may
                        // not run: claim the identity only, so reads take the runtime slot
                        // and the runtime guard arbitrates instead of folding a phantom.
                        identities.insert(key.clone());
                        if conditional {
                            // The define may never run: record the value type so lowering can
                            // arbitrate reads at runtime (flag-guarded slot load, Error when
                            // the branch never ran) instead of folding a phantom value. Every
                            // declaration registers its type: when they disagree, the runtime
                            // flag tag picks the load type.
                            CONDITIONAL_CONSTANT_TYPES.with(|slot| {
                                let mut types = slot.borrow_mut();
                                let entry = types.entry(key).or_default();
                                let ty = constant_expr_type(&args[1].kind);
                                if !entry.contains(&ty) {
                                    entry.push(ty);
                                }
                            });
                        }
                    }
                }
            }
            for arg in args {
                collect_nested_defines_expr(arg, constants, identities, conditional);
            }
        }
        ExprKind::ClosureCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::StaticMethodCall { args, .. } => {
            for arg in args {
                collect_nested_defines_expr(arg, constants, identities, conditional);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            collect_nested_defines_expr(callee, constants, identities, conditional);
            for arg in args {
                collect_nested_defines_expr(arg, constants, identities, conditional);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            collect_nested_defines_expr(name_expr, constants, identities, conditional);
            for arg in args {
                collect_nested_defines_expr(arg, constants, identities, conditional);
            }
        }
        ExprKind::NewDynamicObject { class_name, args, .. } => {
            collect_nested_defines_expr(class_name, constants, identities, conditional);
            for arg in args {
                collect_nested_defines_expr(arg, constants, identities, conditional);
            }
        }
        ExprKind::MethodCall { object, args, .. } => {
            collect_nested_defines_expr(object, constants, identities, conditional);
            for arg in args {
                collect_nested_defines_expr(arg, constants, identities, conditional);
            }
        }
        ExprKind::NullsafeMethodCall { object, args, .. } => {
            collect_nested_defines_expr(object, constants, identities, conditional);
            // The arguments run only when the object is not null.
            for arg in args {
                collect_nested_defines_expr(arg, constants, identities, true);
            }
        }
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            collect_nested_defines_expr(object, constants, identities, conditional);
            // The method expression and arguments run only when the object is not null.
            collect_nested_defines_expr(method, constants, identities, true);
            for arg in args {
                collect_nested_defines_expr(arg, constants, identities, true);
            }
        }
        ExprKind::BinaryOp { left, op, right } => {
            collect_nested_defines_expr(left, constants, identities, conditional);
            // Short-circuit operators evaluate the right side only when the left side
            // decides it; every other operator evaluates both sides.
            let right_conditional = conditional || match op {
                crate::parser::ast::BinOp::And => const_truthiness(&left.kind) != Some(true),
                crate::parser::ast::BinOp::Or => const_truthiness(&left.kind) != Some(false),
                crate::parser::ast::BinOp::NullCoalesce => !const_is_null(&left.kind),
                _ => false,
            };
            collect_nested_defines_expr(right, constants, identities, right_conditional);
        }
        ExprKind::Reference(inner) => collect_nested_defines_expr(inner, constants, identities, conditional),
        ExprKind::InstanceOf { value, target } => {
            collect_nested_defines_expr(value, constants, identities, conditional);
            if let crate::parser::ast::InstanceOfTarget::Expr(target) = target {
                collect_nested_defines_expr(target, constants, identities, conditional);
            }
        }
        ExprKind::Negate(value)
        | ExprKind::Not(value)
        | ExprKind::BitNot(value)
        | ExprKind::Throw(value)
        | ExprKind::ErrorSuppress(value)
        | ExprKind::Print(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::Clone(value)
        | ExprKind::PtrCast { expr: value, .. }
        | ExprKind::YieldFrom(value)
        | ExprKind::ObjectClassName { object: value }
        | ExprKind::BufferNew { len: value, .. }
        | ExprKind::NamedArg { value, .. }
        | ExprKind::Spread(value)
        | ExprKind::IncludeValue { path: value, .. } => {
            collect_nested_defines_expr(value, constants, identities, conditional)
        }
        ExprKind::Pipe { value, callable } => {
            // Both sides of a pipe evaluate when the statement runs.
            collect_nested_defines_expr(value, constants, identities, conditional);
            collect_nested_defines_expr(callable, constants, identities, conditional);
        }
        ExprKind::NullCoalesce { value, default } => {
            collect_nested_defines_expr(value, constants, identities, conditional);
            // The default runs only when the value is null.
            let default_conditional = conditional || !const_is_null(&value.kind);
            collect_nested_defines_expr(default, constants, identities, default_conditional);
        }
        ExprKind::ShortTernary { value, default } => {
            collect_nested_defines_expr(value, constants, identities, conditional);
            // The default runs only when the value is falsy.
            let default_conditional = conditional || const_truthiness(&value.kind) != Some(false);
            collect_nested_defines_expr(default, constants, identities, default_conditional);
        }
        ExprKind::Assignment { target, value, result_target, .. } => {
            collect_nested_defines_expr(target, constants, identities, conditional);
            collect_nested_defines_expr(value, constants, identities, conditional);
            if let Some(result) = result_target {
                collect_nested_defines_expr(result, constants, identities, conditional);
            }
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            collect_nested_defines_expr(condition, constants, identities, conditional);
            match const_truthiness(&condition.kind) {
                // A constant condition selects the one arm that always runs.
                Some(true) => {
                    collect_nested_defines_expr(then_expr, constants, identities, conditional)
                }
                Some(false) => {
                    collect_nested_defines_expr(else_expr, constants, identities, conditional)
                }
                // Either arm may be skipped: neither may fold a value.
                None => {
                    collect_nested_defines_expr(then_expr, constants, identities, true);
                    collect_nested_defines_expr(else_expr, constants, identities, true);
                }
            }
        }
        ExprKind::Match { subject, arms, default } => {
            collect_nested_defines_expr(subject, constants, identities, conditional);
            // Arm conditions and values run only when the match reaches them.
            for (conditions, value) in arms {
                for condition in conditions {
                    collect_nested_defines_expr(condition, constants, identities, true);
                }
                collect_nested_defines_expr(value, constants, identities, true);
            }
            if let Some(default) = default {
                collect_nested_defines_expr(default, constants, identities, true);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_nested_defines_expr(array, constants, identities, conditional);
            collect_nested_defines_expr(index, constants, identities, conditional);
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_nested_defines_expr(item, constants, identities, conditional);
            }
        }
        ExprKind::ArrayLiteralAssoc(items) => {
            for (key, value) in items {
                collect_nested_defines_expr(key, constants, identities, conditional);
                collect_nested_defines_expr(value, constants, identities, conditional);
            }
        }
        ExprKind::ArrayLiteralMixed(items) => {
            for item in items {
                item.exprs().for_each(|value| {
                    collect_nested_defines_expr(value, constants, identities, conditional)
                });
            }
        }
        ExprKind::DynamicPropertyAccess { object, property } => {
            collect_nested_defines_expr(object, constants, identities, conditional);
            collect_nested_defines_expr(property, constants, identities, conditional);
        }
        ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_nested_defines_expr(object, constants, identities, conditional);
            // The property expression runs only when the object is not null.
            collect_nested_defines_expr(property, constants, identities, true);
        }
        ExprKind::PropertyAccess { object, .. } | ExprKind::NullsafePropertyAccess { object, .. } => {
            collect_nested_defines_expr(object, constants, identities, conditional);
        }
        ExprKind::FirstClassCallable(crate::parser::ast::CallableTarget::Method { object, .. }) => {
            collect_nested_defines_expr(object, constants, identities, conditional);
        }
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_nested_defines_expr(key, constants, identities, conditional);
            }
            if let Some(value) = value {
                collect_nested_defines_expr(value, constants, identities, conditional);
            }
        }
        _ => {}
    }
}

/// Compile-time PHP truthiness of a literal expression: `Some` when the value is known
/// without running anything, `None` when it depends on runtime state. Used by the nested
/// define walker to tell which branch of a conditional expression always runs.
pub(crate) fn const_truthiness(kind: &ExprKind) -> Option<bool> {
    match kind {
        ExprKind::BoolLiteral(value) => Some(*value),
        ExprKind::Null => Some(false),
        ExprKind::IntLiteral(value) => Some(*value != 0),
        ExprKind::FloatLiteral(value) => Some(*value != 0.0),
        // PHP strings: "" and "0" are the only falsy strings.
        ExprKind::StringLiteral(value) => Some(!value.is_empty() && value != "0"),
        ExprKind::ArrayLiteral(items) => Some(!items.is_empty()),
        ExprKind::ArrayLiteralAssoc(items) => Some(!items.is_empty()),
        ExprKind::ConstRef(name) => {
            match name.as_str().trim_start_matches('\\').to_ascii_lowercase().as_str() {
                "true" => Some(true),
                "false" | "null" => Some(false),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether a literal expression is compile-time null, for `??` defaults (which run only on
/// null, not on every falsy value).
pub(crate) fn const_is_null(kind: &ExprKind) -> bool {
    match kind {
        ExprKind::Null => true,
        ExprKind::ConstRef(name) => name
            .as_str()
            .trim_start_matches('\\')
            .eq_ignore_ascii_case("null"),
        _ => false,
    }
}

/// Returns whether `kind` is a constant expression the read map can fold: literals, arrays
/// and operators over them, casts, and constant references the folding pass resolves.
/// Anything runtime-evaluated (variables, calls, object access, ...) stays out so the fetch
/// takes the runtime slot instead of re-evaluating the initializer where it is read.
fn foldable_constant_expr(kind: &ExprKind) -> bool {
    match kind {
        ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_) => true,
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::Reference(inner) => foldable_constant_expr(&inner.kind),
        ExprKind::BinaryOp { left, right, .. } => {
            foldable_constant_expr(&left.kind) && foldable_constant_expr(&right.kind)
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            foldable_constant_expr(&condition.kind)
                && foldable_constant_expr(&then_expr.kind)
                && foldable_constant_expr(&else_expr.kind)
        }
        ExprKind::ShortTernary { value, default } | ExprKind::NullCoalesce { value, default } => {
            foldable_constant_expr(&value.kind) && foldable_constant_expr(&default.kind)
        }
        ExprKind::ArrayLiteral(items) => {
            items.iter().all(|item| foldable_constant_expr(&item.kind))
        }
        ExprKind::ArrayLiteralAssoc(items) => items
            .iter()
            .all(|(key, value)| foldable_constant_expr(&key.kind) && foldable_constant_expr(&value.kind)),
        ExprKind::ArrayLiteralMixed(items) => items
            .iter()
            .all(|item| item.exprs().all(|value| foldable_constant_expr(&value.kind))),
        _ => false,
    }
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


#[cfg(test)]
mod tests {
    use super::*;

    /// `collect_constants` also returns the conditional-position type map recorded for the
    /// runtime-arbitrated defines; these tests only assert the constants map, so they read
    /// the first element of the pair.
    fn constants_only(program: &Program, target: Target) -> HashMap<String, (ExprKind, PhpType)> {
        collect_constants(program, target).0
    }

    /// Implements the `int_constant` operation for this module.
    fn int_constant(constants: &HashMap<String, (ExprKind, PhpType)>, name: &str) -> i64 {
        match &constants[name].0 {
            ExprKind::IntLiteral(value) => *value,
            _ => panic!("{name} is not an integer constant"),
        }
    }

    /// Verifies fnmatch constants follow target platform.
    #[test]
    fn test_fnmatch_constants_follow_target_platform() {
        use crate::codegen_support::platform::Arch;

        let mac = constants_only(&vec![], Target::new(Platform::MacOS, Arch::AArch64));
        assert_eq!(int_constant(&mac, "FNM_NOESCAPE"), 1);
        assert_eq!(int_constant(&mac, "FNM_PATHNAME"), 2);
        assert_eq!(int_constant(&mac, "FNM_PERIOD"), 4);
        assert_eq!(int_constant(&mac, "FNM_CASEFOLD"), 16);

        let linux = constants_only(&vec![], Target::new(Platform::Linux, Arch::AArch64));
        assert_eq!(int_constant(&linux, "FNM_NOESCAPE"), 2);
        assert_eq!(int_constant(&linux, "FNM_PATHNAME"), 1);
        assert_eq!(int_constant(&linux, "FNM_PERIOD"), 4);
        assert_eq!(int_constant(&linux, "FNM_CASEFOLD"), 16);
    }

    /// Verifies `CHAR_MAX` and `STREAM_PF_INET6` follow the target's C ABI and socket headers.
    #[test]
    fn test_char_max_and_inet6_family_follow_target() {
        use crate::codegen_support::platform::Arch;

        let mac = constants_only(&vec![], Target::new(Platform::MacOS, Arch::AArch64));
        assert_eq!(int_constant(&mac, "CHAR_MAX"), 127);
        assert_eq!(int_constant(&mac, "STREAM_PF_INET6"), 30);

        let linux_arm = constants_only(&vec![], Target::new(Platform::Linux, Arch::AArch64));
        assert_eq!(int_constant(&linux_arm, "CHAR_MAX"), 255);
        assert_eq!(int_constant(&linux_arm, "STREAM_PF_INET6"), 10);

        let linux_x86 = constants_only(&vec![], Target::new(Platform::Linux, Arch::X86_64));
        assert_eq!(int_constant(&linux_x86, "CHAR_MAX"), 127);
        assert_eq!(int_constant(&linux_x86, "STREAM_PF_INET6"), 10);
    }

    /// Verifies the prescanned `E_ALL` literal follows the selected PHP profile.
    #[test]
    fn test_error_all_follows_php_profile() {
        let default_profile = constants_only(
            &vec![],
            Target::new(Platform::Linux, crate::codegen_support::platform::Arch::X86_64),
        );
        assert_eq!(int_constant(&default_profile, "E_ALL"), 30_719);
    }

    /// Verifies every catalogued constant the compiler registers gets a value here, on every
    /// target, with the type the catalog declares — including each `TargetDependent` one.
    #[test]
    fn every_target_dependent_constant_is_computed() {
        for platform in [Platform::MacOS, Platform::Linux] {
            let constants = constants_only(
                &vec![],
                Target::new(platform, crate::codegen_support::platform::Arch::AArch64),
            );
            for constant in registered_constants() {
                let (_, ty) = constants
                    .get(constant.name)
                    .unwrap_or_else(|| panic!("{} has no value on {platform:?}", constant.name));
                assert_eq!(*ty, php_type_of(constant.value), "{} type", constant.name);
            }
        }
    }

    /// Verifies PCNTL constants are seeded with target-specific values and availability.
    #[test]
    fn test_pcntl_constants_follow_target_platform() {
        use crate::codegen_support::platform::{AppleVariant, Arch};

        let mac = constants_only(&vec![], Target::new(Platform::MacOS, Arch::AArch64));
        assert_eq!(int_constant(&mac, "SIGCHLD"), 20);
        assert_eq!(int_constant(&mac, "PCNTL_EAGAIN"), 35);
        assert!(mac.contains_key("PRIO_DARWIN_BG"));
        assert!(!mac.contains_key("CLONE_NEWNS"));

        let linux = constants_only(&vec![], Target::new(Platform::Linux, Arch::AArch64));
        assert_eq!(int_constant(&linux, "SIGCHLD"), 17);
        assert_eq!(int_constant(&linux, "PCNTL_EAGAIN"), 11);
        assert!(linux.contains_key("CLONE_NEWNS"));
        assert!(!linux.contains_key("PRIO_DARWIN_BG"));

        let ios = constants_only(
            &vec![],
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
        );
        assert!(!ios.contains_key("SIGCHLD"));
        assert!(!ios.contains_key("PCNTL_EAGAIN"));
    }

    /// Verifies the `--web` catch-all keeps top-level `define()` calls visible to the scan,
    /// while an ordinary `try` still hides the ones it guards.
    #[test]
    fn test_web_catch_all_keeps_top_level_defines() {
        use crate::codegen_support::platform::Arch;
        use crate::synthetic_class::{e_call, e_str, s_expr};

        let define = |name: &str, value: &str| s_expr(e_call("define", vec![e_str(name), e_str(value)]));
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let web = crate::web_prelude::wrap_resolved_catch_all(vec![define("WEB_PLUGIN_DIR", "/x/plugins")]);
        assert!(matches!(web.first().map(|stmt| &stmt.kind), Some(StmtKind::Try { .. })));
        let constants = constants_only(&web, target);
        assert!(matches!(&constants["WEB_PLUGIN_DIR"], (ExprKind::StringLiteral(value), PhpType::Str)
            if value == "/x/plugins"));

        let user_try = vec![Stmt::new(
            StmtKind::Try { try_body: vec![define("GUARDED_DIR", "/y")], catches: Vec::new(),
                finally_body: Some(Vec::new()) },
            crate::span::Span::dummy(),
        )];
        assert!(!constants_only(&user_try, target).contains_key("GUARDED_DIR"));
    }
}
