//! Purpose:
//! Decides whether a parsed program references PHP's `ext/curl` surface — any of the
//! `curl_*` functions, any of the `Curl*`/`CURL*` classes, or any `CURLOPT_*` /
//! `CURLINFO_*` / `CURLE_*` / `CURL_*` constant — so the curl prelude is injected only
//! for programs that actually use curl.
//!
//! Called from:
//! - `crate::curl_prelude::inject_if_used`.
//!
//! Key details:
//! - Runs before the pipeline's name-resolution phase, so [`program_uses_curl`] first resolves
//!   a clone with the exact global curl function/class surface seeded as fallback symbols.
//!   This applies the authoritative PHP namespace/import rules without injecting the prelude:
//!   `namespace App; curl_init()` falls back to global curl, while `\App\curl_init()`, an
//!   imported user function, and a namespace-local declaration remain unrelated user symbols.
//! - THREE KINDS OF POSITION trigger injection: (a) a *function call* naming one of
//!   the `curl_*` functions — the dominant way the surface is used, since `curl_init()`
//!   is what mints a `CurlHandle` in the first place; (b) a *class-name* position
//!   naming one of curl's six classes (new, static receivers, `instanceof`, `catch`,
//!   `extends`/`implements`, type hints, trait uses, `use` imports); and (c) a
//!   *constant* reference whose name carries one of curl's four frozen prefixes, so a
//!   program that only mentions `CURLOPT_URL` still injects.
//! - THE FUNCTION SET IS EXACT. Every supported easy/multi/share function is enumerated;
//!   prefixes are never accepted. This prevents user functions such as
//!   `curl_multi_helper()` and `curl_share_cache()` from pulling in the bridge.
//! - Soundness over precision: a missed reference would drop the prelude and turn a
//!   valid program into an "undefined function/class" error, so the `match`es are
//!   exhaustive (no wildcard arm). Adding an AST node forces this file to be updated.
//!   A false positive costs more here than it does for the hash prelude — the injected
//!   declarations call the internal `__elephc_curl_*` builtins, which declare
//!   `Bridge("elephc_curl")` and therefore require the managed native `curl` package —
//!   which is exactly the pay-for-use guarantee this crate holds for every optional
//!   native surface, so the
//!   matching stays deliberately narrow rather than "anything starting with curl".
//! - CONSTANT PREFIXES ARE MATCHED CASE-SENSITIVELY after resolution because PHP constants
//!   are case-sensitive. The four frozen prefixes are `CURLOPT_`/`CURLINFO_`/`CURLE_`/
//!   `CURL_`; other real families (`CURLM_*`, `CURLPROTO_*`, `CURLAUTH_*`) are deliberately
//!   NOT matched, because a constant on its own does no curl work: it resolves through the
//!   builtin constant table unconditionally, with or without
//!   the prelude, and the call or class-name position that actually needs the prelude is
//!   caught by (a) or (b) above.

use elephc_chopper::syntax::names::Name;
use elephc_chopper::syntax::parser::ast::{
    CallableTarget, ClassConst, ClassMethod, ClassProperty, EnumCaseDecl, Expr, ExprKind,
    InstanceOfTarget, PackedField, StaticReceiver, Stmt, StmtKind, TraitAdaptation, TraitUse,
    TypeExpr,
};

/// The exact PHP functions the curl prelude declares. Whole-segment matches ensure future
/// user helpers with a curl-shaped prefix do not silently opt into the native bridge.
pub const CURL_FUNCTIONS: &[&str] = &[
    "curl_init",
    "curl_setopt",
    "curl_setopt_array",
    "curl_exec",
    "curl_close",
    "curl_copy_handle",
    "curl_errno",
    "curl_error",
    "curl_escape",
    "curl_unescape",
    "curl_getinfo",
    "curl_pause",
    "curl_reset",
    "curl_upkeep",
    "curl_version",
    "curl_strerror",
    "curl_file_create",
    "curl_multi_init",
    "curl_multi_add_handle",
    "curl_multi_remove_handle",
    "curl_multi_exec",
    "curl_multi_select",
    "curl_multi_info_read",
    "curl_multi_close",
    "curl_multi_getcontent",
    "curl_multi_setopt",
    "curl_multi_errno",
    "curl_multi_strerror",
    "curl_multi_get_handles",
    "curl_share_init",
    "curl_share_setopt",
    "curl_share_close",
    "curl_share_errno",
    "curl_share_strerror",
    "curl_share_init_persistent",
];

/// The `ext/curl` class-likes, from the shared class catalog (`CurlHandle`, `CurlMultiHandle`,
/// `CurlShareHandle`, `CurlSharePersistentHandle`, `CURLFile`, `CURLStringFile`).
pub fn curl_classes() -> &'static [&'static str] {
    elephc_core::hooks::class_names_in_module::get()(elephc_builtin_contract::PhpModule::Curl)
}

/// The four frozen constant prefixes from the task brief.
const CURL_CONSTANT_PREFIXES: &[&str] = &["CURLOPT_", "CURLINFO_", "CURLE_", "CURL_"];

/// Returns whether any statement resolves to the global curl surface, so the prelude must
/// be injected ahead of user code. Resolution errors are left for the pipeline's normal
/// name-resolution phase; an invalid program does not need speculative bridge injection.
pub fn program_uses_curl(program: &[Stmt]) -> bool {
    crate::resolve_memo::surface(program, CURL_FUNCTIONS, curl_classes())
        .is_some_and(|resolved| resolved.iter().any(stmt_refs_curl))
}

/// Returns whether a resolved name is one of curl's global functions. Function names are
/// case-insensitive, but a name with namespace segments is unrelated to the global surface.
fn name_is_curl_function(name: &Name) -> bool {
    CURL_FUNCTIONS
        .iter()
        .any(|candidate| elephc_core::hooks::is_additional_global_symbol::get()(name, candidate))
}

/// Returns whether a resolved name is one of curl's global classes. Class names are
/// case-insensitive, but a name with namespace segments is unrelated to the global surface.
fn name_is_curl_class(name: &Name) -> bool {
    curl_classes()
        .iter()
        .any(|candidate| elephc_core::hooks::is_additional_global_symbol::get()(name, candidate))
}

/// Returns whether a resolved global name carries one of curl's case-sensitive constant
/// prefixes (`CURLOPT_URL`, `CURLINFO_HTTP_CODE`, `CURLE_OK`, `CURL_HTTP_VERSION_2_0`).
fn name_is_curl_constant(name: &Name) -> bool {
    matches!(name.parts.as_slice(), [segment] if {
        CURL_CONSTANT_PREFIXES.iter().any(|prefix| {
            segment.len() > prefix.len() && segment.starts_with(prefix)
        })
    })
}

/// Returns whether a static receiver names a curl class (`CURLFile::...`).
/// `self`, `static`, and `parent` never resolve to a curl class at this position.
fn receiver_refs_curl(receiver: &StaticReceiver) -> bool {
    matches!(receiver, StaticReceiver::Named(name) if name_is_curl_class(name))
}

/// Returns whether an `instanceof` target references a curl class, recursing into the
/// operand when the target is a runtime expression.
fn instanceof_target_refs_curl(target: &InstanceOfTarget) -> bool {
    match target {
        InstanceOfTarget::Name(name) => name_is_curl_class(name),
        InstanceOfTarget::Generic(class_type) => type_refs_curl(class_type),
        InstanceOfTarget::Expr(expr) => expr_refs_curl(expr),
    }
}

/// Returns whether a first-class-callable target references the curl surface: a free
/// function (`curl_exec(...)`), a static-method receiver, or an instance-method object
/// expression.
fn callable_target_refs_curl(target: &CallableTarget) -> bool {
    match target {
        CallableTarget::Function(name) => name_is_curl_function(name),
        CallableTarget::StaticMethod { receiver, .. } => receiver_refs_curl(receiver),
        CallableTarget::Method { object, .. } => expr_refs_curl(object),
    }
}

/// Returns whether a type expression names a curl class, recursing through
/// nullable/union/array/buffer wrappers and `ptr<Class>` targets.
fn type_refs_curl(type_expr: &TypeExpr) -> bool {
    match type_expr {
        TypeExpr::Int
        | TypeExpr::Float
        | TypeExpr::Bool
        | TypeExpr::False
        | TypeExpr::Str
        | TypeExpr::Void
        | TypeExpr::Never
        | TypeExpr::Iterable => false,
        TypeExpr::Ptr(target) => target.as_ref().is_some_and(|name| name_is_curl_class(&elephc_chopper::syntax::names::pointer_target_leaf_name(name))),
        TypeExpr::Array(inner) | TypeExpr::Buffer(inner) | TypeExpr::Nullable(inner) => {
            type_refs_curl(inner)
        }
        TypeExpr::AssocArray { key, value } => type_refs_curl(key) || type_refs_curl(value),
        // A declared signature can name one of these classes, and a program
        // that mentions it only through a callback still needs the prelude.
        TypeExpr::CallableSig { params, ret } => {
            params.iter().any(type_refs_curl) || type_refs_curl(ret)
        }
        TypeExpr::Named(name) => name_is_curl_class(name),
        TypeExpr::GenericClass { name, args } => {
            name_is_curl_class(name) || args.iter().any(type_refs_curl)
        }
        TypeExpr::Union(members) | TypeExpr::Intersection(members) => {
            members.iter().any(type_refs_curl)
        }
    }
}

/// Returns whether any parameter's type hint or default value references the curl
/// surface. Shared by function, method, and closure parameter lists.
fn params_ref_curl(params: &[(String, Option<TypeExpr>, Option<Expr>, bool)]) -> bool {
    params.iter().any(|(_, type_expr, default, _)| {
        type_expr.as_ref().is_some_and(type_refs_curl)
            || default.as_ref().is_some_and(expr_refs_curl)
    })
}

/// Returns whether a `use Trait` clause names a curl class through its trait list or any
/// conflict-resolution adaptation.
fn trait_use_refs_curl(trait_use: &TraitUse) -> bool {
    trait_use.trait_names.iter().any(name_is_curl_class)
        || trait_use.adaptations.iter().any(|adaptation| match adaptation {
            TraitAdaptation::Alias { trait_name, .. } => {
                trait_name.as_ref().is_some_and(name_is_curl_class)
            }
            TraitAdaptation::InsteadOf {
                trait_name,
                instead_of,
                ..
            } => {
                trait_name.as_ref().is_some_and(name_is_curl_class)
                    || instead_of.iter().any(name_is_curl_class)
            }
        })
}

/// Returns whether a class property's type hint or default value references the curl
/// surface.
fn class_property_refs_curl(property: &ClassProperty) -> bool {
    property.type_expr.as_ref().is_some_and(type_refs_curl)
        || property.default.as_ref().is_some_and(expr_refs_curl)
}

/// Returns whether a method's parameters, return type, or body reference the curl
/// surface.
fn class_method_refs_curl(method: &ClassMethod) -> bool {
    params_ref_curl(&method.params)
        || method.return_type.as_ref().is_some_and(type_refs_curl)
        || method.body.iter().any(stmt_refs_curl)
}

/// Returns whether a class constant's initializer references the curl surface.
fn class_const_refs_curl(constant: &ClassConst) -> bool {
    expr_refs_curl(&constant.value)
}

/// Returns whether an enum case's backing-value expression references the curl surface.
fn enum_case_refs_curl(case: &EnumCaseDecl) -> bool {
    case.value.as_ref().is_some_and(expr_refs_curl)
}

/// Returns whether a `packed class` field's type references a curl class. A curl class is
/// never a valid packed field type, but the field is walked for completeness.
fn packed_field_refs_curl(field: &PackedField) -> bool {
    type_refs_curl(&field.type_expr)
}

/// Returns whether an expression references the curl surface at any function-call,
/// class-name, or constant position, recursing into every child expression and statement.
/// The `match` is exhaustive so a newly added `ExprKind` cannot silently bypass detection.
fn expr_refs_curl(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Runtime(runtime) => runtime.exprs().any(expr_refs_curl),
        ExprKind::Reference(inner) => expr_refs_curl(inner),
        // Leaves and identifier-only forms carry no curl reference.
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::This
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::MagicConstant(_) => false,

        // A bare constant is the third trigger position: `curl_setopt($ch, CURLOPT_URL, …)`
        // names the constant, and a program that mentions only `CURLOPT_URL` still asks for
        // the curl surface.
        ExprKind::ConstRef(name) => name_is_curl_constant(name),

        ExprKind::BinaryOp { left, right, .. } => expr_refs_curl(left) || expr_refs_curl(right),
        ExprKind::InstanceOf { value, target } => {
            expr_refs_curl(value) || instanceof_target_refs_curl(target)
        }
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::YieldFrom(inner) => expr_refs_curl(inner),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            expr_refs_curl(value) || expr_refs_curl(default)
        }
        ExprKind::Pipe { value, callable } => expr_refs_curl(value) || expr_refs_curl(callable),
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            expr_refs_curl(target)
                || expr_refs_curl(value)
                || result_target.as_deref().is_some_and(expr_refs_curl)
                || prelude.iter().any(stmt_refs_curl)
        }
        // A free-function call is the dominant curl position: `curl_init()` is the only
        // way to obtain a `CurlHandle` in the first place, so a program may drive a
        // transfer without ever naming the class.
        ExprKind::FunctionCall { name, args } => {
            name_is_curl_function(name) || args.iter().any(expr_refs_curl)
        }
        ExprKind::ClosureCall { args, .. } => args.iter().any(expr_refs_curl),
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_refs_curl),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs
            .iter()
            .any(|(key, value)| expr_refs_curl(key) || expr_refs_curl(value)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_refs_curl),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_refs_curl(subject)
                || arms.iter().any(|(conditions, body)| {
                    conditions.iter().any(expr_refs_curl) || expr_refs_curl(body)
                })
                || default.as_deref().is_some_and(expr_refs_curl)
        }
        ExprKind::ArrayAccess { array, index } => expr_refs_curl(array) || expr_refs_curl(index),
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => expr_refs_curl(condition) || expr_refs_curl(then_expr) || expr_refs_curl(else_expr),
        ExprKind::Cast { expr, .. } | ExprKind::PtrCast { expr, .. } => expr_refs_curl(expr),
        ExprKind::Closure {
            params,
            return_type,
            body,
            ..
        } => {
            params_ref_curl(params)
                || return_type.as_ref().is_some_and(type_refs_curl)
                || body.iter().any(stmt_refs_curl)
        }
        ExprKind::NamedArg { value, .. } => expr_refs_curl(value),
        ExprKind::ExprCall { callee, args } => {
            expr_refs_curl(callee) || args.iter().any(expr_refs_curl)
        }
        ExprKind::NewObject { class_name, args } => {
            name_is_curl_class(class_name) || args.iter().any(expr_refs_curl)
        }
        ExprKind::NewGeneric { class_type, args } => {
            type_refs_curl(class_type) || args.iter().any(expr_refs_curl)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_refs_curl(name_expr) || args.iter().any(expr_refs_curl)
        }
        ExprKind::NewDynamicObject {
            class_name,
            fallback_class,
            required_parent,
            args,
        } => {
            expr_refs_curl(class_name)
                || name_is_curl_class(fallback_class)
                || name_is_curl_class(required_parent)
                || args.iter().any(expr_refs_curl)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_refs_curl(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_refs_curl(object) || expr_refs_curl(property)
        }
        ExprKind::StaticPropertyAccess { receiver, .. } => receiver_refs_curl(receiver),
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_refs_curl(object) || args.iter().any(expr_refs_curl)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => expr_refs_curl(object) || expr_refs_curl(method) || args.iter().any(expr_refs_curl),
        ExprKind::StaticMethodCall { receiver, args, .. } => {
            receiver_refs_curl(receiver) || args.iter().any(expr_refs_curl)
        }
        ExprKind::FirstClassCallable(target) => callable_target_refs_curl(target),
        ExprKind::BufferNew { element_type, len } => {
            type_refs_curl(element_type) || expr_refs_curl(len)
        }
        ExprKind::ClassConstant { receiver }
        | ExprKind::ScopedConstantAccess { receiver, .. } => receiver_refs_curl(receiver),
        ExprKind::ObjectClassName { object } => expr_refs_curl(object),
        ExprKind::NewScopedObject { receiver, args } => {
            receiver_refs_curl(receiver) || args.iter().any(expr_refs_curl)
        }
        ExprKind::Yield { key, value } => {
            key.as_deref().is_some_and(expr_refs_curl)
                || value.as_deref().is_some_and(expr_refs_curl)
        }
        // Transient: the resolver expands this into the included file's statements before
        // curl detection runs, so it should never reach here. Recurse into the path
        // expression defensively to keep detection exhaustive and correct.
        ExprKind::IncludeValue { path, .. } => expr_refs_curl(path),
    }
}

/// Returns whether a statement references the curl surface at any function-call,
/// class-name, or constant position, recursing into nested statements, expressions, and
/// class members. The `match` is exhaustive so a newly added `StmtKind` cannot silently
/// bypass detection.
fn stmt_refs_curl(stmt: &Stmt) -> bool {
    match &stmt.kind {
        // Statements with no curl-name position and no child expr/stmt.
        StmtKind::RefAssign { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::Global { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => false,

        // An aliased import (`use CurlHandle as Ch;`) names the class only here; the later
        // `new Ch()` / `Ch $c` carries the alias, which the walk cannot otherwise connect
        // back — so skipping imports would be a false negative. Function imports
        // (`use function curl_init as ci;`) land in the same list and are caught by the
        // same check, which is why both name tests are applied.
        StmtKind::UseDecl { imports } => imports
            .iter()
            .any(|item| name_is_curl_class(&item.name) || name_is_curl_function(&item.name)),

        StmtKind::Echo(expr) | StmtKind::Throw(expr) | StmtKind::ExprStmt(expr) => {
            expr_refs_curl(expr)
        }
        StmtKind::Assign { value, .. } => expr_refs_curl(value),
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_refs_curl(condition)
                || then_body.iter().any(stmt_refs_curl)
                || elseif_clauses
                    .iter()
                    .any(|(cond, body)| expr_refs_curl(cond) || body.iter().any(stmt_refs_curl))
                || else_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_refs_curl))
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            then_body.iter().any(stmt_refs_curl)
                || else_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_refs_curl))
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            expr_refs_curl(condition) || body.iter().any(stmt_refs_curl)
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_refs_curl)
                || condition.as_ref().is_some_and(expr_refs_curl)
                || update.as_deref().is_some_and(stmt_refs_curl)
                || body.iter().any(stmt_refs_curl)
        }
        StmtKind::ArrayAssign { index, value, .. } => {
            expr_refs_curl(index) || expr_refs_curl(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_refs_curl(target) || expr_refs_curl(value)
        }
        StmtKind::ArrayPush { value, .. } => expr_refs_curl(value),
        StmtKind::TypedAssign {
            type_expr, value, ..
        } => type_refs_curl(type_expr) || expr_refs_curl(value),
        StmtKind::Foreach { array, body, .. } => {
            expr_refs_curl(array) || body.iter().any(stmt_refs_curl)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            expr_refs_curl(subject)
                || cases.iter().any(|(conditions, body)| {
                    conditions.iter().any(expr_refs_curl) || body.iter().any(stmt_refs_curl)
                })
                || default
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_refs_curl))
        }
        StmtKind::Include { path, .. } => expr_refs_curl(path),
        StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. } => body.iter().any(stmt_refs_curl),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            try_body.iter().any(stmt_refs_curl)
                || catches.iter().any(|catch| {
                    catch.exception_types.iter().any(name_is_curl_class)
                        || catch.body.iter().any(stmt_refs_curl)
                })
                || finally_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_refs_curl))
        }
        StmtKind::FunctionDecl {
            params,
            return_type,
            body,
            ..
        } => {
            params_ref_curl(params)
                || return_type.as_ref().is_some_and(type_refs_curl)
                || body.iter().any(stmt_refs_curl)
        }
        StmtKind::Return(value) => value.as_ref().is_some_and(expr_refs_curl),
        StmtKind::ConstDecl { value, .. } => expr_refs_curl(value),
        StmtKind::ListUnpack { value, .. } => expr_refs_curl(value),
        StmtKind::StaticVar { init, .. } => expr_refs_curl(init),
        StmtKind::ClassDecl {
            extends,
            implements,
            trait_uses,
            properties,
            methods,
            constants,
            ..
        } => {
            extends.as_ref().is_some_and(name_is_curl_class)
                || implements.iter().any(name_is_curl_class)
                || trait_uses.iter().any(trait_use_refs_curl)
                || properties.iter().any(class_property_refs_curl)
                || methods.iter().any(class_method_refs_curl)
                || constants.iter().any(class_const_refs_curl)
        }
        StmtKind::EnumDecl {
            backing_type,
            cases,
            ..
        } => {
            backing_type.as_ref().is_some_and(type_refs_curl)
                || cases.iter().any(enum_case_refs_curl)
        }
        StmtKind::PackedClassDecl { fields, .. } => fields.iter().any(packed_field_refs_curl),
        StmtKind::InterfaceDecl {
            extends,
            properties,
            methods,
            constants,
            ..
        } => {
            extends.iter().any(name_is_curl_class)
                || properties.iter().any(class_property_refs_curl)
                || methods.iter().any(class_method_refs_curl)
                || constants.iter().any(class_const_refs_curl)
        }
        StmtKind::TraitDecl {
            trait_uses,
            properties,
            methods,
            constants,
            ..
        } => {
            trait_uses.iter().any(trait_use_refs_curl)
                || properties.iter().any(class_property_refs_curl)
                || methods.iter().any(class_method_refs_curl)
                || constants.iter().any(class_const_refs_curl)
        }
        StmtKind::PropertyAssign { object, value, .. } => {
            expr_refs_curl(object) || expr_refs_curl(value)
        }
        StmtKind::StaticPropertyAssign {
            receiver, value, ..
        }
        | StmtKind::StaticPropertyArrayPush {
            receiver, value, ..
        } => receiver_refs_curl(receiver) || expr_refs_curl(value),
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            index,
            value,
            ..
        } => receiver_refs_curl(receiver) || expr_refs_curl(index) || expr_refs_curl(value),
        StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_refs_curl(object) || expr_refs_curl(value)
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => expr_refs_curl(object) || expr_refs_curl(index) || expr_refs_curl(value),
    }
}


