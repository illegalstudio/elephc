//! Purpose:
//! Snapshots and intersects compile-time Reflection targets at conditional branches.
//!
//! Called from:
//! - Conditional statement lowering through `LoweringContext`.
//!
//! Key details:
//! - Only identical facts present on every reachable path survive a join.
//! - Each sibling starts with the facts after its own condition has executed.

use super::{Expr, HashMap, LoweringContext};

/// Reflection targets known for local values at one control-flow boundary.
#[derive(Clone, Default)]
pub(crate) struct ReflectionBindings {
    classes: HashMap<String, String>,
    functions: HashMap<String, String>,
    properties: HashMap<String, (String, String)>,
    methods: HashMap<String, (String, String)>,
    argument_arrays: HashMap<String, Vec<Expr>>,
}

impl ReflectionBindings {
    /// Keeps facts that agree with another reachable arm, discarding uncertain targets.
    pub(crate) fn intersect(&mut self, other: &Self) {
        retain_common(&mut self.classes, &other.classes);
        retain_common(&mut self.functions, &other.functions);
        retain_common(&mut self.properties, &other.properties);
        retain_common(&mut self.methods, &other.methods);
        retain_common(&mut self.argument_arrays, &other.argument_arrays);
    }
}

/// Intersects one target inventory without inventing a fact absent from either path.
fn retain_common<T: PartialEq>(facts: &mut HashMap<String, T>, other: &HashMap<String, T>) {
    facts.retain(|name, target| other.get(name) == Some(target));
}

impl LoweringContext<'_, '_> {
    /// Captures Reflection targets after a branch condition or reachable arm.
    pub(crate) fn reflection_bindings_snapshot(&self) -> ReflectionBindings {
        ReflectionBindings {
            classes: self.reflection_class_locals.clone(),
            functions: self.reflection_function_locals.clone(),
            properties: self.reflection_property_locals.clone(),
            methods: self.reflection_method_locals.clone(),
            argument_arrays: self.reflection_arg_array_locals.clone(),
        }
    }

    /// Clears all callable facts except Reflection targets held by plain, unaliased locals
    /// that generated exception/control-flow arms cannot reach.
    pub(crate) fn clear_static_callable_locals_keep_plain_reflection(&mut self) {
        let facts = self.reflection_bindings_snapshot();
        self.clear_static_callable_locals();
        self.restore_plain_reflection_bindings(facts);
    }

    /// Restores Reflection targets from `facts` only for locals that are not reference-bound
    /// and do not use program-global storage.
    fn restore_plain_reflection_bindings(&mut self, facts: ReflectionBindings) {
        let keep = |name: &str, ctx: &Self| {
            !ctx.is_ref_bound_local(name) && !ctx.local_uses_global_storage(name)
        };
        let classes = facts
            .classes
            .into_iter()
            .filter(|(name, _)| keep(name, self))
            .collect();
        let functions = facts
            .functions
            .into_iter()
            .filter(|(name, _)| keep(name, self))
            .collect();
        let properties = facts
            .properties
            .into_iter()
            .filter(|(name, _)| keep(name, self))
            .collect();
        let methods = facts
            .methods
            .into_iter()
            .filter(|(name, _)| keep(name, self))
            .collect();
        let argument_arrays = facts
            .argument_arrays
            .into_iter()
            .filter(|(name, _)| keep(name, self))
            .collect();
        self.reflection_class_locals = classes;
        self.reflection_function_locals = functions;
        self.reflection_property_locals = properties;
        self.reflection_method_locals = methods;
        self.reflection_arg_array_locals = argument_arrays;
    }

    /// Restores the exact targets for a sibling arm or the intersection at a join.
    pub(crate) fn restore_reflection_bindings(&mut self, facts: ReflectionBindings) {
        self.reflection_class_locals = facts.classes;
        self.reflection_function_locals = facts.functions;
        self.reflection_property_locals = facts.properties;
        self.reflection_method_locals = facts.methods;
        self.reflection_arg_array_locals = facts.argument_arrays;
    }
}
