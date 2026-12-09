//! Purpose:
//! Models optimizer side effects for calls behavior.
//! Feeds purity, callable alias, builtin, and call-effect decisions into pruning and dead-code elimination.
//!
//! Called from:
//! - `crate::optimize::effects`
//!
//! Key details:
//! - Effect summaries must account for globals, heap/runtime state, output, throws, and by-reference mutation.

use super::*;
use crate::types::PhpType;

/// Looks up the effect for a named function call.
///
/// Uses thread-local `ACTIVE_FUNCTION_EFFECTS` for user-defined functions. Falls back to
/// Registry builtins consume their shared descriptor; unknown calls remain conservative.
pub(in crate::optimize) fn function_call_effect(name: &str, args: &[Expr]) -> Effect {
    let effect = with_active_function_effects(|effects| effects.and_then(|effects|
        effects.get(name).copied()))
    .unwrap_or_else(|| {
        if let Some(def) = crate::builtins::registry::lookup(name) {
            let arg_types = semantic_optimizer_arg_types(def, args);
            let input = crate::builtins::semantics::BuiltinSemanticInput {
                name: def.name,
                args,
                arg_types: &arg_types,
                span: crate::span::Span::dummy(),
            };
            let effects = crate::builtins::semantics::resolve_builtin_effects(def, &input);
            if let Some((callback_indices, intrinsic_effects)) = builtin_callback_effects(def) {
                // A set operation with a value and a key comparator runs both.
                let callback_effect = callback_indices
                    .into_iter()
                    .map(|callback_index| {
                        args.get(callback_index)
                            .map(|callback| {
                                // The builtin binds each runtime value through the callable
                                // invoker's scalar checks, exactly as a call through a
                                // callable value does.
                                expr_call_effect(callback)
                                    .combine(super::callable_value_binding_effect(callback, args))
                            })
                            .unwrap_or_else(conservative_call_effect)
                    })
                    .fold(Effect::PURE, |effect, callback| effect.combine(callback));
                let mut intrinsic = Effect::from_eir(intrinsic_effects);
                // `array_map()` throws only when a source array arrives boxed (`mixed`/union)
                // and the lowering's array guard rejects it. Literal sources cannot reach that
                // arm, so keep the throw bit only when a source is not statically an array.
                if def.name.eq_ignore_ascii_case("array_map")
                    && args.get(1).is_some_and(|arg| {
                        matches!(arg.kind, ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_))
                    })
                    && args.iter().skip(2).all(|arg| {
                        matches!(arg.kind, ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_))
                    })
                {
                    intrinsic = intrinsic.without_may_throw();
                }
                return intrinsic.combine(callback_effect);
            }
            Effect::from_eir(effects)
        } else {
            conservative_call_effect()
        }
    });
    if builtin_string_param_may_reject(name, args) {
        // php raises `TypeError` when the call RUNS (an array, or an object without
        // `__toString`, at a `string` parameter); the call is never a droppable pure read.
        return effect.with_may_throw();
    }
    if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        // Unpacking can fail before even a pure builtin executes. Its arity guard
        // must remain observable when the caller discards the builtin result.
        effect.with_may_throw()
    } else {
        effect
    }
}

/// Returns whether binding a builtin's runtime values to the callback's parameters can throw.
///
/// The builtin passes container elements whose types are only known at run time, so a declared
/// non-nullable `int`/`float`/`string`/`bool` parameter can reject one with `TypeError` even
/// when the callback body is pure. Only a closure literal's parameters are visible here; a
/// builtin's first-class callable is never checked, and any other callback (a user function's
/// first-class callable, an alias) is assumed to declare one.
pub(super) fn callback_binding_may_throw(callback: &Expr) -> bool {
    let params = match &callback.kind {
        ExprKind::Closure { params, .. } => params,
        // A builtin bound as a callback keeps its own argument rules: the runtime check only
        // covers user callables (a user function cannot reuse a builtin's name).
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            return crate::builtins::registry::lookup(name.as_str()).is_none();
        }
        _ => return true,
    };
    params.iter().any(|(_, hint, default, by_ref)| {
        !*by_ref
            && matches!(hint, Some(TypeExpr::Int | TypeExpr::Float | TypeExpr::Str | TypeExpr::Bool))
            && !matches!(default, Some(Expr { kind: ExprKind::Null, .. }))
    })
}

/// Returns the callback operands and callback-free intrinsic effects for a typed runtime builtin.
fn builtin_callback_effects(
    def: &crate::builtins::registry::BuiltinDef,
) -> Option<(Vec<usize>, crate::ir::Effects)> {
    let crate::builtins::semantics::BuiltinLowering::Runtime(
        crate::ir::RuntimeCallTarget::Function(target),
    ) = def.spec.semantics.lowering
    else {
        return None;
    };
    let indices: Vec<usize> = target.string_callback_operand_indices().collect();
    (!indices.is_empty()).then(|| (indices, target.intrinsic_effects()))
}

/// Returns the full conservative barrier used for an unresolved callable target.
fn conservative_call_effect() -> Effect {
    Effect::PURE
        .with_side_effects()
        .with_may_throw()
        .with_writes_globals()
}

/// Derives safe semantic argument types from literals or the checked registry signature.
fn semantic_optimizer_arg_types(
    def: &crate::builtins::registry::BuiltinDef,
    args: &[Expr],
) -> Vec<PhpType> {
    if args.is_empty() {
        return def.params.iter().map(|(_, ty)| ty.clone()).collect();
    }
    args.iter()
        .enumerate()
        .map(|(index, arg)| match &arg.kind {
            ExprKind::StringLiteral(_) => PhpType::Str,
            ExprKind::IntLiteral(_) => PhpType::Int,
            ExprKind::FloatLiteral(_) => PhpType::Float,
            ExprKind::BoolLiteral(_) => PhpType::Bool,
            ExprKind::Null => PhpType::Void,
            ExprKind::ArrayLiteral(_) => PhpType::Array(Box::new(PhpType::Mixed)),
            ExprKind::ArrayLiteralAssoc(_) => PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Mixed),
            },
            ExprKind::NewObject { class_name, .. } => {
                PhpType::Object(class_name.as_str().to_string())
            }
            // A runtime conversion descriptor consumes the original PHP value, so a
            // checked parameter type cannot describe a non-literal source expression.
            _ if matches!(def.spec.semantics.argument_lowering,
                crate::builtins::semantics::BuiltinArgumentLowering::PreserveUncoerced) => PhpType::Mixed,
            _ => def
                .params
                .get(index)
                .map(|(_, ty)| ty.clone())
                .or_else(|| {
                    def.variadic
                        .as_ref()
                        .and_then(|_| def.params.last().map(|(_, ty)| ty.clone()))
                })
                .unwrap_or(PhpType::Mixed),
        })
        .collect()
}

/// Computes a closure body's effect with its own reference parameters and captures in scope.
fn closure_body_call_effect(callee: &Expr) -> Option<Effect> {
    let ExprKind::Closure { params, return_type, body, variadic, variadic_by_ref,
        captures, capture_refs, by_ref_return, .. } = &callee.kind else { return None; };
    let mut references = reference_parameter_names(params, variadic.as_deref(), *variadic_by_ref);
    references.extend(capture_refs.iter().cloned());
    let values = closure_value_binding_names(params, captures, capture_refs,
        variadic.as_deref(), *variadic_by_ref);
    let facts = ReturnBoundaryFacts::new(return_type.as_ref(),
        params.iter().map(|(name, hint, ..)| (name.as_str(), hint.as_ref())), body);
    Some(with_return_boundary_facts(Some(&facts), || with_reference_value_scope(values, ||
        with_reference_parameter_scope(*by_ref_return, references, || block_effect(body)))))
}

/// Computes the effect for an expression that may be called at runtime.
///
/// Dispatches based on expression variant:
/// - `FirstClassCallable` → delegates to `callable_target_call_effect`
/// - `Closure` → delegates to `closure_body_call_effect`
/// - All other expressions → conservatively returns an observable, throwing call barrier
pub(in crate::optimize) fn expr_call_effect(callee: &Expr) -> Effect {
    if let Some(effect) = closure_body_call_effect(callee) { return effect; }
    match &callee.kind {
        ExprKind::FirstClassCallable(target) => callable_target_call_effect(target),
        ExprKind::Variable(name) => callable_alias_effect(name),
        _ => conservative_call_effect(),
    }
}

/// Looks up the effect for a callable alias (e.g. `$f = foo;`).
///
/// Uses thread-local `ACTIVE_CALLABLE_ALIAS_EFFECTS`. Unknown aliases default to `Effect::PURE`
/// with side effects and may-throw.
pub(in crate::optimize) fn callable_alias_effect(name: &str) -> Effect {
    ACTIVE_CALLABLE_ALIAS_EFFECTS.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|effects| effects.get(name).copied())
    })
    .unwrap_or_else(conservative_call_effect)
}

/// Computes the effect for a callable target resolved at compile time.
///
/// Variant-specific dispatch:
/// - `Function(name)` → delegates to `function_call_effect`
/// - `StaticMethod { receiver, method }` → delegates to `static_method_call_effect`
/// - `Method { object, method }` → combines `expr_effect(object)` with `instance_method_call_effect`
pub(super) fn callable_target_call_effect(target: &CallableTarget) -> Effect {
    match target {
        CallableTarget::Function(name) => function_call_effect(name.as_str(), &[]),
        CallableTarget::StaticMethod { receiver, method } => static_method_call_effect(receiver, method),
        CallableTarget::Method { object, method } => {
            expr_effect(object).combine(instance_method_call_effect(object, method))
        }
    }
}

/// Returns the effect for a closure alias expression, if the expression is a closure.
///
/// Shares the same lexical reference scope as direct closure-call summaries.
pub(super) fn closure_alias_effect(expr: &Expr) -> Option<Effect> {
    closure_body_call_effect(expr)
}

/// Merges a collection of optional call effects into a single optional effect.
///
/// Returns `Some(first)` only when every non-None effect in the iterator equals `first`.
/// Returns `None` if effects differ or if the iterator is empty or contains no `Some` values.
pub(super) fn merge_callable_value_effects(
    effects: impl IntoIterator<Item = Option<Effect>>,
) -> Option<Effect> {
    let mut effects = effects.into_iter();
    let first = effects.next().flatten()?;
    if effects.all(|effect| effect == Some(first)) {
        Some(first)
    } else {
        None
    }
}

/// Looks up the effect for a static method call.
///
/// Resolves the receiver to a class name via `resolve_static_receiver_class`. If resolution
/// fails, returns `Effect::PURE` with side effects and may-throw. Otherwise looks up the effect
/// from thread-local `ACTIVE_STATIC_METHOD_EFFECTS`, falling back to the same conservative default.
pub(in crate::optimize) fn static_method_call_effect(
    receiver: &crate::parser::ast::StaticReceiver,
    method_name: &str,
) -> Effect {
    let Some(class_name) = resolve_static_receiver_class(receiver) else {
        return Effect::PURE.with_side_effects().with_may_throw().with_writes_globals();
    };

    with_active_static_method_effects(|effects| {
        effects.and_then(|effects| effects.get(&method_effect_key(&class_name, method_name)).copied())
    })
    .unwrap_or_else(|| Effect::PURE.with_side_effects().with_may_throw().with_writes_globals())
}

/// Resolves the effect of an instance call when the receiver's runtime class set is closed.
///
/// `$this` includes every concrete declared subclass unless the class/method is final or private.
/// `new Class`, `new self`, and `new parent` have an exact runtime class; `new static` includes
/// subclasses. Unknown receiver expressions remain conservative.
pub(in crate::optimize) fn instance_method_call_effect(
    object: &Expr,
    method_name: &str,
) -> Effect {
    let Some(receiver) = resolve_instance_receiver(object, method_name) else {
        return conservative_call_effect();
    };
    let Some(targets) = instance_dispatch_targets(&receiver, method_name) else {
        return conservative_call_effect();
    };

    with_active_instance_method_effects(|effects| {
        let Some(effects) = effects else {
            return conservative_call_effect();
        };
        targets
            .iter()
            .try_fold(Effect::PURE, |combined, target| {
                effects.get(target).copied().map(|effect| combined.combine(effect))
            })
            .unwrap_or_else(conservative_call_effect)
    })
}

/// Resolves a return representation only when every no-interpreter dispatch target agrees.
pub(in crate::optimize) fn instance_method_result_type(
    object: &Expr, method_name: &str,
) -> Option<crate::types::PhpType> {
    let receiver = resolve_instance_receiver(object, method_name)?;
    let targets = instance_dispatch_targets(&receiver, method_name)?;
    with_active_function_effects(|functions| {
        let functions = functions?;
        let mut results = targets.iter().map(|key| functions.method_result_type(key));
        let first = results.next()??;
        results.all(|result| result.as_ref() == Some(&first)).then_some(first)
    })
}

/// Reads the declared result of a statically resolved method without assuming dynamic dispatch.
pub(in crate::optimize) fn static_method_result_type(
    receiver: &crate::parser::ast::StaticReceiver, method_name: &str,
) -> Option<crate::types::PhpType> {
    let class = resolve_static_receiver_class(receiver)?;
    with_active_function_effects(|functions|
        functions?.method_result_type(&method_effect_key(&class, method_name)))
}

/// Resolves a named instance-property read for syntactically bounded receiver classes.
///
/// Untyped declared slots are non-throwing reads. Typed slots may raise the catchable
/// uninitialized-property `Error`; property hooks and `__get` inherit their method summaries.
/// Unknown layouts remain conservative; a proven missing slot keeps only its warning effect.
pub(in crate::optimize) fn instance_property_read_effect(
    object: &Expr,
    property_name: &str,
) -> Effect {
    let Some(receiver) = resolve_property_receiver(object) else {
        return conservative_call_effect();
    };
    let Some(runtime_classes) = property_receiver_runtime_classes(&receiver) else {
        return conservative_call_effect();
    };

    let property_key = property_name.to_string();
    let mut effect = Effect::PURE;
    let mut hooked = false;
    let mut needs_magic_get = false;
    let mut warns_missing = false;
    let resolved = with_active_instance_dispatch_metadata(|metadata| {
        let metadata = metadata?;
        for runtime_class in &runtime_classes {
            if !class_hierarchy_is_complete(metadata, runtime_class) {
                return None;
            }
            match resolve_instance_property(metadata, runtime_class, &property_key) {
                Some(property) => {
                    if !member_visibility_is_accessible(
                        metadata,
                        &property.declaring_class,
                        &property.visibility,
                    ) {
                        return None;
                    }
                    hooked |= property.hooked;
                    if property.typed && !property.hooked {
                        effect = effect.with_may_throw();
                    }
                }
                None if class_has_magic_get(metadata, runtime_class) => {
                    needs_magic_get = true;
                }
                None => warns_missing = true,
            }
        }
        Some(())
    });
    if resolved.is_none() {
        return conservative_call_effect();
    }
    if hooked {
        effect = effect.combine(instance_method_call_effect(
            object,
            &format!("__propget_{property_name}"),
        ));
    }
    if needs_magic_get {
        effect = effect.combine(instance_method_call_effect(object, "__get"));
    }
    if warns_missing {
        effect = effect.with_side_effects().with_may_throw().with_writes_globals();
    }
    effect
}

/// One statically-bounded receiver class set for instance effect dispatch.
struct InstanceEffectReceiver {
    class_name: String,
    exact: bool,
}

/// Resolves receiver forms for property lookup without applying method-finality rules.
fn resolve_property_receiver(object: &Expr) -> Option<InstanceEffectReceiver> {
    match &object.kind {
        ExprKind::This => {
            let class_name = ACTIVE_CLASS_EFFECT_CONTEXT
                .with(|slot| slot.borrow().as_ref().map(|context| context.class_name.clone()))?;
            let exact = with_active_instance_dispatch_metadata(|metadata| {
                metadata
                    .and_then(|metadata| metadata.classes.get(&class_name))
                    .is_some_and(|class| class.is_final)
            });
            Some(InstanceEffectReceiver { class_name, exact })
        }
        ExprKind::NewObject { class_name, .. } => Some(InstanceEffectReceiver {
            class_name: class_name.as_str().to_string(),
            exact: true,
        }),
        ExprKind::NewScopedObject { receiver, .. } => {
            let context = ACTIVE_CLASS_EFFECT_CONTEXT.with(|slot| slot.borrow().clone())?;
            // A receiver written `Box<int>::of()` names `Box` until instantiation renames
            // it, and this pass can run on a generic function's template body — which is
            // walked and then stripped, never instantiated.
            let receiver = &receiver.written_class_receiver();
            match receiver {
                // A generic receiver is instantiated into an ordinary named one before type checking;
                // a template has no class to reach through.
                crate::parser::ast::StaticReceiver::Generic(_) => unreachable!(
                    "StaticReceiver::Generic must be instantiated by generics::classes"
                ),
                crate::parser::ast::StaticReceiver::Self_ => Some(InstanceEffectReceiver {
                    class_name: context.class_name,
                    exact: true,
                }),
                crate::parser::ast::StaticReceiver::Parent => Some(InstanceEffectReceiver {
                    class_name: context.parent_name?,
                    exact: true,
                }),
                crate::parser::ast::StaticReceiver::Static => Some(InstanceEffectReceiver {
                    class_name: context.class_name,
                    exact: false,
                }),
                crate::parser::ast::StaticReceiver::Named(name) => Some(InstanceEffectReceiver {
                    class_name: name.as_str().to_string(),
                    exact: true,
                }),
                crate::parser::ast::StaticReceiver::Dynamic(_) => None,
            }
        }
        _ => None,
    }
}

/// Returns all concrete runtime classes represented by one property receiver.
fn property_receiver_runtime_classes(
    receiver: &InstanceEffectReceiver,
) -> Option<Vec<String>> {
    with_active_instance_dispatch_metadata(|metadata| {
        let metadata = metadata?;
        if receiver.exact {
            return metadata
                .classes
                .contains_key(&receiver.class_name)
                .then(|| vec![receiver.class_name.clone()]);
        }
        if metadata.has_dynamic_class_barrier {
            return None;
        }
        let classes = metadata
            .classes
            .iter()
            .filter(|(_, class)| !class.is_abstract)
            .filter_map(|(candidate, _)| {
                class_is_same_or_subclass(metadata, candidate, &receiver.class_name)
                    .then_some(candidate.clone())
            })
            .collect::<Vec<_>>();
        (!classes.is_empty()).then_some(classes)
    })
}

/// Resolves the visible property declaration through one runtime class's parent chain.
fn resolve_instance_property(
    metadata: &InstanceDispatchMetadata,
    runtime_class: &str,
    property_name: &str,
) -> Option<PropertyReadMetadata> {
    let mut current = Some(runtime_class);
    while let Some(class_name) = current {
        let class = metadata.classes.get(class_name)?;
        if let Some(property) = class.properties.get(property_name) {
            return Some(property.clone());
        }
        current = class.parent_name.as_deref();
    }
    None
}

/// Returns whether a runtime class inherits a concrete `__get` implementation.
fn class_has_magic_get(metadata: &InstanceDispatchMetadata, runtime_class: &str) -> bool {
    let mut current = Some(runtime_class);
    while let Some(class_name) = current {
        let Some(class) = metadata.classes.get(class_name) else {
            return false;
        };
        if class.has_magic_get {
            return true;
        }
        current = class.parent_name.as_deref();
    }
    false
}

/// Returns whether every parent/member source is locally known, rejecting unresolved trait use.
fn class_hierarchy_is_complete(
    metadata: &InstanceDispatchMetadata,
    runtime_class: &str,
) -> bool {
    let mut current = Some(runtime_class);
    while let Some(class_name) = current {
        let Some(class) = metadata.classes.get(class_name) else {
            return false;
        };
        if class.has_trait_uses {
            return false;
        }
        current = class.parent_name.as_deref();
    }
    true
}

/// Resolves syntactic receiver forms whose runtime class set is known without checker state.
fn resolve_instance_receiver(
    object: &Expr,
    method_name: &str,
) -> Option<InstanceEffectReceiver> {
    match &object.kind {
        ExprKind::This => {
            let class_name = ACTIVE_CLASS_EFFECT_CONTEXT
                .with(|slot| slot.borrow().as_ref().map(|context| context.class_name.clone()))?;
            let exact = instance_member_is_statically_bound(&class_name, method_name);
            Some(InstanceEffectReceiver { class_name, exact })
        }
        ExprKind::NewObject { class_name, .. } => Some(InstanceEffectReceiver {
            class_name: class_name.as_str().to_string(),
            exact: true,
        }),
        ExprKind::NewScopedObject { receiver, .. } => {
            let context = ACTIVE_CLASS_EFFECT_CONTEXT.with(|slot| slot.borrow().clone())?;
            // A receiver written `Box<int>::of()` names `Box` until instantiation renames
            // it, and this pass can run on a generic function's template body — which is
            // walked and then stripped, never instantiated.
            let receiver = &receiver.written_class_receiver();
            match receiver {
                // A generic receiver is instantiated into an ordinary named one before type checking;
                // a template has no class to reach through.
                crate::parser::ast::StaticReceiver::Generic(_) => unreachable!(
                    "StaticReceiver::Generic must be instantiated by generics::classes"
                ),
                crate::parser::ast::StaticReceiver::Self_ => Some(InstanceEffectReceiver {
                    class_name: context.class_name,
                    exact: true,
                }),
                crate::parser::ast::StaticReceiver::Parent => Some(InstanceEffectReceiver {
                    class_name: context.parent_name?,
                    exact: true,
                }),
                crate::parser::ast::StaticReceiver::Static => Some(InstanceEffectReceiver {
                    exact: instance_member_is_statically_bound(&context.class_name, method_name),
                    class_name: context.class_name,
                }),
                crate::parser::ast::StaticReceiver::Named(name) => Some(InstanceEffectReceiver {
                    class_name: name.as_str().to_string(),
                    exact: true,
                }),
                crate::parser::ast::StaticReceiver::Dynamic(_) => None,
            }
        }
        _ => None,
    }
}

/// Returns whether class/method modifiers make `$this` or `new static` dispatch exact.
fn instance_member_is_statically_bound(class_name: &str, method_name: &str) -> bool {
    let method_key = php_symbol_key(method_name);
    with_active_instance_dispatch_metadata(|metadata| {
        let Some(metadata) = metadata else {
            return false;
        };
        let Some(class) = metadata.classes.get(class_name) else {
            return false;
        };
        class.is_final
            || class.private_methods.contains(&method_key)
            || class.final_methods.contains(&method_key)
    })
}

/// Expands one receiver class to the concrete method implementations reachable at runtime.
fn instance_dispatch_targets(
    receiver: &InstanceEffectReceiver,
    method_name: &str,
) -> Option<Vec<String>> {
    let method_key = php_symbol_key(method_name);
    with_active_instance_dispatch_metadata(|metadata| {
        let metadata = metadata?;
        if !receiver.exact && metadata.has_dynamic_class_barrier {
            return None;
        }
        let runtime_classes = if receiver.exact {
            vec![receiver.class_name.clone()]
        } else {
            metadata
                .classes
                .iter()
                .filter(|(_, class)| !class.is_abstract)
                .filter_map(|(candidate, _)| {
                    class_is_same_or_subclass(metadata, candidate, &receiver.class_name)
                        .then_some(candidate.clone())
                })
                .collect()
        };
        if runtime_classes.is_empty() {
            return None;
        }

        let mut targets = Vec::new();
        for runtime_class in runtime_classes {
            if !class_hierarchy_is_complete(metadata, &runtime_class) {
                return None;
            }
            let implementation =
                resolve_instance_method_implementation(metadata, &runtime_class, &method_key)?;
            if !instance_method_target_is_accessible(metadata, &implementation) {
                return None;
            }
            if !targets.contains(&implementation) {
                targets.push(implementation);
            }
        }
        Some(targets)
    })
}

/// Checks PHP instance-method visibility from the active lexical class scope.
fn instance_method_target_is_accessible(
    metadata: &InstanceDispatchMetadata,
    target: &str,
) -> bool {
    let Some((declaring_class, method_key)) = target.rsplit_once("::") else {
        return false;
    };
    let Some(visibility) = metadata
        .classes
        .get(declaring_class)
        .and_then(|class| class.method_visibilities.get(method_key))
    else {
        return false;
    };
    member_visibility_is_accessible(metadata, declaring_class, visibility)
}

/// Checks PHP member visibility from the active lexical class scope.
fn member_visibility_is_accessible(
    metadata: &InstanceDispatchMetadata,
    declaring_class: &str,
    visibility: &crate::parser::ast::Visibility,
) -> bool {
    match visibility {
        crate::parser::ast::Visibility::Public => true,
        crate::parser::ast::Visibility::Private => ACTIVE_CLASS_EFFECT_CONTEXT.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|context| context.class_name == declaring_class)
        }),
        crate::parser::ast::Visibility::Protected => ACTIVE_CLASS_EFFECT_CONTEXT.with(|slot| {
            slot.borrow().as_ref().is_some_and(|context| {
                class_is_same_or_subclass(metadata, &context.class_name, declaring_class)
                    || class_is_same_or_subclass(metadata, declaring_class, &context.class_name)
            })
        }),
    }
}

/// Returns true when `candidate` is `base` or inherits from it.
fn class_is_same_or_subclass(
    metadata: &InstanceDispatchMetadata,
    candidate: &str,
    base: &str,
) -> bool {
    let mut current = Some(candidate);
    while let Some(class_name) = current {
        if class_name == base {
            return true;
        }
        current = metadata
            .classes
            .get(class_name)
            .and_then(|class| class.parent_name.as_deref());
    }
    false
}

/// Resolves the concrete class body implementing one inherited instance method.
fn resolve_instance_method_implementation(
    metadata: &InstanceDispatchMetadata,
    runtime_class: &str,
    method_key: &str,
) -> Option<String> {
    let mut current = Some(runtime_class);
    while let Some(class_name) = current {
        let key = method_effect_key(class_name, method_key);
        let has_body = with_active_instance_method_effects(|effects| {
            effects.is_some_and(|effects| effects.contains_key(&key))
        });
        if has_body {
            return Some(key);
        }
        current = metadata
            .classes
            .get(class_name)
            .and_then(|class| class.parent_name.as_deref());
    }
    None
}

/// Resolves a static receiver to a class name string.
///
/// - `StaticReceiver::Named` → returns the class name directly
/// - `StaticReceiver::Self_` → looks up the current class name from `ACTIVE_CLASS_EFFECT_CONTEXT`
/// - `StaticReceiver::Parent` → looks up the parent class name from `ACTIVE_CLASS_EFFECT_CONTEXT`
/// - `StaticReceiver::Static` → returns `None` (cannot resolve without more context)
pub(super) fn resolve_static_receiver_class(receiver: &crate::parser::ast::StaticReceiver) -> Option<String> {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        crate::parser::ast::StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        crate::parser::ast::StaticReceiver::Named(class_name) => Some(class_name.as_str().to_string()),
        crate::parser::ast::StaticReceiver::Self_ => ACTIVE_CLASS_EFFECT_CONTEXT
            .with(|slot| slot.borrow().as_ref().map(|context| context.class_name.clone())),
        crate::parser::ast::StaticReceiver::Parent => ACTIVE_CLASS_EFFECT_CONTEXT.with(|slot| {
            slot.borrow()
                .as_ref()
                .and_then(|context| context.parent_name.clone())
        }),
        crate::parser::ast::StaticReceiver::Static => None,
        crate::parser::ast::StaticReceiver::Dynamic(_) => None,
    }
}

/// Returns whether a builtin call hands an operand that is not provably scalar to a parameter php
/// types `string` (and does not also accept an array there). Such a call throws `TypeError` for an
/// array operand, so it must neither be dropped as pure nor lose a surrounding `catch (TypeError)`.
/// Operands proven scalar (literals, concatenations, casts, scalar-returning builtins) keep the
/// call pure.
pub(in crate::optimize) fn builtin_string_param_may_reject(name: &str, args: &[Expr]) -> bool {
    if crate::types::checker::builtins::php_accepts_array_at_string_param(name)
        || name.eq_ignore_ascii_case("str_replace")
        || name.eq_ignore_ascii_case("str_ireplace")
    {
        return false;
    }
    let Some(def) = crate::builtins::registry::lookup(name) else {
        return false;
    };
    args.iter().enumerate().any(|(index, arg)| {
        let (param, value) = match &arg.kind {
            ExprKind::NamedArg { name: written, value } => (
                def.params.iter().find(|(param, _)| param == written),
                &**value,
            ),
            _ => (def.params.get(index), arg),
        };
        param.is_some_and(|(_, ty)| *ty == PhpType::Str) && operand_may_be_array_or_object(value)
    })
}

/// Conservative syntactic proof that an operand cannot be an array or an object.
fn operand_may_be_array_or_object(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::MagicConstant(_)
        | ExprKind::Not(_) | ExprKind::Negate(_) | ExprKind::BitNot(_)
        | ExprKind::PreIncrement(_) | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_) | ExprKind::PostDecrement(_)
        | ExprKind::InstanceOf { .. } => false,
        ExprKind::Cast { target, .. } => matches!(
            target,
            crate::parser::ast::CastType::Array | crate::parser::ast::CastType::Object
        ),
        ExprKind::BinaryOp { left, op, right } => {
            use crate::parser::ast::BinOp;
            match op {
                // `array + array` is an array.
                BinOp::Add => operand_may_be_array_or_object(left) || operand_may_be_array_or_object(right),
                BinOp::NullCoalesce => operand_may_be_array_or_object(left) || operand_may_be_array_or_object(right),
                _ => false,
            }
        }
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            operand_may_be_array_or_object(then_expr) || operand_may_be_array_or_object(else_expr)
        }
        ExprKind::FunctionCall { name, .. } => {
            match crate::builtins::registry::lookup(name.as_str()) {
                Some(def) => !matches!(
                    def.return_type,
                    PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Void
                ),
                None => true,
            }
        }
        _ => true,
    }
}
