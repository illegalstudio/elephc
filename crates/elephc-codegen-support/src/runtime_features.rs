//! Purpose:
//! Derives the runtime helper families a compiled program can reference.
//! Keeps runtime object generation aligned with user assembly so optional
//! helper groups do not force unrelated native link dependencies.
//!
//! Called from:
//! - `crate::pipeline::compile()` before runtime-cache preparation.
//! - `crate::cli::capability_report` for the native packages a forced capability needs.
//!
//! Key details:
//! - Direct `preg_*` calls and emitted regex iterator classes both enable regex
//!   helpers because generated SPL methods can call them.
//! - Lowered mbstring calls enable the shared encoding bridge. Dynamic eval uses
//!   the same archive, so settings and caches have a single owner.
//! - Emitted stream/archive classes enable PHAR bridge libraries because their
//!   generated methods route dynamic paths through `__rt_*_maybe_phar` helpers.
//! - The dynamic builtin dispatcher (descriptor invoker) emits per-builtin
//!   wrappers — including md5/sha1/hash — that reference the `elephc_crypto`
//!   staticlib, so its detection forces that crate to link.
//! - `eval()` keeps the dynamic bridge feature separate from scope-only helpers
//!   so AOT fragments can shed bridge-only runtime/link dependencies incrementally.

use std::collections::HashMap;

use elephc_chopper::syntax::names::php_symbol_key;
use elephc_chopper::syntax::parser::ast::{
    CallableTarget, Expr, ExprKind, InstanceOfTarget, Program, StaticReceiver, Stmt, StmtKind,
};
use elephc_core::class_schema::ClassInfo;

use crate::program_usage::{collect_required_class_names, program_has_dynamic_instanceof};

pub use elephc_core::runtime_features::{LinkRequirement, RuntimeFeatures};


/// Returns the optional runtime features referenced by the given optimized program.


/// Returns optional runtime features referenced by the program and emitted class metadata.
pub fn runtime_features_for_program_and_classes(
    program: &Program,
    classes: &HashMap<String, ClassInfo>,
) -> RuntimeFeatures {
    runtime_features_for_program_and_classes_opt(program, Some(classes))
}

/// Turns on the runtime features a `--with-<flag>` capability forces.
///
/// Dynamic source is opaque to AOT feature detection, so these flags enable the
/// runtime families and their native requirements explicitly: `regex` the PCRE2
/// runtime (which eval setup then registers with Magician), and `mbstring` the
/// multibyte, `mb_ereg*`, and MIME families. Bridge-only flags change nothing
/// here. The backend applies this to compiled programs and `--print-capabilities`
/// applies it to report each flag's managed native packages.
pub fn force_runtime_features_for_flag(features: &mut RuntimeFeatures, flag: &str) {
    match flag {
        "regex" => features.regex = true,
        "mbstring" => {
            features.mbstring = true;
            features.mbregex = true;
            features.mbstring_mime = true;
        }
        _ => {}
    }
}

/// Returns typed final-link requirements for the selected optional runtime features.
pub fn link_requirements_for_runtime_features(features: RuntimeFeatures) -> Vec<LinkRequirement> {
    let mut requirements = Vec::new();
    if features.regex || features.mbstring_mime {
        requirements.push(LinkRequirement::NativePackage("pcre2"));
    }
    if features.mbregex { requirements.push(LinkRequirement::NativePackage("oniguruma")); }
    if features.phar_archive {
        requirements.push(LinkRequirement::Bridge("elephc_phar"));
        requirements.push(LinkRequirement::SystemLibrary("z".to_string()));
        requirements.push(LinkRequirement::SystemLibrary("bz2".to_string()));
    }
    if features.descriptor_invoker && !features.eval_bridge {
        // The dynamic builtin dispatcher emits md5/sha1/hash wrappers that reference
        // `elephc_crypto_hash`; force the crate to link when Magician is absent. The
        // Magician staticlib already carries its crypto dependency, and adding the
        // standalone archive beside it produces duplicate C exports on macOS.
        requirements.push(LinkRequirement::Bridge("elephc_crypto"));
    }
    if features.eval_bridge {
        // The interpreter remains an ordinary table-driven Elephc bridge. Its BCMath
        // registry calls the standalone C ABI so AOT and eval share one process scale
        // instead of embedding a second staticlib copy. Keep bcmath after magician so
        // eval-only links resolve the archive's newly introduced references.
        // Regex is a separate optional capability registered only when enabled.
        requirements.push(LinkRequirement::Bridge("elephc_magician"));
        requirements.push(LinkRequirement::Bridge("elephc_bcmath"));
        // The eval catalog registers the callable wrapper of every runtime-bridge builtin,
        // and a wrapper references the bridge its builtin calls (`str_shuffle` and the
        // Mt19937 state) whether or not the AOT source names that builtin.
        for library in (crate::runtime_hooks::eval_runtime_bridge_libraries::get())() {
            requirements.push(LinkRequirement::Bridge(library));
        }
    }
    if features.native_reference_validation {
        requirements.push(LinkRequirement::Bridge("elephc_reference"));
    }
    if features.mbstring || features.mbregex || features.eval_bridge {
        requirements.push(LinkRequirement::Bridge("elephc_mbstring"));
    }
    requirements
}

/// Builds the optional runtime feature set, using class metadata when codegen has it.
pub fn runtime_features_for_program_and_classes_opt(
    program: &Program,
    classes: Option<&HashMap<String, ClassInfo>>,
) -> RuntimeFeatures {
    let mut features = RuntimeFeatures::none();
    features.regex = program_requires_regex(program, classes)
        || filter_default_selects_regexp();
    features.phar_archive = class_emission_can_reference_phar_archive(program, classes);
    features.descriptor_invoker = program_requires_descriptor_invoker(program);
    features
}

/// Returns true when the configured `filter.default` selects `validate_regexp`.
fn filter_default_selects_regexp() -> bool {
    let overrides = elephc_core::ini_overrides::ini_overrides();
    elephc_preludes::filter_prelude::request::config_from_overrides(&overrides).name == "validate_regexp"
        || overrides.iter().any(|(name, value)| {
            name == "filter.default"
                && value.trim().parse::<i64>().ok() == Some(272)
        })
}

/// Returns true when user code or emitted builtin class methods can call regex helpers.
fn program_requires_regex(program: &Program, classes: Option<&HashMap<String, ClassInfo>>) -> bool {
    body_has_regex_call(program) || class_emission_can_reference_regex(program, classes)
}

/// Returns true when class method emission can reference RegexIterator methods.
fn class_emission_can_reference_regex(
    program: &Program,
    classes: Option<&HashMap<String, ClassInfo>>,
) -> bool {
    match classes {
        Some(classes) => emitted_classes_include_regex_iterators(program, classes),
        None => required_classes_include_regex_iterators(program),
    }
}

/// Returns true when the actual emitted class set includes regex iterator classes.
fn emitted_classes_include_regex_iterators(
    program: &Program,
    classes: &HashMap<String, ClassInfo>,
) -> bool {
    if program_has_dynamic_instanceof(program) {
        return classes.keys().any(|name| is_regex_iterator_name(name));
    }
    crate::emitted_classes::collect_emitted_class_names(program, classes)
        .iter()
        .any(|name| is_regex_iterator_name(name))
}

/// Returns true when required class metadata includes regex iterator classes.
fn required_classes_include_regex_iterators(program: &Program) -> bool {
    collect_required_class_names(program)
        .iter()
        .any(|name| is_regex_iterator_name(name))
}

/// Returns true when a canonical class name denotes a regex iterator class.
fn is_regex_iterator_name(name: &str) -> bool {
    matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "regexiterator" | "recursiveregexiterator"
    )
}

/// Returns true when class method emission can reference PHAR bridge helpers.
fn class_emission_can_reference_phar_archive(
    program: &Program,
    classes: Option<&HashMap<String, ClassInfo>>,
) -> bool {
    match classes {
        Some(classes) => emitted_classes_include_phar_archive_helpers(program, classes),
        None => required_classes_include_phar_archive_helpers(program),
    }
}

/// Returns true when the actual emitted class set includes stream/archive helpers.
fn emitted_classes_include_phar_archive_helpers(
    program: &Program,
    classes: &HashMap<String, ClassInfo>,
) -> bool {
    if program_has_dynamic_instanceof(program) {
        return classes
            .keys()
            .any(|name| is_phar_archive_helper_class_name(name));
    }
    crate::emitted_classes::collect_emitted_class_names(program, classes)
        .iter()
        .any(|name| is_phar_archive_helper_class_name(name))
}

/// Returns true when required class metadata includes stream/archive helpers.
fn required_classes_include_phar_archive_helpers(program: &Program) -> bool {
    collect_required_class_names(program)
        .iter()
        .any(|name| is_phar_archive_helper_class_name(name))
}

/// Returns true when a class belongs to the optional PHAR bridge surface.
///
/// Those method bodies call `elephc_phar_*` entry points, so they may only be emitted when
/// `phar_archive` is enabled and the bridge is linked. `SplFileObject` and
/// `SplTempFileObject` are core SPL classes and stay available without the bridge.
pub fn is_phar_bridge_backed_class_name(name: &str) -> bool {
    matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "phar" | "phardata" | "pharfileinfo"
    )
}

/// Returns true when a class has generated methods that publish PHAR bridge pointers.
fn is_phar_archive_helper_class_name(name: &str) -> bool {
    is_phar_bridge_backed_class_name(name)
}

/// Returns true when a statement body contains a direct regex builtin call.
fn body_has_regex_call(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_has_regex_call)
}

/// Returns true when a statement contains a direct regex builtin call.
fn stmt_has_regex_call(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::Return(Some(expr))
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::PropertyAssign { value: expr, .. }
        | StmtKind::PropertyArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. }
        | StmtKind::Include { path: expr, .. } => expr_has_regex_call(expr),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            expr_has_regex_call(index) || expr_has_regex_call(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_has_regex_call(target) || expr_has_regex_call(value)
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_has_regex_call(condition)
                || body_has_regex_call(then_body)
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_has_regex_call(condition) || body_has_regex_call(body)
                })
                || else_body.as_deref().is_some_and(body_has_regex_call)
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            body_has_regex_call(then_body) || else_body.as_deref().is_some_and(body_has_regex_call)
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            expr_has_regex_call(condition) || body_has_regex_call(body)
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_has_regex_call)
                || condition.as_ref().is_some_and(expr_has_regex_call)
                || update.as_deref().is_some_and(stmt_has_regex_call)
                || body_has_regex_call(body)
        }
        StmtKind::Foreach { array, body, .. } => {
            expr_has_regex_call(array) || body_has_regex_call(body)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            expr_has_regex_call(subject)
                || cases.iter().any(|(patterns, body)| {
                    patterns.iter().any(expr_has_regex_call) || body_has_regex_call(body)
                })
                || default.as_deref().is_some_and(body_has_regex_call)
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => body_has_regex_call(body),
        // The injected filter helpers pass the caller's filter id through variables;
        // scanning their bodies would turn every filter program into a PCRE2 user.
        // The public call site that reaches the helper is scanned instead.
        StmtKind::FunctionDecl { name, body, .. }
            if php_symbol_key(name.trim_start_matches('\\')).starts_with("__elephc_filter_") =>
        {
            false
        }
        StmtKind::FunctionDecl { body, .. } => body_has_regex_call(body),
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. } => methods
            .iter()
            .any(|method| body_has_regex_call(&method.body)),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            body_has_regex_call(try_body)
                || catches.iter().any(|catch| body_has_regex_call(&catch.body))
                || finally_body.as_deref().is_some_and(body_has_regex_call)
        }
        StmtKind::Return(None)
        | StmtKind::RefAssign { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::Global { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => false,
    }
}

/// Returns true when an expression contains a direct regex builtin call.
fn expr_has_regex_call(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Runtime(runtime) => runtime.exprs().any(expr_has_regex_call),
        ExprKind::Reference(inner) => expr_has_regex_call(inner),
        // `IncludeValue` is a transient parser node fully expanded by the resolver;
        // it can never reach this pass.
        ExprKind::IncludeValue { .. } => {
            unreachable!("ExprKind::IncludeValue must be expanded by the resolver")
        }
        ExprKind::FunctionCall { name, args } => {
            is_regex_builtin_name(name.as_str())
                || regex_callback_dispatch_call(name.as_str(), args)
                || filter_call_selects_regexp(name.as_str(), args)
                || args.iter().any(expr_has_regex_call)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            expr_has_regex_call(left) || expr_has_regex_call(right)
        }
        ExprKind::InstanceOf { value, target } => {
            expr_has_regex_call(value)
                || match target {
                    InstanceOfTarget::Name(_) => false,
                    InstanceOfTarget::Generic(_) => false,
                    // Dynamic class targets make codegen include the builtin class universe.
                    // That universe contains RegexIterator methods that call preg runtime helpers.
                    InstanceOfTarget::Expr(_) => true,
                }
        }
        ExprKind::Negate(expr)
        | ExprKind::Not(expr)
        | ExprKind::BitNot(expr)
        | ExprKind::Throw(expr)
        | ExprKind::Clone(expr)
        | ExprKind::ErrorSuppress(expr)
        | ExprKind::Print(expr)
        | ExprKind::Spread(expr)
        | ExprKind::Cast { expr, .. }
        | ExprKind::PtrCast { expr, .. }
        | ExprKind::YieldFrom(expr) => expr_has_regex_call(expr),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe {
            value,
            callable: default,
        } => expr_has_regex_call(value) || expr_has_regex_call(default),
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            body_has_regex_call(prelude)
                || expr_has_regex_call(target)
                || expr_has_regex_call(value)
                || result_target.as_deref().is_some_and(expr_has_regex_call)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_has_regex_call),
        ExprKind::ArrayLiteralAssoc(items) => items
            .iter()
            .any(|(key, value)| expr_has_regex_call(key) || expr_has_regex_call(value)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_has_regex_call),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_has_regex_call(subject)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(expr_has_regex_call) || expr_has_regex_call(value)
                })
                || default.as_deref().is_some_and(expr_has_regex_call)
        }
        ExprKind::ArrayAccess { array, index } => {
            expr_has_regex_call(array) || expr_has_regex_call(index)
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            expr_has_regex_call(condition)
                || expr_has_regex_call(then_expr)
                || expr_has_regex_call(else_expr)
        }
        ExprKind::Closure { body, .. } => body_has_regex_call(body),
        ExprKind::NamedArg { value, .. } => expr_has_regex_call(value),
        ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => args.iter().any(expr_has_regex_call),
        ExprKind::NewDynamicObject {
            class_name,
            fallback_class,
            required_parent,
            args,
        } => {
            is_regex_iterator_name(fallback_class.as_str())
                || is_regex_iterator_name(required_parent.as_str())
                || expr_has_regex_call(class_name)
                || args.iter().any(expr_has_regex_call)
        }
        ExprKind::ExprCall { callee, args } => {
            expr_has_regex_call(callee) || args.iter().any(expr_has_regex_call)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_has_regex_call(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_has_regex_call(object) || expr_has_regex_call(property)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_has_regex_call(object) || args.iter().any(expr_has_regex_call)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_has_regex_call(object)
                || expr_has_regex_call(method)
                || args.iter().any(expr_has_regex_call)
        }
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => {
            expr_has_regex_call(object)
        }
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            is_regex_builtin_name(name.as_str())
        }
        ExprKind::FirstClassCallable(CallableTarget::StaticMethod { .. }) => false,
        ExprKind::ObjectClassName { object } => expr_has_regex_call(object),
        ExprKind::StaticPropertyAccess { receiver, .. }
        | ExprKind::ClassConstant { receiver }
        | ExprKind::ScopedConstantAccess { receiver, .. } => {
            static_receiver_has_regex_call(receiver)
        }
        ExprKind::BufferNew { len, .. } => expr_has_regex_call(len),
        ExprKind::Yield { key, value } => {
            key.as_deref().is_some_and(expr_has_regex_call)
                || value.as_deref().is_some_and(expr_has_regex_call)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_has_regex_call(name_expr) || args.iter().any(expr_has_regex_call)
        }
        // FILTER_VALIDATE_REGEXP selects the filter bridge's PCRE2 diagnostic path. The
        // constant is the only link-time marker the user program carries for it; the filter
        // switch itself uses the numeric id.
        ExprKind::ConstRef(name) => name
            .as_str()
            .trim_start_matches('\\')
            .eq_ignore_ascii_case("FILTER_VALIDATE_REGEXP"),
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::This
        | ExprKind::MagicConstant(_) => false,
    }
}

/// Returns true when a filter call can select `FILTER_VALIDATE_REGEXP`.
///
/// A literal filter id or a literal array specification is decided exactly. A computed id
/// (including `filter_id('validate_regexp')` and a runtime variable) is conservatively
/// treated as selecting the regexp filter, because the managed PCRE2 path is the only one
/// that matches php-src's byte-exact semantics. The filter prelude's own dispatch helper is
/// not a user selection: without a selecting call the bridge uses its negative stubs and
/// the Rust fallback, so a simple `FILTER_VALIDATE_INT` program never needs PCRE2.
fn filter_call_selects_regexp(name: &str, args: &[Expr]) -> bool {
    let name = php_symbol_key(name.trim_start_matches('\\'));
    match name.as_str() {
        "filter_var" | "__elephc_filter_var_strict" => {
            filter_argument_may_select_regexp(args.get(1))
        }
        "filter_input" | "__elephc_filter_input_strict" => {
            filter_argument_may_select_regexp(args.get(2))
        }
        "filter_var_array"
        | "filter_input_array"
        | "__elephc_filter_var_array_strict"
        | "__elephc_filter_input_array_strict" => {
            filter_argument_may_select_regexp(args.get(1))
        }
        "call_user_func" | "forward_static_call" => dispatcher_may_select_regexp(args),
        "call_user_func_array" | "forward_static_call_array" => {
            dispatcher_array_may_select_regexp(args)
        }
        _ => false,
    }
}

/// Returns whether an optional filter argument may select `FILTER_VALIDATE_REGEXP`.
fn filter_argument_may_select_regexp(arg: Option<&Expr>) -> bool {
    // An omitted filter uses FILTER_DEFAULT/FILTER_UNSAFE_RAW, never regexp.
    arg.is_some_and(|arg| regexp_filter_id(arg) != Some(false))
}

/// Returns `Some(true)` for the regexp filter id, `Some(false)` for a literal non-regexp id
/// or a literal spec that cannot reach it, and `None` when the value is runtime-dependent.
fn regexp_filter_id(expr: &Expr) -> Option<bool> {
    match &expr.kind {
        ExprKind::IntLiteral(272) => Some(true),
        ExprKind::IntLiteral(_) => Some(false),
        ExprKind::ConstRef(name) => Some(
            name.as_str()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("FILTER_VALIDATE_REGEXP"),
        ),
        ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) => regexp_filter_id(value),
        ExprKind::ArrayLiteral(items) => array_may_select_regexp(items.iter()),
        ExprKind::ArrayLiteralAssoc(entries) => {
            array_may_select_regexp(entries.iter().map(|(_, value)| value))
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            array_may_select_regexp(entries.iter().filter_map(|entry| match entry {
                elephc_chopper::syntax::parser::ast::ArrayEntry::Keyed(_, value)
                | elephc_chopper::syntax::parser::ast::ArrayEntry::KeyReference(_, value)
                | elephc_chopper::syntax::parser::ast::ArrayEntry::Value(value)
                | elephc_chopper::syntax::parser::ast::ArrayEntry::Reference(value) => Some(value),
                elephc_chopper::syntax::parser::ast::ArrayEntry::Spread(_) => None,
            }))
        }
        _ => None,
    }
}

/// Combines literal spec entries without weakening a literal non-regexp result.
fn array_may_select_regexp<'a>(items: impl Iterator<Item = &'a Expr>) -> Option<bool> {
    let mut dynamic = false;
    for item in items {
        match regexp_filter_id(item) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => dynamic = true,
        }
    }
    if dynamic { None } else { Some(false) }
}

/// Returns whether a `call_user_func()` callback and its arguments may select regexp.
fn dispatcher_may_select_regexp(args: &[Expr]) -> bool {
    let Some(callback) = args.first().and_then(literal_callback_name) else {
        return false;
    };
    match callback.as_str() {
        "filter_var" => filter_argument_may_select_regexp(args.get(2)),
        "filter_input" => filter_argument_may_select_regexp(args.get(3)),
        "filter_var_array" | "filter_input_array" => {
            filter_argument_may_select_regexp(args.get(2))
        }
        _ => false,
    }
}

/// Returns whether a `call_user_func_array()` literal argument list may select regexp.
fn dispatcher_array_may_select_regexp(args: &[Expr]) -> bool {
    let Some(callback) = args.first().and_then(literal_callback_name) else {
        return false;
    };
    let Some(array) = args.get(1) else { return false };
    match callback.as_str() {
        "filter_var" => call_array_element(array, 1).is_none_or(|arg| regexp_filter_id(arg) != Some(false)),
        "filter_input" => call_array_element(array, 2).is_none_or(|arg| regexp_filter_id(arg) != Some(false)),
        "filter_var_array" | "filter_input_array" => {
            call_array_element(array, 1).is_none_or(|arg| regexp_filter_id(arg) != Some(false))
        }
        _ => false,
    }
}

/// Returns the literal callback name of a dispatcher's first argument.
fn literal_callback_name(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::StringLiteral(name) => Some(php_symbol_key(name.trim_start_matches('\\'))),
        ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) => {
            literal_callback_name(value)
        }
        _ => None,
    }
}

/// Returns one element of a literal `call_user_func_array()` argument array.
fn call_array_element<'a>(array: &'a Expr, index: usize) -> Option<&'a Expr> {
    match &array.kind {
        ExprKind::ArrayLiteral(items) => items.get(index),
        ExprKind::ArrayLiteralAssoc(entries) => entries.get(index).map(|(_, value)| value),
        ExprKind::ArrayLiteralMixed(entries) => {
            let values = entries
                .iter()
                .filter_map(|entry| match entry {
                    elephc_chopper::syntax::parser::ast::ArrayEntry::Keyed(_, value)
                    | elephc_chopper::syntax::parser::ast::ArrayEntry::KeyReference(_, value)
                    | elephc_chopper::syntax::parser::ast::ArrayEntry::Value(value)
                    | elephc_chopper::syntax::parser::ast::ArrayEntry::Reference(value) => Some(value),
                    elephc_chopper::syntax::parser::ast::ArrayEntry::Spread(_) => None,
                })
                .collect::<Vec<_>>();
            values.get(index).copied()
        }
        _ => None,
    }
}

/// Returns true when a dispatcher builtin directly targets a regex builtin by string.
fn regex_callback_dispatch_call(name: &str, args: &[Expr]) -> bool {
    if !matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "call_user_func" | "call_user_func_array" | "forward_static_call" | "forward_static_call_array"
    ) {
        return false;
    }
    args.first().is_some_and(expr_is_regex_callback_string)
}

/// Returns true when an expression is a literal callback name for a regex builtin.
fn expr_is_regex_callback_string(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(name) => is_regex_builtin_name(name),
        ExprKind::NamedArg { value, .. } => expr_is_regex_callback_string(value),
        _ => false,
    }
}

/// Returns true when a static receiver expression can contain a regex call.
fn static_receiver_has_regex_call(receiver: &StaticReceiver) -> bool {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Named(_)
        | StaticReceiver::Self_
        | StaticReceiver::Static
        | StaticReceiver::Parent
        | StaticReceiver::Dynamic(_) => false,
    }
}

/// Returns true when a function name is one of the runtime regex builtins.
fn is_regex_builtin_name(name: &str) -> bool {
    matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "preg_match"
            | "preg_match_all"
            | "preg_replace"
            | "preg_replace_callback"
            | "preg_split"
            | "__elephc_preg_compile"
            | "__elephc_preg_match_compiled"
            | "__elephc_preg_free"
    )
}

/// Returns true when codegen can emit the runtime callable dispatcher for this program.
///
/// The dispatcher (descriptor invoker / `runtime_callable_cases`) is emitted whenever a
/// dynamic or runtime-string callable must be dispatched by name to a builtin/user/extern
/// entry. Because that case table builds md5/sha1/hash wrappers referencing the
/// `elephc_crypto` staticlib, this scan is a conservative SUPERSET of the emission paths:
/// over-detecting only links the small crate needlessly, while under-detecting would
/// re-introduce the `_elephc_crypto_hash` link failure.
fn program_requires_descriptor_invoker(program: &Program) -> bool {
    body_needs_descriptor_invoker(program)
}

/// Returns true when any statement in a body can trigger descriptor-invoker emission.
fn body_needs_descriptor_invoker(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_needs_descriptor_invoker)
}

/// Returns true when a statement can trigger descriptor-invoker emission.
fn stmt_needs_descriptor_invoker(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::Return(Some(expr))
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::PropertyAssign { value: expr, .. }
        | StmtKind::PropertyArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. }
        | StmtKind::Include { path: expr, .. } => expr_needs_descriptor_invoker(expr),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            expr_needs_descriptor_invoker(index) || expr_needs_descriptor_invoker(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_needs_descriptor_invoker(target) || expr_needs_descriptor_invoker(value)
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_needs_descriptor_invoker(condition)
                || body_needs_descriptor_invoker(then_body)
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_needs_descriptor_invoker(condition) || body_needs_descriptor_invoker(body)
                })
                || else_body
                    .as_deref()
                    .is_some_and(body_needs_descriptor_invoker)
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            body_needs_descriptor_invoker(then_body)
                || else_body
                    .as_deref()
                    .is_some_and(body_needs_descriptor_invoker)
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            expr_needs_descriptor_invoker(condition) || body_needs_descriptor_invoker(body)
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_needs_descriptor_invoker)
                || condition
                    .as_ref()
                    .is_some_and(expr_needs_descriptor_invoker)
                || update.as_deref().is_some_and(stmt_needs_descriptor_invoker)
                || body_needs_descriptor_invoker(body)
        }
        StmtKind::Foreach { array, body, .. } => {
            expr_needs_descriptor_invoker(array) || body_needs_descriptor_invoker(body)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            expr_needs_descriptor_invoker(subject)
                || cases.iter().any(|(patterns, body)| {
                    patterns.iter().any(expr_needs_descriptor_invoker)
                        || body_needs_descriptor_invoker(body)
                })
                || default
                    .as_deref()
                    .is_some_and(body_needs_descriptor_invoker)
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::FunctionDecl { body, .. } => body_needs_descriptor_invoker(body),
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. } => methods
            .iter()
            .any(|method| body_needs_descriptor_invoker(&method.body)),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            body_needs_descriptor_invoker(try_body)
                || catches
                    .iter()
                    .any(|catch| body_needs_descriptor_invoker(&catch.body))
                || finally_body
                    .as_deref()
                    .is_some_and(body_needs_descriptor_invoker)
        }
        StmtKind::Return(None)
        | StmtKind::RefAssign { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::Global { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => false,
    }
}

/// Returns true when an expression can trigger descriptor-invoker emission.
fn expr_needs_descriptor_invoker(expr: &Expr) -> bool {
    if expr_is_descriptor_invoker_trigger(expr) {
        return true;
    }
    match &expr.kind {
        ExprKind::Runtime(_) => true,
        ExprKind::Reference(inner) => expr_needs_descriptor_invoker(inner),
        // `IncludeValue` is a transient parser node fully expanded by the resolver;
        // it can never reach this pass.
        ExprKind::IncludeValue { .. } => {
            unreachable!("ExprKind::IncludeValue must be expanded by the resolver")
        }
        // A direct dynamic call on an arbitrary callee (e.g. `$callback(...)`) lowers
        // through runtime callable dispatch when the callee resolves to a string name.
        ExprKind::ExprCall { callee, args } => {
            expr_needs_descriptor_invoker(callee) || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::FunctionCall { args, .. } => args.iter().any(expr_needs_descriptor_invoker),
        ExprKind::BinaryOp { left, right, .. } => {
            expr_needs_descriptor_invoker(left) || expr_needs_descriptor_invoker(right)
        }
        ExprKind::InstanceOf { value, .. } => expr_needs_descriptor_invoker(value),
        ExprKind::Negate(expr)
        | ExprKind::Not(expr)
        | ExprKind::BitNot(expr)
        | ExprKind::Throw(expr)
        | ExprKind::Clone(expr)
        | ExprKind::ErrorSuppress(expr)
        | ExprKind::Print(expr)
        | ExprKind::Spread(expr)
        | ExprKind::Cast { expr, .. }
        | ExprKind::PtrCast { expr, .. }
        | ExprKind::YieldFrom(expr) => expr_needs_descriptor_invoker(expr),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe {
            value,
            callable: default,
        } => expr_needs_descriptor_invoker(value) || expr_needs_descriptor_invoker(default),
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            body_needs_descriptor_invoker(prelude)
                || expr_needs_descriptor_invoker(target)
                || expr_needs_descriptor_invoker(value)
                || result_target
                    .as_deref()
                    .is_some_and(expr_needs_descriptor_invoker)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_needs_descriptor_invoker),
        ExprKind::ArrayLiteralAssoc(items) => items.iter().any(|(key, value)| {
            expr_needs_descriptor_invoker(key) || expr_needs_descriptor_invoker(value)
        }),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_needs_descriptor_invoker),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_needs_descriptor_invoker(subject)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(expr_needs_descriptor_invoker)
                        || expr_needs_descriptor_invoker(value)
                })
                || default
                    .as_deref()
                    .is_some_and(expr_needs_descriptor_invoker)
        }
        ExprKind::ArrayAccess { array, index } => {
            expr_needs_descriptor_invoker(array) || expr_needs_descriptor_invoker(index)
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            expr_needs_descriptor_invoker(condition)
                || expr_needs_descriptor_invoker(then_expr)
                || expr_needs_descriptor_invoker(else_expr)
        }
        ExprKind::Closure { body, .. } => body_needs_descriptor_invoker(body),
        ExprKind::NamedArg { value, .. } => expr_needs_descriptor_invoker(value),
        ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => args.iter().any(expr_needs_descriptor_invoker),
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            expr_needs_descriptor_invoker(class_name)
                || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_needs_descriptor_invoker(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_needs_descriptor_invoker(object) || expr_needs_descriptor_invoker(property)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_needs_descriptor_invoker(object) || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_needs_descriptor_invoker(object)
                || expr_needs_descriptor_invoker(method)
                || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => {
            expr_needs_descriptor_invoker(object)
        }
        ExprKind::FirstClassCallable(_) => false,
        ExprKind::ObjectClassName { object } => expr_needs_descriptor_invoker(object),
        ExprKind::StaticPropertyAccess { .. }
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. } => false,
        ExprKind::BufferNew { len, .. } => expr_needs_descriptor_invoker(len),
        ExprKind::Yield { key, value } => {
            key.as_deref().is_some_and(expr_needs_descriptor_invoker)
                || value.as_deref().is_some_and(expr_needs_descriptor_invoker)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_needs_descriptor_invoker(name_expr)
                || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::This
        | ExprKind::MagicConstant(_) => false,
    }
}

/// Returns true when this expression node itself is a descriptor-invoker emission trigger.
///
/// Triggers (conservative superset of the codegen `runtime_callable_cases` paths):
/// - any direct dynamic call `ExprCall` whose callee may be a runtime string name;
/// - `call_user_func`/`call_user_func_array` whose callback is not a statically resolved
///   form (closure / first-class callable / array literal);
/// - `iterator_apply` whose callback is not a statically resolved form;
/// - `preg_replace_callback`, whose raw match array always crosses a descriptor adapter;
/// - `new Fiber($cb)` whose callback is not a statically resolved form.
fn expr_is_descriptor_invoker_trigger(expr: &Expr) -> bool {
    match &expr.kind {
        // `$callback(...)` — a direct call on a variable or complex callee can dispatch a
        // runtime string name through the descriptor case table. `ClosureCall` covers the
        // simple-variable form (`$cb(...)`); `ExprCall` covers complex callee expressions.
        ExprKind::ClosureCall { .. } | ExprKind::ExprCall { .. } => true,
        ExprKind::FunctionCall { name, args } => {
            let function_name = php_symbol_key(name.as_str().trim_start_matches('\\'));
            if function_name == "session_set_save_handler" || function_name == "eval" {
                return true;
            }
            if matches!(function_name.as_str(), "function_exists" | "is_callable")
                && args.first().is_some_and(|arg| {
                    matches!(
                        &arg.kind,
                        ExprKind::StringLiteral(value)
                            if php_symbol_key(value.trim_start_matches('\\'))
                                == "session_set_save_handler"
                    )
                })
            {
                return true;
            }
            function_call_needs_descriptor_invoker(name.as_str(), args)
        }
        // `new Fiber($cb)` selects a runtime callable descriptor by name. Unlike the
        // call_user_func family, the Fiber path treats any string-typed callback — including
        // string literals — as runtime dispatch, so this uses the broader predicate.
        ExprKind::NewObject { class_name, args } => {
            is_fiber_class_name(class_name.as_str())
                && args
                    .first()
                    .is_some_and(fiber_callback_may_be_runtime_dispatch)
        }
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            php_symbol_key(name.as_str().trim_start_matches('\\')) == "session_set_save_handler"
        }
        _ => false,
    }
}

/// Returns true when a dispatcher builtin call can route a runtime callable by name.
///
/// The callback argument position differs by builtin: `call_user_func`/
/// `call_user_func_array` and `array_map` take it first, while the array
/// filter/reduce/walk/sort helpers, `iterator_apply`, and `preg_replace_callback`
/// take it second (after the source array, pattern, or iterator).
fn function_call_needs_descriptor_invoker(name: &str, args: &[Expr]) -> bool {
    let callback = match php_symbol_key(name.trim_start_matches('\\')).as_str() {
        // Literal function names also need argument adaptation: a declared PHP `array`
        // parameter is boxed and cannot receive the regex runtime's raw match array.
        "preg_replace_callback" => return true,
        "call_user_func" | "call_user_func_array" | "forward_static_call"
        | "forward_static_call_array" | "array_map" | "register_shutdown_function"
        | "register_tick_function" | "unregister_tick_function" => args.first(),
        "array_filter" | "array_walk" | "array_walk_recursive" | "array_reduce" | "usort"
        | "uasort" | "uksort" | "iterator_apply" | "array_find" | "array_find_key"
        | "array_any" | "array_all" => args.get(1),
        "array_udiff" | "array_uintersect" | "array_diff_ukey" | "array_intersect_ukey"
        | "array_diff_uassoc" | "array_intersect_uassoc" | "array_udiff_assoc"
        | "array_uintersect_assoc" => args.get(2),
        // Two comparators: either one may be a runtime callable.
        "array_udiff_uassoc" | "array_uintersect_uassoc" => {
            return args
                .iter()
                .skip(2)
                .take(2)
                .any(callback_arg_may_be_runtime_dispatch);
        }
        _ => return false,
    };
    callback.is_some_and(callback_arg_may_be_runtime_dispatch)
}

/// Returns true when a callback argument may resolve to a runtime callable dispatch.
///
/// Statically resolved callback forms never go through the builtin string-name case table,
/// so they are excluded: closures, first-class callables, `[obj, "m"]` callable arrays, and
/// constant string-literal names (codegen resolves a literal callback name at compile time;
/// `callback_is_runtime_string` excludes string literals for the same reason). Everything
/// else (variables, concatenations, property reads, ternaries, calls) is conservatively
/// treated as a possible runtime-string dispatch.
fn callback_arg_may_be_runtime_dispatch(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => callback_arg_may_be_runtime_dispatch(value),
        ExprKind::Closure { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::ArrayLiteral(_)
        | ExprKind::ArrayLiteralAssoc(_)
        | ExprKind::ArrayLiteralMixed(_)
        | ExprKind::StringLiteral(_) => false,
        _ => true,
    }
}

/// Returns true when a `new Fiber($cb)` callback may resolve to a runtime callable dispatch.
///
/// The Fiber callable lowering selects a descriptor by runtime string name for any callback
/// whose contextual type is a string, so a string-literal callback (`new Fiber("strlen")`)
/// also uses the case table. Only closures, first-class callables, and callable arrays are
/// excluded because those build descriptors without consulting the string-name table.
fn fiber_callback_may_be_runtime_dispatch(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => fiber_callback_may_be_runtime_dispatch(value),
        ExprKind::Closure { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::ArrayLiteral(_)
        | ExprKind::ArrayLiteralAssoc(_) => false,
        _ => true,
    }
}

/// Returns true when a constructed class name denotes a `Fiber`.
fn is_fiber_class_name(name: &str) -> bool {
    php_symbol_key(name.trim_start_matches('\\')) == "fiber"
}
