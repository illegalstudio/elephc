//! Purpose:
//! Lowers array literals that reference an element of another array, `[&$a[2]]`.
//!
//! Called from:
//! - `super::prefix` while it parses an array literal, and the statement parser.
//!
//! Key details:
//! - Lowering can only rebind a local to a new entry's cell, so a compiler local aliases the
//!   element first.
//! - Everything written before a referenced element is evaluated before it, in source order.
//! - The temporaries must not outlive the literal: PHP copies an array's references only while
//!   something else shares them. A `finally` releases them when building the literal can throw.

use crate::syntax::parser::ast::{ArrayEntry, Expr, ExprKind, Stmt, StmtKind};

/// Stem of the local that holds a finished literal until its aliases are released.
///
/// EIR lowering recognizes it, and gives the array to the expression that uses the literal.
pub const REFERENCED_LITERAL_LOCAL: &str = "__elephc_reflit_built";

/// Returns whether `expr` is an element of an array held by a local variable, however deep.
///
/// Those places can lend a managed cell to another array; typed property storage cannot.
pub(in crate::syntax::parser) fn is_local_element(expr: &Expr) -> bool {
    let ExprKind::ArrayAccess { array, .. } = &expr.kind else {
        return false;
    };
    matches!(array.kind, ExprKind::Variable(_)) || is_local_element(array)
}

/// Returns whether `expr` reads a property or something inside one.
pub(super) fn is_property_place(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::ArrayAccess { array, .. } => is_property_place(array),
        _ => false,
    }
}

/// Builds a literal after binding a compiler local to each place it references.
///
/// `[f(), &$a[g()]]` becomes `$v = f(); $t =& $a[g()]; $r = [$v, &$t]; unset($t, $v);` with `$r`
/// as the value, so the entry and the place share one cell and the calls keep their order. The
/// `unset()` sits in a `finally` when a call or an index may throw before it.
/// [`flatten_literal_assignment`] drops `$r` where it can.
pub(super) fn bind_referenced_places(mut literal: Expr, places: Vec<(String, Expr)>) -> Expr {
    if places.is_empty() {
        return literal;
    }
    let span = literal.span;
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let temp = |stem: &str| {
        crate::syntax::names::generated_local_name(&format!("{stem}_{}_{}", span.line, span.col))
    };
    let (built, result) = (temp(REFERENCED_LITERAL_LOCAL), temp("__elephc_reflit_value"));
    let throws = !entries(&literal).into_iter().chain(places.iter().map(|(_, place)| place)).all(is_quiet);
    let mut order = Order { stem: temp("__elephc_reflit_item"), places, prelude: Vec::new(), temps: Vec::new() };
    order.literal(&mut literal);
    let Order { mut prelude, temps, .. } = order;
    prelude.push(Stmt::new(StmtKind::Assign { name: built.clone(), value: literal }, span));
    let release = temps.iter().map(|name| {
        let unset = ExprKind::FunctionCall {
            name: crate::syntax::names::Name::unqualified("unset"),
            args: vec![variable(name)],
        };
        Stmt::new(StmtKind::ExprStmt(Expr::new(unset, span)), span)
    });
    if throws {
        let finally_body = Some(release.collect());
        prelude = vec![Stmt::new(StmtKind::Try { try_body: prelude, catches: Vec::new(), finally_body }, span)];
    } else {
        prelude.extend(release);
    }
    Expr::new(
        ExprKind::Assignment {
            target: Box::new(variable(&result)),
            value: Box::new(variable(&built)),
            result_target: None,
            prelude,
            conditional_value_temp: None,
        },
        span,
    )
}

/// Moves the parts of a literal into statements, in the order PHP evaluates them.
struct Order {
    stem: String,
    /// The referenced places not bound yet, in source order.
    places: Vec<(String, Expr)>,
    prelude: Vec<Stmt>,
    temps: Vec<String>,
}

impl Order {
    /// Walks the entries until every place is bound; what follows the last one stays in place.
    fn literal(&mut self, literal: &mut Expr) {
        match &mut literal.kind {
            ExprKind::ArrayLiteral(items) => items.iter_mut().for_each(|item| self.value(item)),
            ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter_mut().for_each(|(key, value)| {
                self.value(key);
                self.value(value);
            }),
            ExprKind::ArrayLiteralMixed(entries) => entries.iter_mut().for_each(|entry| match entry {
                ArrayEntry::Keyed(key, value) | ArrayEntry::KeyReference(key, value) => {
                    self.value(key);
                    self.value(value);
                }
                ArrayEntry::Spread(value) | ArrayEntry::Value(value) | ArrayEntry::Reference(value) => self.value(value),
            }),
            _ => {}
        }
    }

    /// Binds a referenced place, or keeps the value of an expression that precedes one.
    fn value(&mut self, expr: &mut Expr) {
        if self.places.is_empty() || is_constant(expr) {
            return;
        }
        let span = expr.span;
        if let ExprKind::Reference(inner) = &expr.kind {
            let ExprKind::Variable(name) = &inner.kind else { return };
            if self.places[0].0 == *name {
                let (name, place) = self.places.remove(0);
                let at = place.span;
                self.prelude.push(Stmt::new(StmtKind::RefAssign { target: name.clone(), source: place }, at));
                self.temps.push(name);
            }
            return;
        }
        let name = format!("{}_{}", self.stem, self.temps.len());
        let kept = Expr::new(ExprKind::Variable(name.clone()), span);
        // The spread array is copied here, so what the next index does cannot change it.
        let value = if matches!(expr.kind, ExprKind::Spread(_)) {
            let spread = Expr::new(ExprKind::Spread(Box::new(kept)), span);
            let source = std::mem::replace(expr, spread);
            Expr::new(ExprKind::ArrayLiteral(vec![source]), span)
        } else {
            std::mem::replace(expr, kept)
        };
        self.prelude.push(Stmt::new(StmtKind::Assign { name: name.clone(), value }, span));
        self.temps.push(name);
    }
}

/// Returns the keys and values an array literal evaluates.
fn entries(literal: &Expr) -> Vec<&Expr> {
    match &literal.kind {
        ExprKind::ArrayLiteral(items) => items.iter().collect(),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter().flat_map(|(key, value)| [key, value]).collect(),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| match entry {
                ArrayEntry::Keyed(key, value) | ArrayEntry::KeyReference(key, value) => vec![key, value],
                ArrayEntry::Spread(value) | ArrayEntry::Value(value) | ArrayEntry::Reference(value) => vec![value],
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Returns whether `expr` runs no code that could throw: a constant, a variable or a reference
/// to one, or an element at such an index.
fn is_quiet(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_) => true,
        ExprKind::Reference(inner) => is_quiet(inner),
        ExprKind::ArrayAccess { array, index } => is_quiet(array) && is_quiet(index),
        _ => is_constant(expr),
    }
}

/// Returns whether evaluating `expr` early or late makes no difference.
pub(in crate::syntax::parser) fn is_constant(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null => true,
        ExprKind::Negate(inner) => is_constant(inner),
        _ => false,
    }
}

/// Assigns a literal built by [`bind_referenced_places`] directly to its variable.
///
/// The expression form keeps a second copy of the array, whose entries would then count as
/// shared references when the variable is next written.
pub(in crate::syntax::parser) fn flatten_literal_assignment(mut stmt: Stmt) -> Stmt {
    let StmtKind::Assign { name, value } = &mut stmt.kind else {
        return stmt;
    };
    let ExprKind::Assignment { prelude, .. } = &mut value.kind else {
        return stmt;
    };
    let steps = match prelude.first_mut().map(|step| &mut step.kind) {
        Some(StmtKind::Try { try_body, .. }) => try_body,
        _ => &mut *prelude,
    };
    let built = steps.iter_mut().find_map(|step| match &mut step.kind {
        StmtKind::Assign { name, .. } if name.starts_with(REFERENCED_LITERAL_LOCAL) => Some(name),
        _ => None,
    });
    let Some(built) = built else {
        return stmt;
    };
    built.clone_from(name);
    stmt.kind = StmtKind::Synthetic(std::mem::take(prelude));
    stmt
}
