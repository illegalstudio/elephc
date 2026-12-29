//! Purpose:
//! Decides whether `array_splice()`'s `$replacement` fits its receiver's element storage and
//! widens the receiver's checked type when it does not.
//!
//! Called from:
//! - `Checker::infer_type_with_assignment_effects`, after an `array_splice()` call.
//! - `crate::builtins::array::array_splice`, for the type of the removed elements.
//!
//! Key details:
//! - PHP arrays have no element type, so `$a = [1, 2]; array_splice($a, 0, 1, ["x"])` leaves
//!   `["x", 2]`. An inferred `array<int>` receiver becomes `array<mixed>`, exactly as it does
//!   for the element write `$a[0] = "x"`, whatever place it was reached through.
//! - The decision is recorded in `CheckResult::array_splice_storage`. Lowering boxes the receiver
//!   at the recorded calls, so the checked type and the stored representation cannot disagree.
//! - An `int|float` replacement value (`$n + 1`, which can overflow) does not fit an `int` slot.
//! - A declared element type (`array<int>`) is a contract and refuses the widening.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::{ArraySpliceStorage, PhpType, TypeEnv};

use super::super::super::Checker;

/// The receiver and replacement operands of one `array_splice()` call.
struct SpliceOperands<'a> {
    receiver: &'a Expr,
    /// `None` when the call has no `$replacement`.
    replacement: Option<&'a Expr>,
    /// A run-time spread may supply a `$replacement` whose type is unknown.
    open_ended: bool,
}

impl Checker {
    /// Returns the storage this call leaves its receiver with, or `None` when the receiver is
    /// not a packed array with concrete element slots.
    pub(crate) fn array_splice_storage(
        &mut self,
        args: &[Expr],
        env: &TypeEnv,
    ) -> Result<Option<ArraySpliceStorage>, CompileError> {
        let Some(operands) = splice_operands(args) else {
            return Ok(None);
        };
        let PhpType::Array(element) = self.infer_type(operands.receiver, env)?.codegen_repr()
        else {
            return Ok(None);
        };
        let element = element.codegen_repr();
        if element == PhpType::Mixed {
            return Ok(None);
        }
        let fits = match operands.replacement {
            Some(replacement) => {
                let ty = self.infer_type(replacement, env)?;
                let ty = self.element_storage_type(replacement, ty);
                crate::types::splice_replacement_fits(&element, &ty)
            }
            None => !operands.open_ended,
        };
        Ok(Some(if fits { ArraySpliceStorage::Kept } else { ArraySpliceStorage::Boxed }))
    }

    /// Records the call's storage decision and widens the receiver's checked type to match.
    ///
    /// Every visit re-decides the call: the checker walks a body more than once, and only the
    /// last walk's decision may reach lowering.
    pub(super) fn apply_array_splice_storage(
        &mut self,
        args: &[Expr],
        call_span: Span,
        env: &mut TypeEnv,
    ) -> Result<(), CompileError> {
        let storage = self.array_splice_storage(args, env)?;
        if call_span.identifies_a_node() {
            match storage {
                Some(storage) => self.array_splice_storage.insert(call_span, storage),
                None => self.array_splice_storage.remove(&call_span),
            };
        }
        if storage != Some(ArraySpliceStorage::Boxed) {
            return Ok(());
        }
        let Some(SpliceOperands { receiver, .. }) = splice_operands(args) else {
            return Ok(());
        };
        if let ExprKind::Variable(name) = &receiver.kind {
            if let Some(declared) = self.typed_local_names.get(name) {
                return Err(CompileError::new(
                    receiver.span,
                    &format!(
                        "array_splice() $replacement values do not fit ${name} declared as {declared}"
                    ),
                ));
            }
            let boxed = PhpType::Array(Box::new(PhpType::Mixed));
            self.record_local_storage_effect(name, &boxed);
            env.insert(name.clone(), boxed);
            return Ok(());
        }
        for write in heterogeneous_writes(receiver) {
            self.check_stmt(&write, env)?;
        }
        Ok(())
    }
}

/// Finds the receiver and `$replacement` of a call, looking through literal positional spreads.
fn splice_operands(args: &[Expr]) -> Option<SpliceOperands<'_>> {
    let mut parameters: [Option<&Expr>; 4] = [None; 4];
    let mut next = 0;
    let mut open_ended = false;
    let mut place = |index: usize, value| {
        if let Some(slot) = parameters.get_mut(index) {
            *slot = Some(value);
        }
    };
    for arg in args {
        match &arg.kind {
            ExprKind::NamedArg { name, value } => {
                let index = match name.trim_start_matches('$') {
                    "array" => 0,
                    "offset" => 1,
                    "length" => 2,
                    "replacement" => 3,
                    _ => continue,
                };
                place(index, value.as_ref());
            }
            ExprKind::Spread(source) => match &source.kind {
                ExprKind::ArrayLiteral(items)
                    if !items.iter().any(|item| matches!(item.kind, ExprKind::Spread(_))) =>
                {
                    for item in items {
                        place(next, item);
                        next += 1;
                    }
                }
                _ => open_ended = true,
            },
            _ => {
                place(next, arg);
                next += 1;
            }
        }
    }
    let [receiver, _, _, replacement] = parameters;
    Some(SpliceOperands { receiver: receiver?, replacement, open_ended })
}

/// Builds the ordinary writes that give a non-local receiver heterogeneous elements.
///
/// Checking them applies the same storage effects, on every enclosing container and property,
/// as the PHP statements would. A property takes two appends of unrelated types, because a
/// whole-value assignment does not widen its inferred storage; an element takes one assignment,
/// at the span lowering writes the spliced array back with. The written values carry no source
/// position, so nothing is recorded for them.
fn heterogeneous_writes(receiver: &Expr) -> Vec<Stmt> {
    let span = receiver.span;
    let values = [ExprKind::StringLiteral(String::new()), ExprKind::IntLiteral(0)]
        .map(|kind| Expr::new(kind, Span::dummy()));
    let kinds: Vec<StmtKind> = match &receiver.kind {
        ExprKind::PropertyAccess { object, property } => values
            .into_iter()
            .map(|value| StmtKind::PropertyArrayPush {
                object: object.clone(),
                property: property.clone(),
                value,
            })
            .collect(),
        ExprKind::StaticPropertyAccess { receiver, property } => values
            .into_iter()
            .map(|value| StmtKind::StaticPropertyArrayPush {
                receiver: receiver.clone(),
                property: property.clone(),
                value,
            })
            .collect(),
        ExprKind::ArrayAccess { array, index } => {
            let value = Expr::new(ExprKind::ArrayLiteral(values.into()), Span::dummy());
            let index = index.as_ref().clone();
            vec![match &array.kind {
                ExprKind::Variable(array) => {
                    StmtKind::ArrayAssign { array: array.clone(), index, value }
                }
                ExprKind::PropertyAccess { object, property } => StmtKind::PropertyArrayAssign {
                    object: object.clone(),
                    property: property.clone(),
                    index,
                    value,
                },
                ExprKind::StaticPropertyAccess { receiver, property } => {
                    StmtKind::StaticPropertyArrayAssign {
                        receiver: receiver.clone(),
                        property: property.clone(),
                        index,
                        value,
                    }
                }
                _ => StmtKind::NestedArrayAssign { target: receiver.clone(), value },
            }]
        }
        // The backend refuses any other receiver whose slots would have to change.
        _ => Vec::new(),
    };
    kinds.into_iter().map(|kind| Stmt::new(kind, span)).collect()
}
