//! Purpose:
//! Passes a property to a callable whose signature is only known at run time the way the
//! selected target takes it: by value, or bound so the target's writes reach the property.
//!
//! Called from:
//! - `descriptor_native_selections`, which captures the passing mode of each argument.
//! - `emit_callable_descriptor_invoke`, which runs the write-backs after the call.
//!
//! Key details:
//! - The mode comes from the callable descriptor, so no `eval()` interpreter is linked.
//! - A declared property the checker stored as a boxed reference cell is bound live. A
//!   `stdClass` or dynamic property of a known class without magic methods is copied and
//!   written back after the call. Behind a receiver of unknown class that happens only when it
//!   turns out to be a `stdClass` at run time. Any other property passes by value.
//! - The receiver and a dynamic name are evaluated once, and released after the call.

use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use crate::names::Name;
use crate::parser::ast::{BinOp, InstanceOfTarget, Stmt, StmtKind, Visibility};

/// The staged locals of one property argument of a signature-unknown call.
#[derive(Clone)]
pub(super) struct PropertyArgument {
    place: Expr,
    by_reference: String,
    bound: String,
    /// Declared while lowering, with the receiver's own type, so reading it borrows.
    receiver: Rc<RefCell<String>>,
    name: String,
    /// Set while lowering when `bound` holds a copy the property needs back.
    writes_back: Rc<Cell<bool>>,
    /// Set when that depends on the receiver being a `stdClass` at run time.
    needs_std_class: Rc<Cell<bool>>,
}

/// Returns the property an argument passes, or `None` for any other argument.
pub(super) fn property_place(arg: &Expr) -> Option<&Expr> {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => property_place(value),
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. } => Some(arg),
        _ => None,
    }
}

impl PropertyArgument {
    /// Declares the locals of one argument and records its captured passing mode.
    pub(super) fn declare(
        ctx: &mut LoweringContext<'_, '_>,
        place: &Expr,
        by_reference: LoweredValue,
    ) -> Self {
        let mode = ctx.declare_synthetic_php_local(PhpType::Bool);
        store_value_into_temp(ctx, &mode, PhpType::Bool, by_reference, place.span);
        Self {
            place: place.clone(),
            by_reference: mode,
            bound: ctx.declare_synthetic_php_local(PhpType::Mixed),
            receiver: Rc::default(),
            name: ctx.declare_synthetic_php_local(PhpType::Mixed),
            writes_back: Rc::default(),
            needs_std_class: Rc::default(),
        }
    }

    /// Returns the copy the call keeps to run the write-back after it returns.
    pub(super) fn finisher(&self) -> Self {
        self.clone()
    }

    /// Evaluates the argument in the passing mode its target selected.
    pub(super) fn lower(&self, ctx: &mut LoweringContext<'_, '_>) -> LoweredValue {
        let span = self.place.span;
        let result = ctx.declare_owned_hidden_temp(PhpType::Mixed);
        let initial = ctx.initialized_slots_snapshot();
        let reference = ctx.builder.create_named_block("call.property.reference", Vec::new());
        let read = ctx.builder.create_named_block("call.property.value", Vec::new());
        let merge = ctx.builder.create_named_block("call.property.argument", Vec::new());
        let mode = lower_expr(ctx, &variable(&self.by_reference, span));
        ctx.builder.terminate(Terminator::CondBr {
            cond: mode.value,
            then_target: reference,
            then_args: Vec::new(),
            else_target: read,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(reference);
        let value = self.lower_reference(ctx);
        store_value_into_temp(ctx, &result, PhpType::Mixed, value, span);
        branch_to(ctx, merge);
        let reference_initialized = ctx.initialized_slots_snapshot();
        ctx.builder.position_at_end(read);
        ctx.restore_initialized_slots(initial.clone());
        let value = lower_expr(ctx, &self.place);
        store_value_into_temp(ctx, &result, PhpType::Mixed, value, span);
        branch_to(ctx, merge);
        let read_initialized = ctx.initialized_slots_snapshot();
        ctx.builder.position_at_end(merge);
        ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
            &initial,
            reference_initialized,
            true,
            read_initialized,
            true,
        ));
        take_owned_temp(ctx, &result, span)
    }

    /// Binds `bound` to the property, or to a copy that is written back, and passes it.
    fn lower_reference(&self, ctx: &mut LoweringContext<'_, '_>) -> LoweredValue {
        let span = self.place.span;
        let (object, dynamic_name) = match &self.place.kind {
            ExprKind::PropertyAccess { object, .. } => (object, None),
            ExprKind::DynamicPropertyAccess { object, property } => (object, Some(property)),
            _ => unreachable!("only property arguments are staged"),
        };
        let receiver = lower_expr(ctx, object);
        let receiver_type = ctx.builder.value_php_type(receiver.value);
        let staged = ctx.declare_synthetic_php_local(receiver_type.clone());
        // A call that threw leaves its receiver staged, and a loop comes back here.
        self.release(ctx, &staged);
        store_value_into_temp(ctx, &staged, receiver_type, receiver, span);
        *self.receiver.borrow_mut() = staged;
        if let Some(name) = dynamic_name {
            let name = lower_expr(ctx, name);
            let name_type = ctx.builder.value_php_type(name.value);
            store_value_into_temp(ctx, &self.name, name_type, name, span);
        }
        // Reading or binding the property can throw; the unwinder then releases the receiver.
        let slot = ctx.local_slots[self.receiver.borrow().as_str()];
        register_owned_call_operand(ctx, slot, span);
        if self.binds_live(ctx) {
            let bind = Stmt::new(
                StmtKind::RefAssign { target: self.bound.clone(), source: self.staged_place() },
                span,
            );
            crate::ir_lower::stmt::lower_stmt(ctx, &bind);
            // The alias owns the cell, so the receiver is released before the call, as PHP does.
            unregister_owned_call_operand(ctx, slot, span);
            self.release(ctx, &self.receiver.borrow());
        } else if self.is_dynamic(ctx) || self.has_unknown_class(ctx) {
            // PHP creates a missing property bound by reference, without a warning.
            let mut read = Expr::new(
                ExprKind::NullCoalesce {
                    value: Box::new(self.staged_place()),
                    default: Box::new(Expr::new(ExprKind::Null, span)),
                },
                span,
            );
            if !self.is_dynamic(ctx) {
                // `??` would ask `__isset` first, so only a `stdClass` is read that way.
                read = Expr::new(
                    ExprKind::Ternary {
                        condition: Box::new(self.is_std_class()),
                        then_expr: Box::new(read),
                        else_expr: Box::new(self.staged_place()),
                    },
                    span,
                );
                self.needs_std_class.set(true);
            }
            let value = lower_expr(ctx, &read);
            store_value_into_temp(ctx, &self.bound, PhpType::Mixed, value, span);
            ctx.promote_local_mixed_ref_cell(&self.bound, Some(span));
            unregister_owned_call_operand(ctx, slot, span);
            self.writes_back.set(true);
        } else {
            // A write-back could bypass `readonly`, hooks or magic methods, or undo what the
            // callee did to the property itself.
            let value = lower_expr(ctx, &self.staged_place());
            let value = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span));
            unregister_owned_call_operand(ctx, slot, span);
            self.release(ctx, &self.receiver.borrow());
            return value;
        }
        lower_untyped_descriptor_invoker_arg_value(ctx, &variable(&self.bound, span))
    }

    /// Writes a copied value back where the target took it by reference, then drops the
    /// staged alias and receiver.
    pub(super) fn finish(&self, ctx: &mut LoweringContext<'_, '_>) {
        let span = self.place.span;
        if self.writes_back.get() {
            let assign = Expr::new(
                ExprKind::Assignment {
                    target: Box::new(self.staged_place()),
                    value: Box::new(variable(&self.bound, span)),
                    result_target: None,
                    prelude: Vec::new(),
                    conditional_value_temp: None,
                },
                span,
            );
            let store = match &assign.kind {
                ExprKind::Assignment { target, value, .. } => match &target.kind {
                    ExprKind::PropertyAccess { object, property } => Stmt::new(
                        StmtKind::PropertyAssign {
                            object: object.clone(),
                            property: property.clone(),
                            value: value.as_ref().clone(),
                        },
                        span,
                    ),
                    _ => Stmt::new(StmtKind::ExprStmt(assign.clone()), span),
                },
                _ => unreachable!("built as an assignment"),
            };
            let mut condition = variable(&self.by_reference, span);
            if self.needs_std_class.get() {
                condition = Expr::new(
                    ExprKind::BinaryOp {
                        left: Box::new(condition),
                        op: BinOp::And,
                        right: Box::new(self.is_std_class()),
                    },
                    span,
                );
            }
            let guarded = Stmt::new(
                StmtKind::If {
                    condition,
                    then_body: vec![store],
                    elseif_clauses: Vec::new(),
                    else_body: None,
                },
                span,
            );
            crate::ir_lower::stmt::lower_stmt(ctx, &guarded);
        }
        // A reference only the property still holds is a plain value again, as a later
        // `clone` sees.
        self.release(ctx, &self.bound);
        self.release(ctx, &self.receiver.borrow());
    }

    /// Drops one staged local.
    fn release(&self, ctx: &mut LoweringContext<'_, '_>, local: &str) {
        let span = self.place.span;
        let null = ctx.emit_value(
            Op::ConstNull,
            Vec::new(),
            None,
            PhpType::Void,
            Op::ConstNull.default_effects(),
            Some(span),
        );
        ctx.unset_local(local, null, Some(span));
    }

    /// The property read through the staged receiver and name.
    fn staged_place(&self) -> Expr {
        let span = self.place.span;
        let object = Box::new(variable(&self.receiver.borrow(), span));
        let kind = match &self.place.kind {
            ExprKind::PropertyAccess { property, .. } => {
                ExprKind::PropertyAccess { object, property: property.clone() }
            }
            _ => ExprKind::DynamicPropertyAccess {
                object,
                property: Box::new(variable(&self.name, span)),
            },
        };
        Expr::new(kind, span)
    }

    /// Tests the staged receiver for `stdClass`.
    fn is_std_class(&self) -> Expr {
        let span = self.place.span;
        Expr::new(
            ExprKind::InstanceOf {
                value: Box::new(variable(&self.receiver.borrow(), span)),
                target: InstanceOfTarget::Name(Name::unqualified("stdClass")),
            },
            span,
        )
    }

    /// Returns whether the receiver's class is only known at run time.
    fn has_unknown_class(&self, ctx: &LoweringContext<'_, '_>) -> bool {
        singular_object_class(&ctx.local_type(&self.receiver.borrow())).is_none()
    }

    /// Returns the receiver's class and the property name when both are known here.
    fn known_property<'a>(&'a self, ctx: &LoweringContext<'_, '_>) -> Option<(String, &'a str)> {
        let ExprKind::PropertyAccess { property, .. } = &self.place.kind else {
            return None;
        };
        let ty = ctx.local_type(&self.receiver.borrow());
        let (class, _) = singular_object_class(&ty)?;
        Some((class.trim_start_matches('\\').to_string(), property))
    }

    /// Returns whether the property is a plain dynamic one: of `stdClass`, or undeclared on a
    /// known class whose accesses run no magic method.
    fn is_dynamic(&self, ctx: &LoweringContext<'_, '_>) -> bool {
        let ty = ctx.local_type(&self.receiver.borrow());
        let Some((class, _)) = singular_object_class(&ty) else {
            return false;
        };
        let class = class.trim_start_matches('\\');
        if class.eq_ignore_ascii_case("stdClass") {
            return true;
        }
        ctx.classes.get(class).is_some_and(|info| {
            let declared = match &self.place.kind {
                ExprKind::PropertyAccess { property, .. } => {
                    info.visible_property_index(property).is_some()
                }
                _ => true,
            };
            !declared
                && ["__get", "__set", "__isset"]
                    .iter()
                    .all(|method| !info.methods.contains_key(*method))
        })
    }

    /// Returns whether the property is a boxed reference cell this scope may alias directly:
    /// no hooks, not readonly, no asymmetric visibility.
    fn binds_live(&self, ctx: &LoweringContext<'_, '_>) -> bool {
        let Some((class, property)) = self.known_property(ctx) else {
            return false;
        };
        let Some(info) = ctx.classes.get(&class) else {
            return false;
        };
        let declaring = info
            .property_declaring_classes
            .get(property)
            .map_or(class.as_str(), String::as_str);
        let accessible =
            matches!(info.property_visibilities.get(property), Some(Visibility::Public))
                || ctx.current_class.as_deref() == Some(declaring);
        let Some(index) = info.visible_property_index(property) else {
            return false;
        };
        info.property_slot_is_reference(index, property)
            && info.properties[index].1.codegen_repr() == PhpType::Mixed
            && accessible
            && !info.readonly_properties.contains(property)
            && !info.property_set_visibilities.contains_key(property)
            && info.property_hooks.get(property).is_none_or(|hooks| !hooks.any())
    }
}

/// Builds a read of a staged local.
fn variable(name: &str, span: Span) -> Expr {
    Expr::new(ExprKind::Variable(name.to_string()), span)
}
