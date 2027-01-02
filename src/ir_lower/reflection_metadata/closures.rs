//! Purpose:
//! Records the closures a program creates, keyed by their compiled function name.
//!
//! Called from:
//! - `crate::ir_lower::expr::closures`, which reports each closure it lowers.
//! - `super::Builder::build()`, which turns them into records.
//!
//! Key details:
//! - A closure has no declaration statement, so its lowering is the only place that knows both
//!   its compiled name and its lexical scope.
//! - Two closures on one source line share their PHP name, hence the compiled name as key.
//! - A closure the compiler wrote stands for a method: `via` names the one it always calls, and
//!   `mg` marks the closure over `__call()`/`__callStatic()`, whose captures name it.

use std::cell::RefCell;

use crate::parser::ast::{Expr, ExprKind};

use super::callables::Callable;
use super::{Builder, Record, Value};

/// One closure expression with the facts only its lowering site knows.
struct Closure {
    name: String,
    display: String,
    scope: Option<String>,
    generator: bool,
    expr: Expr,
    /// The class and method a compiler-written wrapper stands for.
    via: Option<(String, String)>,
}

impl Closure {
    /// Returns whether this is the closure `crate::magic_callable_prelude` builds.
    fn is_magic(&self) -> bool {
        !self.expr.span.is_from_source() && is_magic_wrapper(&self.expr)
    }
}

/// Returns whether a closure has the captures of the one `crate::magic_callable_prelude` builds.
fn is_magic_wrapper(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Closure { captures, .. }
        if captures.iter().take(3).map(String::as_str).eq(["target", "method", "open"]))
}

std::thread_local! {
    /// Closures lowered since the last build on this thread.
    static CLOSURES: RefCell<Vec<Closure>> = const { RefCell::new(Vec::new()) };
    /// Whether the program being lowered reflects and names a closure binder.
    static BINDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Forgets the closures of an earlier compile that ended before its records were built, and
/// notes whether `program` can bind one.
pub(in crate::ir_lower) fn reset_closures(program: &[crate::parser::ast::Stmt]) {
    CLOSURES.with(|closures| closures.borrow_mut().clear());
    let binds = crate::reflection_prelude::active() && {
        let usage = crate::reflection_prelude::user_usage(program);
        usage.methods.contains("bindto") || usage.classes.contains("closure")
    };
    BINDS.with(|flag| flag.set(binds));
}

/// Returns whether a reflecting program can bind a closure, whose `$this` a reflector then reports
/// even when its body never names it.
pub(in crate::ir_lower) fn binds_closures() -> bool {
    BINDS.with(std::cell::Cell::get)
}

/// Remembers a lowered closure when the program can reflect it.
pub(in crate::ir_lower) fn record_closure(
    name: &str,
    display: Option<String>,
    scope: Option<&str>,
    generator: bool,
    expr: &Expr,
) {
    if !crate::reflection_prelude::active() || !(expr.span.is_from_source() || is_magic_wrapper(expr)) {
        return;
    }
    let closure = Closure {
        name: name.to_string(),
        display: display.unwrap_or_else(|| "{closure}".to_string()),
        scope: scope.map(str::to_string),
        generator,
        expr: expr.clone(),
        via: None,
    };
    CLOSURES.with(|closures| closures.borrow_mut().push(closure));
}

/// Notes that the closure just lowered at `span` only calls `class::method`, which it stands for.
pub(in crate::ir_lower) fn record_method_wrapper(span: crate::span::Span, class: &str, method: &str) {
    CLOSURES.with(|closures| {
        if let Some(closure) = closures.borrow_mut().last_mut().filter(|closure| closure.expr.span == span) {
            closure.via = Some((class.to_string(), method.to_string()));
        }
    });
}

/// Records the copy of a closure compiled for another class scope.
pub(in crate::ir_lower) fn record_scoped_closure(source: &str, name: &str, scope: &str) {
    CLOSURES.with(|closures| {
        let mut closures = closures.borrow_mut();
        let copy = closures.iter().find(|closure| closure.name == source).map(|closure| Closure {
            name: name.to_string(),
            display: closure.display.clone(),
            scope: Some(scope.to_string()),
            generator: closure.generator,
            expr: closure.expr.clone(),
            via: closure.via.clone(),
        });
        closures.extend(copy);
    });
}

impl Builder<'_> {
    /// Returns a record per closure, keyed `closure:` and its compiled name.
    pub(super) fn closure_records(&mut self) -> Vec<(String, Value)> {
        let closures = CLOSURES.with(|closures| std::mem::take(&mut *closures.borrow_mut()));
        let mut out = Vec::new();
        for closure in &closures {
            let ExprKind::Closure {
                params, param_attributes, variadic, variadic_by_ref, variadic_type, return_type, body,
                is_static, by_ref_return, captures, ..
            } = &closure.expr.kind else { continue };
            let mut record = Record::default();
            let class = closure.scope.as_ref().filter(|scope| crate::parser::is_anonymous_class_name(scope));
            let visible = class.and_then(|class| self.module.class_infos.get(class)?.php_name.as_deref());
            let display = match visible {
                Some(visible) => closure.display.replacen("class@anonymous", visible, 1),
                None => closure.display.clone(),
            };
            record.set("n", Value::name(&display));
            record.set("flags", Value::Int(if *is_static { 17 } else { 1 }));
            record.set("scope", Value::opt_str(closure.scope.clone()));
            record.set("gen", Value::Bool(closure.generator));
            record.set("mg", Value::Bool(closure.is_magic()));
            if let Some((class, method)) = &closure.via {
                record.set("via", Value::List(vec![Value::str(class.as_str()), Value::str(method.as_str())]));
            }
            let used = captures.iter().filter(|name| *name != "this").map(|name| Value::str(name.as_str())).collect();
            record.set("use", Value::List(used));
            self.callable(&mut record, &Callable {
                scope: closure.scope.as_deref(),
                compiled: closure.name.clone(),
                relative: None,
                params,
                param_attributes,
                variadic: variadic.as_deref(),
                variadic_by_ref: *variadic_by_ref,
                variadic_type: variadic_type.as_ref(),
                return_type: return_type.as_ref(),
                by_ref_return: *by_ref_return,
                attributes: &[],
                promoted: Vec::new(),
                body,
                span: closure.expr.span,
            });
            out.push((format!("closure:{}", closure.name), record.finish()));
        }
        out
    }
}
