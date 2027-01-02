//! Purpose:
//! Resolves PHP parameter passing modes before source-order call argument evaluation.
//!
//! Called from:
//! - Eval function, method, constructor, callable and mutating builtin dispatch.
//!
//! Key details:
//! - This is a passing-mode view only; existing binders still own validation and defaults.
//! - Native XML reference selections require write context at their source position.

use super::*;

/// A caller-visible signature snapshot that remains stable across argument side effects.
#[derive(Default)]
pub(in crate::interpreter) struct CallArgumentModes {
    names: Vec<String>,
    references: Vec<bool>,
    variadic: Option<usize>,
    native_boxed_references: Vec<bool>,
    /// True when the callee was found, so its passing modes are facts rather than defaults.
    resolved: bool,
    /// Number of leading parameters whose modes are proven, or `None` when surplus positions count too.
    /// A builtin contract may omit or not support a trailing by-reference parameter that PHP has,
    /// such as `str_replace`'s `$count`, so nothing past its accepted arity is proven.
    proven_parameters: Option<usize>,
}

/// Reports whether registration named every slot; a partial registration proves no passing mode.
fn names_registered(names: &[String]) -> bool {
    names.iter().all(|name| !name.is_empty())
}

impl CallArgumentModes {
    /// Captures an eval-declared function's public signature.
    pub(in crate::interpreter) fn for_function(function: &EvalFunction) -> Self {
        Self { names: function.params().to_vec(), references: function.parameter_is_by_ref().to_vec(),
            variadic: function.parameter_is_variadic().iter().position(|flag| *flag),
            resolved: true, ..Self::default() }
    }

    /// Captures a registered free function without the compiler's hidden collector.
    pub(in crate::interpreter) fn for_native_function(function: &NativeFunction) -> Self {
        Self { names: function.param_names().to_vec(),
            references: (0..function.param_count()).map(|index| function.param_by_ref(index)).collect(),
            native_boxed_references: (0..function.param_count()).map(|index| function.param_by_ref(index) && function.param_boxed_ref(index)
                && super::function_staging::native_reference_uses_boxed_staging(
                    function.param_type(index), function.param_tagged_scalar_ref(index))).collect(),
            variadic: function.source_variadic_index(),
            resolved: function.param_names().len() == function.param_count()
                && names_registered(function.param_names()),
            proven_parameters: None }
    }

    /// Captures a generated method's visible physical slots and source variadic.
    fn for_native_signature(signature: crate::context::NativeCallableSignature) -> Self {
        let indexes = signature.visible_param_indexes();
        let names = indexes.iter().map(|index| signature.param_names().get(*index).cloned().unwrap_or_default())
            .collect::<Vec<_>>();
        Self { resolved: names_registered(&names), names,
            references: indexes.iter().map(|index| signature.param_by_ref(*index)).collect(),
            native_boxed_references: indexes.iter().map(|index| signature.param_by_ref(*index)
                && super::function_staging::native_reference_uses_boxed_staging(signature.param_type(*index), false)).collect(),
            variadic: signature.source_variadic_index().and_then(|physical| indexes.iter().position(|index| *index == physical)),
            proven_parameters: None }
    }

    /// Captures shared builtin reference flags, including named parameters.
    pub(in crate::interpreter) fn for_builtin(name: &str) -> Self {
        let Some(contract) = elephc_builtin_contract::lookup(name) else { return Self::default(); };
        let mut names = contract.params.iter().map(|parameter| parameter.name.to_string()).collect::<Vec<_>>();
        let mut references = contract.params.iter().map(|parameter| parameter.by_ref).collect::<Vec<_>>();
        let variadic = contract.variadic.map(|name| {
            names.push(name.to_string());
            // The scanf contracts describe elephc's array-returning form, but PHP takes these outputs by reference.
            references.push(contract.variadic_by_ref || matches!(contract.name, "sscanf" | "fscanf"));
            names.len() - 1
        });
        let proven = contract.max_args.map_or(names.len(), |max| names.len().min(max));
        Self { names, references, variadic, resolved: true, proven_parameters: Some(proven), ..Self::default() }
    }

    /// Chooses the declared parameter or the source variadic without rebinding values.
    pub(in crate::interpreter) fn by_reference(&self, name: Option<&str>, position: usize) -> bool {
        self.parameter_index(name, position).and_then(|index| self.references.get(index)).copied().unwrap_or(false)
    }

    /// Reports an argument known to be passed by value, including one past a user callee's parameters.
    /// An unresolved signature reports none, and neither does a name the callee does not declare.
    pub(super) fn known_by_value(&self, name: Option<&str>, position: usize) -> bool {
        self.resolved && !self.by_reference(name, position)
            && self.parameter_index(name, position)
                .is_some_and(|index| self.proven_parameters.is_none_or(|proven| index < proven))
    }

    /// Promotes fresh variables only for native boxed slots that may acquire a lasting cell owner.
    pub(super) fn persistent_native_reference(&self, name: Option<&str>, position: usize) -> bool {
        self.parameter_index(name, position).and_then(|index| self.native_boxed_references.get(index))
            .copied().unwrap_or(false)
    }

    /// Shares positional, named and variadic selection between passing-mode views.
    fn parameter_index(&self, name: Option<&str>, position: usize) -> Option<usize> {
        match name {
            Some(name) => self.names.iter().position(|candidate| candidate == name).or(self.variadic),
            None => Some(self.variadic.map_or(position, |index| index.min(position))),
        }
    }

    /// Resolves the method selected by the active lexical scope without executing it.
    pub(in crate::interpreter) fn for_method(
        object: RuntimeCellHandle, method: &str, context: &ElephcEvalContext,
        values: &mut impl RuntimeValueOps,
    ) -> Result<Self, EvalStatus> {
        let closure = values.object_identity(object).ok()
            .and_then(|identity| context.closure_object_target(identity)).is_some();
        if closure && method.eq_ignore_ascii_case("__invoke") {
            return Self::for_callable(&eval_object_callable(object, context, values)?, context, values);
        }
        if closure && method.eq_ignore_ascii_case("call") {
            // `Closure::call()` forwards every argument by value, whatever the closure declares.
            return Ok(Self { resolved: true, ..Self::default() });
        }
        let class = values.object_identity(object).ok().and_then(|identity| context.dynamic_object_class(identity))
            .map(|class| class.name().to_string());
        let class = match class { Some(class) => class, None => runtime_object_class_name(object, values)? };
        Ok(Self::for_class_method(&class, method, false, context))
    }

    /// Reads eval metadata first and generated method metadata for a native inherited slot.
    pub(in crate::interpreter) fn for_class_method(
        class: &str, method: &str, is_static: bool, context: &ElephcEvalContext,
    ) -> Self {
        let dynamic = if is_static { eval_dynamic_static_method_for_call(class, method, context) }
            else { eval_dynamic_method_for_call(class, method, context) };
        if let Some((owner, method)) = dynamic {
            if validate_eval_member_access(&owner, method.visibility(), context).is_ok() {
                return Self { names: method.params().to_vec(), references: method.parameter_is_by_ref().to_vec(),
                    variadic: method.parameter_is_variadic().iter().position(|flag| *flag),
                    resolved: true, ..Self::default() };
            }
            return Self::for_magic_call(class, is_static, context);
        }
        let signature = |owner: &str| if is_static { context.native_static_method_signature(owner, method) }
            else { context.native_method_signature(owner, method) };
        // An eval-declared class registers no native signatures: its compiled ancestor owns them.
        let inherited = || context.class(class).and_then(|_| context.class_native_parent_name(class))
            .and_then(|parent| signature(&parent));
        signature(class).or_else(inherited).map(Self::for_native_signature)
            .unwrap_or_else(|| Self::for_magic_call(class, is_static, context))
    }

    /// `__call` and `__callStatic` collect every argument by value. A native parent may still own
    /// the method without a registered signature, so only fully eval-declared classes resolve here.
    fn for_magic_call(class: &str, is_static: bool, context: &ElephcEvalContext) -> Self {
        let magic = if is_static { "__callStatic" } else { "__call" };
        Self { resolved: context.class_method(class, magic).is_some()
            && context.class_native_parent_name(class).is_none(), ..Self::default() }
    }

    /// Constructor lookup keeps the same public parameter flags as ordinary dispatch.
    pub(in crate::interpreter) fn for_constructor(class: &str, context: &ElephcEvalContext) -> Self {
        if context.class(class).is_some() { return Self::for_class_method(class, "__construct", false, context); }
        context.native_constructor_signature(class).map(Self::for_native_signature).unwrap_or_default()
    }

    /// Reads a resolved first-class callable's signature before evaluating its operands.
    pub(in crate::interpreter) fn for_callable(
        callable: &EvaluatedCallable, context: &ElephcEvalContext, values: &mut impl RuntimeValueOps,
    ) -> Result<Self, EvalStatus> {
        Ok(match callable {
            EvaluatedCallable::ForeignContext { callback, owner } => {
                let owner_context = unsafe { owner.context_ptr().as_ref() }.ok_or(EvalStatus::RuntimeFatal)?;
                Self::for_callable(callback, owner_context, values)?
            }
            EvaluatedCallable::NativeDescriptor { callback, .. } => {
                match values.native_callable_signature(*callback)? {
                    Some(signature) => Self {
                        resolved: signature.parameters.iter().all(|parameter| !parameter.name.is_empty()),
                        names: signature.parameters.iter().map(|parameter| parameter.name.clone()).collect(),
                        references: signature.parameters.iter().map(|parameter| parameter.by_ref).collect(),
                        native_boxed_references: signature.parameters.iter().map(|parameter|
                            parameter.by_ref && parameter.type_tag == 7).collect(),
                        variadic: signature.variadic_index, proven_parameters: None },
                    None => Self::default(),
                }
            }
            EvaluatedCallable::Named { name, .. } | EvaluatedCallable::BoundClosure { name, .. } => {
                if let Some(closure) = context.closure(name) { Self::for_function(closure.function()) }
                else if let Some(function) = context.function(name) { Self::for_function(function) }
                else if let Some(function) = context.native_function(name) { Self::for_native_function(&function) }
                else { Self::for_builtin(name) }
            }
            EvaluatedCallable::InvokableObject { object } => Self::for_method(*object, "__invoke", context, values)?,
            EvaluatedCallable::ObjectMethod { object, method, bridge_scope, .. } => {
                if let Some(class) = bridge_scope { Self::for_class_method(class, method, false, context) }
                else { Self::for_method(*object, method, context, values)? }
            }
            EvaluatedCallable::StaticMethod { class_name, method, bridge_scope, .. } =>
                Self::for_class_method(bridge_scope.as_deref().unwrap_or(class_name), method, true, context),
        })
    }
}
