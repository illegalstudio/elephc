//! Purpose:
//! Decides whether a parsed program references the surface the hash prelude declares:
//! one of its PHP functions, the `HashContext` class, or a `hash()` / `hash_file()` call
//! that passes `$options`. The prelude is injected only for such programs.
//!
//! Called from:
//! - `crate::hash_prelude::inject_if_used` and `crate::hash_prelude::program_uses_surface`.
//!
//! Key details:
//! - Runs before or after name resolution, so names may be raw or canonical while PHP function
//!   and class names remain case-insensitive. A reference may be written `hash_init`,
//!   `\hash_init`, or `\Some\hash_init`, and `HashContext` may be spelled
//!   `\HashContext` or `hashcontext`. The walk therefore matches the unqualified
//!   last segment case-insensitively.
//! - Three kinds of positions trigger injection: (a) a *function call* or first-class
//!   callable naming a prelude function; (b) a *class-name* position naming
//!   `HashContext` (new, static receivers, `instanceof`, `catch`,
//!   `extends`/`implements`, type hints, trait uses, `use` imports); and (c) a call to
//!   `hash` or `hash_file` whose arguments pass `$options`, which the name resolver
//!   renames to a prelude helper (`crate::hash_prelude::call_passes_options`).
//!   A `use function` import of either global name counts too, because the alias it
//!   introduces hides the name from that call-site test.
//! - A prelude function named only by a string (`array_map('md5_file', $files)`,
//!   `function_exists('hash_hkdf')`) is found through the shared usage collector, which
//!   knows the callable positions; the walk here does not read string literals.
//! - THE FUNCTION SET IS EXACT, NOT A PREFIX. The rest of the `hash*` family (`hash`,
//!   `hash_hmac`, `hash_file`, `hash_algos`, `hash_equals`) are ordinary native builtins
//!   that need no prelude, so a `hash` prefix test would inject the prelude for every
//!   one-shot `hash('sha256', $s)`. Matching whole segments keeps those programs
//!   untouched.
//! - Soundness over precision: a missed reference would drop the prelude and turn a
//!   valid program into an "undefined function/class" error, so the `match`es are
//!   exhaustive (no wildcard arm). Adding an AST node forces this file to be
//!   updated. False positives (e.g. a namespaced `\App\hash_final()` of the user's
//!   own) only inject declarations, which is harmless: the prelude carries no
//!   executable top-level code.

use crate::names::Name;
use crate::parser::ast::{
    CallableTarget, ClassConst, ClassMethod, ClassProperty, EnumCaseDecl, Expr, ExprKind,
    InstanceOfTarget, PackedField, StaticReceiver, Stmt, StmtKind, TraitAdaptation, TraitUse,
    TypeExpr, UseKind,
};

/// The PHP functions the hash prelude declares. Deliberately exhaustive and exact:
/// every other `hash*` function stays a native builtin and must NOT pull the prelude
/// into a program that does not need it.
const HASH_PRELUDE_FUNCTIONS: &[&str] = &[
    "hash_init",
    "hash_update",
    "hash_update_file",
    "hash_update_stream",
    "hash_final",
    "hash_copy",
    "hash_hmac_algos",
    "hash_hmac_file",
    "hash_pbkdf2",
    "hash_hkdf",
    "md5_file",
    "sha1_file",
    "mhash",
    "mhash_count",
    "mhash_get_block_size",
    "mhash_get_hash_name",
    "mhash_keygen_s2k",
];

/// The single OOP class the hash prelude declares. PHP 8 migrated the streaming
/// context from a resource to this object, so it is the only class-name position
/// worth detecting.
const HASH_CONTEXT_CLASS: &str = "HashContext";

/// Returns whether the program references the hash prelude's surface, so the prelude
/// must be injected ahead of user code.
pub(super) fn program_uses_hash_surface(program: &[Stmt]) -> bool {
    program.iter().any(stmt_refs_hash) || names_prelude_function_in_a_string(program)
}

/// Returns whether a string literal in a callable or existence-probe position names a
/// prelude function (`array_map('md5_file', ...)`, `function_exists('hash_hkdf')`).
fn names_prelude_function_in_a_string(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    let names = |literal: &String| {
        let segment = literal.rsplit('\\').next().unwrap_or(literal);
        HASH_PRELUDE_FUNCTIONS
            .iter()
            .any(|candidate| segment.eq_ignore_ascii_case(candidate))
    };
    // The native one-shot builtins take `$options` through the prelude helper when reached by a
    // callable (php accepts `call_user_func('hash', ..., $options)`), so a string naming one of
    // them in a callable slot pulls the prelude in too.
    let options_names = |literal: &String| {
        let segment = literal.rsplit('\\').next().unwrap_or(literal);
        super::options_helper(segment).is_some()
    };
    usage.literals.iter().any(names)
        || usage.callable_slot_literals.iter().any(|literal| names(literal) || options_names(literal))
}

/// Returns whether a call to `name` with `args` is a `hash()` / `hash_file()` call the
/// name resolver will route to a prelude helper because it passes `$options`.
fn call_routes_to_an_options_helper(name: &Name, args: &[Expr]) -> bool {
    name.last_segment()
        .is_some_and(|segment| super::options_helper(segment).is_some())
        && super::call_passes_options(args)
}

/// Returns whether `name`'s unqualified last segment is one of the prelude's
/// functions, compared case-insensitively to match PHP's case-insensitive function
/// names and any namespace/leading-backslash form (`hash_init`, `\hash_init`,
/// `\Some\hash_init`). Whole-segment equality, never a prefix — see the module
/// preamble.
fn name_is_hash_function(name: &Name) -> bool {
    name.last_segment().is_some_and(|segment| {
        HASH_PRELUDE_FUNCTIONS
            .iter()
            .any(|candidate| segment.eq_ignore_ascii_case(candidate))
    })
}

/// Returns whether `name`'s unqualified last segment is `HashContext`, compared
/// case-insensitively and tolerant of any namespace/leading-backslash form
/// (`HashContext`, `\HashContext`, `\Foo\HashContext`).
fn name_is_hash_class(name: &Name) -> bool {
    name.last_segment()
        .is_some_and(|segment| segment.eq_ignore_ascii_case(HASH_CONTEXT_CLASS))
}

/// Returns whether a static receiver names the hash class (`HashContext::...`).
/// `self`, `static`, and `parent` never resolve to `HashContext` at this position.
fn receiver_refs_hash(receiver: &StaticReceiver) -> bool {
    matches!(receiver, StaticReceiver::Named(name) if name_is_hash_class(name))
}

/// Returns whether an `instanceof` target references the hash class, recursing into
/// the operand when the target is a runtime expression.
fn instanceof_target_refs_hash(target: &InstanceOfTarget) -> bool {
    match target {
        InstanceOfTarget::Name(name) => name_is_hash_class(name),
        InstanceOfTarget::Generic(class_type) => type_refs_hash(class_type),
        InstanceOfTarget::Expr(expr) => expr_refs_hash(expr),
    }
}

/// Returns whether a first-class-callable target references the hashing surface: a
/// free function (`hash_update(...)`), a static-method receiver, or an
/// instance-method object expression.
fn callable_target_refs_hash(target: &CallableTarget) -> bool {
    match target {
        CallableTarget::Function(name) => {
            name_is_hash_function(name)
                || name.last_segment().is_some_and(|segment| super::options_helper(segment).is_some())
        }
        CallableTarget::StaticMethod { receiver, .. } => receiver_refs_hash(receiver),
        CallableTarget::Method { object, .. } => expr_refs_hash(object),
    }
}

/// Returns whether a type expression names the hash class, recursing through
/// nullable/union/array/buffer wrappers and `ptr<Class>` targets.
fn type_refs_hash(type_expr: &TypeExpr) -> bool {
    match type_expr {
        TypeExpr::Int
        | TypeExpr::Float
        | TypeExpr::Bool
        | TypeExpr::False
        | TypeExpr::Str
        | TypeExpr::Void
        | TypeExpr::Never
        | TypeExpr::Iterable => false,
        TypeExpr::Ptr(target) => target.as_ref().is_some_and(|name| name_is_hash_class(&crate::names::pointer_target_leaf_name(name))),
        TypeExpr::Array(inner) | TypeExpr::Buffer(inner) | TypeExpr::Nullable(inner) => {
            type_refs_hash(inner)
        }
        TypeExpr::AssocArray { key, value } => type_refs_hash(key) || type_refs_hash(value),
        // A declared signature can name one of these classes, and a program
        // that mentions it only through a callback still needs the prelude.
        TypeExpr::CallableSig { params, ret } => {
            params.iter().any(type_refs_hash) || type_refs_hash(ret)
        }
        TypeExpr::Named(name) => name_is_hash_class(name),
        TypeExpr::GenericClass { name, args } => {
            name_is_hash_class(name) || args.iter().any(type_refs_hash)
        }
        TypeExpr::Union(members) | TypeExpr::Intersection(members) => {
            members.iter().any(type_refs_hash)
        }
    }
}

/// Returns whether any parameter's type hint or default value references the
/// hashing surface. Shared by function, method, and closure parameter lists.
fn params_ref_hash(params: &[(String, Option<TypeExpr>, Option<Expr>, bool)]) -> bool {
    params.iter().any(|(_, type_expr, default, _)| {
        type_expr.as_ref().is_some_and(type_refs_hash)
            || default.as_ref().is_some_and(expr_refs_hash)
    })
}

/// Returns whether a `use Trait` clause names the hash class through its trait list
/// or any conflict-resolution adaptation.
fn trait_use_refs_hash(trait_use: &TraitUse) -> bool {
    trait_use.trait_names.iter().any(name_is_hash_class)
        || trait_use.adaptations.iter().any(|adaptation| match adaptation {
            TraitAdaptation::Alias { trait_name, .. } => {
                trait_name.as_ref().is_some_and(name_is_hash_class)
            }
            TraitAdaptation::InsteadOf {
                trait_name,
                instead_of,
                ..
            } => {
                trait_name.as_ref().is_some_and(name_is_hash_class)
                    || instead_of.iter().any(name_is_hash_class)
            }
        })
}

/// Returns whether a class property's type hint or default value references the
/// hashing surface.
fn class_property_refs_hash(property: &ClassProperty) -> bool {
    property.type_expr.as_ref().is_some_and(type_refs_hash)
        || property.default.as_ref().is_some_and(expr_refs_hash)
}

/// Returns whether a method's parameters, return type, or body reference the
/// hashing surface.
fn class_method_refs_hash(method: &ClassMethod) -> bool {
    params_ref_hash(&method.params)
        || method.return_type.as_ref().is_some_and(type_refs_hash)
        || method.body.iter().any(stmt_refs_hash)
}

/// Returns whether a class constant's initializer references the hashing surface.
fn class_const_refs_hash(constant: &ClassConst) -> bool {
    expr_refs_hash(&constant.value)
}

/// Returns whether an enum case's backing-value expression references the hashing
/// surface.
fn enum_case_refs_hash(case: &EnumCaseDecl) -> bool {
    case.value.as_ref().is_some_and(expr_refs_hash)
}

/// Returns whether a `packed class` field's type references the hash class.
/// `HashContext` is never a valid packed field type, but the field is walked for
/// completeness.
fn packed_field_refs_hash(field: &PackedField) -> bool {
    type_refs_hash(&field.type_expr)
}

/// Returns whether an expression references the hashing surface at any
/// function-call or class-name position, recursing into every child expression and
/// statement. The `match` is exhaustive so a newly added `ExprKind` cannot silently
/// bypass detection.
fn expr_refs_hash(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Runtime(runtime) => runtime.exprs().any(expr_refs_hash),
        ExprKind::Reference(inner) => expr_refs_hash(inner),
        // Leaves and identifier-only forms carry no hash reference.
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
        | ExprKind::ConstRef(_)
        | ExprKind::MagicConstant(_) => false,

        ExprKind::BinaryOp { left, right, .. } => expr_refs_hash(left) || expr_refs_hash(right),
        ExprKind::InstanceOf { value, target } => {
            expr_refs_hash(value) || instanceof_target_refs_hash(target)
        }
        ExprKind::Negate(inner)
        | ExprKind::ArrayReference(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::YieldFrom(inner) => expr_refs_hash(inner),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            expr_refs_hash(value) || expr_refs_hash(default)
        }
        ExprKind::Pipe { value, callable } => expr_refs_hash(value) || expr_refs_hash(callable),
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            expr_refs_hash(target)
                || expr_refs_hash(value)
                || result_target.as_deref().is_some_and(expr_refs_hash)
                || prelude.iter().any(stmt_refs_hash)
        }
        // A free-function call is the dominant hash-context position: `hash_init()`
        // is the only way to obtain a `HashContext` in the first place, so a program
        // may stream a hash without ever naming the class.
        ExprKind::FunctionCall { name, args } => {
            name_is_hash_function(name)
                || call_routes_to_an_options_helper(name, args)
                || args.iter().any(expr_refs_hash)
        }
        ExprKind::ClosureCall { args, .. } => args.iter().any(expr_refs_hash),
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_refs_hash),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs
            .iter()
            .any(|(key, value)| expr_refs_hash(key) || expr_refs_hash(value)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_refs_hash),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_refs_hash(subject)
                || arms.iter().any(|(conditions, body)| {
                    conditions.iter().any(expr_refs_hash) || expr_refs_hash(body)
                })
                || default.as_deref().is_some_and(expr_refs_hash)
        }
        ExprKind::ArrayAccess { array, index } => expr_refs_hash(array) || expr_refs_hash(index),
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => expr_refs_hash(condition) || expr_refs_hash(then_expr) || expr_refs_hash(else_expr),
        ExprKind::Cast { expr, .. } | ExprKind::PtrCast { expr, .. } => expr_refs_hash(expr),
        ExprKind::Closure {
            params,
            return_type,
            body,
            ..
        } => {
            params_ref_hash(params)
                || return_type.as_ref().is_some_and(type_refs_hash)
                || body.iter().any(stmt_refs_hash)
        }
        ExprKind::NamedArg { value, .. } => expr_refs_hash(value),
        ExprKind::ExprCall { callee, args } => {
            expr_refs_hash(callee) || args.iter().any(expr_refs_hash)
        }
        ExprKind::NewObject { class_name, args } => {
            name_is_hash_class(class_name) || args.iter().any(expr_refs_hash)
        }
        ExprKind::NewGeneric { class_type, args } => {
            type_refs_hash(class_type) || args.iter().any(expr_refs_hash)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_refs_hash(name_expr) || args.iter().any(expr_refs_hash)
        }
        ExprKind::NewDynamicObject {
            class_name,
            fallback_class,
            required_parent,
            args,
        } => {
            expr_refs_hash(class_name)
                || name_is_hash_class(fallback_class)
                || name_is_hash_class(required_parent)
                || args.iter().any(expr_refs_hash)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_refs_hash(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_refs_hash(object) || expr_refs_hash(property)
        }
        ExprKind::StaticPropertyAccess { receiver, .. } => receiver_refs_hash(receiver),
        ExprKind::DynamicStaticPropertyAccess { receiver, property } => {
            receiver_refs_hash(receiver) || expr_refs_hash(property)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_refs_hash(object) || args.iter().any(expr_refs_hash)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => expr_refs_hash(object) || expr_refs_hash(method) || args.iter().any(expr_refs_hash),
        ExprKind::StaticMethodCall { receiver, args, .. } => {
            receiver_refs_hash(receiver) || args.iter().any(expr_refs_hash)
        }
        ExprKind::FirstClassCallable(target) => callable_target_refs_hash(target),
        ExprKind::BufferNew { element_type, len } => {
            type_refs_hash(element_type) || expr_refs_hash(len)
        }
        ExprKind::ClassConstant { receiver }
        | ExprKind::ScopedConstantAccess { receiver, .. } => receiver_refs_hash(receiver),
        ExprKind::ObjectClassName { object } => expr_refs_hash(object),
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => expr_refs_hash(receiver),
        ExprKind::NewScopedObject { receiver, args } => {
            receiver_refs_hash(receiver) || args.iter().any(expr_refs_hash)
        }
        ExprKind::Yield { key, value } => {
            key.as_deref().is_some_and(expr_refs_hash)
                || value.as_deref().is_some_and(expr_refs_hash)
        }
        // Transient: the resolver expands this into the included file's statements
        // before hash detection runs, so it should never reach here. Recurse into the
        // path expression defensively to keep detection exhaustive and correct.
        ExprKind::IncludeValue { path, .. } => expr_refs_hash(path),
    }
}

/// Returns whether a statement references the hashing surface at any function-call
/// or class-name position, recursing into nested statements, expressions, and class
/// members. The `match` is exhaustive so a newly added `StmtKind` cannot silently
/// bypass detection.
fn stmt_refs_hash(stmt: &Stmt) -> bool {
    match &stmt.kind {
        // Statements with no hash-name position and no child expr/stmt.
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

        // An aliased import (`use HashContext as Ctx;`) names the class only here;
        // the later `new Ctx()` / `Ctx $c` carries the alias, which the walk cannot
        // otherwise connect back — so skipping imports would be a false negative.
        // Function imports (`use function hash_init as hi;`) land in the same list
        // and are caught by the same check, which is why both name tests are applied.
        // A function import of the global `hash` or `hash_file` counts as well:
        // `use function hash as h;` hides the name from the call-site test, and
        // `h("xxh32", $data, false, $options)` is only sent to the options helper when
        // the prelude declared it. A class or constant of that name, or a function of
        // another namespace (`use function Vendor\hash;`), is not the builtin.
        StmtKind::UseDecl { imports } => imports.iter().any(|item| {
            name_is_hash_class(&item.name)
                || name_is_hash_function(&item.name)
                || (item.kind == UseKind::Function
                    && item.name.parts.len() == 1
                    && item
                        .name
                        .last_segment()
                        .is_some_and(|segment| super::options_helper(segment).is_some()))
        }),

        StmtKind::Echo(expr) | StmtKind::Throw(expr) | StmtKind::ExprStmt(expr) => {
            expr_refs_hash(expr)
        }
        StmtKind::Assign { value, .. } => expr_refs_hash(value),
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_refs_hash(condition)
                || then_body.iter().any(stmt_refs_hash)
                || elseif_clauses
                    .iter()
                    .any(|(cond, body)| expr_refs_hash(cond) || body.iter().any(stmt_refs_hash))
                || else_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_refs_hash))
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            then_body.iter().any(stmt_refs_hash)
                || else_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_refs_hash))
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            expr_refs_hash(condition) || body.iter().any(stmt_refs_hash)
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_refs_hash)
                || condition.as_ref().is_some_and(expr_refs_hash)
                || update.as_deref().is_some_and(stmt_refs_hash)
                || body.iter().any(stmt_refs_hash)
        }
        StmtKind::ArrayAssign { index, value, .. } => {
            expr_refs_hash(index) || expr_refs_hash(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_refs_hash(target) || expr_refs_hash(value)
        }
        StmtKind::ArrayPush { value, .. } => expr_refs_hash(value),
        StmtKind::TypedAssign {
            type_expr, value, ..
        } => type_refs_hash(type_expr) || expr_refs_hash(value),
        StmtKind::Foreach { array, body, .. } => {
            expr_refs_hash(array) || body.iter().any(stmt_refs_hash)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            expr_refs_hash(subject)
                || cases.iter().any(|(conditions, body)| {
                    conditions.iter().any(expr_refs_hash) || body.iter().any(stmt_refs_hash)
                })
                || default
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_refs_hash))
        }
        StmtKind::Include { path, .. } => expr_refs_hash(path),
        StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. } => body.iter().any(stmt_refs_hash),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            try_body.iter().any(stmt_refs_hash)
                || catches.iter().any(|catch| {
                    catch.exception_types.iter().any(name_is_hash_class)
                        || catch.body.iter().any(stmt_refs_hash)
                })
                || finally_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_refs_hash))
        }
        StmtKind::FunctionDecl {
            params,
            return_type,
            body,
            ..
        } => {
            params_ref_hash(params)
                || return_type.as_ref().is_some_and(type_refs_hash)
                || body.iter().any(stmt_refs_hash)
        }
        StmtKind::Return(value) => value.as_ref().is_some_and(expr_refs_hash),
        StmtKind::ConstDecl { value, .. } => expr_refs_hash(value),
        StmtKind::ListUnpack { value, .. } => expr_refs_hash(value),
        StmtKind::StaticVar { init, .. } => expr_refs_hash(init),
        StmtKind::ClassDecl {
            extends,
            implements,
            trait_uses,
            properties,
            methods,
            constants,
            ..
        } => {
            extends.as_ref().is_some_and(name_is_hash_class)
                || implements.iter().any(name_is_hash_class)
                || trait_uses.iter().any(trait_use_refs_hash)
                || properties.iter().any(class_property_refs_hash)
                || methods.iter().any(class_method_refs_hash)
                || constants.iter().any(class_const_refs_hash)
        }
        StmtKind::EnumDecl {
            backing_type,
            cases,
            ..
        } => {
            backing_type.as_ref().is_some_and(type_refs_hash)
                || cases.iter().any(enum_case_refs_hash)
        }
        StmtKind::PackedClassDecl { fields, .. } => fields.iter().any(packed_field_refs_hash),
        StmtKind::InterfaceDecl {
            extends,
            properties,
            methods,
            constants,
            ..
        } => {
            extends.iter().any(name_is_hash_class)
                || properties.iter().any(class_property_refs_hash)
                || methods.iter().any(class_method_refs_hash)
                || constants.iter().any(class_const_refs_hash)
        }
        StmtKind::TraitDecl {
            trait_uses,
            properties,
            methods,
            constants,
            ..
        } => {
            trait_uses.iter().any(trait_use_refs_hash)
                || properties.iter().any(class_property_refs_hash)
                || methods.iter().any(class_method_refs_hash)
                || constants.iter().any(class_const_refs_hash)
        }
        StmtKind::PropertyAssign { object, value, .. } => {
            expr_refs_hash(object) || expr_refs_hash(value)
        }
        StmtKind::PropertyRefAssign { object, source, .. } => {
            expr_refs_hash(object) || expr_refs_hash(source)
        }
        StmtKind::StaticPropertyAssign {
            receiver, value, ..
        }
        | StmtKind::StaticPropertyArrayPush {
            receiver, value, ..
        } => receiver_refs_hash(receiver) || expr_refs_hash(value),
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            index,
            value,
            ..
        } => receiver_refs_hash(receiver) || expr_refs_hash(index) || expr_refs_hash(value),
        StmtKind::StaticPropertyElementRefAssign {
            receiver,
            index,
            source,
            ..
        } => receiver_refs_hash(receiver) || expr_refs_hash(index) || expr_refs_hash(source),
        StmtKind::DynamicStaticPropertyWrite {
            receiver,
            property,
            index,
            value,
            ..
        } => {
            receiver_refs_hash(receiver)
                || expr_refs_hash(property)
                || index.as_ref().is_some_and(expr_refs_hash)
                || expr_refs_hash(value)
        }
        StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_refs_hash(object) || expr_refs_hash(value)
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => expr_refs_hash(object) || expr_refs_hash(index) || expr_refs_hash(value),
        StmtKind::ClassLikeActivate { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for the hash prelude trigger: every prelude function, every
    //! `HashContext` class-name position and the `$options` forms of `hash()` and
    //! `hash_file()` are detected across `\`-qualified and mixed-case spellings, while
    //! the one-shot `hash*` builtins and non-call mentions are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_hash_surface` runs inside `inject_if_used`.

    use super::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse,
    /// before any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = crate::lexer::tokenize(source).expect("test source must tokenize");
        crate::parser::parse(&tokens).expect("test source must parse")
    }

    /// `hash_init(...)` — the only way to mint a context — is detected as a call.
    #[test]
    fn detects_hash_init_call() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php $ctx = hash_init("sha256");"#
        )));
    }

    /// `hash_update` / `hash_final` / `hash_copy` are each detected on their own,
    /// so a helper that only consumes a context passed in still pulls the prelude.
    #[test]
    fn detects_remaining_streaming_calls() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php function f($c) { hash_update($c, "x"); }"#
        )));
        assert!(program_uses_hash_surface(&parse(
            "<?php function f($c) { return hash_final($c); }"
        )));
        assert!(program_uses_hash_surface(&parse(
            "<?php function f($c) { return hash_copy($c); }"
        )));
    }

    /// A `HashContext` parameter type hint is detected as a class reference, even
    /// when the body never calls a streaming function.
    #[test]
    fn detects_class_type_hint() {
        assert!(program_uses_hash_surface(&parse(
            "<?php function f(HashContext $c): bool { return true; }"
        )));
    }

    /// An `instanceof HashContext` check is detected.
    #[test]
    fn detects_instanceof() {
        assert!(program_uses_hash_surface(&parse(
            "<?php if ($x instanceof HashContext) { echo 1; }"
        )));
    }

    /// A fully-qualified, differently-cased reference is detected on both the
    /// function side and the class side (last segment, case-insensitive).
    #[test]
    fn detects_fully_qualified_and_case_insensitive() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php $ctx = \HASH_INIT("md5");"#
        )));
        assert!(program_uses_hash_surface(&parse(
            "<?php function f(\\hashcontext $c): bool { return true; }"
        )));
    }

    /// An aliased import (`use HashContext as Ctx;`) is detected through the import
    /// name: the later `Ctx $c` carries only the alias, so without inspecting the
    /// import the program would be a false negative (no prelude injected).
    #[test]
    fn detects_aliased_use_import() {
        assert!(program_uses_hash_surface(&parse(
            "<?php use HashContext as Ctx; function f(Ctx $c): bool { return true; }"
        )));
    }

    /// A reference nested inside a call argument and a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php function run() { return helper(hash_init("sha256")); }"#
        )));
    }

    /// The one-shot `hash*` builtins stay native: none of them injects the prelude.
    /// This is the reason the function set is matched exactly rather than by a
    /// `hash` prefix — otherwise every `hash('sha256', $s)` would bridge-link
    /// `elephc_crypto` for nothing.
    #[test]
    fn ignores_one_shot_hash_builtins() {
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash("sha256", "x");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash_hmac("sha256", "x", "k");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash_file("sha256", "a.txt");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            "<?php print_r(hash_algos());"
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php var_dump(hash_equals("a", "b"));"#
        )));
    }

    /// Mentions of the names only inside string literals and variable names do not
    /// trigger detection — the precision win over a `Debug`-string scan.
    #[test]
    fn ignores_non_call_mentions() {
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php $hashNote = "call hash_init first"; echo $hashNote;"#
        )));
    }

    /// Each function added with the rest of `ext/hash` is detected on its own.
    #[test]
    fn detects_every_prelude_function() {
        for name in HASH_PRELUDE_FUNCTIONS {
            let source = format!("<?php function f() {{ return {name}(); }}");
            assert!(program_uses_hash_surface(&parse(&source)), "{name}");
        }
        assert!(program_uses_hash_surface(&parse(
            "<?php namespace App; echo \\MD5_File('a.txt');"
        )));
    }

    /// `hash()` and `hash_file()` pull the prelude only when a call passes `$options`:
    /// a fourth argument, a named `options:` argument, or a spread.
    #[test]
    fn detects_calls_that_pass_options() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php echo hash("xxh32", "x", false, ["seed" => 7]);"#
        )));
        assert!(program_uses_hash_surface(&parse(
            r#"<?php echo hash("xxh3", "x", options: ["seed" => 7]);"#
        )));
        assert!(program_uses_hash_surface(&parse(
            r#"<?php echo \Hash_File("murmur3a", "a.txt", false, ["seed" => 7]);"#
        )));
        assert!(program_uses_hash_surface(&parse("<?php echo hash(...$arguments);")));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash("sha256", "x", binary: true);"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash_hmac("sha256", "x", "k", true);"#
        )));
    }

    /// A function import of the global `hash` or `hash_file` is a reference: the alias
    /// hides the name from the call-site test, so `h("xxh32", "x", false, [...])` would
    /// otherwise find no options helper to be sent to. Importing another one-shot
    /// builtin, a class or constant named `Hash`, or a namespaced function is not.
    #[test]
    fn detects_imports_of_hash_and_hash_file() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php namespace App; use function hash as h; echo h("xxh32", "x", false, ["seed" => 7]);"#
        )));
        assert!(program_uses_hash_surface(&parse(
            r#"<?php namespace App; use function Hash_File as hf; echo hf("md5", "a.txt", options: []);"#
        )));
        assert!(program_uses_hash_surface(&parse(
            r#"<?php namespace App; use function \hash as h; echo h("md5", "x", options: []);"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php namespace App; use function hash_hmac as hm; echo hm("sha256", "x", "k");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php use Vendor\Hash; echo Hash::of("x");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php use function Vendor\hash as h; echo h("x");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php use const Vendor\HASH; echo HASH;"#
        )));
    }

    /// A prelude function named by a string in a callable or probe position is a
    /// reference too; a native builtin named the same way is not.
    #[test]
    fn detects_callable_strings_and_probes() {
        assert!(program_uses_hash_surface(&parse(
            "<?php print_r(array_map('md5_file', $files));"
        )));
        assert!(program_uses_hash_surface(&parse(
            "<?php var_dump(function_exists('hash_hkdf'));"
        )));
        assert!(!program_uses_hash_surface(&parse(
            "<?php print_r(array_map('hash_algos', $unused));"
        )));
    }

    /// A program with no hashing mention at all is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_hash_surface(&parse(
            "<?php $sum = 0; for ($i = 0; $i < 10; $i++) { $sum += $i; } echo $sum;"
        )));
    }
}
