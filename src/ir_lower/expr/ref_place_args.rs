//! Purpose:
//! Lowers a mutating builtin call whose by-reference array argument is a *place* other than
//! a plain local — an object property, a static property, or a container element — as an
//! explicit read/mutate/write-back sequence through a hidden temporary.
//!
//! Called from:
//! - `crate::ir_lower::expr::lower_function_call()`, before the builtin fast paths, so the
//!   rewritten call re-enters the ordinary local-variable by-reference lowering.
//!
//! Key details:
//! - Only a receiver the backend can resolve to a slot reaches its COW write-back
//!   (`ReceiverPlace` in `crate::codegen::lower_inst::receiver_place`), and a plain local
//!   variable is the only argument shape that produces one.
//!   A property or element operand is loaded, `acquire`d, handed to the runtime, and released,
//!   so `__rt_array_ensure_unique` separates a private copy that nothing ever stores back.
//!   That is a silent wrong answer: `usort($obj->items, ...)` used to leave `$obj->items`
//!   untouched with no diagnostic.
//! - The rewrite is `$tmp = <place>; f($tmp, ...); <place> = $tmp;`, where `$tmp` is a
//!   synthetic slot with ordinary PHP local ownership (`declare_synthetic_php_local`), so the
//!   store retains even when the place read is a borrowed pointer — a static-property load
//!   carries no reference of its own, and moving it into a hidden temp would let the
//!   write-back's release of the previous occupant free an array another variable still holds.
//! - Because `$tmp` retains, the runtime's ensure-unique sees a shared buffer and separates
//!   before mutating — which is exactly PHP's copy-on-write behavior: an earlier
//!   `$c = $obj->items;` alias stays unsorted, and a `usort` comparator that reads the
//!   property while sorting still sees the pre-sort array.
//! - A request superglobal passed to a user function under `--web` is such a place too.
//! - Only array/hash-typed places are rewritten while the place's type is known. Scalar
//!   by-reference parameters (`settype`, `preg_match` `$matches`, `str_replace` `$count`) keep
//!   their existing lowering and their existing diagnostics, because a hidden temp declared with
//!   the place's scalar type cannot represent a builtin that re-types its argument. A property
//!   whose receiver has widened to Mixed is the exception: its read is Mixed, so the temp can
//!   carry any by-reference parameter and the rewrite is what keeps the place writable at all.
//! - Place types are resolved statically (no IR is emitted before the decision), so a shape
//!   this module cannot resolve falls through to the pre-existing lowering unchanged.

mod superglobal_alias;
mod unknown_receiver;

use crate::ir::{BlockId, Immediate, Op, PhpTypePredicate, RuntimeCallTarget, RuntimeFnId, Terminator, ValueId};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::names::Name;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType};

mod key_sort;
mod array_push;
mod live_property;

pub(super) use live_property::lower_unshift_property_reference;

use super::{
    call_signature, is_spread_arg, lower_expr, lower_function_call,
    lower_non_local_assignment_write, normalize_value_php_type, source_prefers_extension_builtin,
};

/// One by-reference argument rewritten into a hidden temporary.
///
/// `place` is the stabilized target expression written back after the call; `temp` is the
/// hidden local holding the mutated array while the builtin runs.
struct RefPlacePlan {
    index: usize,
    place: Expr,
    temp: String,
    temp_type: PhpType,
    /// The temporary was promoted to a boxed Mixed ref cell for the callee ABI.
    promoted: bool,
    /// `Class::$property` label used by PHP's typed-reference assignment diagnostic.
    place_label: String,
    /// Pre-call snapshot taken at the argument's source position, for typed property places.
    snapshot: Option<String>,
    /// The receiver's class is only known at run time (see `unknown_receiver`).
    unknown_receiver: bool,
    /// The temporary may alias the property's own cell, so it only drops its lease.
    binds_cell: bool,
    /// Local that is true when the bound value came from `__get`, so it is never written back.
    magic_read: Option<String>,
}

/// One rewritten call: arguments that now name hidden locals plus the write-back plans.
pub(super) struct RefPlaceRewrite {
    pub(super) args: Vec<Expr>,
    plans: Vec<RefPlacePlan>,
    /// Handler writing the places back when the call throws (see `unknown_receiver`).
    guard: Option<BlockId>,
}

/// Returns true when a slot is stored the way the parameter's cell is read: the parameter's own
/// type, or the one-member union that boxes an object for a by-reference object parameter.
fn stores_parameter_shape(stored: &PhpType, expected: &PhpType) -> bool {
    // A `mixed` parameter reads any boxed slot in place.
    if *expected == PhpType::Mixed && stored.codegen_repr() == PhpType::Mixed {
        return true;
    }
    match (stored, expected) {
        (PhpType::Union(members), PhpType::Object(_)) => members.len() == 1 && members[0] == *expected,
        (PhpType::Object(_), PhpType::Object(_)) => false,
        _ => stored == expected,
    }
}

/// Selects an owned physical slot of exactly the parameter's type, whose ordinary PHP binding
/// can cross a native call, so both sides read and write the property itself.
pub(super) fn live_property_argument(
    ctx: &LoweringContext<'_, '_>, arg: &Expr, expected: &PhpType,
) -> bool {
    // A live write is only checked where the property's cell can check it, so unions of
    // several types keep the copy that validates on the way back.
    if *expected != PhpType::Mixed
        && !matches!(expected, PhpType::Object(class) if !class.is_empty())
        && !crate::types::param_binding::property_cell_can_check(expected)
    {
        return false;
    }
    // `eval()` can redeclare what `static::` names, and no live reference reaches that storage.
    if matches!(
        &arg.kind,
        ExprKind::StaticPropertyAccess { receiver: crate::parser::ast::StaticReceiver::Static, .. }
    ) && crate::ir_lower::program_eval::contains_eval()
    {
        return false;
    }
    if let ExprKind::StaticPropertyAccess { receiver, property } = &arg.kind {
        return static_property_slot_type(ctx, receiver, property)
            .is_some_and(|ty| stores_parameter_shape(&ty, expected));
    }
    let ExprKind::PropertyAccess { object, property } = &arg.kind else { return false; };
    let Some(class_name) = place_object_class_name(ctx, object) else { return false; };
    let Some(info) = ctx.classes.get(class_name.as_str()) else { return false; };
    let (index, metadata) = match crate::types::resolve_property_name(
        ctx.classes, &class_name, property, ctx.current_class.as_deref(),
    ) {
        crate::types::PropertyNameResolution::Visible => {
            let Some(index) = info.visible_property_index(property) else { return false; };
            (index, info)
        }
        crate::types::PropertyNameResolution::ScopePrivate { scope, index } => {
            let Some(metadata) = ctx.classes.get(&scope) else { return false; };
            (index, metadata)
        }
        _ => return false,
    };
    info.properties.get(index).is_some_and(|(_, ty)| stores_parameter_shape(ty, expected))
        && info.property_slot_owns_reference(index)
        && !metadata.is_internal && !metadata.readonly_properties.contains(property)
        && metadata.property_hooks.get(property).is_none_or(|hooks| !hooks.any())
}

/// Rewrites a direct user method/constructor call whose by-reference argument is a property
/// with the parameter's exact storage type.
///
/// Unlike the builtin array rewrite, this path is not limited to containers: a typed
/// `GMP &$a` parameter can receive a `GMP` property through the same read/mutate/write-back
/// sequence, because the hidden temporary carries the property's declared type unchanged.
pub(super) fn rewrite_typed_property_ref_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> Option<RefPlaceRewrite> {
    rewrite_property_ref_args(ctx, sig, args, true)
}

/// Keeps eligible source-function property references live instead of detaching their value.
pub(super) fn rewrite_direct_function_property_ref_args(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, args: &[Expr],
) -> Option<RefPlaceRewrite> {
    rewrite_property_ref_args(ctx, sig, args, true)
}

/// Shares the legacy rewrite while selecting only explicitly supported live argument bindings.
fn rewrite_property_ref_args(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, args: &[Expr], live_arguments: bool,
) -> Option<RefPlaceRewrite> {
    if args.iter().any(is_spread_arg) {
        return None;
    }
    let mut call_args = args.to_vec();
    let mut plans = Vec::new();
    let mut rebound = false;
    let variadic_by_ref = sig
        .variadic
        .as_ref()
        .is_some_and(|_| {
            crate::types::signatures::variadic_param_index(sig)
                .and_then(|index| sig.ref_params.get(index))
                .copied()
                .unwrap_or(false)
        });
    let regular_count = crate::types::call_args::regular_param_count(sig);
    for (index, arg) in args.iter().enumerate() {
        let (place_arg, expected_ty, regular_reference) =
            if let Some((param_index, place_arg)) = ref_param_binding(sig, index, arg) {
                let Some((_, expected_ty)) = sig.params.get(param_index) else {
                    continue;
                };
                (place_arg, expected_ty.clone(), param_index < regular_count)
            } else if variadic_by_ref
                && index >= regular_count
                && !matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))
            {
                (arg, PhpType::Mixed, false)
            } else {
                continue;
            };
        // `$alias =& $object->property` makes the local share the property's reference cell.
        // Rewriting the alias as the property place keeps that cell (and the typed write-back)
        // instead of detaching the value into a plain local.
        let mapped_place = alias_property_place(ctx, place_arg);
        let place_arg = mapped_place.as_ref().unwrap_or(place_arg);
        if super::call_arg_coercion::is_native_selection_reference_argument(ctx, place_arg) {
            continue;
        }
        if is_typed_global_receiver(ctx, place_arg) {
            rebound |= evaluate_earlier_arguments(ctx, sig, &mut call_args, index);
        }
        let typed_receiver = typed_global_receiver_place(ctx, place_arg);
        if let Some(place) = &typed_receiver {
            call_args[index] = renamed_argument(arg, place.clone());
            rebound = true;
        }
        let place_arg = typed_receiver.as_ref().unwrap_or(place_arg);
        if live_arguments && regular_reference && live_property_argument(ctx, place_arg, &expected_ty) {
            continue;
        }
        // A by-reference `__get` hands the callee the reference it returns, not a copy. Where the
        // object may hold a dynamic property of the name, that is only known at run time.
        let mut boxed_receiver_place = None;
        if let ExprKind::PropertyAccess { object, property } = &place_arg.kind {
            let magic_class = (expected_ty.codegen_repr() == PhpType::Mixed)
                .then(|| place_object_class_name(ctx, object))
                .flatten()
                .filter(|class| unknown_receiver::uses_by_ref_getter(ctx, class, property));
            if let Some(class) = magic_class {
                let may_hold_dynamic = ctx.classes.get(&class).is_some_and(|info| {
                    info.dynamic_property_hash_is_name_addressable()
                        && info.visible_property_index(property).is_none()
                });
                evaluate_earlier_arguments(ctx, sig, &mut call_args, index);
                if may_hold_dynamic {
                    // The run-time binding reads a boxed receiver, like one of unknown class.
                    let value = lower_expr(ctx, object);
                    let value = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(object.span));
                    let receiver = ctx.declare_synthetic_php_local(PhpType::Mixed);
                    ctx.store_local(&receiver, value, PhpType::Mixed, Some(object.span));
                    let receiver = Expr::new(ExprKind::Variable(receiver), object.span);
                    boxed_receiver_place = Some(Expr::new(
                        ExprKind::PropertyAccess {
                            object: Box::new(receiver),
                            property: property.clone(),
                        },
                        place_arg.span,
                    ));
                } else {
                    let temp = ctx.declare_synthetic_php_local(PhpType::Mixed);
                    unknown_receiver::bind_getter_reference(
                        ctx, &temp, object, property, place_arg.span,
                    );
                    let temp = Expr::new(ExprKind::Variable(temp), place_arg.span);
                    call_args[index] = renamed_argument(arg, temp);
                    rebound = true;
                    continue;
                }
            }
        }
        let getter_or_dynamic = boxed_receiver_place.is_some();
        let place_arg = boxed_receiver_place.as_ref().unwrap_or(place_arg);
        let typed_element = typed_property_element_place(ctx, place_arg, &expected_ty);
        if element_needs_write_back_refusal(ctx, place_arg, &expected_ty) {
            // The write-back cannot validate a pointer word or a hash of containers/objects.
            crate::ir_lower::diagnostics::refuse(
                place_arg.span,
                "A typed array element holding pointers, or whose own entries are arrays or \
                 objects, cannot be passed to a wider by-reference parameter; declare the \
                 parameter with the element's exact type",
            );
            continue;
        }
        // A global's value lives in its symbol, not in the frame slot declared under the same
        // name, so a boxed by-reference parameter binds that storage.
        if let ExprKind::Variable(name) = &place_arg.kind {
            if expected_ty.codegen_repr() == PhpType::Mixed
                && !crate::superglobals::is_superglobal(name)
            {
                // Earlier arguments may unset or rebind the global, so they run first.
                if ctx.local_uses_global_storage(name) {
                    rebound |= evaluate_earlier_arguments(ctx, sig, &mut call_args, index);
                }
                if let Some(alias) = ctx.stage_global_reference_alias(name, Some(place_arg.span)) {
                    let alias = Expr::new(ExprKind::Variable(alias), place_arg.span);
                    call_args[index] = renamed_argument(arg, alias);
                    rebound = true;
                    continue;
                }
            }
        }
        match &place_arg.kind {
            // `stabilize_place` retains a nested receiver in a synthetic local, so the
            // rewrite targets the same object PHP resolved when it bound the reference.
            ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } => {}
            ExprKind::ArrayAccess { .. } if typed_element => {}
            ExprKind::Variable(name)
                if is_request_superglobal(ctx, name)
                    || (ctx.web && ctx.superglobal_aliases.contains(name)) => {}
            // A static local cannot be promoted to the boxed cell a widened parameter reads.
            ExprKind::Variable(name)
                if super::call_arg_coercion::widened_reference_param_type(&expected_ty)
                    && ctx.has_local_slot(name)
                    && !ctx.local_uses_global_storage(name)
                    && !ctx.is_ref_bound_local(name)
                    && !ctx.local_can_own_reference_cell(name) => {}
            _ => continue,
        }
        // A request superglobal whose storage already has the parameter's shape is bound
        // itself, so the callee and every other reader see one array during the call.
        if let ExprKind::Variable(name) = &place_arg.kind {
            if let Some(temp) = bind_superglobal_argument(ctx, name, &expected_ty, place_arg.span) {
                let temp = Expr::new(ExprKind::Variable(temp), place_arg.span);
                call_args[index] = renamed_argument(arg, temp);
                rebound = true;
                continue;
            }
        }
        let unknown_receiver = getter_or_dynamic
            || (expected_ty.codegen_repr() == PhpType::Mixed
                && unknown_receiver::is_unknown_receiver_property(ctx, place_arg));
        let Some(place_ty) = static_place_type(ctx, place_arg)
            .or_else(|| unknown_receiver.then_some(PhpType::Mixed))
        else {
            continue;
        };
        // A superglobal bound to several parameters is one variable to the callee: every
        // later argument shares the temporary of the first, which alone writes it back.
        let shared_superglobal = superglobal_argument_name(ctx, place_arg)
            .filter(|_| expected_ty.codegen_repr() == PhpType::Mixed)
            .filter(|name| args.iter().filter(|arg| names_variable(arg, name)).count() > 1);
        if let Some(plan) = plans.iter().find(|plan: &&RefPlacePlan| {
            plan.promoted
                && shared_superglobal.as_deref().is_some_and(|name| {
                    matches!(&plan.place.kind, ExprKind::Variable(place) if place == name)
                })
        }) {
            let temp = Expr::new(ExprKind::Variable(plan.temp.clone()), place_arg.span);
            call_args[index] = renamed_argument(arg, temp);
            continue;
        }
        // The call ABI boxes typed references as Mixed; the write-back narrows the cell back
        // to the property's declared storage before the ordinary assignment runs.
        let accepted = crate::types::param_binding::by_ref_property_storage_compatible(
            &expected_ty,
            &place_ty,
        );
        if !accepted {
            continue;
        }
        // A `mixed &` parameter binds the property's live cell, so the receiver is resolved
        // here, after the arguments before it.
        let binds_cell = unknown_receiver && expected_ty == PhpType::Mixed;
        // The receiver is resolved below, ahead of the call, so what comes before it goes first.
        if unknown_receiver || place_runs_code(place_arg) {
            rebound |= evaluate_earlier_arguments(ctx, sig, &mut call_args, index);
        }
        let place = if unknown_receiver {
            stabilize_property_receiver_place(ctx, place_arg)
        } else {
            stabilize_place(ctx, place_arg)
        };
        let property_place = matches!(
            place.kind,
            ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. }
        );
        let value_type = static_place_type(ctx, &place)
            .map(normalize_value_php_type)
            .unwrap_or(PhpType::Mixed);
        let variadic_tail = variadic_by_ref && index >= regular_count;
        // A typed scalar, nullable-int or object element bound to a wider parameter travels as a
        // boxed cell too, so the write-back can check what the callee stored against the
        // element's declared type. A typed array element instead keeps a temporary of its own
        // layout: the call's by-reference write-back converts what the callee stored into that
        // layout and validates every nested element before the place is assigned.
        let container_element = matches!(
            value_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        );
        // Arguments that share a superglobal need one boxed cell between them.
        let promoted = variadic_tail
            || shared_superglobal.is_some()
            || (typed_element && !container_element)
            || matches!(
                value_type.codegen_repr(),
                PhpType::Object(_) | PhpType::Mixed
            )
            || (matches!(
                expected_ty.codegen_repr(),
                PhpType::Mixed | PhpType::Union(_)
            ) && !container_element);
        let place_label = property_place_label(ctx, place_arg);
        // A variadic collector transports reference markers in a boxed array, so its property
        // places always travel as boxed Mixed cells. A `mixed`/union parameter boxes the
        // property too: the callee's ABI cell is Mixed, and the write-back narrows it back to
        // the declared property type. Fixed object/mixed slots need the same boxed cell.
        // Fixed scalar/string/array property slots keep their raw payload and are promoted into
        // a managed cell carrying the typed-reference acceptance rule instead. Typed array
        // elements keep their own container write-back path.
        let temp_type = if promoted { PhpType::Mixed } else { value_type.clone() };
        let temp = ctx.declare_synthetic_php_local(temp_type.clone());
        // Recorded before anything runs: a getter may create the property it was asked for.
        let magic_read = unknown_receiver
            .then(|| unknown_receiver::record_magic_read(ctx, &place))
            .flatten();
        // Arguments that name one property of one object are one reference in PHP.
        let earlier: Vec<(Expr, String)> = match &place.kind {
            ExprKind::PropertyAccess { property, .. } if promoted => plans
                .iter()
                .filter_map(|plan: &RefPlacePlan| match &plan.place.kind {
                    ExprKind::PropertyAccess { object, property: other }
                        if plan.promoted && other == property =>
                    {
                        Some((object.as_ref().clone(), plan.temp.clone()))
                    }
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        unknown_receiver::bind_shared(ctx, &temp, &place, &earlier, place_arg.span, |ctx| {
            if binds_cell {
                unknown_receiver::bind_property_cell(
                    ctx, &temp, &place, magic_read.as_deref(), place_arg.span,
                );
            } else if promoted {
                ctx.promote_local_mixed_ref_cell(&temp, Some(place_arg.span));
            } else if property_place {
                if let Some(type_code) =
                    crate::types::param_binding::property_ref_type_code(&value_type)
                {
                    let suffix = format!(
                        " to reference held by property {} of type {}",
                        place_label,
                        crate::types::diagnostic_names::php_type_name(&value_type),
                    );
                    ctx.promote_local_property_ref_cell(&temp, &suffix, type_code, Some(place_arg.span));
                }
            }
        });
        // The snapshot and the hidden reference value are taken at THIS argument's source
        // position, not while planning the call: `g(noise(), $box->n)` must observe the
        // mutation `noise()` performed before the reference binds.
        let snapshot = ctx.declare_synthetic_php_local(value_type.clone());
        let prelude = vec![crate::parser::ast::Stmt::new(
            crate::parser::ast::StmtKind::Assign {
                name: snapshot.clone(),
                value: if unknown_receiver {
                    unknown_receiver::quiet_read(ctx, &place, &temp, magic_read.as_deref())
                } else {
                    place.clone()
                },
            },
            place_arg.span,
        )];
        let assignment = Expr::new(
            ExprKind::Assignment {
                target: Box::new(Expr::new(
                    ExprKind::Variable(temp.clone()),
                    place_arg.span,
                )),
                value: Box::new(Expr::new(
                    ExprKind::Variable(snapshot.clone()),
                    place_arg.span,
                )),
                result_target: None,
                prelude,
                conditional_value_temp: None,
            },
            arg.span,
        );
        call_args[index] = renamed_argument(arg, assignment);
        plans.push(RefPlacePlan {
            index,
            place_label,
            place,
            temp,
            temp_type: value_type,
            promoted,
            snapshot: Some(snapshot),
            unknown_receiver,
            binds_cell,
            magic_read,
        });
    }
    if plans.is_empty() && !rebound {
        return None;
    }
    // A property without a cell of its own is only written after the call, so a throwing
    // callee needs the same write-back PHP's live reference gives it.
    let writes_on_throw = |plan: &RefPlacePlan| {
        plan.unknown_receiver || matches!(plan.place.kind, ExprKind::Variable(_))
    };
    let guard = plans.iter().any(writes_on_throw).then(|| {
        let handler = ctx.builder.create_named_block("ref.writeback.catch", Vec::new());
        handler_op(ctx, Op::TryPushHandler, handler, args[0].span);
        handler
    });
    Some(RefPlaceRewrite {
        args: call_args,
        plans,
        guard,
    })
}

/// Puts `value` in the place of `arg`, under the same argument name when it has one.
fn renamed_argument(arg: &Expr, value: Expr) -> Expr {
    match &arg.kind {
        ExprKind::NamedArg { name, .. } => Expr::new(
            ExprKind::NamedArg {
                name: name.clone(),
                value: Box::new(value),
            },
            arg.span,
        ),
        _ => value,
    }
}

/// Returns the name of a superglobal, or of an alias of one, passed as a place.
fn superglobal_argument_name(ctx: &LoweringContext<'_, '_>, place: &Expr) -> Option<String> {
    match &place.kind {
        ExprKind::Variable(name)
            if is_request_superglobal(ctx, name)
                || (ctx.web && ctx.superglobal_aliases.contains(name)) =>
        {
            Some(name.clone())
        }
        _ => None,
    }
}

/// Aliases a hidden local to the storage of a `--web` request superglobal when a by-reference
/// parameter of type `expected` can read it in place, and returns that local's name.
///
/// A boxed parameter takes the whole cell of a boxed superglobal, and a hash parameter the
/// symbol of a superglobal that holds its hash. Any other pair keeps the copy.
fn bind_superglobal_argument(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    expected: &PhpType,
    span: crate::span::Span,
) -> Option<String> {
    if !is_request_superglobal(ctx, name) {
        return None;
    }
    let boxed = crate::superglobals::is_boxed_superglobal(name);
    let (payload, pointer) = match expected.codegen_repr() {
        PhpType::Mixed if boxed => (PhpType::Mixed, Some("mixed".to_string())),
        shape if !boxed && shape == crate::superglobals::superglobal_type() => (shape, None),
        _ => return None,
    };
    let temp = ctx.declare_synthetic_php_local(payload.clone());
    let global = ctx.intern_global_name(name);
    let address = ctx.emit_value(
        Op::LoadGlobalRefCell, Vec::new(), Some(Immediate::GlobalName(global)),
        PhpType::Pointer(pointer), Op::LoadGlobalRefCell.default_effects(), Some(span),
    );
    ctx.bind_local_ref_cell_ptr(&temp, address, payload, Some(span));
    Some(temp)
}

/// Returns whether a call argument, named or positional, is the variable `name`.
fn names_variable(arg: &Expr, name: &str) -> bool {
    let value = match &arg.kind {
        ExprKind::NamedArg { value, .. } => value,
        _ => arg,
    };
    matches!(&value.kind, ExprKind::Variable(variable) if variable == name)
}

/// Accepts `$object->prop[$key]`, `Class::$prop[$key]` and ref-bound `$local[$key]` places (at
/// any nesting depth) whose declared element type is a concrete scalar or class, bound to a
/// wider by-reference parameter.
///
/// The element's container keeps its declared storage, so the callee cannot be handed the
/// entry's own slot: a `mixed &$slot` parameter would store an object into an `int` entry that
/// every later typed read still decodes as an integer. A plain local may widen its own storage
/// instead, but a ref-bound local (a by-reference parameter, a `&` alias or capture) shares its
/// table with another frame that keeps reading it with the declared type. The element instead
/// travels through the hidden boxed temporary, and the write-back applies the declared element
/// type the way php-src applies a typed property's type to a reference it holds.
fn typed_property_element_place(
    ctx: &LoweringContext<'_, '_>,
    place: &Expr,
    expected: &PhpType,
) -> bool {
    if !shared_element_root(ctx, place) {
        return false;
    }
    let Some(element) = static_place_type(ctx, place) else { return false; };
    let element_repr = element.codegen_repr();
    matches!(
        element_repr,
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str | PhpType::Object(_)
            | PhpType::TaggedScalar | PhpType::Array(_) | PhpType::AssocArray { .. }
    ) && expected.codegen_repr() != element_repr
        // A nullable-int element declares a union, which the property rewrite's compatibility
        // table leaves out; a `mixed` parameter still binds it through the boxed temporary.
        && ((element_repr == PhpType::TaggedScalar && expected.codegen_repr() == PhpType::Mixed)
            || crate::types::param_binding::by_ref_property_storage_compatible(expected, &element))
}

/// Returns true for an array-element place whose container another frame keeps reading with
/// its declared layout: an instance or static property, or a ref-bound local (a by-reference
/// parameter, a `&` alias or capture).
fn shared_element_root(ctx: &LoweringContext<'_, '_>, place: &Expr) -> bool {
    let ExprKind::ArrayAccess { array, .. } = &place.kind else { return false; };
    let mut root = array.as_ref();
    while let ExprKind::ArrayAccess { array, .. } = &root.kind {
        root = array.as_ref();
    }
    match &root.kind {
        ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::Variable(name) => ctx.has_local_slot(name) && ctx.is_ref_bound_local(name),
        _ => false,
    }
}

/// Returns true for a shared typed element, bound to a wider parameter, that the by-reference
/// write-back cannot validate: a raw pointer word (a boxed cell cannot say which `ptr<T>` it
/// held, and binding the entry would box every pointer of the container), or a hash whose
/// values are themselves containers or objects (a hash's entries are checked against a scalar
/// value kind only).
fn element_needs_write_back_refusal(
    ctx: &LoweringContext<'_, '_>,
    place: &Expr,
    expected: &PhpType,
) -> bool {
    if !shared_element_root(ctx, place) {
        return false;
    }
    let Some(element) = static_place_type(ctx, place).map(|ty| ty.codegen_repr()) else {
        return false;
    };
    if expected.codegen_repr() == element {
        return false;
    }
    element_layout_needs_refusal(&element)
}

/// Walks an element layout, through nested indexed arrays, for a pointer word or a hash whose
/// values are not scalars: the write-back checks indexed arrays recursively and a hash's
/// entries against a scalar kind, and nothing else.
fn element_layout_needs_refusal(element: &PhpType) -> bool {
    match element.codegen_repr() {
        PhpType::Pointer(_) => true,
        PhpType::Array(inner) => element_layout_needs_refusal(&inner),
        PhpType::AssocArray { value, .. } => !matches!(
            value.codegen_repr(),
            PhpType::Int | PhpType::Str | PhpType::Float | PhpType::Bool | PhpType::Mixed
        ),
        _ => false,
    }
}

/// Maps a local that aliases `$object->property` to the property place for a call boundary.
fn alias_property_place(ctx: &LoweringContext<'_, '_>, place: &Expr) -> Option<Expr> {
    let ExprKind::Variable(name) = &place.kind else { return None; };
    // A compiler-generated alias already IS the property's live reference cell. Mapping it
    // back to the property would rewrite the same receiver a second time, and the inner
    // scoped aliasing path retires its receiver snapshot before that outer write-back runs.
    if crate::names::is_generated_local_name(name) {
        return None;
    }
    ctx.property_ref_alias_sources.get(name).cloned()
}

/// Formats the `Class::$property` label php-src uses in typed-reference diagnostics.
fn property_place_label(ctx: &LoweringContext<'_, '_>, place: &Expr) -> String {
    match &place.kind {
        ExprKind::PropertyAccess { object, property } => {
            let class = place_object_class_name(ctx, object)
                .and_then(|class| {
                    ctx.classes
                        .get(class.as_str())
                        .map(|info| {
                            info.property_declaring_classes
                                .get(property)
                                .cloned()
                                .unwrap_or(class)
                        })
                })
                .unwrap_or_else(|| "object".to_string());
            format!("{}::${}", class.trim_start_matches('\\'), property)
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            let class = super::static_receiver_class_name(ctx, receiver)
                .unwrap_or_else(|| "static".to_string());
            format!("{}::${}", class.trim_start_matches('\\'), property)
        }
        // A typed container element names the property that declares its element type.
        ExprKind::ArrayAccess { array, .. } => {
            let mut root = array.as_ref();
            while let ExprKind::ArrayAccess { array, .. } = &root.kind {
                root = array.as_ref();
            }
            match &root.kind {
                ExprKind::Variable(name) => format!("${name} element"),
                _ => format!("{} element", property_place_label(ctx, root)),
            }
        }
        _ => format!("${}", "value"),
    }
}

/// Narrows a boxed reference result back to the property's declared storage.
fn lower_place_writeback_value(
    ctx: &mut LoweringContext<'_, '_>,
    mixed: LoweredValue,
    property_ty: &PhpType,
    span: crate::span::Span,
) -> LoweredValue {
    let span = Some(span);
    match property_ty.codegen_repr() {
        // Container hashes and untyped properties share boxed Mixed storage already.
        PhpType::Mixed | PhpType::AssocArray { .. } => mixed,
        PhpType::Object(_) | PhpType::Array(_) => ctx.emit_owned_value(
            Op::MixedUnbox,
            vec![mixed.value],
            None,
            property_ty.clone(),
            Op::mixed_unbox_effects(property_ty),
            span,
        ),
        PhpType::Str => super::coerce_to_string_at_span(ctx, mixed, span),
        PhpType::Int => super::coerce_to_int_at_span(ctx, mixed, span),
        PhpType::Float => super::coerce_to_float_at_span(ctx, mixed, span),
        PhpType::Bool => super::lower_truthy_bool(ctx, mixed, span),
        _ => mixed,
    }
}

/// Returns whether `name` is a superglobal whose raw hash lives in a program-wide symbol.
///
/// It has no local slot in any scope, `main` included, so a by-reference parameter cannot be
/// handed one: the argument travels through the hidden temporary, like a property. So does an
/// alias of one (`superglobal_aliases`), whose cell is that symbol.
fn is_request_superglobal(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    ctx.web && crate::superglobals::is_superglobal(name)
}

/// Assigns `value` to a rewritten place.
fn write_place_back(ctx: &mut LoweringContext<'_, '_>, place: &Expr, value: &Expr) {
    if let ExprKind::Variable(name) = &place.kind {
        crate::ir_lower::stmt::lower_assign(ctx, name, value, place.span);
    } else {
        lower_non_local_assignment_write(ctx, place, value, place.span);
    }
}

/// Writes every rewritten place back and retires the hidden temporary, on the exceptional path
/// too when the rewrite installed a handler around the call.
pub(super) fn finish_ref_place_rewrite(
    ctx: &mut LoweringContext<'_, '_>,
    rewrite: RefPlaceRewrite,
    span: crate::span::Span,
) {
    let Some(handler) = rewrite.guard else {
        write_back_plans(ctx, &rewrite.plans, span);
        return;
    };
    let done = ctx.builder.create_named_block("ref.writeback.done", Vec::new());
    handler_op(ctx, Op::TryPopHandler, handler, span);
    write_back_plans(ctx, &rewrite.plans, span);
    super::merge_temps::branch_to(ctx, done);
    ctx.builder.position_at_end(handler);
    ctx.clear_static_callable_locals();
    handler_op(ctx, Op::TryPopHandler, handler, span);
    let exception_type = PhpType::Object("Throwable".to_string());
    let exception = ctx.emit_owned_value(
        Op::CatchBind, Vec::new(), None, exception_type.clone(),
        Op::CatchBind.default_effects(), Some(span),
    );
    let slot = ctx.declare_owned_hidden_temp(exception_type.clone());
    ctx.store_local(&slot, exception, exception_type, Some(span));
    write_back_plans(ctx, &rewrite.plans, span);
    let exception = super::take_owned_temp(ctx, &slot, span);
    ctx.builder.terminate(Terminator::Throw { value: exception.value });
    ctx.builder.position_at_end(done);
    ctx.clear_static_callable_locals();
}

/// Pushes or pops the runtime handler around a call whose places need the write-back.
fn handler_op(
    ctx: &mut LoweringContext<'_, '_>, op: Op, handler: BlockId, span: crate::span::Span,
) {
    let target = Some(Immediate::I64(i64::from(handler.as_raw())));
    ctx.emit_void(op, Vec::new(), target, op.default_effects(), Some(span));
}

/// Writes each place back from its hidden temporary and releases the temporary.
fn write_back_plans(
    ctx: &mut LoweringContext<'_, '_>,
    plans: &[RefPlacePlan],
    span: crate::span::Span,
) {
    for plan in plans {
        // The callee wrote through a boxed ref cell. Narrow it back to the property's
        // declared storage before the ordinary assignment runs.
        // A nullable-int element is stored as a boxed Mixed cell, so once the guard admitted
        // an int or null the boxed temporary is written back as it is.
        let tagged = plan.temp_type.codegen_repr() == PhpType::TaggedScalar;
        let needs_typed_local = plan.promoted
            && !matches!(
                plan.temp_type.codegen_repr(),
                PhpType::Mixed | PhpType::AssocArray { .. } | PhpType::TaggedScalar
            );
        let needs_guard = needs_typed_local || (plan.promoted && tagged);
        let next = needs_guard
            .then(|| ctx.builder.create_named_block("ref.writeback.next", vec![]));
        if needs_guard {
            guard_typed_writeback(ctx, plan, span);
        }
        let writeback = if needs_typed_local {
            let temp_value = ctx.load_local(&plan.temp, Some(span));
            let converted =
                lower_place_writeback_value(ctx, temp_value, &plan.temp_type, span);
            let name = ctx.declare_synthetic_php_local(plan.temp_type.clone());
            ctx.store_local(&name, converted, plan.temp_type.clone(), Some(span));
            Some(name)
        } else {
            None
        };
        let value_name = writeback.as_deref().unwrap_or(&plan.temp);
        let value = Expr::new(ExprKind::Variable(value_name.to_string()), plan.place.span);
        let release_writeback = |ctx: &mut LoweringContext<'_, '_>| {
            if plan.binds_cell || (plan.unknown_receiver && plan.promoted) {
                // Releasing the slot would empty a cell the property or another argument shares.
                ctx.release_ref_cell_owner(&plan.temp, Some(span));
            } else {
                release_plan_local(ctx, &plan.temp, &plan.temp_type, span);
            }
            if let Some(writeback) = &writeback {
                release_plan_local(ctx, writeback, &plan.temp_type, span);
            }
            if let Some(snapshot) = &plan.snapshot {
                release_plan_local(ctx, snapshot, &plan.temp_type, span);
            }
        };
        if let Some(snapshot) = &plan.snapshot {
            // A second path (for example `$this->n = 7` inside the callee) may have changed
            // the property while the hidden reference temp was live. PHP's real reference
            // keeps that later write; only write the temp back when the property still holds
            // the value observed when the reference bound.
            let current = if plan.unknown_receiver {
                unknown_receiver::quiet_read(ctx, &plan.place, &plan.temp, plan.magic_read.as_deref())
            } else {
                plan.place.clone()
            };
            let mut unchanged = Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(current),
                    op: crate::parser::ast::BinOp::StrictEq,
                    right: Box::new(Expr::new(
                        ExprKind::Variable(snapshot.clone()),
                        plan.place.span,
                    )),
                },
                plan.place.span,
            );
            if plan.unknown_receiver {
                unchanged = unknown_receiver::exclude_magic_reads(unchanged, plan.magic_read.as_deref());
            }
            let condition = lower_expr(ctx, &unchanged).value;
            let write = ctx.builder.create_named_block("ref.writeback.unchanged", vec![]);
            let skip = ctx.builder.create_named_block("ref.writeback.changed", vec![]);
            let merge = ctx.builder.create_named_block("ref.writeback.merge", vec![]);
            ctx.builder.terminate(Terminator::CondBr {
                cond: condition,
                then_target: write,
                then_args: Vec::new(),
                else_target: skip,
                else_args: Vec::new(),
            });
            ctx.builder.position_at_end(write);
            write_place_back(ctx, &plan.place, &value);
            release_writeback(ctx);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(skip);
            release_writeback(ctx);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(merge);
        } else {
            write_place_back(ctx, &plan.place, &value);
            release_writeback(ctx);
        }
        if let Some(next) = next {
            ctx.builder.terminate(Terminator::Br {
                target: next,
                args: Vec::new(),
            });
            ctx.builder.position_at_end(next);
        }
    }
}

/// Rejects a boxed reference value that PHP's typed property would not accept.
///
/// A variadic or `mixed` by-reference parameter can assign any value through the reference
/// held by a typed property. php-src checks that value against the property type at the
/// assignment site, so a mismatched object would otherwise be unboxed as a raw pointer.
fn guard_typed_writeback(
    ctx: &mut LoweringContext<'_, '_>,
    plan: &RefPlacePlan,
    span: crate::span::Span,
) {
    // Read the current cell without taking ownership: the collector and the write-back still
    // need the same reference storage.
    let loaded = ctx.load_local(&plan.temp, Some(span));
    // Integer properties need php-src's weak int acceptance, including the finite i64
    // range check: a numeric string or float outside [-2^63, 2^63) is rejected instead of
    // being truncated into the reference cell.
    let condition = if matches!(
        plan.temp_type.codegen_repr(),
        PhpType::Int | PhpType::Narrow(_)
    ) {
        let temp = Expr::new(ExprKind::Variable(plan.temp.clone()), span);
        let accepted = crate::types::param_binding::runtime_weak_int_param_acceptance(&temp);
        Some(lower_expr(ctx, &accepted).value)
    } else {
        writeback_accepts_type(ctx, loaded.value, &plan.temp_type, span)
    };
    let Some(condition) = condition else {
        return;
    };
    let accepted = ctx.builder.create_named_block("ref.writeback.accepted", vec![]);
    let rejected = ctx.builder.create_named_block("ref.writeback.rejected", vec![]);
    ctx.builder.terminate(Terminator::CondBr {
        cond: condition,
        then_target: accepted,
        then_args: Vec::new(),
        else_target: rejected,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(rejected);
    emit_typed_reference_error(ctx, plan, span);
    ctx.builder.position_at_end(accepted);
}

/// Builds php-src's weak typed-property acceptance predicate with pure EIR reads.
///
/// Builtin predicates such as `is_int()` lower to calls whose argument cleanup can retire an
/// owned view of a promoted reference cell. These opcodes read the borrowed cell and never
/// release it.
fn writeback_accepts_type(
    ctx: &mut LoweringContext<'_, '_>,
    value: ValueId,
    ty: &PhpType,
    span: crate::span::Span,
) -> Option<ValueId> {
    let predicate = |ctx: &mut LoweringContext<'_, '_>, predicate: PhpTypePredicate| {
        ctx.emit_value(
            Op::TypePredicate,
            vec![value],
            Some(Immediate::TypePredicate(predicate)),
            PhpType::Bool,
            Op::TypePredicate.default_effects(),
            Some(span),
        )
        .value
    };
    let or = |ctx: &mut LoweringContext<'_, '_>, left: ValueId, right: ValueId| {
        ctx.emit_value(
            Op::IBitOr,
            vec![left, right],
            None,
            PhpType::Bool,
            Op::IBitOr.default_effects(),
            Some(span),
        )
        .value
    };
    match ty.codegen_repr() {
        // Integer and float properties accept numeric strings, floats and bools in PHP's
        // weak mode. The i64 range check is omitted (out-of-range numeric strings are a
        // separate parity gap), but this still keeps object and array payloads away from
        // the unbox path.
        PhpType::Int | PhpType::Float | PhpType::Narrow(_) => {
            let numeric = ctx.emit_value(
                Op::RuntimeCall,
                vec![value],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::IsNumeric,
                ))),
                PhpType::Bool,
                crate::ir_lower::effects_lookup::runtime_effects(),
                Some(span),
            );
            let boolean = predicate(ctx, PhpTypePredicate::Bool);
            Some(or(ctx, numeric.value, boolean))
        }
        PhpType::Str => {
            let stringable_class = ctx.intern_class_name("Stringable");
            let stringable = ctx.emit_value(
                Op::InstanceOf,
                vec![value],
                Some(Immediate::Data(stringable_class)),
                PhpType::Bool,
                Op::InstanceOf.default_effects(),
                Some(span),
            );
            let scalar = predicate(ctx, PhpTypePredicate::Scalar);
            Some(or(ctx, scalar, stringable.value))
        }
        PhpType::Bool | PhpType::False => Some(predicate(ctx, PhpTypePredicate::Scalar)),
        PhpType::Object(class) if class.is_empty() => {
            Some(predicate(ctx, PhpTypePredicate::Object))
        }
        PhpType::Object(class) => {
            let class_name = ctx.intern_class_name(class.as_str());
            Some(
                ctx.emit_value(
                    Op::InstanceOf,
                    vec![value],
                    Some(Immediate::Data(class_name)),
                    PhpType::Bool,
                    Op::InstanceOf.default_effects(),
                    Some(span),
                )
                .value,
            )
        }
        // A nullable-int element accepts exactly an int or null.
        PhpType::TaggedScalar => {
            let int = predicate(ctx, PhpTypePredicate::Int);
            let null = ctx.emit_value(Op::IsNull, vec![value], None, PhpType::Bool,
                Op::IsNull.default_effects(), Some(span)).value;
            Some(or(ctx, int, null))
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            Some(predicate(ctx, PhpTypePredicate::Array))
        }
        PhpType::Iterable => Some(predicate(ctx, PhpTypePredicate::Iterable)),
        PhpType::Resource(_) => Some(predicate(ctx, PhpTypePredicate::Resource)),
        PhpType::Callable => Some(
            ctx.emit_value(
                Op::RuntimeCall,
                vec![value],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::IsCallable,
                ))),
                PhpType::Bool,
                crate::ir_lower::effects_lookup::runtime_effects(),
                Some(span),
            )
            .value,
        ),
        PhpType::Void | PhpType::Never => Some(
            ctx.emit_value(
                Op::IsNull,
                vec![value],
                None,
                PhpType::Bool,
                Op::IsNull.default_effects(),
                Some(span),
            )
            .value,
        ),
        PhpType::Union(members) => {
            let mut predicates = members
                .iter()
                .map(|member| writeback_accepts_type(ctx, value, member, span))
                .collect::<Option<Vec<_>>>()?;
            let first = predicates.pop()?;
            Some(predicates.into_iter().fold(first, |left, right| {
                or(ctx, left, right)
            }))
        }
        // `mixed` accepts everything, and buffer/pointer/packed storage has no PHP-visible
        // assignment guard in this path.
        _ => None,
    }
}

/// Throws php-src's `Cannot assign ... to reference held by property ...` TypeError.
fn emit_typed_reference_error(
    ctx: &mut LoweringContext<'_, '_>,
    plan: &RefPlacePlan,
    span: crate::span::Span,
) {
    // The property still holds its pre-call value; the rejected type belongs to the boxed
    // reference cell the callee wrote. Read that cell, not the place.
    let rejected = Expr::new(ExprKind::Variable(plan.temp.clone()), span);
    let given = super::enum_argument_guards::runtime_debug_type(&rejected, span);
    let expected = crate::types::diagnostic_names::php_type_name(&plan.temp_type);
    let literal = |text: &str| Expr::new(ExprKind::StringLiteral(text.to_string()), span);
    let message = [
        literal("Cannot assign "),
        given,
        // A ref-bound local element names its variable, not a property.
        literal(if plan.place_label.starts_with('$') {
            " to reference held by "
        } else {
            " to reference held by property "
        }),
        literal(&plan.place_label),
        literal(" of type "),
        literal(&expected),
    ]
    .into_iter()
    .reduce(|left, right| {
        Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(left),
                op: crate::parser::ast::BinOp::Concat,
                right: Box::new(right),
            },
            span,
        )
    })
    .expect("the diagnostic always has a prefix and expected type");
    let exception = lower_expr(
        ctx,
        &Expr::new(
            ExprKind::NewObject {
                class_name: Name::unqualified("TypeError"),
                args: vec![message],
            },
            span,
        ),
    );
    // The throw unwinds the frame, which retires the reference cell; releasing the slot
    // here as well would race the unwind cleanup that already owns it.
    ctx.builder.terminate(Terminator::Throw {
        value: exception.value,
    });
}

/// Lowers a builtin call whose by-reference array argument is a non-local place.
///
/// Returns `None` — leaving the call to the ordinary lowering — unless the callee is a
/// registry builtin with a by-reference regular parameter and at least one such argument is a
/// statically array-typed property, static property, or container element. On a rewrite the
/// place is read into a hidden temporary, the call is re-lowered against that temporary, and
/// the temporary is written back to the place so the caller's storage observes the mutation.
pub(super) fn lower_builtin_ref_place_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let canonical = name.as_str();
    let prefer_extension = source_prefers_extension_builtin(canonical);
    if !prefer_extension
        && (ctx.functions.contains_key(canonical) || ctx.extern_functions.contains_key(canonical))
    {
        // User-defined and extern callees own a separate by-reference machine that already
        // rejects non-local arguments with a named diagnostic.
        return None;
    }
    let sig = call_signature(ctx, canonical, prefer_extension)?;
    let mb_variables = canonical.eq_ignore_ascii_case("mb_convert_variables");
    if !sig.ref_params.iter().any(|is_ref| *is_ref) {
        return None;
    }
    if let Some(result) = superglobal_alias::lower_superglobal_alias_ref_call(ctx, name, &sig, args, expr) {
        return Some(result);
    }
    if let Some(result) = array_push::lower_live_array_push_place(ctx, name, &sig, args, expr) {
        return Some(result);
    }
    if let Some(result) = live_property::lower_unshift_property_reference(ctx, name, &sig, args, expr) {
        return Some(result);
    }
    if args.iter().any(is_spread_arg) {
        // A spread cannot be split into per-parameter places here; PHP also rejects spreading
        // into a by-reference parameter, and the checker already reports that.
        return None;
    }
    if let Some(result) = lower_declared_array_usort_ref_place_call(
        ctx,
        name,
        canonical,
        &sig,
        args,
        expr,
    ) {
        return Some(result);
    }
    if let Some(result) =
        key_sort::lower_key_sort_ref_place_call(ctx, canonical, &sig, args, expr)
    {
        return Some(result);
    }
    let rewrite_indices: Vec<usize> = args
        .iter()
        .enumerate()
        .filter(|(index, arg)| {
            if mb_variables {
                let place = match &arg.kind {
                    ExprKind::NamedArg { name, value } if name == "var" || name == "vars" => value.as_ref(),
                    ExprKind::NamedArg { .. } => return false,
                    _ if *index >= 2 => arg,
                    _ => return false,
                };
                is_candidate_place_shape(place)
            } else {
                ref_param_binding(&sig, *index, arg).is_some_and(|(param_index, place)| {
                    is_array_place(ctx, place, &sig.params[param_index].1)
                })
            }
        })
        .map(|(index, _)| index)
        .collect();
    if rewrite_indices.is_empty() {
        return None;
    }
    let mut call_args: Vec<Expr> = args.to_vec();
    let mut plans: Vec<RefPlacePlan> = Vec::with_capacity(rewrite_indices.len());
    for index in rewrite_indices {
        let arg = &args[index];
        let place_arg = if mb_variables {
            match &arg.kind {
                ExprKind::NamedArg { value, .. } => value.as_ref(),
                _ => arg,
            }
        } else { ref_param_place(&sig, index, arg)? };
        let place = stabilize_place(ctx, place_arg);
        let read = lower_expr(ctx, &place);
        let value_type = normalize_value_php_type(ctx.builder.value_php_type(read.value));
        let temp = ctx.declare_synthetic_php_local(value_type.clone());
        ctx.store_local(&temp, read, value_type.clone(), Some(place_arg.span));
        let variable = Expr::new(ExprKind::Variable(temp.clone()), place_arg.span);
        call_args[index] = match &arg.kind {
            ExprKind::NamedArg { name, .. } => Expr::new(
                ExprKind::NamedArg {
                    name: name.clone(),
                    value: Box::new(variable),
                },
                arg.span,
            ),
            _ => variable,
        };
        plans.push(RefPlacePlan {
            index,
            place_label: property_place_label(ctx, place_arg),
            place,
            temp,
            temp_type: value_type,
            promoted: false,
            snapshot: None,
            unknown_receiver: false,
            binds_cell: false,
            magic_read: None,
        });
    }
    // Every rewritten argument now names a plain local (directly, or as the value of the named
    // argument it replaced), so the recursive call takes the ordinary by-reference path and
    // this rewrite cannot re-fire.
    debug_assert!(plans.iter().all(|plan| {
        let rewritten = &call_args[plan.index];
        let place = match &rewritten.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => rewritten,
        };
        matches!(place.kind, ExprKind::Variable(_))
    }));
    let result = lower_function_call(ctx, name, &call_args, expr);
    for plan in plans {
        let writeback = |ctx: &mut LoweringContext<'_, '_>| {
            let value = Expr::new(ExprKind::Variable(plan.temp.clone()), plan.place.span);
            write_place_back(ctx, &plan.place, &value);
        };
        if let Some(snapshot) = &plan.snapshot {
            // A second path (for example `$this->n = 7` inside the callee) may have changed
            // the property while the hidden reference temp was live. PHP's real reference
            // would keep that later write; only write the temp back when the property still
            // holds the value it had when the reference bound.
            let unchanged = Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(plan.place.clone()),
                    op: crate::parser::ast::BinOp::StrictEq,
                    right: Box::new(Expr::new(
                        ExprKind::Variable(snapshot.clone()),
                        plan.place.span,
                    )),
                },
                plan.place.span,
            );
            let condition = lower_expr(ctx, &unchanged).value;
            let write = ctx.builder.create_named_block("ref.writeback.unchanged", vec![]);
            let skip = ctx.builder.create_named_block("ref.writeback.changed", vec![]);
            let merge = ctx.builder.create_named_block("ref.writeback.merge", vec![]);
            ctx.builder.terminate(Terminator::CondBr {
                cond: condition,
                then_target: write,
                then_args: Vec::new(),
                else_target: skip,
                else_args: Vec::new(),
            });
            ctx.builder.position_at_end(write);
            writeback(ctx);
            release_plan_local(ctx, &plan.temp, &plan.temp_type, expr.span);
            release_plan_local(ctx, snapshot, &plan.temp_type, expr.span);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(skip);
            release_plan_local(ctx, &plan.temp, &plan.temp_type, expr.span);
            release_plan_local(ctx, snapshot, &plan.temp_type, expr.span);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(merge);
        } else {
            writeback(ctx);
            release_plan_local(ctx, &plan.temp, &plan.temp_type, expr.span);
        }
    }
    Some(result)
}

/// Releases one hidden reference/snapshot local after its write-back path is done.
fn release_plan_local(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    ty: &PhpType,
    span: crate::span::Span,
) {
    // The write-back retains into the place, so the temporary's own reference has to retire
    // here. Holding it to the end of the enclosing scope would keep the replaced value alive
    // past the statement that replaced it.
    let slot = ctx.declare_local(name, ty.clone());
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
}

/// Normalizes an unrestricted declared-array property before `usort()` mutates it.
///
/// Declared `array` storage is a boxed indexed-or-associative value, while the existing user-sort
/// runtime permutes one dense indexed layout. `array_values()` already owns the target-neutral
/// normalization needed by `usort`, whose PHP contract discards keys. The normalized value then
/// follows the ordinary hidden-local mutation and place writeback path.
fn lower_declared_array_usort_ref_place_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    canonical: &str,
    sig: &FunctionSig,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let definition = crate::builtins::registry::lookup(canonical)?;
    if !matches!(
        definition.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(
            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::Usort)
        )
    ) {
        return None;
    }
    let (index, original_arg, place_arg) = args
        .iter()
        .enumerate()
        .find_map(|(index, arg)| ref_param_place(sig, index, arg).map(|place| (index, arg, place)))?;
    if !is_candidate_place_shape(place_arg)
        || !static_place_type(ctx, place_arg)?.is_php_array()
    {
        return None;
    }

    let place = stabilize_place(ctx, place_arg);
    let source = lower_expr(ctx, &place);
    let normalized_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let normalized = super::emit_builtin_call_value(
        ctx,
        "array_values",
        vec![source.value],
        normalized_ty.clone(),
        place_arg.span,
        None,
    );
    let temp = ctx.declare_synthetic_php_local(normalized_ty.clone());
    ctx.store_local(&temp, normalized, normalized_ty, Some(place_arg.span));

    let variable = Expr::new(ExprKind::Variable(temp.clone()), place_arg.span);
    let mut call_args = args.to_vec();
    call_args[index] = match &original_arg.kind {
        ExprKind::NamedArg { name, .. } => Expr::new(
            ExprKind::NamedArg {
                name: name.clone(),
                value: Box::new(variable),
            },
            original_arg.span,
        ),
        _ => variable,
    };
    let result = lower_function_call(ctx, name, &call_args, expr);
    let value = Expr::new(ExprKind::Variable(temp), place.span);
    lower_non_local_assignment_write(ctx, &place, &value, place.span);
    Some(result)
}

/// Returns the argument expression bound to a by-reference parameter, or `None`.
///
/// A positional argument binds to the parameter at the same index; a named argument
/// (`sort(array: $obj->items)`) binds to the parameter its name selects, so both call forms
/// reach the same rewrite. Variadic tail positions are excluded because only the visible
/// regular parameters carry the registry's by-reference markers.
fn ref_param_binding<'a>(
    sig: &FunctionSig,
    index: usize,
    arg: &'a Expr,
) -> Option<(usize, &'a Expr)> {
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    let (param_index, place) = match &arg.kind {
        ExprKind::NamedArg { name, value } => (
            sig.params.iter().position(|(param, _)| param == name)?,
            value.as_ref(),
        ),
        _ => (index, arg),
    };
    if param_index >= regular_param_count {
        return None;
    }
    if !sig.ref_params.get(param_index).copied().unwrap_or(false) {
        return None;
    }
    Some((param_index, place))
}

/// Returns only the bound place for consumers that do not need parameter metadata.
fn ref_param_place<'a>(sig: &FunctionSig, index: usize, arg: &'a Expr) -> Option<&'a Expr> {
    ref_param_binding(sig, index, arg).map(|(_, place)| place)
}

/// Returns whether a by-reference argument is a non-local place holding array storage.
///
/// Plain locals are excluded because the existing lowering already writes the separated array
/// back to their frame slot. Scalar places are excluded so builtins that re-type their
/// by-reference argument keep their current lowering and diagnostics.
fn is_array_place(ctx: &LoweringContext<'_, '_>, arg: &Expr, param_type: &PhpType) -> bool {
    if super::call_arg_coercion::is_native_selection_reference_argument(ctx, arg) {
        return false;
    }
    if !is_candidate_place_shape(arg) {
        return false;
    }
    if static_place_type(ctx, arg).is_some_and(|php_type| {
        php_type.is_php_array() || matches!(
            php_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        )
    }) {
        return true;
    }
    stable_untyped_receiver_property(ctx, arg, param_type)
}

/// Accepts a direct stable property whose receiver type no longer names a single class.
///
/// A dynamic callable, or a `global` declaration anywhere in the program, widens the receiver
/// local to Mixed, and the property's storage shape stops being statically knowable. The read
/// then lowers to a Mixed value, so the hidden temporary is Mixed too and can represent an
/// array receiver as faithfully as a builtin that re-types a scalar argument — which is why the
/// param-type filter here only has to exclude parameters the temporary cannot carry. The
/// builtin's own by-reference contract performs the runtime value check. Restricting the
/// fallback to a local, `$this`, or an unclassifiable call-result receiver keeps the receiver
/// from being evaluated twice: a call result is lowered once into a hidden local by
/// `stabilize_place`, and the read and the write-back both address that local.
fn stable_untyped_receiver_property(
    ctx: &LoweringContext<'_, '_>,
    arg: &Expr,
    param_type: &PhpType,
) -> bool {
    if !param_type.is_php_array()
        && !matches!(
            param_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed
        )
    {
        return false;
    }
    let ExprKind::PropertyAccess { object, .. } = &arg.kind else {
        return false;
    };
    // A call result whose class the checker cannot name is retained once by `stabilize_place`
    // before the read, so its side effects run a single time and the write-back targets that
    // same object.
    if matches!(
        object.kind,
        ExprKind::FunctionCall { .. } | ExprKind::MethodCall { .. }
            | ExprKind::StaticMethodCall { .. } | ExprKind::ExprCall { .. }
            | ExprKind::ClosureCall { .. }
    ) {
        return place_object_class_name(ctx, object).is_none();
    }
    if !matches!(object.kind, ExprKind::Variable(_) | ExprKind::This) {
        return false;
    }
    matches!(
        static_place_type(ctx, object).map(|ty| ty.codegen_repr()),
        Some(PhpType::Mixed | PhpType::Union(_))
    )
}

/// Returns whether an argument has one of the place shapes this rewrite can read and write.
fn is_candidate_place_shape(arg: &Expr) -> bool {
    matches!(
        arg.kind,
        ExprKind::PropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
            | ExprKind::ArrayAccess { .. }
    )
}

/// Resolves the static PHP type of a place expression without emitting any IR.
///
/// Only the shapes this module can read and write back are resolved — locals, `$this`,
/// declared instance properties, declared static properties, and elements of those. Anything
/// else returns `None`, which keeps the call on its pre-existing lowering path.
pub(super) fn static_place_type(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> Option<PhpType> {
    match &expr.kind {
        ExprKind::Variable(name) => {
            if is_request_superglobal(ctx, name) {
                Some(crate::superglobals::superglobal_type())
            } else if ctx.has_local_slot(name) {
                Some(ctx.local_type(name))
            } else {
                None
            }
        }
        ExprKind::This => {
            if ctx.has_local_slot("this") {
                Some(ctx.local_type("this"))
            } else {
                None
            }
        }
        ExprKind::PropertyAccess { object, property } => {
            let class_name = place_object_class_name(ctx, object)?;
            let class_info = ctx.classes.get(class_name.as_str())?;
            if let Some((_, (_, property_ty))) = class_info.visible_property(property) {
                return Some(normalize_value_php_type(unboxed_object_slot(property_ty)));
            }
            // An undeclared property on a class that permits dynamic properties has no
            // static layout. Its live Mixed cell can still be read, mutated through a
            // hidden reference temporary, and assigned back.
            (class_info.has_property_hash_storage()
                || class_name.eq_ignore_ascii_case("stdClass"))
            .then_some(PhpType::Mixed)
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            // Class metadata retains the declared PHP array shape; the ordinary
            // value-result query has already collapsed that shape to Mixed.
            static_property_slot_type(ctx, receiver, property).map(|ty| unboxed_object_slot(&ty))
        }
        ExprKind::ArrayAccess { array, .. } => {
            match static_place_type(ctx, array)?.codegen_repr() {
                PhpType::Array(elem_ty) => Some(normalize_value_php_type(*elem_ty)),
                PhpType::AssocArray { value, .. } => Some(normalize_value_php_type(*value)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Returns true for `$global->property` whose global holds an object of a known class.
fn is_typed_global_receiver(ctx: &LoweringContext<'_, '_>, place: &Expr) -> bool {
    typed_global_receiver_class(ctx, place).is_some()
}

/// Returns the class the checker gave the global receiver of a `$global->property` place.
fn typed_global_receiver_class(ctx: &LoweringContext<'_, '_>, place: &Expr) -> Option<PhpType> {
    let ExprKind::PropertyAccess { object, property } = &place.kind else { return None; };
    let ExprKind::Variable(name) = &object.kind else { return None; };
    if !ctx.local_uses_global_storage(name) || ctx.local_type(name).codegen_repr() != PhpType::Mixed {
        return None;
    }
    let target = ctx.top_level_env.get(name).cloned()?;
    let PhpType::Object(class) = &target else { return None; };
    ctx.classes.get(class.trim_start_matches('\\'))?.visible_property(property)?;
    Some(target)
}

/// Evaluates what the arguments before `index` evaluate, when the rewrite is about to run code
/// for `index` ahead of the call or an earlier argument could assign what `index` reads: by-value
/// arguments go to hidden locals, and by-reference places keep the object and key they name now.
fn evaluate_earlier_arguments(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    call_args: &mut [Expr],
    index: usize,
) -> bool {
    let value_of = |arg: &Expr| match &arg.kind {
        ExprKind::NamedArg { value, .. } => value.as_ref().clone(),
        _ => arg.clone(),
    };
    let may_run_code = |arg: &Expr| {
        !matches!(
            value_of(arg).kind,
            ExprKind::Variable(_)
                | ExprKind::IntLiteral(_)
                | ExprKind::FloatLiteral(_)
                | ExprKind::StringLiteral(_)
                | ExprKind::BoolLiteral(_)
                | ExprKind::Null
        )
    };
    if !call_args[..index].iter().any(may_run_code) && !place_runs_code(&value_of(&call_args[index])) {
        return false;
    }
    let mut changed = false;
    for earlier in 0..index {
        let arg = call_args[earlier].clone();
        // A spread cannot be split here.
        if matches!(arg.kind, ExprKind::Spread(_)) {
            continue;
        }
        let variadic_reference = earlier >= crate::types::call_args::regular_param_count(sig)
            && crate::types::signatures::variadic_param_index(sig)
                .and_then(|variadic| sig.ref_params.get(variadic))
                .copied()
                .unwrap_or(false);
        // By-reference arguments stay places, on the receiver and key they have at this point.
        if ref_param_binding(sig, earlier, &arg).is_some() || variadic_reference {
            let place = value_of(&arg);
            let stable = match &place.kind {
                ExprKind::PropertyAccess { .. } => stabilize_property_receiver_place(ctx, &place),
                ExprKind::ArrayAccess { .. } => stabilize_place(ctx, &place),
                _ => continue,
            };
            call_args[earlier] = renamed_argument(&arg, stable);
            changed = true;
            continue;
        }
        let value = value_of(&arg);
        let lowered = lower_expr(ctx, &value);
        // The store takes its own owner of the value and retires a temporary one.
        let ty = ctx.builder.value_php_type(lowered.value);
        let temp = ctx.declare_synthetic_php_local(ty.clone());
        ctx.store_local(&temp, lowered, ty, Some(value.span));
        call_args[earlier] = renamed_argument(&arg, Expr::new(ExprKind::Variable(temp), value.span));
        changed = true;
    }
    changed
}

/// Returns true when resolving a place calls code: its receiver or key is not already a value.
fn place_runs_code(place: &Expr) -> bool {
    let settled = |expr: &Expr| {
        matches!(
            expr.kind,
            ExprKind::Variable(_)
                | ExprKind::This
                | ExprKind::IntLiteral(_)
                | ExprKind::StringLiteral(_)
        )
    };
    match &place.kind {
        ExprKind::PropertyAccess { object, .. } => !settled(object),
        ExprKind::ArrayAccess { array, index } => {
            !settled(index) || (!settled(array) && place_runs_code(array))
        }
        _ => false,
    }
}

/// Rebinds `$global->property` to a typed local holding the same object.
///
/// Program globals are stored as boxed cells, which hides the class that fixes the
/// property's layout. The class the checker gave the global is checked at runtime.
fn typed_global_receiver_place(ctx: &mut LoweringContext<'_, '_>, place: &Expr) -> Option<Expr> {
    let target = typed_global_receiver_class(ctx, place)?;
    let ExprKind::PropertyAccess { object, property } = &place.kind else { return None; };
    let ExprKind::Variable(name) = &object.kind else { return None; };
    let value = lower_expr(ctx, object);
    // The global read lends its box; the check below releases the reference it is given.
    let value = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(object.span));
    let value = crate::ir_lower::object_boundaries::coerce_reference_store(
        ctx, name, value, &target, Some(object.span),
    );
    let temp = ctx.declare_synthetic_php_local(target.clone());
    ctx.store_local(&temp, value, target, Some(object.span));
    Some(Expr::new(
        ExprKind::PropertyAccess {
            object: Box::new(Expr::new(ExprKind::Variable(temp), object.span)),
            property: property.clone(),
        },
        place.span,
    ))
}

/// Returns the type a static property's slot is stored as.
fn static_property_slot_type(
    ctx: &LoweringContext<'_, '_>, receiver: &crate::parser::ast::StaticReceiver, property: &str,
) -> Option<PhpType> {
    let class_name = super::static_receiver_class_name(ctx, receiver)?;
    ctx.classes.get(class_name.as_str())?.static_properties.iter()
        .find(|(name, _)| name == property)
        .map(|(_, ty)| ty.clone())
}

/// Returns the PHP type of a slot, undoing the one-member union that stores an object boxed:
/// a call that copies the property moves the object, not the box.
fn unboxed_object_slot(ty: &PhpType) -> PhpType {
    match ty {
        PhpType::Union(members) if matches!(members.as_slice(), [PhpType::Object(_)]) => {
            members[0].clone()
        }
        _ => ty.clone(),
    }
}

/// Resolves the class a property receiver refers to, for property-type lookup.
///
/// Returns `None` for a receiver whose static type is not a single known class — `Mixed`,
/// a union, or an unresolved local — so the caller leaves the argument on its existing path.
fn place_object_class_name(ctx: &LoweringContext<'_, '_>, object: &Expr) -> Option<String> {
    if let Some(PhpType::Object(class_name)) =
        static_place_type(ctx, object).map(|ty| ty.codegen_repr())
    {
        return Some(class_name.trim_start_matches('\\').to_string());
    }
    super::instance_callable_object_class(ctx, object)
}

/// Rebuilds a place expression so it can be evaluated twice — once to read, once to write.
///
/// Non-trivial container indexes are evaluated once into synthetic locals. A property receiver
/// reached through another place is likewise retained in a synthetic local before the initial
/// read: the builtin may replace that containing place while it runs, and the write-back must
/// still target the object selected when PHP resolved the by-reference argument. Reusing that
/// borrowed local also avoids leaking the owned object returned by a second container read.
///
/// Infallible by construction: the caller only reaches this for an argument
/// `static_place_type` already resolved, and that resolver matches exactly the variants below.
/// An unmatched shape is returned unchanged, which is the conservative identity — it cannot be
/// reached without emitting IR for a place this module then refuses to write back.
pub(super) fn stabilize_place(ctx: &mut LoweringContext<'_, '_>, place: &Expr) -> Expr {
    match &place.kind {
        ExprKind::PropertyAccess { object, property } => {
            let object = stabilize_place(ctx, object);
            let object = if matches!(&object.kind, ExprKind::Variable(_) | ExprKind::This) {
                object
            } else {
                let value = lower_expr(ctx, &object);
                let value_type =
                    normalize_value_php_type(ctx.builder.value_php_type(value.value));
                let temp = ctx.declare_synthetic_php_local(value_type.clone());
                ctx.store_local(&temp, value, value_type, Some(object.span));
                Expr::new(ExprKind::Variable(temp), object.span)
            };
            Expr::new(
                ExprKind::PropertyAccess {
                    object: Box::new(object),
                    property: property.clone(),
                },
                place.span,
            )
        }
        ExprKind::ArrayAccess { array, index } => {
            let array = stabilize_place(ctx, array);
            let index = stabilize_index(ctx, index);
            Expr::new(
                ExprKind::ArrayAccess {
                    array: Box::new(array),
                    index: Box::new(index),
                },
                place.span,
            )
        }
        _ => place.clone(),
    }
}

/// Stabilizes a property place for a by-reference argument.
///
/// A variable receiver can be reassigned by a later argument (`f($box->p, $box = $other)`),
/// but PHP binds the property of the object that was there when the first argument was
/// evaluated. Capture that object in a hidden local so the deferred guard and the write-back
/// keep addressing it instead of the replacement.
pub(super) fn stabilize_property_receiver_place(
    ctx: &mut LoweringContext<'_, '_>,
    place: &Expr,
) -> Expr {
    let place = stabilize_place(ctx, place);
    let ExprKind::PropertyAccess { object, property } = &place.kind else {
        return place;
    };
    if !matches!(object.kind, ExprKind::Variable(_)) {
        return place;
    }
    let value = lower_expr(ctx, object);
    let value_type = ctx.builder.value_php_type(value.value);
    let temp = ctx.declare_synthetic_php_local(value_type.clone());
    ctx.store_local(&temp, value, value_type, Some(object.span));
    Expr::new(
        ExprKind::PropertyAccess {
            object: Box::new(Expr::new(ExprKind::Variable(temp), object.span)),
            property: property.clone(),
        },
        place.span,
    )
}

/// Evaluates a container index once when re-evaluating it could repeat a side effect.
///
/// Literals and already-stored locals are re-read directly; anything else is lowered into a
/// synthetic local whose variable reference replaces the original index expression, so
/// `sort($m[next_index()])` calls `next_index()` exactly once like PHP.
fn stabilize_index(ctx: &mut LoweringContext<'_, '_>, index: &Expr) -> Expr {
    if matches!(
        index.kind,
        ExprKind::Variable(_)
            | ExprKind::This
            | ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::StringLiteral(_)
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
    ) {
        return index.clone();
    }
    let value = lower_expr(ctx, index);
    let value_type = normalize_value_php_type(ctx.builder.value_php_type(value.value));
    let temp = ctx.declare_synthetic_php_local(value_type.clone());
    ctx.store_local(&temp, value, value_type, Some(index.span));
    Expr::new(ExprKind::Variable(temp), index.span)
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit coverage for the by-reference place rewrite's argument classification.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - These assertions are pure predicates over AST shapes; the end-to-end behavior is
    //!   covered by `tests/codegen/arrays/` and `tests/codegen/objects/property_access/`.

    use super::*;
    use crate::parser::ast::StaticReceiver;
    use crate::span::Span;

    /// A plain local argument is never treated as a rewritable place: the backend's
    /// local-slot write-back already stores the separated array back for it.
    #[test]
    fn plain_local_is_not_a_candidate_place_shape() {
        let local = Expr::new(ExprKind::Variable("a".to_string()), Span::dummy());
        assert!(!is_candidate_place_shape(&local));
    }

    /// Property, static-property, and element arguments are the shapes the rewrite considers.
    #[test]
    fn property_and_element_shapes_are_candidate_places() {
        let span = Span::dummy();
        let object = Expr::new(ExprKind::Variable("o".to_string()), span);
        let property = Expr::new(
            ExprKind::PropertyAccess {
                object: Box::new(object.clone()),
                property: "items".to_string(),
            },
            span,
        );
        let static_property = Expr::new(
            ExprKind::StaticPropertyAccess {
                receiver: StaticReceiver::Self_,
                property: "items".to_string(),
            },
            span,
        );
        let element = Expr::new(
            ExprKind::ArrayAccess {
                array: Box::new(object),
                index: Box::new(Expr::new(ExprKind::IntLiteral(0), span)),
            },
            span,
        );
        assert!(is_candidate_place_shape(&property));
        assert!(is_candidate_place_shape(&static_property));
        assert!(is_candidate_place_shape(&element));
    }
}
