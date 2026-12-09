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
use crate::parser::ast::{BinOp, Expr, ExprKind, Stmt, StmtKind};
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
    static ITERATOR_SITES: RefCell<crate::fast_hash::FastMap<Span, (u8, Vec<String>)>> =
        RefCell::new(crate::fast_hash::FastMap::default());
}

/// Restores the enclosing lowering invocation's iterator sites on drop.
pub(crate) struct IteratorSitesGuard {
    previous: crate::fast_hash::FastMap<Span, (u8, Vec<String>)>,
}

impl Drop for IteratorSitesGuard {
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        ITERATOR_SITES.with(|sites| *sites.borrow_mut() = previous);
    }
}

/// Publishes the checker's Traversable by-reference walks for one lowering invocation.
pub(crate) fn set_iterator_sites(
    sites: crate::fast_hash::FastMap<Span, (u8, Vec<String>)>,
) -> IteratorSitesGuard {
    let previous = ITERATOR_SITES.with(|set| std::mem::replace(&mut *set.borrow_mut(), sites));
    IteratorSitesGuard { previous }
}

/// The source classes the by-reference walk of a Traversable can reach at run time; the checker
/// records which of them the program declares, and the lowering rebuilds the same rewrite.
pub(crate) const SITE_ARRAY_OBJECT: u8 = 1;
pub(crate) const SITE_ARRAY_ITERATOR: u8 = 2;
/// The source is a variable of unknown static type: arrays and plain objects keep the ordinary
/// by-reference walk, which is the loop kept under `mixed_source_inner_span`.
pub(crate) const SITE_MIXED_SOURCE: u8 = 4;
/// With `SITE_MIXED_SOURCE`: `$value` already held a binding when the loop was reached, so the
/// rewrite drops it up front (an unbound variable has nothing to drop, and `unset` of it is an
/// undefined-variable error for the checker).
pub(crate) const SITE_VALUE_BOUND: u8 = 8;

/// The span of the ordinary by-reference loop a mixed source falls back to.
pub(crate) fn mixed_source_inner_span(span: Span) -> Span {
    Span { col: span.col.wrapping_add(40_009), ..span }
}

/// The checker's rewrite of the by-reference `foreach` at `span`: the `SITE_*` classes the walk
/// dispatches on and the `ArrayIterator` subclasses that overload an iteration method (php
/// refuses to walk those by reference), or `None` for a loop that was not rewritten.
pub(crate) fn iterator_site(span: Span) -> Option<(u8, Vec<String>)> {
    ITERATOR_SITES.with(|sites| sites.borrow().get(&span).cloned())
}

/// `foreach ($traversable as [$key =>] &$value)`, as php runs it.
///
/// php walks an `ArrayObject` and an `ArrayIterator` (and so what `ArrayObject::getIterator()` or
/// any aggregate handing out one returns) by reference over their own storage, writing through
/// to it; an aggregate is asked for its iterator first. Every other Traversable throws when the
/// loop starts: `Error: An iterator cannot be used with foreach by reference`, or for a plain
/// generator `Exception: You can only iterate a generator by-reference if it declared that it
/// yields by-reference`. The source is evaluated once, before any of that.
///
/// The walk is `foreach ($storage as $key => &$value)` over the storage the hidden
/// `__elephc_*_ref()` accessors hand out by reference, so the whole by-reference array machinery
/// (appends during the loop included) applies. The body is lowered once per storage shape; the
/// final `else` keeps a by-value copy behind the throw so a program naming neither class still
/// has its body checked. Each loop carries its own span, derived from the statement's, because a
/// loop span keys the checker's storage contracts and the lowering must rebuild the very same
/// statement.
pub(crate) fn iterator_rewrite(
    array: &Expr,
    key_var: Option<&str>,
    value_var: &str,
    body: &[Stmt],
    span: Span,
    classes: u8,
    overloaded: &[String],
) -> Stmt {
    use crate::synthetic_class::*;

    let tag = format!("{}_{}", span.line, span.col);
    // One cell per storage shape: an `ArrayObject`'s storage is php's unrestricted array, an
    // `ArrayIterator`'s values a list, and one name cannot hold both representations.
    let (traversable, object_storage, source_storage, values_storage, source, index) = (
        format!("0ibr_t_{tag}"),
        format!("0ibr_o_{tag}"),
        format!("0ibr_r_{tag}"),
        format!("0ibr_v_{tag}"),
        format!("0ibr_s_{tag}"),
        format!("0ibr_i_{tag}"),
    );
    let loop_span = |n: u32| Span { col: span.col.wrapping_add(40_000 + n), ..span };
    let walk = |source: Expr, key: Option<&str>, prefix: Option<Stmt>, n: u32| {
        let mut loop_body: Vec<Stmt> = prefix.into_iter().collect();
        loop_body.extend(body.iter().cloned());
        Stmt::new(
            StmtKind::Foreach {
                array: source,
                key_var: key.map(str::to_string),
                value_var: value_var.to_string(),
                value_by_ref: true,
                body: loop_body,
            },
            loop_span(n),
        )
    };
    let bind = |target: &str, source: Expr| {
        Stmt::new(StmtKind::RefAssign { target: target.to_string(), source }, span)
    };
    let throw_new = |class: &str, text: &str| {
        s_throw(Expr::new(
            ExprKind::NewObject {
                class_name: Name::from_parts(NameKind::FullyQualified, vec![class.to_string()]),
                args: vec![Expr::new(ExprKind::StringLiteral(text.to_string()), Span::dummy())],
            },
            Span::dummy(),
        ))
    };
    let iterator_error = "An iterator cannot be used with foreach by reference";
    let mut arms: Vec<(Expr, Vec<Stmt>)> = Vec::new();
    if classes & SITE_ARRAY_OBJECT != 0 {
        arms.push((
            e_instance_of(e_var(&traversable), "ArrayObject"),
            vec![
                bind(&object_storage, e_method_call(e_var(&traversable), "__elephc_storage_ref", vec![])),
                walk(e_var(&object_storage), key_var, None, 1),
            ],
        ));
    }
    if classes & SITE_ARRAY_ITERATOR != 0 {
        let key_prefix = key_var.map(|key| {
            s_assign(key, e_method_call(e_var(&traversable), "__elephc_key_at", vec![e_var(&index)]))
        });
        // php refuses a walk by reference when a subclass overloads rewind(), valid(), key(),
        // current() or next(): its own storage would no longer be what the loop sees.
        let mut plain_iterator = e_instance_of(e_var(&traversable), "ArrayIterator");
        for class in overloaded {
            plain_iterator = e_binop(
                plain_iterator,
                BinOp::And,
                e_not(e_instance_of(e_var(&traversable), &format!("\\{class}"))),
            );
        }
        arms.push((
            plain_iterator,
            vec![
                s_assign(&source, e_method_call(e_var(&traversable), "__elephc_source", vec![])),
                s_if(
                    e_binop(e_var(&source), BinOp::StrictNotEq, e_null()),
                    vec![
                        bind(&source_storage, e_method_call(e_var(&source), "__elephc_storage_ref", vec![])),
                        walk(e_var(&source_storage), key_var, None, 2),
                    ],
                    vec![],
                    Some(vec![
                        bind(&values_storage, e_method_call(e_var(&traversable), "__elephc_values_ref", vec![])),
                        walk(e_var(&values_storage), Some(&index), key_prefix, 3),
                    ]),
                ),
            ],
        ));
    }
    arms.push((
        e_instance_of(e_var(&traversable), "Generator"),
        vec![throw_new(
            "Exception",
            "You can only iterate a generator by-reference if it declared that it yields by-reference",
        )],
    ));
    let fallback = vec![
        throw_new("Error", iterator_error),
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
    ];
    let mut statements = vec![s_assign(&traversable, array.clone())];
    if classes & SITE_ARRAY_OBJECT != 0 || classes & SITE_ARRAY_ITERATOR != 0 {
        // An aggregate hands out the iterator the walk is decided on (and that one may be an
        // aggregate itself); ArrayObject is an aggregate too, but php walks it directly.
        // Its own deterministic span: a loop span keys the checker's loop contracts, and the
        // lowering rebuilds this statement.
        statements.push(Stmt::new(
            StmtKind::While {
                condition: e_binop(
                    e_instance_of(e_var(&traversable), "IteratorAggregate"),
                    BinOp::And,
                    e_not(e_instance_of(e_var(&traversable), "ArrayObject")),
                ),
                body: vec![s_assign(&traversable, e_method_call(e_var(&traversable), "getIterator", vec![]))],
            },
            loop_span(0),
        ));
    }
    statements.push(s_else_if(arms, Some(fallback)));
    let iterator_walk = Stmt::new(StmtKind::Synthetic(statements), span);
    if classes & SITE_MIXED_SOURCE == 0 {
        return iterator_walk;
    }
    let ordinary = Stmt::new(
        StmtKind::Foreach {
            array: array.clone(),
            key_var: key_var.map(str::to_string),
            value_var: value_var.to_string(),
            value_by_ref: true,
            body: body.to_vec(),
        },
        mixed_source_inner_span(span),
    );
    // `$value` is rebound by whichever loop runs, so the binding it held before is dropped up
    // front (an `eval()` writeback can leave an owned null cell in a not-yet-bound slot, and only
    // the first lowered copy of the loop would retire it).
    let mut dispatch = Vec::new();
    // A loop whose target names its own source (`foreach ($v as $k => &$v)`, var-dumper's
    // `ReflectionCaster`) is parsed over a hidden local bound BY REFERENCE to that source
    // (`__elephc_foreach_src_*`): the cell is shared with `$value`, so dropping `$value` up front
    // would release the array the walk is about to read.
    let source_is_value_alias = matches!(&array.kind, ExprKind::Variable(name)
        if name.starts_with("__elephc_foreach_src_"));
    if classes & SITE_VALUE_BOUND != 0 && !source_is_value_alias {
        dispatch.push(s_expr(e_call("unset", vec![e_var(value_var)])));
    }
    // The ordinary loop is lowered first: the lowering retires an owned null cell an `eval()`
    // writeback left in the not-yet-bound `$value` slot in the first copy it lowers, and that is
    // the copy arrays (the common case) run.
    dispatch.push(s_if(
        e_not(e_instance_of(array.clone(), "Traversable")),
        vec![ordinary],
        vec![],
        Some(vec![iterator_walk]),
    ));
    Stmt::new(StmtKind::Synthetic(dispatch), span)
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
