//! Purpose:
//! Lowers parsed list destructuring patterns into ordinary assignment statements.
//! Creates temporary value access expressions for positional and keyed destructuring entries.
//!
//! Called from:
//! - `crate::syntax::parser::stmt::assign::list::parse_list_unpack()`.
//!
//! Key details:
//! - Lowering preserves assignment target spans and skips invalid append targets that cannot be represented safely.

use crate::syntax::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::syntax::span::Span;

use super::{ListEntry, ListPattern, ListTarget};

/// Lowers a `ListPattern` into either a `ListUnpack` statement (when all entries are simple
/// positional local variables) or a sequence of ordinary `Assign` statements using temporary
/// variables to anchor each list element access.
///
/// Returns a single `ListUnpack` stmt when the pattern contains only `$var` targets in
/// positional order; otherwise emits a chain of assignments through synthetic temporaries.
pub(super) fn lower_list_unpack(pattern: ListPattern, value: Expr, span: Span) -> Stmt {
    if let Some(destructure) = super::runtime_destructure(&pattern, &value, span) {
        return Stmt::new(StmtKind::ExprStmt(destructure), span);
    }
    if let Some(vars) = simple_local_positional_vars(&pattern) {
        // `ListUnpack` reads each element straight out of `value`, so a pattern that ASSIGNS the
        // variable it is reading from destroys the source mid-way: `[$m, $z] = $m;` stored element
        // 0 into `$m` and then looked for element 1 in the scalar it had just written, answering
        // `Warning: Undefined array key 1` and an empty `$z`. PHP evaluates the right-hand side
        // ONCE and assigns from that value. Symfony's `PhpFilesAdapter` unpacks exactly this way
        // (`[$expiresAt, $value] = $expiresAt;`). The general path below anchors the source in a
        // temporary first, which is precisely the missing step.
        if !list_unpack_target_shadows_source(&vars, &value) {
            return Stmt::new(StmtKind::ListUnpack { vars, value }, span);
        }
    }

    let mut lowerer = ListLowerer::new(span);
    // A by-reference entry aliases an element of the SOURCE, so an addressable source is read in
    // place rather than through a copy of it.
    let by_ref = pattern_has_ref_target(&pattern);
    let source = if by_ref && is_addressable(&value) { value } else { lowerer.bind_temp(value) };
    lowerer.by_ref = by_ref;
    lowerer.lower_pattern(&pattern, source);
    Stmt::new(StmtKind::Synthetic(lowerer.stmts), span)
}

/// Whether the pattern, nested ones included, has a `&$var` entry.
fn pattern_has_ref_target(pattern: &ListPattern) -> bool {
    pattern.entries.iter().any(|entry| match entry {
        ListEntry::Target { target: ListTarget::Ref(_), .. } => true,
        ListEntry::Target { target: ListTarget::Nested(nested), .. } => {
            pattern_has_ref_target(nested)
        }
        _ => false,
    })
}

/// Whether `expr` names storage a reference can be taken to (a variable or an element chain).
fn is_addressable(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_)
        | ExprKind::PropertyAccess { .. }
        | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::ArrayAccess { array, .. } => is_addressable(array),
        _ => false,
    }
}

/// Returns whether one of the unpack targets names the variable the value is read from.
fn list_unpack_target_shadows_source(vars: &[String], value: &Expr) -> bool {
    let ExprKind::Variable(source) = &value.kind else {
        return false;
    };
    vars.iter().any(|var| var == source)
}

/// Returns `Some(vars)` if every entry in the pattern is a bare `$variable` with no key and
/// no nesting. In that case the pattern can be handled by the simpler `ListUnpack` stmt form.
/// Returns `None` if any entry involves a computed key, a non-variable target, a nested
/// pattern, or an append target.
fn simple_local_positional_vars(pattern: &ListPattern) -> Option<Vec<String>> {
    let mut vars = Vec::new();
    for entry in &pattern.entries {
        match entry {
            ListEntry::Target {
                key: None,
                target: ListTarget::Expr(expr),
            } => match &expr.kind {
                ExprKind::Variable(name) => vars.push(name.clone()),
                _ => return None,
            },
            _ => return None,
        }
    }
    Some(vars)
}

/// Stateful lowerer that accumulates `Stmt`s as it walks a `ListPattern`, generating
/// temporary variable bindings to anchor intermediate values.
struct ListLowerer {
    /// Source span used for synthetic temporaries and value reads.
    span: Span,
    /// Counter for generating unique temporary variable names.
    next_temp: usize,
    /// Statements emitted during lowering, in order.
    stmts: Vec<Stmt>,
    /// Whether the pattern has a by-reference entry: nested sources are then read in place.
    by_ref: bool,
}

impl ListLowerer {
    /// Initialises the lowerer with the span to use for synthetic temporaries and a
    /// zero-initialized temp counter.
    fn new(span: Span) -> Self {
        Self {
            span,
            next_temp: 0,
            stmts: Vec::new(),
            by_ref: false,
        }
    }

    /// Binds `value` to a fresh temporary variable by emitting an `Assign` statement, then
    /// returns an expression referring to that temporary. The caller uses the returned
    /// expression as the source for subsequent `lower_pattern` or `lower_target` calls.
    fn bind_temp(&mut self, value: Expr) -> Expr {
        let name = self.next_temp_name();
        self.stmts.push(Stmt::new(
            StmtKind::Assign {
                name: name.clone(),
                value,
            },
            self.span,
        ));
        Expr::new(ExprKind::Variable(name), self.span)
    }

    /// Walks each entry of `pattern` in order. For each entry with no explicit key, emits an
    /// integer literal key based on its position. Creates an `ArrayAccess` expression from
    /// `source` and the (positional or keyed) key, then delegates to `lower_target`.
    fn lower_pattern(&mut self, pattern: &ListPattern, source: Expr) {
        for (index, entry) in pattern.entries.iter().enumerate() {
            let ListEntry::Target { key, target } = entry else {
                continue;
            };
            let key_expr = key.clone().unwrap_or_else(|| Expr::int_lit(index as i64));
            let value = Expr::new(
                ExprKind::ArrayAccess {
                    array: Box::new(source.clone()),
                    index: Box::new(key_expr),
                },
                self.span,
            );
            self.lower_target(target, value);
        }
    }

    /// Dispatches on the variant of `target`:
    /// - `Nested`: binds the value to a temp then recursively lowers the nested pattern.
    /// - `Expr`: produces an ordinary assignment via `lower_assignment_target`, if the target
    ///   expression kind is supported.
    /// - `Append`: produces an array-push statement via `lower_append_target`, if supported.
    /// Skips targets that cannot be safely represented, adding nothing to `stmts` in that case.
    fn lower_target(&mut self, target: &ListTarget, value: Expr) {
        match target {
            ListTarget::Nested(pattern) => {
                let nested_source =
                    if self.by_ref { value } else { self.bind_temp(value) };
                self.lower_pattern(pattern, nested_source);
            }
            ListTarget::Ref(name) => {
                self.stmts.push(Stmt::new(
                    StmtKind::RefAssign { target: name.clone(), source: value },
                    self.span,
                ));
            }
            ListTarget::Expr(expr) => {
                if let Some(stmt) = lower_assignment_target(expr.clone(), value, expr.span) {
                    self.stmts.push(stmt);
                }
            }
            ListTarget::Append(base) => {
                if let Some(stmt) = lower_append_target(base.clone(), value, base.span) {
                    self.stmts.push(stmt);
                }
            }
        }
    }

    /// Returns a unique temporary variable name using the source span line/column and an
    /// incrementing counter. The format is `__elephc_list_{line}_{col}_{N}`.
    fn next_temp_name(&mut self) -> String {
        let name = crate::syntax::names::generated_local_name(&format!(
            "__elephc_list_{}_{}_{}",
            self.span.line, self.span.col, self.next_temp
        ));
        self.next_temp += 1;
        name
    }
}

/// Converts a bare expression `target` and a value into an assignment statement kind,
/// mapping supported expression forms to the corresponding `StmtKind` variant:
/// - `Variable(name)` → `Assign`
/// - `ArrayAccess` on a `Variable` → `ArrayAssign`
/// - `ArrayAccess` on a `PropertyAccess` → `PropertyArrayAssign`
/// - `ArrayAccess` on a `StaticPropertyAccess` → `StaticPropertyArrayAssign`
/// - `PropertyAccess` → `PropertyAssign`
/// - `StaticPropertyAccess` → `StaticPropertyAssign`
///
/// Returns `None` if the target expression kind is not a supported lvalue form.
fn lower_assignment_target(target: Expr, value: Expr, span: Span) -> Option<Stmt> {
    // A deeper element (`$a['k'][$j]`, `$o->p['a']['b']`) is the plain assignment's
    // `NestedArrayAssign`, exactly as `$a['k'][$j] = $v;` parses.
    if let ExprKind::ArrayAccess { array, .. } = &target.kind {
        if matches!(array.kind, ExprKind::ArrayAccess { .. }) {
            return Some(Stmt::new(StmtKind::NestedArrayAssign { target, value }, span));
        }
    }
    let kind = match target.kind {
        ExprKind::Variable(name) => StmtKind::Assign { name, value },
        ExprKind::ArrayAccess { array, index } => match array.kind {
            ExprKind::Variable(array) => StmtKind::ArrayAssign {
                array,
                index: *index,
                value,
            },
            ExprKind::PropertyAccess { object, property } => StmtKind::PropertyArrayAssign {
                object,
                property,
                index: *index,
                value,
            },
            ExprKind::StaticPropertyAccess { receiver, property } => {
                StmtKind::StaticPropertyArrayAssign {
                    receiver,
                    property,
                    index: *index,
                    value,
                }
            }
            _ => return None,
        },
        ExprKind::PropertyAccess { object, property } => StmtKind::PropertyAssign {
            object,
            property,
            value,
        },
        ExprKind::StaticPropertyAccess { receiver, property } => StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value,
        },
        _ => return None,
    };
    Some(Stmt::new(kind, span))
}

/// Converts a `base` expression and a `value` into an array-push statement kind, mapping
/// supported receiver forms to the corresponding `StmtKind` variant:
/// - `Variable(array)` → `ArrayPush`
/// - `PropertyAccess` → `PropertyArrayPush`
/// - `StaticPropertyAccess` → `StaticPropertyArrayPush`
///
/// Returns `None` if the base expression kind does not support append semantics.
fn lower_append_target(base: Expr, value: Expr, span: Span) -> Option<Stmt> {
    // `[$a['k'][]] = ...` appends through a nested element, as `$a['k'][] = $v;` does.
    if matches!(base.kind, ExprKind::ArrayAccess { .. }) {
        return super::super::postfix::lower_nested_append_assignment(base, value, span).ok();
    }
    let kind = match base.kind {
        ExprKind::Variable(array) => StmtKind::ArrayPush { array, value },
        ExprKind::PropertyAccess { object, property } => {
            StmtKind::PropertyArrayPush {
                object,
                property,
                value,
            }
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            StmtKind::StaticPropertyArrayPush {
                receiver,
                property,
                value,
            }
        }
        _ => return None,
    };
    Some(Stmt::new(kind, span))
}
