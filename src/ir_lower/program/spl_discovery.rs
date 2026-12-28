//! Purpose:
//! Builtin SPL method reachability and dynamic-construction metadata.
//!
//! Called from:
//! - `crate::ir_lower::program`.
//!
//! Key details:
//! - Keeps program metadata deterministic and EIR lowering behavior unchanged.

use super::*;

/// Lowers the small builtin SPL method slice currently consumed by the EIR backend.
pub(super) fn lower_referenced_builtin_spl_methods(
    module: &mut Module,
    check_result: &CheckResult,
    constants: &crate::types::GlobalConstants,
    fiber_return_sigs: &std::collections::HashMap<String, crate::types::FunctionSig>,
) {
    loop {
        let mut methods = referenced_builtin_spl_methods(module);
        methods.sort();
        methods.dedup();
        methods.retain(|(class_name, method_key)| {
            !class_method_already_lowered(module, class_name, method_key, false)
                && !runtime_intrinsic_method_has_wrapper(class_name, method_key, false)
        });
        if methods.is_empty() {
            break;
        }

        let before = module.class_methods.len();
        for (class_name, method_key) in methods {
            lower_builtin_spl_method(
                &class_name,
                &method_key,
                module,
                check_result,
                constants,
                fiber_return_sigs,
            );
        }
        for method in module.class_methods.iter_mut().skip(before) {
            method.flags.is_synthetic = true;
        }
        if module.class_methods.len() == before {
            break;
        }
    }
}

/// Finds builtin SPL methods whose symbols are required by already-lowered EIR.
pub(super) fn referenced_builtin_spl_methods(module: &Module) -> Vec<(String, String)> {
    let mut methods = Vec::new();
    let demand = eval_demand(module);
    for (class_name, info) in &module.class_infos {
        for method_key in info.methods.keys() {
            if demand.names_class(class_name)
                || demand.names_wildcard_method(|name| name == method_key)
            {
                push_supported_builtin_spl_method_for_receiver(
                    &mut methods, module, class_name, method_key,
                );
            }
        }
    }
    // Any Throwable can be converted to a string through a boxed value, an interface or a runtime
    // table (`_class_tostring_ptrs`), and the runtime raises its own errors without an `ObjectNew`,
    // so no instruction can say which program needs the two `__toString` bodies.
    for class_name in ["Error", "Exception"] {
        push_supported_builtin_spl_method_for_receiver(
            &mut methods, module, class_name, &php_method_key("__toString"),
        );
    }
    // Opaque eval can reach native methods without enabling optional providers. Regex iterator
    // bodies introduce preg_* calls, so only an already enabled regex surface may demand them
    // implicitly. Ordinary EIR references below still lower explicit iterator use as before.
    if !module.required_runtime_features.regex {
        methods.retain(|(class_name, _)| !matches!(class_name.as_str(),
            "RegexIterator" | "RecursiveRegexIterator"));
    }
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
            match inst.op {
                Op::StaticMethodCall => {
                    let Some((receiver, method)) = string_data_name(module, inst)
                        .and_then(|name| name.rsplit_once("::")) else {
                        continue;
                    };
                    let lexical_class = function.name.rsplit_once("::").map(|(class, _)| class);
                    let class_name = match receiver {
                        "parent" => lexical_class.and_then(|class| module.class_infos.get(class))
                            .and_then(|class| class.parent.as_deref()),
                        "self" | "static" => lexical_class,
                        name => Some(name.trim_start_matches('\\')),
                    };
                    if let Some(class_name) = class_name {
                        push_supported_builtin_spl_method_for_receiver(
                            &mut methods, module, class_name, &php_method_key(method),
                        );
                    }
                }
                Op::ObjectNew => {
                    if let Some(class_name) = class_data_name(module, inst) {
                        let construct_key = php_method_key("__construct");
                        push_supported_builtin_spl_method_for_receiver(
                            &mut methods,
                            module,
                            class_name,
                            &construct_key,
                        );
                        push_builtin_spl_metadata_methods(&mut methods, module, class_name);
                    }
                }
                Op::DynamicObjectNew => {
                    if let Some((fallback_class, required_parent)) =
                        dynamic_object_new_metadata_names(module, inst)
                    {
                        let construct_key = php_method_key("__construct");
                        if is_supported_builtin_spl_method(fallback_class, &construct_key) {
                            methods.push((fallback_class.to_string(), construct_key.clone()));
                        }
                        if is_supported_builtin_spl_method(required_parent, &construct_key) {
                            methods.push((required_parent.to_string(), construct_key));
                        }
                        push_builtin_spl_metadata_methods(&mut methods, module, fallback_class);
                        push_builtin_spl_metadata_methods(&mut methods, module, required_parent);
                    }
                }
                Op::DynamicObjectNewMixed => {
                    let construct_key = php_method_key("__construct");
                    for class_name in module.class_infos.keys() {
                        if !is_dynamic_new_mixed_metadata_candidate(class_name) {
                            continue;
                        }
                        push_supported_builtin_spl_method_for_receiver(
                            &mut methods,
                            module,
                            class_name,
                            &construct_key,
                        );
                        push_builtin_spl_metadata_methods(&mut methods, module, class_name);
                    }
                }
                Op::DynamicObjectNewWithoutConstructorMixed => {
                    let required_parent = module.constructorless_required_parent(inst);
                    for class_name in module.class_infos.keys() {
                        if !is_dynamic_new_mixed_metadata_candidate(class_name) {
                            continue;
                        }
                        if required_parent
                            .is_some_and(|parent| !class_is_same_or_descendant(module, class_name, parent))
                        {
                            continue;
                        }
                        push_builtin_spl_metadata_methods(&mut methods, module, class_name);
                    }
                }
                Op::MethodCall | Op::NullsafeMethodCall => {
                    let Some(receiver) = inst.operands.first().copied() else {
                        continue;
                    };
                    let Some(receiver_ty) = function
                        .value(receiver)
                        .map(|value| value.php_type.codegen_repr())
                    else {
                        continue;
                    };
                    let Some(method_name) = string_data_name(module, inst) else {
                        continue;
                    };
                    let method_key = php_method_key(method_name);
                    match receiver_ty {
                        PhpType::Object(class_name) => {
                            let normalized = class_name.trim_start_matches('\\');
                            push_supported_builtin_spl_method_for_receiver(
                                &mut methods,
                                module,
                                normalized,
                                &method_key,
                            );
                        }
                        // A Mixed/Union receiver dispatches at runtime over every class whose
                        // flattened method set contains this name (mirrors `mixed_method_candidates`
                        // in the EIR backend). Register the builtin SPL implementation behind each
                        // candidate so its vtable slot is emitted; otherwise the runtime class-id
                        // dispatch jumps through a null vtable slot and segfaults. This covers
                        // method calls on a `mixed` value and on foreach values from object
                        // iterators (e.g. DirectoryIterator), which the EIR lowers as Mixed locals.
                        PhpType::Mixed | PhpType::Union(_) => {
                            for (candidate_class, class_info) in &module.class_infos {
                                if class_info.methods.contains_key(&method_key) {
                                    push_supported_builtin_spl_method_for_receiver(
                                        &mut methods,
                                        module,
                                        candidate_class,
                                        &method_key,
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Op::RuntimeCall => {
                    let Some(method_key) = runtime_array_access_method_key(inst) else {
                        continue;
                    };
                    let Some(receiver) = inst.operands.first().copied() else {
                        continue;
                    };
                    let Some(receiver_ty) = function
                        .value(receiver)
                        .map(|value| value.php_type.codegen_repr())
                    else {
                        continue;
                    };
                    match receiver_ty {
                        PhpType::Object(class_name) => {
                            push_runtime_array_access_method_for_receiver(
                                &mut methods,
                                module,
                                class_name.trim_start_matches('\\'),
                                &method_key,
                            );
                        }
                        PhpType::Union(members) => {
                            for member in members {
                                if let PhpType::Object(class_name) = member.codegen_repr() {
                                    push_runtime_array_access_method_for_receiver(
                                        &mut methods,
                                        module,
                                        class_name.trim_start_matches('\\'),
                                        &method_key,
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    // `unserialize()` names its class inside the payload, so no instruction can say which SPL
    // container will be built. Keep what each serializable container needs to be a working object
    // (its dispatch metadata for `foreach`/`count`/`[]`, and the serialization hooks, which the
    // runtime reaches only through the class tables): without them the object came back with a
    // null vtable slot and crashed on its first use.
    if crate::ir_lower::builtin_datetime::module_uses_unserialize(module) {
        for class_name in UNSERIALIZABLE_BUILTIN_SPL_CLASSES {
            if !module.class_infos.contains_key(*class_name) {
                continue;
            }
            push_builtin_spl_metadata_methods(&mut methods, module, class_name);
            for hook in ["__serialize", "__unserialize"] {
                push_supported_builtin_spl_method_for_receiver(
                    &mut methods,
                    module,
                    class_name,
                    &php_method_key(hook),
                );
            }
        }
    }
    methods
}

/// Returns the PHP method selected by an ArrayAccess-shaped runtime fallback.
fn runtime_array_access_method_key(inst: &crate::ir::Instruction) -> Option<String> {
    if matches!(inst.immediate, Some(Immediate::RuntimeCall(_) | Immediate::Data(_))) {
        return None;
    }
    let method = match (inst.result.is_some(), inst.operands.len()) {
        (true, 2 | 3) => "offsetGet",
        (false, 2) => "append",
        (false, 3) => "offsetSet",
        _ => return None,
    };
    Some(php_method_key(method))
}

/// Registers the builtin body selected by a concrete class or ArrayAccess interface receiver.
fn push_runtime_array_access_method_for_receiver(
    methods: &mut Vec<(String, String)>,
    module: &Module,
    receiver: &str,
    method_key: &str,
) {
    if !module_type_supports_array_access(module, receiver) {
        return;
    }
    if module.interface_infos.contains_key(receiver) {
        for class_name in module.class_infos.keys() {
            if module_type_satisfies_interface(module, class_name, receiver) {
                push_supported_builtin_spl_method_for_receiver(
                    methods,
                    module,
                    class_name,
                    method_key,
                );
            }
        }
        return;
    }
    push_supported_builtin_spl_method_for_receiver(methods, module, receiver, method_key);
}

/// Mirrors the backend's concrete ArrayAccess and native-dimension classification.
fn module_type_supports_array_access(module: &Module, type_name: &str) -> bool {
    crate::types::builtin_classes::has_native_dimensions(type_name, &module.class_infos)
        || module_type_satisfies_interface(module, type_name, "ArrayAccess")
}

/// Returns whether a lowered class or interface satisfies one interface contract.
fn module_type_satisfies_interface(
    module: &Module,
    type_name: &str,
    interface_name: &str,
) -> bool {
    let type_name = type_name.trim_start_matches('\\');
    let interface_name = interface_name.trim_start_matches('\\');
    let interface_key = php_symbol_key(interface_name);
    if php_symbol_key(type_name) == interface_key {
        return true;
    }
    if let Some(info) = module.interface_infos.get(type_name) {
        return info.parents.iter().any(|parent| php_symbol_key(parent) == interface_key);
    }
    let mut current = Some(type_name);
    while let Some(class_name) = current {
        let Some(info) = module.class_infos.get(class_name) else {
            return false;
        };
        if info
            .interfaces
            .iter()
            .any(|implemented| php_symbol_key(implemented) == interface_key)
        {
            return true;
        }
        current = info.parent.as_deref().map(|parent| parent.trim_start_matches('\\'));
    }
    false
}

/// Builtin SPL containers `unserialize()` can rebuild, whose methods must be lowered whenever the
/// program unserializes anything.
const UNSERIALIZABLE_BUILTIN_SPL_CLASSES: &[&str] = &[
    "ArrayIterator",
    "ArrayObject",
    "RecursiveArrayIterator",
    "SplDoublyLinkedList",
    "SplFixedArray",
    "SplMaxHeap",
    "SplMinHeap",
    "SplObjectStorage",
    "SplPriorityQueue",
    "SplQueue",
    "SplStack",
];

/// Returns true when generic `new $class` can emit static metadata for this class.
pub(super) fn is_dynamic_new_mixed_metadata_candidate(class_name: &str) -> bool {
    if class_name.starts_with("__Elephc") {
        return false;
    }
    if supported_dynamic_new_builtin_class_name(class_name) {
        return true;
    }
    !known_dynamic_new_builtin_class_name(class_name)
}

/// Returns true for builtin classes with safe static allocation paths in generic dynamic new.
pub(super) fn supported_dynamic_new_builtin_class_name(class_name: &str) -> bool {
    matches!(
        php_symbol_key(class_name.trim_start_matches('\\')).as_str(),
        "arrayiterator"
            | "arrayobject"
            | "badfunctioncallexception"
            | "badmethodcallexception"
            | "callbackfilteriterator"
            | "domainexception"
            | "error"
            | "exception"
            | "fiber"
            | "fibererror"
            | "invalidargumentexception"
            | "iteratoriterator"
            | "jsonexception"
            | "lengthexception"
            | "logicexception"
            | "outofboundsexception"
            | "outofrangeexception"
            | "overflowexception"
            | "rangeexception"
            | "recursivearrayiterator"
            | "recursivecallbackfilteriterator"
            | "runtimeexception"
            | "spldoublylinkedlist"
            | "splfixedarray"
            | "splqueue"
            | "splstack"
            | "typeerror"
            | "underflowexception"
            | "unexpectedvalueexception"
            | "valueerror"
            | "stdclass"
    )
}

/// Returns true for builtin classes that generic dynamic new must not treat as user classes.
pub(super) fn known_dynamic_new_builtin_class_name(class_name: &str) -> bool {
    matches!(
        php_symbol_key(class_name.trim_start_matches('\\')).as_str(),
        "appenditerator"
            | "arrayiterator"
            | "arrayobject"
            | "badfunctioncallexception"
            | "badmethodcallexception"
            | "cachingiterator"
            | "callbackfilteriterator"
            | "directoryiterator"
            | "domainexception"
            | "emptyiterator"
            | "error"
            | "exception"
            | "fiber"
            | "fibererror"
            | "filesystemiterator"
            | "filteriterator"
            | "generator"
            | "globiterator"
            | "infiniteiterator"
            | "internaliterator"
            | "invalidargumentexception"
            | "iteratoriterator"
            | "jsonexception"
            | "lengthexception"
            | "limititerator"
            | "logicexception"
            | "multipleiterator"
            | "norewinditerator"
            | "outofboundsexception"
            | "outofrangeexception"
            | "overflowexception"
            | "parentiterator"
            | "phar"
            | "phardata"
            | "rangeexception"
            | "recursivearrayiterator"
            | "recursivecachingiterator"
            | "recursivecallbackfilteriterator"
            | "recursivedirectoryiterator"
            | "recursivefilteriterator"
            | "recursiveiteratoriterator"
            | "recursiveregexiterator"
            | "reflectionattribute"
            | "reflectionclass"
            | "reflectionmethod"
            | "reflectionparameter"
            | "reflectionproperty"
            | "regexiterator"
            | "runtimeexception"
            | "spldoublylinkedlist"
            | "splfileinfo"
            | "splfileobject"
            | "splfixedarray"
            | "splheap"
            | "splmaxheap"
            | "splminheap"
            | "splobjectstorage"
            | "splpriorityqueue"
            | "splqueue"
            | "splstack"
            | "spltempfileobject"
            | "typeerror"
            | "underflowexception"
            | "unexpectedvalueexception"
            | "valueerror"
            | "stdclass"
    )
}

/// Adds the supported builtin SPL method owner for a receiver class or one of its parents.
pub(super) fn push_supported_builtin_spl_method_for_receiver(
    methods: &mut Vec<(String, String)>,
    module: &Module,
    class_name: &str,
    method_key: &str,
) {
    let mut current = Some(class_name);
    while let Some(name) = current {
        if is_supported_builtin_spl_method(name, method_key) {
            methods.push((name.to_string(), method_key.to_string()));
            return;
        }
        current = module
            .class_infos
            .get(name)
            .and_then(|class_info| class_info.parent.as_deref());
    }
}

/// Reports whether `class_name` is `ancestor` or one of its descendants in the module.
fn class_is_same_or_descendant(module: &Module, class_name: &str, ancestor: &str) -> bool {
    let ancestor_key = crate::names::php_symbol_key(ancestor.trim_start_matches('\\'));
    let mut visited = std::collections::HashSet::new();
    let mut current = Some(class_name.trim_start_matches('\\'));
    while let Some(name) = current {
        if !visited.insert(name) {
            return false;
        }
        if crate::names::php_symbol_key(name) == ancestor_key {
            return true;
        }
        current = module
            .class_infos
            .get(name)
            .and_then(|info| info.parent.as_deref())
            .map(|parent| parent.trim_start_matches('\\'));
    }
    false
}

/// Returns the class-name immediate attached to an instruction.
pub(in crate::ir_lower) fn class_data_name<'a>(
    module: &'a Module,
    inst: &crate::ir::Instruction,
) -> Option<&'a str> {
    let Some(Immediate::Data(data)) = inst.immediate else {
        return None;
    };
    module
        .data
        .class_names
        .get(data.as_raw() as usize)
        .map(String::as_str)
}

/// Parses dynamic object factory fallback and required-parent metadata.
pub(in crate::ir_lower) fn dynamic_object_new_metadata_names<'a>(
    module: &'a Module,
    inst: &crate::ir::Instruction,
) -> Option<(&'a str, &'a str)> {
    class_data_name(module, inst)?.split_once('|')
}

/// Returns the string immediate attached to an instruction.
pub(in crate::ir_lower) fn string_data_name<'a>(
    module: &'a Module,
    inst: &crate::ir::Instruction,
) -> Option<&'a str> {
    let Some(Immediate::Data(data)) = inst.immediate else {
        return None;
    };
    module
        .data
        .strings
        .get(data.as_raw() as usize)
        .map(String::as_str)
}

/// Normalizes a PHP method name for metadata lookups.
pub(in crate::ir_lower) fn php_method_key(method_name: &str) -> String {
    crate::names::php_symbol_key(method_name)
}

/// Lowers a constructor-padding thunk for every (class, argument count) a dynamic `new` can reach.
///
/// Runs after `main` because the argument counts are read off the LOWERED instructions: a
/// `new $c($a)` site carries its operands, and codegen will later dispatch that site across every
/// candidate class. A class whose constructor declares more parameters than the site passes needs
/// its defaults filled in, and only a thunk lowered here can do that — see
/// `function::lower_dynamic_constructor_thunk`.
///
/// The pass is bounded by the sites actually present: one thunk per (class, argc) pair, and only
/// for classes that can pad. A program with no dynamic `new` lowers nothing.
pub(super) fn lower_dynamic_constructor_thunks(
    module: &mut Module,
    check_result: &CheckResult,
    constants: &crate::types::GlobalConstants,
    fiber_return_sigs: &std::collections::HashMap<String, crate::types::FunctionSig>,
) {
    let mut arg_counts = BTreeSet::new();
    for function in all_lowered_functions(module) {
        for inst in &function.instructions {
            // `new $class(...)` lowers to DynamicObjectNewMixed; `new static(...)` and a named
            // dynamic `new` lower to DynamicObjectNew. Both pick a constructor at run time, so
            // both need padding thunks for the defaults the call site omits (#797).
            if !matches!(inst.op, Op::DynamicObjectNewMixed | Op::DynamicObjectNew) {
                continue;
            }
            // A runtime argument container carries its arguments dynamically; there is no static
            // count to pad against, and codegen does not build fixed candidates for it either.
            if matches!(inst.immediate, Some(Immediate::Bool(true))) {
                continue;
            }
            arg_counts.insert(inst.operands.len().saturating_sub(1));
        }
    }
    if arg_counts.is_empty() {
        return;
    }
    // The MODULE's ClassInfo, not the checker's: codegen forms the thunk symbol from
    // `module.class_infos[..].class_id`, and looking the class up anywhere else risks naming a
    // symbol nothing will call.
    //
    // `class_infos` is a randomly seeded `HashMap`; thunks are appended to `module.functions` in
    // this loop's order, which fixes function order and every later global label number. Sort by
    // class name so the same program always lowers to the same module.
    let mut classes = module
        .class_infos
        .iter()
        .map(|(name, info)| (name.clone(), info.clone()))
        .collect::<Vec<_>>();
    classes.sort_by(|left, right| left.0.cmp(&right.0));
    for (class_name, class_info) in classes {
        if !is_dynamic_new_mixed_metadata_candidate(&class_name) {
            continue;
        }
        for &provided_args in &arg_counts {
            function::lower_dynamic_constructor_thunk(
                &class_name,
                &class_info,
                provided_args,
                module,
                check_result,
                constants,
                fiber_return_sigs,
            );
        }
    }
}
