//! Purpose:
//! Finds class metadata referenced by static property, static method, and static method
//! callable EIR instructions, and by runtime callable dispatch that can select a static method.
//!
//! Called from:
//! - `super::classes::runtime_referenced_class_names()`.
//! - Program shutdown and web request reset for shared static-property ownership.
//!
//! Key details:
//! - Resolves self, parent, and late-static receivers against the current method owner.

use super::*;

/// The owning static-property slots, once per declaring class in initializer order, split for shutdown: the program's own, then the hosted
/// extension tables (`__ElephcPhpExtObjects`). An extension's request shutdown runs after the
/// program's destructors but may still reach those tables (dropping a callable it kept calls back
/// into them), so they are released after it, as php-src frees memory after RSHUTDOWN.
pub(in crate::codegen) fn static_properties_hosting_last(
    module: &Module,
) -> (Vec<(String, PhpType)>, Vec<(String, PhpType)>) {
    let hosting = |class_name: &str| class_name == crate::php_ext::prelude::OBJECT_TABLE;
    (owning_static_properties(module, |class_name| !hosting(class_name)), owning_static_properties(module, hosting))
}

/// The owning static-property slots of the classes `keep` accepts.
fn owning_static_properties(module: &Module, keep: impl Fn(&str) -> bool) -> Vec<(String, PhpType)> {
    let mut class_names = super::runtime_referenced_class_names(module).into_iter().collect::<Vec<_>>();
    class_names.sort();
    let mut props = Vec::new();
    for class_name in class_names {
        if !keep(&class_name) { continue; }
        let Some(class_info) = module.class_infos.get(&class_name) else { continue; };
        for (property, php_type) in &class_info.static_properties {
            let declaring_class = class_info.static_property_declaring_classes.get(property)
                .map(String::as_str).unwrap_or(class_name.as_str());
            if declaring_class != class_name { continue; }
            let ty = php_type.codegen_repr();
            if matches!(ty, PhpType::Str | PhpType::Callable) || ty.is_refcounted() {
                props.push((crate::names::static_property_symbol(&class_name, property), php_type.clone()));
            }
        }
    }
    props
}

/// Returns class names encoded in static property load/store immediates.
pub(in crate::codegen) fn referenced_static_property_class_names(module: &Module) -> HashSet<String> {
    let mut names = HashSet::new();
    for function in module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
    {
        for inst in &function.instructions {
            if !matches!(
                inst.op,
                Op::LoadStaticProperty
                    | Op::LoadStaticPropertyRefCell
                    | Op::StoreStaticProperty
                    | Op::StaticPropInitialized
                    | Op::LoadReflectionStaticProperty
                    | Op::ReflectionStaticPropertyInitialized
                    | Op::StoreReflectionStaticProperty
            ) {
                continue;
            }
            let Some(Immediate::Data(data)) = inst.immediate else {
                continue;
            };
            let Some(label) = module.data.strings.get(data.as_raw() as usize) else {
                continue;
            };
            let Some((class_name, _)) = label.rsplit_once("::") else {
                continue;
            };
            if let Some(class_name) =
                resolve_static_property_metadata_class(module, function, class_name)
            {
                names.insert(class_name);
            }
            if class_name.trim_start_matches('\\') == "static" {
                names.extend(redeclared_late_static_property_classes(
                    module, function, label,
                ));
            }
        }
    }
    names
}

/// Resolves lexical static-property receivers for runtime metadata collection.
pub(in crate::codegen) fn resolve_static_property_metadata_class(
    module: &Module,
    function: &Function,
    class_name: &str,
) -> Option<String> {
    let class_name = class_name.trim_start_matches('\\');
    match class_name {
        "self" => current_function_class(function).map(str::to_string),
        "parent" => {
            let current = current_function_class(function)?;
            module.class_infos.get(current)?.parent.clone()
        }
        "static" => current_function_class(function).map(str::to_string),
        _ => Some(class_name.to_string()),
    }
}

/// Returns descendant classes that redeclare a late-bound static property label.
pub(in crate::codegen) fn redeclared_late_static_property_classes(
    module: &Module,
    function: &Function,
    label: &str,
) -> HashSet<String> {
    let mut names = HashSet::new();
    let Some(base_class) = current_function_class(function) else {
        return names;
    };
    let Some((_, property)) = label.rsplit_once("::") else {
        return names;
    };
    let Some(base_info) = module.class_infos.get(base_class) else {
        return names;
    };
    let fallback_declaring_class = base_info
        .static_property_declaring_classes
        .get(property)
        .map(String::as_str)
        .unwrap_or(base_class);
    for (class_name, class_info) in &module.class_infos {
        if !is_same_or_descendant(module, class_name, base_class) {
            continue;
        }
        let Some(declaring_class) = class_info.static_property_declaring_classes.get(property)
        else {
            continue;
        };
        if declaring_class != fallback_declaring_class {
            names.insert(declaring_class.clone());
        }
    }
    names
}

/// Returns class names encoded in static-method call and static-method callable immediates.
pub(in crate::codegen) fn referenced_static_method_class_names(module: &Module) -> HashSet<String> {
    let mut names = HashSet::new();
    for function in module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
    {
        for inst in &function.instructions {
            // A static method callable (`[Class::class, 'm']`, `'Class::m'`, `Class::m(...)`)
            // runs the method without a static call instruction; `static::class` inside it
            // still reads the called class's name from the class metadata.
            let data = match (inst.op, &inst.immediate) {
                (Op::StaticMethodCall, Some(Immediate::Data(data))) => *data,
                (
                    Op::FirstClassCallableNew | Op::CallableValueNew | Op::CallableArrayNew,
                    Some(Immediate::Data(data) | Immediate::ProfiledData { data, .. }),
                ) => *data,
                _ => continue,
            };
            let Some(label) = module.data.strings.get(data.as_raw() as usize) else {
                continue;
            };
            let Some((class_name, _)) = label.rsplit_once("::") else {
                continue;
            };
            // A same-signature late private dispatch also calls each arm's class.
            if let Some((arms, _)) =
                class_name.strip_prefix("@late@").and_then(|rest| rest.rsplit_once('@'))
            {
                names.extend(arms.split(';').filter_map(|arm| {
                    arm.split_once('=').map(|(arm_class, _)| arm_class.to_string())
                }));
            }
            if let Some(class_name) =
                resolve_static_method_metadata_class(module, function, class_name)
            {
                names.insert(class_name);
            }
        }
    }
    names
}

/// Returns the classes whose static methods a runtime callable dispatch can select by name.
///
/// A callback known only at run time (`call_user_func($cb)`, `call_user_func(['C', 'm'])` in a
/// class scope, a callable string passed to a builtin) runs the selected static method with its
/// class as the called class, without any static call instruction naming that class, so
/// `static::class` inside it must still find the class's name. A callable string with a finite
/// set of names adds the classes those names select; any other runtime callable (an array, a
/// boxed value, an open string) adds every class with an emitted static method the dispatch
/// could select.
pub(in crate::codegen) fn runtime_dispatched_static_method_class_names(module: &Module) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut open_dispatch = false;
    for function in module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
    {
        let analysis = std::cell::OnceCell::new();
        for inst in &function.instructions {
            let indices: Vec<usize> = match inst.op {
                Op::NormalizeCallable | Op::CallablePtr | Op::ExprCall | Op::CallableDescriptorInvoke => vec![0],
                Op::RuntimeCall => match typed_builtin_target(inst) {
                    Some(target) => target.string_callback_operand_indices().collect(),
                    None => continue,
                },
                _ => continue,
            };
            for index in indices {
                let Some(value) = inst.operands.get(index).copied() else { continue; };
                let Some(metadata) = function.value(value) else { continue; };
                match metadata.php_type.codegen_repr() {
                    // A descriptor names its own class through the instruction that built it.
                    PhpType::Callable => {}
                    PhpType::Str => {
                        let analysis = analysis.get_or_init(|| {
                            crate::codegen::callable_reachability::CallableReachabilityAnalysis::new(module, function)
                        });
                        match analysis.candidates(value) {
                            Some(candidates) => names.extend(candidates.iter().filter_map(|name| {
                                let (class_name, _) = name.rsplit_once("::")?;
                                canonical_module_class_name(module, class_name)
                            })),
                            None => open_dispatch = true,
                        }
                    }
                    _ => open_dispatch = true,
                }
            }
        }
    }
    if open_dispatch {
        let emitted = emitted_class_method_keys(module);
        for (class_name, class_info) in &module.class_infos {
            let selectable = class_info.static_methods.keys().any(|method| {
                let key = php_symbol_key(method);
                let impl_class = class_info
                    .static_method_impl_classes
                    .get(&key)
                    .map_or(class_name.as_str(), String::as_str);
                emitted.contains(&(impl_class.to_string(), key, true))
            });
            // Registering a class name needs none of its method symbols (a static call registers
            // its class the same way), so a class whose unused methods were pruned still counts.
            if selectable {
                names.insert(class_name.clone());
            }
        }
    }
    names
}

/// Resolves lexical static-method receivers for runtime metadata collection.
pub(in crate::codegen) fn resolve_static_method_metadata_class(
    module: &Module,
    function: &Function,
    class_name: &str,
) -> Option<String> {
    let class_name = class_name.trim_start_matches('\\');
    // A forwarded late-static call (or one forwarded to `$this`) names the class whose method
    // it runs; a same-signature late private dispatch names `static` after its arms.
    let class_name = class_name
        .strip_prefix("@forward@")
        .or_else(|| class_name.strip_prefix("@this@"))
        .or_else(|| class_name.strip_prefix("@late@").and_then(|rest| rest.rsplit_once('@')).map(|(_, name)| name))
        .unwrap_or(class_name);
    match class_name {
        "self" | "static" => current_function_class(function).map(str::to_string),
        "parent" => {
            let current = current_function_class(function)?;
            module.class_infos.get(current)?.parent.clone()
        }
        _ => Some(class_name.to_string()),
    }
}

/// Returns true when `class_name` is `ancestor` or one of its descendants.
pub(in crate::codegen) fn is_same_or_descendant(module: &Module, class_name: &str, ancestor: &str) -> bool {
    let mut cursor = Some(class_name);
    while let Some(name) = cursor {
        if name == ancestor {
            return true;
        }
        cursor = module
            .class_infos
            .get(name)
            .and_then(|class_info| class_info.parent.as_deref());
    }
    false
}

/// Returns the class encoded in an EIR method function name.
pub(in crate::codegen) fn current_function_class(function: &Function) -> Option<&str> {
    function
        .name
        .rsplit_once("::")
        .map(|(class_name, _)| class_name)
}
