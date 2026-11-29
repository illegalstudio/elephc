//! Purpose:
//! Compiles `foreach ($object as $key => &$value)` over a `stdClass` (laravel/serializable-closure's
//! `Native::mapPointers()`). A stdClass keeps its properties in a per-instance hash, so the walk is
//! checked and lowered as the equivalent loop over the property names that binds each one:
//! `foreach (array_keys(get_object_vars($object)) as $key) { $value = &$object->{$key}; ... }`.
//!
//! Called from:
//! - `crate::types::checker::stmt_check::control_flow` (records the site, checks the rewrite).
//! - `crate::ir_lower::stmt::typed_foreach::lower_foreach` (lowers the rewrite at a recorded site).
//! - `crate::ir_lower::program` (publishes the checker's sites for one lowering invocation).
//!
//! Key details:
//! - Only a variable source is rewritten: the rewrite reads it once per iteration.
//! - The names are read when the walk starts, as php's by-reference walk of a stdClass visits
//!   the properties present then; a property the body adds is not visited (php does visit it).
//! - The rewritten loop carries the SOURCE expression's span, so it is not itself a recorded
//!   site; the reference binding carries the statement's.

use std::cell::RefCell;
use crate::fast_hash::FastSet as HashSet;

use crate::names::{Name, NameKind};
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;

thread_local! {
    /// The by-reference stdClass walks the checker rewrote, for the current lowering invocation.
    static SITES: RefCell<HashSet<Span>> = RefCell::new(HashSet::default());
}

/// Restores the enclosing lowering invocation's sites on drop.
pub(crate) struct SitesGuard {
    previous: HashSet<Span>,
}

impl Drop for SitesGuard {
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        SITES.with(|sites| *sites.borrow_mut() = previous);
    }
}

/// Publishes the checker's rewritten walks for one program-lowering invocation.
pub(crate) fn set_sites(sites: HashSet<Span>) -> SitesGuard {
    let previous = SITES.with(|set| std::mem::replace(&mut *set.borrow_mut(), sites));
    SitesGuard { previous }
}

thread_local! {
    /// The by-reference walks of a Traversable the checker rewrote to their run-time throw.
    static ITERATOR_SITES: RefCell<crate::fast_hash::FastMap<Span, bool>> =
        RefCell::new(crate::fast_hash::FastMap::default());
}

/// Restores the enclosing lowering invocation's iterator sites on drop.
pub(crate) struct IteratorSitesGuard {
    previous: crate::fast_hash::FastMap<Span, bool>,
}

impl Drop for IteratorSitesGuard {
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        ITERATOR_SITES.with(|sites| *sites.borrow_mut() = previous);
    }
}

/// Publishes the checker's Traversable by-reference walks for one lowering invocation.
pub(crate) fn set_iterator_sites(
    sites: crate::fast_hash::FastMap<Span, bool>,
) -> IteratorSitesGuard {
    let previous = ITERATOR_SITES.with(|set| std::mem::replace(&mut *set.borrow_mut(), sites));
    IteratorSitesGuard { previous }
}

/// The checker's rewrite of the by-reference `foreach` at `span` to the Traversable throw:
/// `Some(true)` when the source is a `Generator`, which php answers with an `Exception` of its
/// own, `Some(false)` for every other Traversable, `None` for a loop that was not rewritten.
pub(crate) fn iterator_site(span: Span) -> Option<bool> {
    ITERATOR_SITES.with(|sites| sites.borrow().get(&span).copied())
}

/// `foreach ($iterator as &$value)`: php evaluates the source, then throws
/// `Error: An iterator cannot be used with foreach by reference` when the loop starts; the body
/// never runs. The rewrite evaluates the source, throws, and keeps the body as a by-value loop
/// behind the throw so it is still checked and its variables exist. The inner loop carries the
/// SOURCE expression's span, so it is not itself a recorded site.
pub(crate) fn iterator_rewrite(
    array: &Expr,
    key_var: Option<&str>,
    value_var: &str,
    body: &[Stmt],
    span: Span,
    generator: bool,
) -> Stmt {
    let (class, text) = if generator {
        (
            "Exception",
            "You can only iterate a generator by-reference if it declared that it yields by-reference",
        )
    } else {
        ("Error", "An iterator cannot be used with foreach by reference")
    };
    let message = Expr::new(ExprKind::StringLiteral(text.to_string()), Span::dummy());
    let error = Expr::new(
        ExprKind::NewObject {
            class_name: Name::from_parts(NameKind::FullyQualified, vec![class.to_string()]),
            args: vec![message],
        },
        Span::dummy(),
    );
    Stmt::new(
        StmtKind::Synthetic(vec![
            Stmt::new(StmtKind::ExprStmt(array.clone()), array.span),
            Stmt::new(StmtKind::Throw(error), span),
            Stmt::new(
                StmtKind::Foreach {
                    array: array.clone(),
                    key_var: key_var.map(str::to_string),
                    value_var: value_var.to_string(),
                    value_by_ref: false,
                    body: body.to_vec(),
                },
                array.span,
            ),
        ]),
        span,
    )
}

/// Whether the checker rewrote the `foreach` at `span`.
pub(crate) fn is_site(span: Span) -> bool {
    SITES.with(|sites| sites.borrow().contains(&span))
}

/// The loop the walk at `span` is checked and lowered as, or `None` for a source the rewrite does
/// not take (anything but a variable).
pub(crate) fn rewrite(
    array: &Expr,
    key_var: Option<&str>,
    value_var: &str,
    body: &[Stmt],
    span: Span,
) -> Option<Stmt> {
    if !matches!(array.kind, ExprKind::Variable(_)) {
        return None;
    }
    let key = key_var
        .map(str::to_string)
        .unwrap_or_else(|| format!("__elephc_stdclass_walk_key_{}_{}", span.line, span.col));
    let names = call("array_keys", vec![call("get_object_vars", vec![array.clone()])]);
    let property = Expr::new(
        ExprKind::DynamicPropertyAccess {
            object: Box::new(array.clone()),
            property: Box::new(Expr::new(ExprKind::Variable(key.clone()), span)),
        },
        span,
    );
    let mut walk_body = Vec::with_capacity(body.len() + 1);
    walk_body.push(Stmt::new(
        StmtKind::RefAssign {
            target: value_var.to_string(),
            source: property,
        },
        span,
    ));
    walk_body.extend(body.iter().cloned());
    Some(Stmt::new(
        StmtKind::Foreach {
            array: names,
            key_var: None,
            value_var: key,
            value_by_ref: false,
            body: walk_body,
        },
        array.span,
    ))
}

/// `\name(args)` with a synthesized span, so no checker fact keyed by a source span lands on it.
fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::new(
        ExprKind::FunctionCall {
            name: Name::from_parts(NameKind::FullyQualified, vec![name.to_string()]),
            args,
        },
        Span::dummy(),
    )
}
