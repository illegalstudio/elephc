//! Purpose:
//! Keeps property-write receivers alive and visible to same-frame exception cleanup.
//!
//! Called from:
//! - Literal, runtime-name and array-element property write lowering.
//!
//! Key details:
//! - Static loads borrow either a concrete object or a boxed nullable value.
//! - Nullable receivers are guarded before extracting an owned object payload.
//! - A boxed receiver that holds a non-object or a Closure raises PHP's receiver Error, so the
//!   backend's Mixed ladders only ever see objects that can take a property.
//! - Direct writes guard only after RHS evaluation, with its owner visible to unwind.

use super::*;

/// One receiver lease covering RHS evaluation, coercion and the eventual property mutation.
#[derive(Clone)]
pub(crate) struct PropertyWriteReceiver {
    pub(crate) value: LoweredValue,
    nullable_class: Option<String>,
    nullable_mixed: bool,
    pins: Vec<crate::ir_lower::expr::PinnedInFlightOwner>,
    owners: Vec<LoweredValue>,
    temporary_may_destroy: bool,
}

impl PropertyWriteReceiver {
    /// Acquires borrowed static storage and parks any independently owned receiver for unwind.
    pub(crate) fn new(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span) -> Self {
        let nullable_class = nullable_write_class(ctx, value);
        let nullable_mixed = ctx.builder.value_php_type(value.value).codegen_repr() == PhpType::Mixed;
        ctx.with_independent_write_receiver(|ctx| {
            // PHP cannot rebind `$this`, so its concrete parameter slot never widens to
            // Mixed. Keep that borrowed load visible to buffer-property loop hoisting.
            let immutable_this = ctx.builder.function().flags.is_method
                && ctx.builder.value_defining_instruction(value.value).is_some_and(|inst| {
                    inst.op == Op::LoadLocal
                        && matches!(inst.immediate, Some(Immediate::LocalSlot(slot))
                            if ctx.local_slots.get("this") == Some(&slot))
                });
            let provisional_unbox = !immutable_this
                && ctx.value_is_owned_unboxed_local_load(value.value);
            let temporary_may_destroy = !immutable_this && !provisional_unbox
                && ctx.value_is_owning_temporary(value);
            let value = if provisional_unbox {
                // A final Mixed slot owns its cell while the typed load owns another payload
                // reference. Move that provisional lease into an independently pinnable value.
                let retained = crate::ir_lower::ownership::acquire_lifetime_pin_if_refcounted(ctx, value, Some(span));
                crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
                retained
            } else if ctx.builder.value_defining_op(value.value) == Some(Op::LoadStaticProperty) {
                crate::ir_lower::ownership::acquire_lifetime_pin_if_refcounted(ctx, value, Some(span))
            } else { value };
            let pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &[value.value], span);
            let owners = if ctx.value_is_owning_temporary(value) { vec![value] } else { Vec::new() };
            Self { value, nullable_class, nullable_mixed, pins, owners, temporary_may_destroy }
        })
    }

    /// Identifies an original temporary whose retirement can run a PHP destructor.
    pub(crate) fn temporary_may_destroy(&self) -> bool { self.temporary_may_destroy }

    /// Guards an array mutation after its keys and RHS have run, rooting their owners on Error.
    pub(crate) fn narrow_for_array(
        &mut self, ctx: &mut LoweringContext<'_, '_>, property: &str, operands: &[crate::ir::ValueId], span: Span,
    ) {
        self.narrow_for_write(ctx, WritePropertyName::Literal(property), "modify", operands, span);
    }

    /// Guards a runtime-name intermediate hop while keeping its name and pending RHS unwind-visible.
    pub(crate) fn narrow_for_dynamic_array(
        &mut self, ctx: &mut LoweringContext<'_, '_>, property: LoweredValue,
        operands: &[crate::ir::ValueId], span: Span,
    ) {
        let mut protected = vec![property.value];
        protected.extend_from_slice(operands);
        self.narrow_for_write(ctx, WritePropertyName::Runtime(property), "modify", &protected, span);
    }

    /// Guards a direct write after its RHS runs and retires that RHS if the null Error unwinds.
    pub(crate) fn narrow_for_assignment(
        &mut self, ctx: &mut LoweringContext<'_, '_>, property: &str, value: LoweredValue, span: Span,
    ) {
        self.narrow_for_write(ctx, WritePropertyName::Literal(property), "assign", &[value.value], span);
    }

    /// Narrows a runtime-name write after its name and RHS are evaluated exactly once.
    pub(crate) fn narrow_for_dynamic_assignment(
        &mut self, ctx: &mut LoweringContext<'_, '_>, property: LoweredValue, value: LoweredValue, span: Span,
    ) {
        self.narrow_for_write(ctx, WritePropertyName::Runtime(property), "assign", &[property.value, value.value], span);
    }

    /// Keeps write operands above the receiver on the LIFO unwind stack only over the null guard.
    fn narrow_for_write(
        &mut self, ctx: &mut LoweringContext<'_, '_>, property: WritePropertyName<'_>, verb: &str,
        operands: &[crate::ir::ValueId], span: Span,
    ) {
        let class = self.nullable_class.clone();
        if class.is_none() && !self.nullable_mixed { return; }
        // A computed name belongs to receiver evaluation, even when the RHS is borrowed.
        let (mut pins, operands) = if let WritePropertyName::Runtime(name) = &property {
            let pins = ctx.with_independent_write_receiver(|ctx|
                crate::ir_lower::expr::pin_in_flight_owners(ctx, &[name.value], span));
            let operands = operands.iter().copied().filter(|value| *value != name.value).collect::<Vec<_>>();
            (pins, operands)
        } else { (Vec::new(), operands.to_vec()) };
        pins.extend(crate::ir_lower::expr::pin_in_flight_owners(ctx, &operands, span));
        let object = ctx.with_independent_write_receiver(|ctx|
            narrow_nullable_write_receiver(ctx, self.value, class.as_deref(), property, verb, span));
        crate::ir_lower::expr::unpin_in_flight_owners(ctx, pins, span);
        // The runtime unwind stack is LIFO. Detach the RHS record before publishing the
        // narrowed object's lease, which must outlive all subsequent coercion/store work.
        self.adopt_narrowed(ctx, object, span);
    }

    /// Retains the narrowed object view while preserving the boxed receiver's unwind lease.
    fn adopt_narrowed(
        &mut self, ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, span: Span,
    ) {
        if object.value != self.value.value {
            self.pins.extend(ctx.with_independent_write_receiver(|ctx|
                crate::ir_lower::expr::pin_in_flight_owners(ctx, &[object.value], span)));
            self.owners.push(object);
            self.value = object;
        }
    }

    /// Publishes a selected child before retiring parent leases that may run throwing destructors.
    pub(crate) fn handoff(
        self, ctx: &mut LoweringContext<'_, '_>, child: LoweredValue, span: Span,
    ) -> Self {
        // Detach parent records without releasing, then publish the child at the LIFO top.
        crate::ir_lower::expr::unpin_in_flight_owners(ctx, self.pins, span);
        let child = Self::new(ctx, child, span);
        for value in self.owners.into_iter().rev() {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        }
        child
    }

    /// Dispatches a delayed interface receiver by its current class after RHS/name effects.
    ///
    /// A guard observed before those effects may describe an object the static slot no longer
    /// holds. Keep the raw slot unchanged and lend boxing a borrow of its independently held
    /// pointer, then transfer the receiver lease to the runtime-shaped cell.
    pub(crate) fn into_runtime_interface_view(
        self, ctx: &mut LoweringContext<'_, '_>, span: Span,
    ) -> Self {
        let ty = ctx.builder.value_php_type(self.value.value);
        if !matches!(&ty, PhpType::Object(name) if ctx.interfaces.contains_key(name.as_str())) {
            return self;
        }
        ctx.with_independent_write_receiver(|ctx| {
            let borrowed = ctx.emit_value(Op::Borrow, vec![self.value.value], None, ty,
                Op::Borrow.default_effects(), Some(span));
            ctx.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
            let boxed = ctx.box_value_as_mixed(borrowed, PhpType::Mixed, Some(span));
            let temporary_may_destroy = self.temporary_may_destroy;
            let mut view = self.handoff(ctx, boxed, span);
            view.temporary_may_destroy = temporary_may_destroy;
            view
        })
    }

    /// Retires an earlier operand window without popping it through newer receiver records.
    pub(crate) fn finish_operand_window(
        &mut self, ctx: &mut LoweringContext<'_, '_>,
        operands: Vec<crate::ir_lower::expr::PinnedInFlightOwner>, span: Span,
    ) {
        if operands.is_empty() { return; }
        // Detach only records, not leases. No throwing operation runs while the receiver
        // records are suspended, and the caller keeps owning all protected operands.
        crate::ir_lower::expr::unpin_in_flight_owners(ctx, std::mem::take(&mut self.pins), span);
        crate::ir_lower::expr::unpin_in_flight_owners(ctx, operands, span);
        let owners = self.owners.iter().map(|owner| owner.value).collect::<Vec<_>>();
        self.pins = ctx.with_independent_write_receiver(|ctx|
            crate::ir_lower::expr::pin_in_flight_owners(ctx, &owners, span));
    }

    /// Moves already published operands below this receiver's records in the unwind stack.
    pub(crate) fn place_above_operand_roots(
        &mut self,
        ctx: &mut LoweringContext<'_, '_>,
        operands: &[crate::ir::LocalSlotId],
        span: Span,
    ) {
        if operands.is_empty() {
            return;
        }
        for operand in operands.iter().rev() {
            crate::ir_lower::expr::unregister_owned_call_operand(ctx, *operand, span);
        }
        crate::ir_lower::expr::unpin_in_flight_owners(
            ctx,
            std::mem::take(&mut self.pins),
            span,
        );
        for operand in operands {
            crate::ir_lower::expr::register_owned_call_operand(ctx, *operand, span);
        }
        let owners = self.owners.iter().map(|owner| owner.value).collect::<Vec<_>>();
        self.pins = ctx.with_independent_write_receiver(|ctx| {
            crate::ir_lower::expr::pin_in_flight_owners(ctx, &owners, span)
        });
    }

    /// Retires the unwind record and releases precisely the receiver's independent lease.
    pub(crate) fn finish(self, ctx: &mut LoweringContext<'_, '_>, span: Span) {
        crate::ir_lower::expr::unpin_in_flight_owners(ctx, self.pins, span);
        for value in self.owners.into_iter().rev() {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        }
    }
}

/// Supplies a literal or already evaluated runtime property name to the receiver Error branches.
#[derive(Clone, Copy)]
enum WritePropertyName<'a> {
    Literal(&'a str),
    Runtime(LoweredValue),
}

/// Recovers nullable interface metadata only for writes, leaving ordinary reads boxed.
fn nullable_write_class(ctx: &LoweringContext<'_, '_>, value: LoweredValue) -> Option<String> {
    let ty = ctx.builder.value_php_type(value.value);
    if let Some((class, true)) = crate::ir_lower::expr::singular_object_class(&ty) {
        return Some(class.to_string());
    }
    let load = ctx.builder.value_defining_instruction(value.value)?;
    if load.op != Op::LoadStaticProperty { return None; }
    let Some(Immediate::Data(data)) = load.immediate else { return None; };
    let (class, property) = ctx.data.strings.get(data.as_raw() as usize)?.rsplit_once("::")?;
    let receiver = match class {
        "self" => StaticReceiver::Self_, "static" => StaticReceiver::Static,
        "parent" => StaticReceiver::Parent,
        name => StaticReceiver::Named(crate::names::Name::unqualified(name)),
    };
    let class = static_receiver_class_name(ctx, &receiver)?;
    let (_, ty) = ctx.classes.get(&class)?.static_properties.iter().find(|(name, _)| name == property)?;
    let (interface, nullable) = crate::ir_lower::expr::singular_object_class(ty)?;
    (nullable && ctx.interfaces.contains_key(interface.trim_start_matches('\\')))
        .then(|| interface.to_string())
}

/// Narrows a known nullable class for fixed-slot mutation, with PHP's operation-specific null Error.
fn narrow_nullable_write_receiver(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, class: Option<&str>,
    property: WritePropertyName<'_>, verb: &str, span: Span,
) -> LoweredValue {
    let is_null = ctx.emit_value(Op::IsNull, vec![value.value], None, PhpType::Bool,
        Op::IsNull.default_effects(), Some(span));
    let null = ctx.builder.create_named_block("property.write.null", Vec::new());
    let present = ctx.builder.create_named_block("property.write.present", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value, then_target: null, then_args: Vec::new(),
        else_target: present, else_args: Vec::new(),
    });
    // A boxed receiver with no known class words its null Error with its other refusals, in the
    // one block that reject_unwritable_receiver ends in.
    let rejection = (class.is_none()
        && ctx.builder.value_php_type(value.value).codegen_repr() == PhpType::Mixed
        && !matches!(property, WritePropertyName::Literal(name) if name.starts_with("__elephc_")))
        .then(|| ctx.builder.create_named_block("property.write.non_object", Vec::new()));
    ctx.builder.position_at_end(null);
    if let Some(rejection) = rejection {
        ctx.builder.terminate(Terminator::Br { target: rejection, args: Vec::new() });
    } else if ctx.builder.value_php_type(value.value).codegen_repr() == PhpType::Mixed {
        // The shared message helper words the null Error too, so no site builds its own.
        lower_receiver_rejection(ctx, value, property, verb, span);
        ctx.builder.terminate(Terminator::Unreachable);
    } else {
        lower_receiver_type_error(ctx, property, verb, "null", span);
    }
    ctx.builder.position_at_end(present);
    let Some(class) = class else {
        reject_unwritable_receiver(ctx, value, property, verb, span, rejection);
        return value;
    };
    if ctx.interfaces.contains_key(class.trim_start_matches('\\')) {
        let boxed = ctx.emit_value(Op::Borrow, vec![value.value], None, PhpType::Mixed,
            Op::Borrow.default_effects(), Some(span));
        ctx.builder.set_value_ownership(boxed.value, Ownership::Borrowed);
        return boxed;
    }
    let target = PhpType::Object(class.to_string());
    ctx.emit_owned_value(Op::MixedUnbox, vec![value.value], None, target.clone(),
        Op::mixed_unbox_effects(&target), Some(span))
}

/// Guards a write-context property receiver against `null`.
///
/// Taking a property by reference (`f($receiver->prop)`, `$ref = &$receiver->prop`) fetches
/// the receiver for WRITE, so a null receiver raises PHP's modification Error before the
/// callee runs instead of emitting read warnings and failing at write-back.
pub(crate) fn guard_write_receiver_not_null(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    property: &str,
    span: Span,
) {
    let ty = ctx.builder.value_php_type(value.value).codegen_repr();
    if !matches!(ty, PhpType::Mixed | PhpType::Union(_) | PhpType::Void) {
        return;
    }
    narrow_nullable_write_receiver(
        ctx,
        value,
        None,
        WritePropertyName::Literal(property),
        "modify",
        span,
    );
}

/// Guards a boxed intermediate property hop without changing its enclosing receiver lease.
pub(crate) fn guard_mixed_write_hop(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, property: &str, span: Span,
) {
    guard_mixed_write_hop_name(ctx, value, WritePropertyName::Literal(property), "modify", &[], span);
}

/// Guards a computed-name intermediate hop while its evaluated name remains unwind-visible.
pub(crate) fn guard_mixed_dynamic_write_hop(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, property: LoweredValue, span: Span,
) {
    guard_mixed_dynamic_write(ctx, value, property, "modify", span);
}

/// Guards a captured update using its operation-specific PHP Error verb.
pub(crate) fn guard_mixed_dynamic_write(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, property: LoweredValue,
    verb: &str, span: Span,
) {
    guard_mixed_write_hop_name(ctx, value, WritePropertyName::Runtime(property), verb, &[property.value], span);
}

/// Null boxed receivers raise the same modification Error regardless of their source provenance.
fn guard_mixed_write_hop_name(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, property: WritePropertyName<'_>, verb: &str,
    extra: &[crate::ir::ValueId], span: Span,
) {
    if ctx.builder.value_php_type(value.value).codegen_repr() != PhpType::Mixed { return; }
    let mut operands = vec![value.value];
    operands.extend_from_slice(extra);
    let pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &operands, span);
    narrow_nullable_write_receiver(ctx, value, None, property, verb, span);
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, pins, span);
}

/// Raises PHP's Error for a boxed receiver that holds no object able to take a property.
///
/// The caller has already answered `null`. Any other scalar, an array or a resource raises
/// `Attempt to <verb> property "p" on <type>`, and a Closure, an object PHP gives no dynamic
/// properties, raises `Cannot create dynamic property Closure::$p`. The backend's Mixed ladders
/// only know how to store into objects, so without this guard such a write was dropped in
/// silence. Internal `__elephc_` names are compiler-owned and keep the backend's own handling.
fn reject_unwritable_receiver(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, property: WritePropertyName<'_>,
    verb: &str, span: Span, rejection: Option<crate::ir::BlockId>,
) {
    if matches!(property, WritePropertyName::Literal(name) if name.starts_with("__elephc_")) {
        return;
    }
    let is_object = ctx.emit_value(Op::TypePredicate, vec![value.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object)), PhpType::Bool,
        Op::TypePredicate.default_effects(), Some(span));
    let object = ctx.builder.create_named_block("property.write.object", Vec::new());
    let scalar = rejection.unwrap_or_else(||
        ctx.builder.create_named_block("property.write.non_object", Vec::new()));
    let accepted = ctx.builder.create_named_block("property.write.receiver", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_object.value, then_target: object, then_args: Vec::new(),
        else_target: scalar, else_args: Vec::new(),
    });
    ctx.builder.position_at_end(object);
    let data = ctx.intern_class_name("Closure");
    let closure = ctx.emit_value(Op::InstanceOf, vec![value.value], Some(Immediate::Data(data)),
        PhpType::Bool, Op::InstanceOf.default_effects(), Some(span));
    ctx.builder.terminate(Terminator::CondBr {
        cond: closure.value, then_target: scalar, then_args: Vec::new(),
        else_target: accepted, else_args: Vec::new(),
    });
    // A Closure is classified with the non-objects: the shared message helper names both.
    ctx.builder.position_at_end(scalar);
    lower_receiver_rejection(ctx, value, property, verb, span);
    ctx.builder.terminate(Terminator::Br { target: accepted, args: Vec::new() });
    ctx.builder.position_at_end(accepted);
}

/// Calls the module's one refusal helper, which throws PHP's Error for this receiver.
///
/// The helper returns for a receiver the backend's own ladders handle, which falls through. Only
/// the call is per site; the classification of receiver kinds and the Error are shared, and the
/// Error reports the calling statement's line like every outlined write helper.
fn lower_receiver_rejection(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, property: WritePropertyName<'_>,
    verb: &str, span: Span,
) {
    let receiver = ctx.emit_value(Op::Borrow, vec![value.value], None, PhpType::Mixed,
        Op::Borrow.default_effects(), Some(span));
    ctx.builder.set_value_ownership(receiver.value, Ownership::Borrowed);
    let name = match property {
        WritePropertyName::Literal(name) =>
            lower_expr(ctx, &Expr::new(ExprKind::StringLiteral(name.to_string()), span)),
        WritePropertyName::Runtime(name) => {
            let view = ctx.emit_value(Op::Borrow, vec![name.value], None, PhpType::Str,
                Op::Borrow.default_effects(), Some(span));
            ctx.builder.set_value_ownership(view.value, Ownership::Borrowed);
            view
        }
    };
    let verb = lower_expr(ctx, &Expr::new(ExprKind::StringLiteral(verb.to_string()), span));
    let callee = ctx.intern_function_name(crate::ir_lower::write_receiver_message::NAME);
    ctx.emit_void(Op::Call, vec![receiver.value, name.value, verb.value],
        Some(Immediate::Data(callee)), Op::Call.default_effects(), Some(span));
}

/// Raises `Attempt to <verb> property "p" on <receiver type>` for a literal or runtime name.
fn lower_receiver_type_error(
    ctx: &mut LoweringContext<'_, '_>, property: WritePropertyName<'_>, verb: &str,
    receiver_type: &str, span: Span,
) {
    lower_property_name_error(ctx, property, &format!("Attempt to {verb} property \""),
        &format!("\" on {receiver_type}"), span);
}

/// Raises an Error whose message is `prefix`, the property name, then `suffix`.
fn lower_property_name_error(
    ctx: &mut LoweringContext<'_, '_>, property: WritePropertyName<'_>, prefix: &str,
    suffix: &str, span: Span,
) {
    match property {
        WritePropertyName::Literal(property) =>
            lower_throw_access_error(ctx, &format!("{prefix}{property}{suffix}"), span),
        WritePropertyName::Runtime(property) =>
            lower_dynamic_name_error(ctx, property, prefix, suffix, span),
    }
}

/// Builds the runtime-name Error through ordinary constructor lowering without replaying the name.
fn lower_dynamic_name_error(
    ctx: &mut LoweringContext<'_, '_>, property: LoweredValue, prefix: &str, suffix: &str,
    span: Span,
) {
    // The surrounding in-flight pin owns the name. This scratch alias must not create a
    // second consuming read when ordinary concat lowering uses it in the Error message.
    let temp = ctx.declare_hidden_temp(PhpType::Str);
    let name = ctx.emit_value(Op::Borrow, vec![property.value], None, PhpType::Str,
        Op::Borrow.default_effects(), Some(span));
    ctx.builder.set_value_ownership(name.value, Ownership::Borrowed);
    ctx.store_local(&temp, name, PhpType::Str, Some(span));
    let concat = |left, right| Expr::new(ExprKind::BinaryOp {
        left: Box::new(left), op: crate::parser::ast::BinOp::Concat, right: Box::new(right),
    }, span);
    let message = concat(concat(
        Expr::new(ExprKind::StringLiteral(prefix.to_string()), span),
        Expr::new(ExprKind::Variable(temp.clone()), span),
    ), Expr::new(ExprKind::StringLiteral(suffix.to_string()), span));
    let error = lower_expr(ctx, &Expr::new(ExprKind::NewObject {
        class_name: crate::names::Name::unqualified("Error"), args: vec![message],
    }, span));
    ctx.emit_void(Op::UnsetLocal, Vec::new(), Some(Immediate::LocalSlot(ctx.local_slots[&temp])),
        Op::UnsetLocal.default_effects(), Some(span));
    terminate_throw(ctx, error.value);
}
