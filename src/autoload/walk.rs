//! Purpose:
//! Collects declared and referenced fully-qualified class-like names, plus declared function
//! names, from the AST.
//! Gives the autoload pass the missing symbols it can try to resolve from disk.
//!
//! Called from:
//! - `crate::autoload::run()`
//!
//! Key details:
//! - Literal `class_exists(..., true)` shapes are treated as compile-time autoload demands.
//! - Dynamic autoload flags are not guessed because the checker rejects them in AOT mode.

use std::collections::HashSet;

use crate::parser::ast::{
    CallableTarget, CatchClause, ClassConst, ClassMethod, ClassProperty, Expr, ExprKind, Program,
    StaticReceiver, Stmt, StmtKind, TraitUse, TypeExpr,
};

/// Collect all declared fully-qualified class-like names from the program.
pub(super) fn collect_declared_fqns(program: &Program) -> HashSet<String> {
    let mut out = HashSet::new();
    for stmt in program {
        collect_declared_in_stmt(stmt, &mut out);
    }
    out
}

/// Returns the canonical names of the functions `program` declares, at the top level or inside
/// namespace blocks, so later-resolved autoloaded files can fall back to them.
pub(super) fn collect_declared_functions(program: &Program) -> Vec<String> {
    let mut out = Vec::new();
    for stmt in program {
        collect_functions_in_stmt(stmt, &mut out);
    }
    out
}

/// Recurse into a statement to collect declared function names.
fn collect_functions_in_stmt(stmt: &Stmt, out: &mut Vec<String>) {
    match &stmt.kind {
        StmtKind::FunctionDecl { name, .. } | StmtKind::FunctionVariantGroup { name, .. } => {
            out.push(name.trim_start_matches('\\').to_string());
        }
        StmtKind::NamespaceBlock { body, .. } => {
            for inner in body {
                collect_functions_in_stmt(inner, out);
            }
        }
        _ => {}
    }
}

/// Recurse into a statement to collect declared class names.
fn collect_declared_in_stmt(stmt: &Stmt, out: &mut HashSet<String>) {
    match &stmt.kind {
        StmtKind::ClassDecl { name, .. }
        | StmtKind::InterfaceDecl { name, .. }
        | StmtKind::TraitDecl { name, .. }
        | StmtKind::EnumDecl { name, .. }
        | StmtKind::PackedClassDecl { name, .. } => {
            out.insert(name.trim_start_matches('\\').to_string());
        }
        StmtKind::NamespaceBlock { body, .. } => {
            for inner in body {
                collect_declared_in_stmt(inner, out);
            }
        }
        _ => {}
    }
}

/// Collect all class reference points in the program, returning (statement index, FQN) pairs.
pub(super) fn collect_reference_points(program: &Program) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (stmt_idx, stmt) in program.iter().enumerate() {
        let mut refs = HashSet::new();
        collect_refs_stmt(stmt, &mut refs);
        let mut refs: Vec<String> = refs.into_iter().collect();
        refs.sort();
        out.extend(refs.into_iter().map(|fqn| (stmt_idx, fqn)));
    }
    out
}

/// Recurse into a statement to collect class references.
fn collect_refs_stmt(stmt: &Stmt, out: &mut HashSet<String>) {
    match &stmt.kind {
        StmtKind::ClassDecl {
            extends,
            implements,
            trait_uses,
            properties,
            methods,
            constants,
            ..
        } => {
            if let Some(parent) = extends {
                push_name(parent, out);
            }
            for iface in implements {
                push_name(iface, out);
            }
            for tu in trait_uses {
                collect_trait_use(tu, out);
            }
            for prop in properties {
                collect_property(prop, out);
            }
            for method in methods {
                collect_method(method, out);
            }
            for constant in constants {
                collect_class_const(constant, out);
            }
        }
        StmtKind::InterfaceDecl {
            extends,
            methods,
            constants,
            ..
        } => {
            for parent in extends {
                push_name(parent, out);
            }
            for method in methods {
                collect_method(method, out);
            }
            for constant in constants {
                collect_class_const(constant, out);
            }
        }
        StmtKind::TraitDecl {
            trait_uses,
            properties,
            methods,
            constants,
            ..
        } => {
            for tu in trait_uses {
                collect_trait_use(tu, out);
            }
            for prop in properties {
                collect_property(prop, out);
            }
            for method in methods {
                collect_method(method, out);
            }
            for constant in constants {
                collect_class_const(constant, out);
            }
        }
        StmtKind::EnumDecl {
            backing_type,
            cases,
            ..
        } => {
            if let Some(t) = backing_type {
                collect_type_expr(t, out);
            }
            for case in cases {
                if let Some(value) = &case.value {
                    collect_refs_expr(value, out);
                }
            }
        }
        StmtKind::PackedClassDecl { fields, .. } => {
            for field in fields {
                collect_type_expr(&field.type_expr, out);
            }
        }
        StmtKind::FunctionDecl {
            params,
            return_type,
            body,
            ..
        } => {
            for (_, type_expr, default, _) in params {
                if let Some(t) = type_expr {
                    collect_type_expr(t, out);
                }
                if let Some(d) = default {
                    collect_refs_expr(d, out);
                }
            }
            if let Some(rt) = return_type {
                collect_type_expr(rt, out);
            }
            for s in body {
                collect_refs_stmt(s, out);
            }
        }
        StmtKind::NamespaceBlock { body, .. } => {
            for inner in body {
                collect_refs_stmt(inner, out);
            }
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            for s in then_body {
                collect_refs_stmt(s, out);
            }
            if let Some(body) = else_body {
                for s in body {
                    collect_refs_stmt(s, out);
                }
            }
        }
        StmtKind::Assign { value, .. } => collect_refs_expr(value, out),
        StmtKind::RefAssign { .. } => {}
        StmtKind::ExprStmt(e) => collect_refs_expr(e, out),
        StmtKind::Return(Some(e)) => collect_refs_expr(e, out),
        StmtKind::Echo(e) => collect_refs_expr(e, out),
        StmtKind::Include { path, .. } => collect_refs_expr(path, out),
        StmtKind::IncludeOnceGuard { body, .. } => {
            for s in body {
                collect_refs_stmt(s, out);
            }
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_refs_expr(condition, out);
            for s in then_body {
                collect_refs_stmt(s, out);
            }
            for (cond, body) in elseif_clauses {
                collect_refs_expr(cond, out);
                for s in body {
                    collect_refs_stmt(s, out);
                }
            }
            if let Some(body) = else_body {
                for s in body {
                    collect_refs_stmt(s, out);
                }
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            collect_refs_expr(condition, out);
            for s in body {
                collect_refs_stmt(s, out);
            }
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(s) = init {
                collect_refs_stmt(s, out);
            }
            if let Some(c) = condition {
                collect_refs_expr(c, out);
            }
            if let Some(s) = update {
                collect_refs_stmt(s, out);
            }
            for s in body {
                collect_refs_stmt(s, out);
            }
        }
        StmtKind::Foreach {
            array, body, ..
        } => {
            collect_refs_expr(array, out);
            for s in body {
                collect_refs_stmt(s, out);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            for s in try_body {
                collect_refs_stmt(s, out);
            }
            for catch in catches {
                collect_refs_catch(catch, out);
            }
            if let Some(f) = finally_body {
                for s in f {
                    collect_refs_stmt(s, out);
                }
            }
        }
        StmtKind::Switch { subject, cases, default } => {
            collect_refs_expr(subject, out);
            for (values, body) in cases {
                for v in values {
                    collect_refs_expr(v, out);
                }
                for s in body {
                    collect_refs_stmt(s, out);
                }
            }
            if let Some(default_body) = default {
                for s in default_body {
                    collect_refs_stmt(s, out);
                }
            }
        }
        StmtKind::ConstDecl { value, .. } | StmtKind::StaticVar { init: value, .. } => {
            collect_refs_expr(value, out);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_refs_expr(object, out);
            collect_refs_expr(value, out);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_refs_expr(object, out);
            collect_refs_expr(index, out);
            collect_refs_expr(value, out);
        }
        StmtKind::StaticPropertyAssign {
            receiver, value, ..
        }
        | StmtKind::StaticPropertyArrayPush {
            receiver, value, ..
        } => {
            collect_static_receiver(receiver, out);
            collect_refs_expr(value, out);
        }
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            index,
            value,
            ..
        } => {
            collect_static_receiver(receiver, out);
            collect_refs_expr(index, out);
            collect_refs_expr(value, out);
        }
        StmtKind::ArrayAssign { value, index, .. } => {
            collect_refs_expr(value, out);
            collect_refs_expr(index, out);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            collect_refs_expr(target, out);
            collect_refs_expr(value, out);
        }
        StmtKind::ArrayPush { value, .. } => collect_refs_expr(value, out),
        StmtKind::ListUnpack { value, .. } => collect_refs_expr(value, out),
        StmtKind::TypedAssign { type_expr, value, .. } => {
            collect_type_expr(type_expr, out);
            collect_refs_expr(value, out);
        }
        StmtKind::Throw(e) => collect_refs_expr(e, out),
        StmtKind::Synthetic(stmts) => {
            for s in stmts {
                collect_refs_stmt(s, out);
            }
        }
        _ => {}
    }
}

/// Collect class references from a catch clause.
fn collect_refs_catch(catch: &CatchClause, out: &mut HashSet<String>) {
    for ty in &catch.exception_types {
        push_name(ty, out);
    }
    for s in &catch.body {
        collect_refs_stmt(s, out);
    }
}

/// Collect class references from a class method declaration.
fn collect_method(method: &ClassMethod, out: &mut HashSet<String>) {
    for (_, type_expr, default, _) in &method.params {
        if let Some(t) = type_expr {
            collect_type_expr(t, out);
        }
        if let Some(d) = default {
            collect_refs_expr(d, out);
        }
    }
    if let Some(rt) = &method.return_type {
        collect_type_expr(rt, out);
    }
    for s in &method.body {
        collect_refs_stmt(s, out);
    }
}

/// Collect class references from a class property declaration.
fn collect_property(prop: &ClassProperty, out: &mut HashSet<String>) {
    if let Some(t) = &prop.type_expr {
        collect_type_expr(t, out);
    }
    if let Some(d) = &prop.default {
        collect_refs_expr(d, out);
    }
}

/// Collect class references from a class constant declaration.
fn collect_class_const(constant: &ClassConst, out: &mut HashSet<String>) {
    collect_refs_expr(&constant.value, out);
}

/// Collect class references from a trait use declaration.
fn collect_trait_use(trait_use: &TraitUse, out: &mut HashSet<String>) {
    for name in &trait_use.trait_names {
        push_name(name, out);
    }
}

/// Collect class references from a type expression.
fn collect_type_expr(ty: &TypeExpr, out: &mut HashSet<String>) {
    match ty {
        TypeExpr::Named(name) => push_name(name, out),
        TypeExpr::Array(inner) => collect_type_expr(inner, out),
        // Both halves: a class named only in `array<string, Foo>` still has to be discovered,
        // or autoloading never pulls it in and the program fails at the first use.
        TypeExpr::AssocArray { key, value } => {
            collect_type_expr(key, out);
            collect_type_expr(value, out);
        }
        TypeExpr::Nullable(inner) => collect_type_expr(inner, out),
        TypeExpr::Union(parts) | TypeExpr::Intersection(parts) => {
            for p in parts {
                collect_type_expr(p, out);
            }
        }
        TypeExpr::Buffer(inner) => collect_type_expr(inner, out),
        TypeExpr::Ptr(Some(name)) => {
            let canonical = name.as_canonical();
            let leaf = crate::names::pointer_target_leaf(&canonical).trim_start_matches('\\');
            if !leaf.is_empty() { out.insert(leaf.to_string()); }
        }
        // The TEMPLATE is the file to load: `Box<User>` is declared in whatever file declares
        // `class Box`, and the instantiated class does not exist until after autoloading. Its
        // arguments name classes with files of their own, so both halves are collected — the
        // same reason `array<string, Foo>` collects both.
        TypeExpr::GenericClass { name, args } => {
            push_name(name, out);
            for arg in args {
                collect_type_expr(arg, out);
            }
        }
        _ => {}
    }
}

/// Recurse into an expression to collect class references, including compile-time
/// autoload demands from `class_exists`/`interface_exists`/etc. with literal arguments.
fn collect_refs_expr(expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::NewObject { class_name, args } => {
            push_name(class_name, out);
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        // `new Box<User>(...)` demands the file declaring `Box` and the file declaring `User`,
        // and its constructor arguments can name classes of their own.
        ExprKind::NewGeneric { class_type, args } => {
            collect_type_expr(class_type, out);
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        ExprKind::InstanceOf { value, target } => {
            collect_refs_expr(value, out);
            match target {
                crate::parser::ast::InstanceOfTarget::Name(name) => push_name(name, out),
                // `instanceof Box<User>` demands both files, exactly as the type position does.
                crate::parser::ast::InstanceOfTarget::Generic(class_type) => {
                    collect_type_expr(class_type, out)
                }
                crate::parser::ast::InstanceOfTarget::Expr(inner) => collect_refs_expr(inner, out),
            }
        }
        ExprKind::ClassConstant { receiver, .. }
        | ExprKind::ScopedConstantAccess { receiver, .. }
        | ExprKind::StaticPropertyAccess { receiver, .. } => {
            collect_static_receiver(receiver, out);
        }
        ExprKind::StaticMethodCall {
            receiver, args, ..
        } => {
            collect_static_receiver(receiver, out);
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        ExprKind::Cast { expr: inner, .. } => collect_refs_expr(inner, out),
        ExprKind::PtrCast { expr: inner, .. } => collect_refs_expr(inner, out),
        ExprKind::BinaryOp { left, right, .. } => {
            collect_refs_expr(left, out);
            collect_refs_expr(right, out);
        }
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner) => collect_refs_expr(inner, out),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            collect_refs_expr(value, out);
            collect_refs_expr(default, out);
        }
        ExprKind::Pipe { value, callable } => {
            collect_refs_expr(value, out);
            collect_refs_expr(callable, out);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_refs_expr(condition, out);
            collect_refs_expr(then_expr, out);
            collect_refs_expr(else_expr, out);
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_refs_expr(subject, out);
            for (patterns, value) in arms {
                for p in patterns {
                    collect_refs_expr(p, out);
                }
                collect_refs_expr(value, out);
            }
            if let Some(d) = default {
                collect_refs_expr(d, out);
            }
        }
        ExprKind::Assignment { target, value, prelude, .. } => {
            collect_refs_expr(target, out);
            collect_refs_expr(value, out);
            for s in prelude {
                collect_refs_stmt(s, out);
            }
        }
        ExprKind::FunctionCall { name, args } => {
            // Detect compile-time demands for a literal class name. The
            // autoload pass picks these up like any other class reference.
            let canonical = name.as_canonical();
            let trimmed = canonical.trim_start_matches('\\');
            match trimmed {
                "spl_autoload_call" | "spl_autoload" => {
                    push_literal_fqn(call_argument_for_parameter(args, 0, "class"), out);
                }
                "class_exists" | "interface_exists" | "trait_exists" | "enum_exists" => {
                    // Each probe names its first parameter after the kind it asks about.
                    let class_parameter = match trimmed {
                        "class_exists" => "class",
                        "interface_exists" => "interface",
                        "trait_exists" => "trait",
                        "enum_exists" => "enum",
                        _ => unreachable!("matched class-existence probe"),
                    };
                    // The autoload-controlling second arg only triggers when
                    // omitted or when it is a literal truthy value. A dynamic
                    // expression must not be guessed as true at AOT time.
                    let triggers_autoload = match call_argument_for_parameter(args, 1, "autoload")
                        .map(|arg| &arg.kind)
                    {
                        None => true,
                        Some(ExprKind::BoolLiteral(b)) => *b,
                        Some(ExprKind::IntLiteral(n)) => *n != 0,
                        Some(_) => false,
                    };
                    if triggers_autoload {
                        push_literal_fqn(
                            call_argument_for_parameter(args, 0, class_parameter),
                            out,
                        );
                    }
                }
                _ => {}
            }
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        ExprKind::ClosureCall { args, .. } => {
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            collect_refs_expr(callee, out);
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_refs_expr(array, out);
            collect_refs_expr(index, out);
        }
        ExprKind::ArrayLiteral(items) => {
            for i in items {
                collect_refs_expr(i, out);
            }
        }
        ExprKind::ArrayLiteralAssoc(pairs) => {
            for (k, v) in pairs {
                collect_refs_expr(k, out);
                collect_refs_expr(v, out);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for expr in entry.exprs() {
                    collect_refs_expr(expr, out);
                }
            }
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. }
        | ExprKind::ObjectClassName { object } => collect_refs_expr(object, out),
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            collect_refs_expr(object, out);
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            collect_refs_expr(object, out);
            collect_refs_expr(method, out);
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        ExprKind::NewScopedObject { receiver, args } => {
            collect_static_receiver(receiver, out);
            for a in args {
                collect_refs_expr(a, out);
            }
        }
        ExprKind::NamedArg { value, .. } => collect_refs_expr(value, out),
        ExprKind::Closure {
            params,
            return_type,
            body,
            ..
        } => {
            for (_, type_expr, default, _) in params {
                if let Some(t) = type_expr {
                    collect_type_expr(t, out);
                }
                if let Some(d) = default {
                    collect_refs_expr(d, out);
                }
            }
            if let Some(rt) = return_type {
                collect_type_expr(rt, out);
            }
            for s in body {
                collect_refs_stmt(s, out);
            }
        }
        ExprKind::FirstClassCallable(target) => collect_callable_target(target, out),
        ExprKind::BufferNew { element_type, len } => {
            collect_type_expr(element_type, out);
            collect_refs_expr(len, out);
        }
        ExprKind::Yield { key, value } => {
            if let Some(k) = key {
                collect_refs_expr(k, out);
            }
            if let Some(v) = value {
                collect_refs_expr(v, out);
            }
        }
        ExprKind::YieldFrom(inner) => collect_refs_expr(inner, out),
        _ => {}
    }
}

/// Collect a class reference from a static receiver (::scope).
fn collect_static_receiver(receiver: &StaticReceiver, out: &mut HashSet<String>) {
    match receiver {
        StaticReceiver::Named(name) => push_name(name, out),
        // `Box<User>::of()` demands the file declaring `Box` and the file declaring `User`.
        StaticReceiver::Generic(class_type) => collect_type_expr(class_type, out),
        StaticReceiver::Self_ | StaticReceiver::Static | StaticReceiver::Parent => {}
        StaticReceiver::Dynamic(class_expr) => collect_refs_expr(class_expr, out),
    }
}

/// Collect a class reference from a first-class callable target.
fn collect_callable_target(target: &CallableTarget, out: &mut HashSet<String>) {
    match target {
        CallableTarget::StaticMethod { receiver, .. } => collect_static_receiver(receiver, out),
        CallableTarget::Method { object, .. } => collect_refs_expr(object, out),
        CallableTarget::Function(_) => {}
    }
}

/// Normalize a name to its canonical FQN (strip leading `\`), then insert it into `out` if non-empty.
fn push_name(name: &crate::names::Name, out: &mut HashSet<String>) {
    let canonical = name.as_canonical();
    let trimmed = canonical.trim_start_matches('\\');
    if !trimmed.is_empty() {
        out.insert(trimmed.to_string());
    }
}

/// Returns the argument bound to a named or positional parameter for autoload analysis.
fn call_argument_for_parameter<'a>(
    args: &'a [crate::parser::ast::Expr],
    position: usize,
    parameter: &str,
) -> Option<&'a crate::parser::ast::Expr> {
    if let Some(value) = args.iter().find_map(|arg| match &arg.kind {
        ExprKind::NamedArg { name, value } if name == parameter => Some(value.as_ref()),
        _ => None,
    }) {
        return Some(value);
    }
    args.iter()
        .filter(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. }))
        .nth(position)
}

/// Extract a literal string FQN from an expression argument (used for `class_exists` etc.).
/// Inserts the cleaned FQN into `out` if the argument is a string literal.
fn push_literal_fqn(arg: Option<&crate::parser::ast::Expr>, out: &mut HashSet<String>) {
    let Some(arg) = arg else { return };
    let ExprKind::StringLiteral(name) = &arg.kind else {
        return;
    };
    let cleaned = name.trim_start_matches('\\').to_string();
    if !cleaned.is_empty() {
        out.insert(cleaned);
    }
}
