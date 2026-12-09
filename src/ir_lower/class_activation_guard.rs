//! Purpose:
//! Guards the first use of a class whose declaring file php has not necessarily included yet.
//!
//! Called from:
//! - `crate::ir_lower::program` (installs the tracked names for one program).
//! - `crate::ir_lower::expr::lower_expr`, before `new X`, `X::m()` and `X::C` on a tracked class.
//!
//! Key details:
//! - A class an included file declares exists in the binary from the start, but php declares it
//!   only when that include runs (`StmtKind::ClassLikeActivate` raises the request-local cell
//!   `class_exists()` reads). A use ahead of the include is a class-not-found for php, which runs
//!   the registered autoloaders first: the guard is `if (!class_exists('X', false)) {
//!   __elephc_class_guard('X'); }`, one cell load and a branch on the hot path and a call into the
//!   shared cold helper on a miss.
//! - Only a no-interpreter program that names the autoload chain gets guards: the chain is what
//!   makes a miss recoverable, and a program without one never loads a class lazily.
//! - A class with no activation event (declared by the entry file, or by a file the compiler
//!   spliced in) is active from the start and is never guarded.

use std::cell::RefCell;
use std::rc::Rc;

use super::context::LoweringContext;
use crate::fast_hash::FastSet;
use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{ClassLikeKind, Expr, ExprKind, Stmt, StmtKind, StaticReceiver};

thread_local! {
    static TRACKED: RefCell<Option<Rc<FastSet<String>>>> = const { RefCell::new(None) };
}

/// Keeps the tracked class names of one program installed, restoring the previous ones on drop.
pub(super) struct Installed(Option<Rc<FastSet<String>>>);

/// Collects the lookup keys of every class and enum an activation event raises.
pub(super) fn install(program: &[Stmt]) -> Installed {
    let mut names: FastSet<String> = FastSet::default();
    crate::parser::ast::visit::walk_stmts(program, &mut |statement| {
        if let StmtKind::ClassLikeActivate { name, kind, .. } = &statement.kind {
            // PHP's `class_exists()` never answers an anonymous class's synthetic name: the
            // declaration travels with the enclosing file, so a use inside that file is always in
            // scope once the code runs. Guarding it sent Doctrine's `new class implements
            // ProxyClassNameResolver` to the autoloader for
            // `Doctrine\Persistence\Mapping\class@anonymous#12` and threw "Class not found".
            if matches!(kind, ClassLikeKind::Class | ClassLikeKind::Enum)
                && !crate::parser::is_anonymous_class_name(name)
            {
                names.insert(php_symbol_key(name.trim_start_matches('\\')));
            }
        }
    });
    let tracked = (!names.is_empty()).then(|| Rc::new(names));
    Installed(TRACKED.with(|slot| slot.replace(tracked)))
}

impl Drop for Installed {
    fn drop(&mut self) {
        let previous = self.0.take();
        TRACKED.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Name of the shared cold helper (declared by `crate::backend_gap_prelude`).
pub(crate) const GUARD_HELPER_NAME: &str = crate::backend_gap_prelude::CLASS_GUARD_NAME;

/// Emits the guard for the class an expression is about to use, when that class is tracked.
pub(super) fn guard_class_use(ctx: &mut LoweringContext<'_, '_>, expr: &Expr) {
    if let Some(receiver) = dynamic_receiver(expr) {
        guard_dynamic_class_use(ctx, expr, receiver);
        return;
    }
    let class_name = match &expr.kind {
        ExprKind::NewObject { class_name, .. } => class_name.as_str(),
        ExprKind::StaticMethodCall { receiver: StaticReceiver::Named(name), .. }
        | ExprKind::ScopedConstantAccess { receiver: StaticReceiver::Named(name), .. } => name.as_str(),
        _ => return,
    };
    let tracked = TRACKED.with(|slot| slot.borrow().clone());
    let Some(tracked) = tracked else { return };
    let key = php_symbol_key(class_name.trim_start_matches('\\'));
    if !tracked.contains(&key) {
        return;
    }
    if !ctx.module_declares_function(GUARD_HELPER_NAME) {
        return;
    }
    // The chain's own helpers probe by name; guarding inside them would recurse.
    if ctx.builder.function().name.to_ascii_lowercase().starts_with("__elephc_") {
        return;
    }
    let span = expr.span;
    let name_literal = || Expr::new(ExprKind::StringLiteral(class_name.trim_start_matches('\\').to_string()), span);
    let missing = Expr::new(
        ExprKind::Not(Box::new(Expr::new(
            ExprKind::FunctionCall {
                name: Name::unqualified("class_exists"),
                args: vec![name_literal(), Expr::new(ExprKind::BoolLiteral(false), span)],
            },
            span,
        ))),
        span,
    );
    let call = Stmt::new(
        StmtKind::ExprStmt(Expr::new(
            ExprKind::FunctionCall {
                name: Name::unqualified(GUARD_HELPER_NAME),
                args: vec![name_literal()],
            },
            span,
        )),
        span,
    );
    let guard = Stmt::new(
        StmtKind::If { condition: missing, then_body: vec![call], elseif_clauses: Vec::new(), else_body: None },
        span,
    );
    super::stmt::lower_stmt(ctx, &guard);
}

/// Name of the internal predicate `lower_expr` turns into `Op::ClassPending`.
pub(crate) const PENDING_PREDICATE_NAME: &str = "__elephc_class_pending";

/// The receiver expression of a use that names its class at run time (`new $c`, `$c::C`,
/// `$c::m()`), when it is a plain variable or `$this->property` that may be read twice.
fn dynamic_receiver(expr: &Expr) -> Option<&Expr> {
    let receiver: &Expr = match &expr.kind {
        ExprKind::NewDynamic { name_expr, .. } => name_expr,
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => receiver,
        // The parser spells `$c::m(...)` as `call_user_func([$c, 'm'], ...)`.
        ExprKind::FunctionCall { name, args } if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("call_user_func") => {
            match args.first().map(|first| &first.kind) {
                Some(ExprKind::ArrayLiteral(pair)) if pair.len() == 2 => &pair[0],
                _ => return None,
            }
        }
        _ => return None,
    };
    let simple = match &receiver.kind {
        ExprKind::Variable(_) => true,
        ExprKind::PropertyAccess { object, .. } => matches!(object.kind, ExprKind::This),
        _ => false,
    };
    simple.then_some(receiver)
}

/// Guards `new $c`, `$c::C` and `$c::m()`: `if (is_string($c) && __elephc_class_pending($c))
/// __elephc_class_guard($c);`. One hashed lookup on the hot path; the guard runs only for a name
/// whose file php has not included yet.
fn guard_dynamic_class_use(ctx: &mut LoweringContext<'_, '_>, expr: &Expr, receiver: &Expr) {
    // Not only tracked classes: a name no compiled class has is what php hands to every
    // registered loader, which may echo, throw, or `class_alias()` it onto a compiled class.
    if !ctx.module_declares_function(GUARD_HELPER_NAME) {
        return;
    }
    if ctx.builder.function().name.to_ascii_lowercase().starts_with("__elephc_") {
        return;
    }
    let span = expr.span;
    let call = |name: &str| {
        Expr::new(
            ExprKind::FunctionCall { name: Name::unqualified(name), args: vec![receiver.clone()] },
            span,
        )
    };
    let condition = Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(call("is_string")),
            op: crate::parser::ast::BinOp::And,
            right: Box::new(call(PENDING_PREDICATE_NAME)),
        },
        span,
    );
    let guard_call = Stmt::new(StmtKind::ExprStmt(call(GUARD_HELPER_NAME)), span);
    let guard = Stmt::new(
        StmtKind::If { condition, then_body: vec![guard_call], elseif_clauses: Vec::new(), else_body: None },
        span,
    );
    super::stmt::lower_stmt(ctx, &guard);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::{ClassLikeKind, Stmt, StmtKind};
    use crate::span::Span;

    /// Makes one class-activation event for a class a compiled file declares.
    fn activation(name: &str) -> Stmt {
        Stmt::new(
            StmtKind::ClassLikeActivate {
                name: name.to_string(),
                kind: ClassLikeKind::Class,
                source_path: std::path::PathBuf::new(),
                starts_inactive: true,
            },
            Span::dummy(),
        )
    }

    /// An anonymous class is never tracked, so `new class` inside its own file is not guarded
    /// by a `class_exists()` PHP would answer `false` for (the Doctrine proxy resolver bug).
    #[test]
    fn anonymous_classes_are_never_tracked_for_activation_guards() {
        let program = vec![
            activation("Doctrine\\Persistence\\Mapping\\AbstractClassMetadataFactory"),
            activation("Doctrine\\Persistence\\Mapping\\class@anonymous#12"),
        ];
        let _installed = install(&program);
        let tracked = TRACKED.with(|slot| slot.borrow().clone()).expect("the named class is tracked");
        assert!(tracked.contains(&php_symbol_key(
            "Doctrine\\Persistence\\Mapping\\AbstractClassMetadataFactory"
        )));
        assert!(!tracked.contains(&php_symbol_key(
            "Doctrine\\Persistence\\Mapping\\class@anonymous#12"
        )));
    }
}
