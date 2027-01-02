//! Purpose:
//! Selects runtime class and interface metadata and validates emitted method coverage.
//!
//! Called from:
//! - `super::super::finalize_user_asm()` while assembling runtime metadata tables.
//!
//! Key details:
//! - Expands throwable, reflection, inheritance, interface, and dynamic-instanceof dependencies.

use super::*;

/// Returns class metadata trimmed to method symbols emitted by the EIR backend.
pub(in crate::codegen) fn runtime_class_infos(module: &Module) -> HashMap<String, ClassInfo> {
    let emitted_methods = emitted_class_method_keys(module);
    let emitted_property_init_thunks = module
        .functions
        .iter()
        .filter(|function| is_property_init_thunk_function(function))
        .map(|function| function.name.as_str())
        .collect::<HashSet<_>>();
    let mut classes = module.class_infos.clone();
    for class_info in classes.values_mut() {
        class_info
            .method_impl_classes
            .retain(|method_name, impl_class| {
                emitted_methods.contains(&(impl_class.clone(), method_name.clone(), false))
            });
        class_info
            .static_method_impl_classes
            .retain(|method_name, impl_class| {
                emitted_methods.contains(&(impl_class.clone(), method_name.clone(), true))
            });
        let property_init_thunk = format!("_class_propinit_{}", class_info.class_id);
        if !emitted_property_init_thunks.contains(property_init_thunk.as_str()) {
            class_info.defaults.fill(None);
        }
    }
    classes
}

std::thread_local! {
    /// The module whose referenced-class answer is memoized for the compile in progress on this
    /// thread, with the answer once it has been computed. Set only while a `ClassNameScope` lives.
    static CLASS_NAME_SCOPE: std::cell::RefCell<Option<(usize, Option<HashSet<String>>)>> =
        const { std::cell::RefCell::new(None) };
    /// Counts full `runtime_referenced_class_names` computations on this thread (tests only).
    #[cfg(test)]
    static CLASS_NAME_COMPUTATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Counts `emitted_class_method_keys` builds on this thread (tests only).
    #[cfg(test)]
    static EMITTED_KEY_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Returns how many times the referenced-class set was fully computed on this thread.
#[cfg(test)]
pub(in crate::codegen) fn class_name_computations() -> usize {
    CLASS_NAME_COMPUTATIONS.with(|count| count.get())
}

/// Returns how many times the emitted-method key table was built on this thread.
#[cfg(test)]
pub(in crate::codegen) fn emitted_key_builds() -> usize {
    EMITTED_KEY_BUILDS.with(|count| count.get())
}

/// Memoizes `runtime_referenced_class_names` for one module while the guard lives.
///
/// The set is a pure function of the immutable `&Module` that codegen borrows for the whole
/// compile, yet the frame, web, static-member and metadata emitters each asked for it again and
/// every ask rescanned all functions and classes. The guard is keyed by module address and
/// restores the previous scope on drop, so nested or sequential compiles never see a stale set.
pub(in crate::codegen) struct ClassNameScope {
    previous: Option<(usize, Option<HashSet<String>>)>,
}

impl ClassNameScope {
    /// Starts memoizing the referenced-class set of `module` on this thread.
    pub(in crate::codegen) fn enter(module: &Module) -> Self {
        let previous = CLASS_NAME_SCOPE
            .with(|scope| scope.borrow_mut().replace((module as *const Module as usize, None)));
        Self { previous }
    }
}

impl Drop for ClassNameScope {
    /// Restores the scope that was active before this one.
    fn drop(&mut self) {
        let previous = self.previous.take();
        CLASS_NAME_SCOPE.with(|scope| *scope.borrow_mut() = previous);
    }
}

/// Returns classes that EIR object allocation or named `instanceof` can reference at runtime.
///
/// Inside a `ClassNameScope` for `module` the set is computed once and cloned afterwards.
pub(in crate::codegen) fn runtime_referenced_class_names(module: &Module) -> HashSet<String> {
    let key = module as *const Module as usize;
    let cached = CLASS_NAME_SCOPE.with(|scope| match &*scope.borrow() {
        Some((scoped, Some(names))) if *scoped == key => Some(names.clone()),
        _ => None,
    });
    if let Some(names) = cached {
        return names;
    }
    let names = compute_runtime_referenced_class_names(module);
    CLASS_NAME_SCOPE.with(|scope| {
        if let Some((scoped, slot)) = &mut *scope.borrow_mut() {
            if *scoped == key {
                *slot = Some(names.clone());
            }
        }
    });
    names
}

/// Scans the module for every class that EIR object allocation or named `instanceof` can reference.
fn compute_runtime_referenced_class_names(module: &Module) -> HashSet<String> {
    #[cfg(test)]
    CLASS_NAME_COMPUTATIONS.with(|count| count.set(count.get() + 1));
    let mut names = HashSet::new();
    if module.functions.iter().any(|function| function.signature.as_ref().is_some_and(|signature|
        signature.param_attributes.iter().flatten().flat_map(|group| &group.attributes)
            .any(|attribute| attribute.name.as_canonical().eq_ignore_ascii_case("SensitiveParameter")))) {
        names.insert("SensitiveParameterValue".to_string());
    }
    if module_contains_generator(module) {
        names.insert("Generator".to_string());
    }
    if module_uses_dynamic_instanceof(module) {
        names.extend(dynamic_instanceof_class_names(module));
    }
    for class_name in referenced_static_property_class_names(module) {
        if module.class_infos.contains_key(&class_name) {
            names.insert(class_name);
        }
    }
    for class_name in referenced_static_method_class_names(module) {
        if module.class_infos.contains_key(&class_name) {
            names.insert(class_name);
        }
    }
    names.extend(runtime_selected_static_class_names(module));
    for class_name in referenced_class_data_names(module) {
        if module.class_infos.contains_key(&class_name) {
            names.insert(class_name);
        }
    }
    for class_name in referenced_dynamic_object_new_class_names(module) {
        if module.class_infos.contains_key(&class_name) {
            names.insert(class_name);
        }
    }
    for class_name in referenced_class_name_lookup_builtin_names(module) {
        if module.class_infos.contains_key(&class_name) {
            names.insert(class_name);
        }
    }
    for class_name in referenced_stream_registration_class_names(module) {
        if let Some(canonical) = canonical_module_class_name(module, &class_name) {
            names.insert(canonical);
        }
    }
    for class_name in referenced_scoped_constant_class_names(module) {
        if module.class_infos.contains_key(&class_name) {
            names.insert(class_name);
        }
    }
    names.extend(static_default_enum_class_names(module));
    seed_runtime_throwable_class_names(module, &mut names);
    seed_runtime_stdclass_name(module, &mut names);
    seed_runtime_directory_class_name(module, &mut names);
    seed_builtin_reflection_class_names(module, &mut names);
    expand_class_dependencies(&mut names, &module.class_infos);
    names
}

/// Keeps `Directory`, which `__rt_dir` stamps from `_directory_class_id` with no EIR class
/// reference. The checker registers the class only for a program that can reach `dir()`, names
/// the class, or introspects, so its presence is the condition.
fn seed_runtime_directory_class_name(module: &Module, names: &mut HashSet<String>) {
    if module.class_infos.contains_key("Directory") {
        names.insert("Directory".to_string());
    }
}

/// Returns whether emitted EIR can deserialize a runtime-selected declared class.
///
/// `unserialize()` resolves serialized class names and `allowed_classes` object
/// entries through dense class-id metadata, so its indirect runtime dispatch
/// requires every declared class to remain represented in those tables.
pub(in crate::codegen) fn module_uses_unserialize(module: &Module) -> bool {
    module.can_hydrate_objects()
}

/// Returns enums whose singletons static property defaults materialize outside EIR.
///
/// `main`'s prologue stores those defaults directly, so no `ScopedConstantGet` names the enum
/// and the dense class-name table would otherwise drop it: `var_dump()` of the stored case then
/// printed an anonymous `object()`. Every singleton the default reads is kept, including
/// reads behind a folded scalar such as `E::A ? 1 : 2`.
fn static_default_enum_class_names(module: &Module) -> HashSet<String> {
    let mut names = HashSet::new();
    for (class_name, class_info) in &module.class_infos {
        let context = crate::codegen::const_default_values::ConstDefaultContext::for_class(module, class_name);
        for default in class_info.static_defaults.iter().flatten() {
            let reads = crate::codegen::const_default_values::resolve_enum_case_default(default, &context)
                .map(|value| value.evaluated)
                .or_else(|| crate::codegen::const_default_values::resolve_enum_read_scalar_default(default, &context)
                    .map(|(_, reads)| reads))
                .unwrap_or_default();
            names.extend(reads.into_iter().map(|(enum_name, _)| enum_name)
                .filter(|enum_name| module.class_infos.contains_key(enum_name)));
        }
    }
    names
}

// The eager enum-singleton reachability scan that used to live here is gone.
// It existed only to keep `main`'s prologue from allocating a case object (and
// burning an object handle) for an enum user code never touched. Cases are now
// materialized lazily on first evaluation by `crate::codegen::enum_singletons`,
// so an unreferenced enum costs nothing and no reachability analysis is needed.

/// Adds builtin throwable classes that runtime helpers can materialize without EIR class references.
pub(in crate::codegen) fn seed_runtime_throwable_class_names(module: &Module, names: &mut HashSet<String>) {
    if names.contains("Fiber") && module.class_infos.contains_key("FiberError") {
        names.insert("FiberError".to_string());
    }
    // WHAT BELONGS IN THIS LIST. Only a class some helper can MATERIALIZE without an EIR
    // class reference — everything a program names is already covered by the referenced-name
    // scans above and by `expand_class_dependencies` below. The authority on "can be
    // materialized" is the class-id symbol table in `codegen_support::runtime::data::user`:
    // a helper stamps `[obj+0]` from a `_*_class_id` symbol, so a throwable with no such
    // symbol has no unreferenced producer anywhere in the runtime.
    for class_name in [
        "Throwable",
        "Error",               // _spl_error_class_id
        "TypeError",           // _spl_type_error_class_id
        "ArgumentCountError",  // _spl_argument_count_error_class_id, including dynamic mbstring calls
        "ValueError",          // _spl_value_error_class_id
        "ArithmeticError",     // _spl_arithmetic_error_class_id
        "ReflectionException", // _spl_reflection_exception_class_id
        "DivisionByZeroError", // _spl_division_by_zero_error_class_id
        "JsonException",       // _json_exception_class_id
        // `JsonException extends Exception` DIRECTLY, as in reference PHP, so the ancestor
        // expansion brings Exception back regardless; naming it here only states the dependency
        // the catch-time walk relies on. (It also has `_exception_class_id` of its own.)
        "Exception",
    ] {
        if module.class_infos.contains_key(class_name) {
            names.insert(class_name.to_string());
        }
    }
    // `__rt_assert` stamps AssertionError from `_assertion_error_class_id`. The checker only
    // registers the class for a program that calls `assert` (or names the class, or reaches
    // every builtin through eval, introspection or a dynamic `new`), so its presence is the
    // condition.
    if module.class_infos.contains_key("AssertionError") {
        names.insert("AssertionError".to_string());
    }
    // UnhandledMatchError has no id symbol: a match with no arm and no default ends in
    // `Terminator::Fatal` (`ir_lower::expr::match_expr`), not a throw. Reference PHP throws a
    // catchable `UnhandledMatchError` there, so this is a real gap; closing it will add an EIR
    // reference, which is exactly what makes the class survive this gate.
    // A program that names it still gets it — `throw new UnhandledMatchError(...)` is an EIR
    // reference. Only eval can conjure one from a string with nothing to scan, and the eval
    // constructor bridge emits helpers for the whole family (see
    // `codegen::eval_constructor_helpers::BUILTIN_THROWABLE_CONSTRUCTOR_CLASSES`).
    if module.required_runtime_features.eval_bridge {
        for class_name in [
            "AssertionError", "UnhandledMatchError", "ClosedGeneratorException",
            "CompileError", "ParseError", "RequestParseBodyException",
        ] {
            if module.class_infos.contains_key(class_name) {
                names.insert(class_name.to_string());
            }
        }
    }
    // THE SECOND HALF OF THE SAME GATE. `codegen_support::emitted_classes` decides which class
    // descriptors exist at all; this decides which of them the runtime tables carry. Both seed
    // the throwable hierarchy, so narrowing one alone changes nothing — measured, after gating
    // only the other: 7,990 lines before, 7,990 after.
    //
    // The condition matches that one exactly: these five are thrown by id from SPL container
    // helpers only. RuntimeException is one of them and has no other producer — it used to come
    // back through the ancestor expansion because `JsonException extends RuntimeException`, which
    // was elephc's own invention; reference PHP puts JsonException directly under Exception. See
    // `emitted_classes` for the full reasoning and for why getting it wrong is loud rather than
    // silent.
    if ["SplDoublyLinkedList", "SplFixedArray", "IteratorIterator"]
        .iter()
        .any(|name| module.class_infos.contains_key(*name))
    {
        for class_name in [
            "LogicException",
            "RuntimeException",
            "InvalidArgumentException",
            "OutOfBoundsException",
            "OutOfRangeException",
        ] {
            if module.class_infos.contains_key(class_name) {
                names.insert(class_name.to_string());
            }
        }
    }
    if module.class_infos.contains_key("ReflectionClass") {
        names.insert("ReflectionException".to_string());
    }
}

/// Adds builtin `stdClass` metadata for runtime helpers that materialize dynamic objects.
pub(in crate::codegen) fn seed_runtime_stdclass_name(module: &Module, names: &mut HashSet<String>) {
    if module.class_infos.contains_key("stdClass") {
        names.insert("stdClass".to_string());
    }
}

/// Adds builtin reflection classes whose objects can be materialized by metadata helpers.
pub(in crate::codegen) fn seed_builtin_reflection_class_names(module: &Module, names: &mut HashSet<String>) {
    for class_name in [
        "ReflectionAttribute",
        "ReflectionClass",
        "ReflectionObject",
        "ReflectionEnum",
        "ReflectionClassConstant",
        "ReflectionEnumBackedCase",
        "ReflectionEnumUnitCase",
        "ReflectionMethod",
        "ReflectionProperty",
        "ReflectionFunction",
        "ReflectionParameter",
        "ReflectionNamedType",
        "ReflectionUnionType",
        "ReflectionIntersectionType",
    ] {
        let emitted_natively = module.class_methods.iter().any(|function| {
            current_function_class(function)
                .is_some_and(|owner| php_symbol_key(owner) == php_symbol_key(class_name))
        });
        if module.class_infos.contains_key(class_name)
            && (module.required_runtime_features.eval_bridge || emitted_natively)
        {
            names.insert(class_name.to_string());
        }
    }
    // ReflectionEnum owner construction eagerly materializes one internal case object per enum
    // case, even when user code never calls getCases(). Keep both layouts available; only one
    // family can be instantiated for a given enum, depending on whether it is backed.
    if names.contains("ReflectionEnum") {
        for case_class in ["ReflectionEnumBackedCase", "ReflectionEnumUnitCase"] {
            if module.class_infos.contains_key(case_class) {
                names.insert(case_class.to_string());
            }
        }
    }
}

/// Returns true when any EIR function is emitted through the generator bridge.
pub(in crate::codegen) fn module_contains_generator(module: &Module) -> bool {
    module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
        .any(|function| function.flags.is_generator)
}

/// Returns interface metadata needed by named `instanceof` and emitted class metadata.
pub(in crate::codegen) fn runtime_referenced_interfaces(
    module: &Module,
    class_names: &HashSet<String>,
) -> HashMap<String, InterfaceInfo> {
    let mut names = HashSet::new();
    if module.required_runtime_features.eval_bridge {
        names.extend(module.interface_infos.keys().cloned());
    }
    if module_uses_dynamic_instanceof(module) {
        names.extend(dynamic_instanceof_interface_names(module));
    }
    for class_name in referenced_class_data_names(module) {
        if module.interface_infos.contains_key(&class_name) {
            names.insert(class_name);
        }
    }
    for class_name in class_names {
        if let Some(class_info) = module.class_infos.get(class_name) {
            names.extend(class_info.interfaces.iter().cloned());
        }
    }
    expand_interface_dependencies(&mut names, &module.interface_infos);
    names
        .into_iter()
        .filter_map(|name| {
            module
                .interface_infos
                .get(&name)
                .cloned()
                .map(|info| (name, info))
        })
        .collect()
}

/// Returns whether any lowered EIR function uses dynamic `instanceof`.
pub(in crate::codegen) fn module_uses_dynamic_instanceof(module: &Module) -> bool {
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
        if function
            .instructions
            .iter()
            .any(|inst| matches!(inst.op, Op::InstanceOfDynamic))
        {
            return true;
        }
    }
    false
}

/// Returns class names safe to include in dynamic lookup metadata for the current EIR slice.
pub(in crate::codegen) fn dynamic_instanceof_class_names(module: &Module) -> HashSet<String> {
    // The emitted-method table is the same for every class, so it is built once, not per class.
    let emitted_methods = emitted_class_method_keys(module);
    module
        .class_infos
        .keys()
        .filter(|name| {
            // Optional PHAR classes carry method bodies that call the phar bridge. A program
            // that only performs a dynamic `instanceof`/`is_a()` has not asked for that bridge,
            // so keep those classes out of the broad metadata set instead of emitting methods
            // whose bridge symbols will not be linked.
            (module.required_runtime_features.phar_archive
                || !crate::codegen_support::is_phar_bridge_backed_class_name(name))
                && class_metadata_supported_for_dynamic_instanceof(name, module, &emitted_methods)
        })
        .cloned()
        .collect()
}

/// Returns the classes a callable named at run time can select a static method of.
///
/// `$class::make()`, `call_user_func([$class, 'make'])` and `Closure::fromCallable()` name no class
/// in EIR, yet the method they run may read `static::class` from the class-name table.
fn runtime_selected_static_class_names(module: &Module) -> HashSet<String> {
    let selects = module.functions.iter().chain(&module.class_methods).chain(&module.closures)
        .flat_map(|function| function.instructions.iter().map(move |inst| (function, inst)))
        .any(|(function, inst)| {
            matches!(inst.op, Op::CallableDescriptorInvoke | Op::NormalizeCallable)
                && inst.operands.first().and_then(|callable| function.value(*callable))
                    .is_some_and(|callable| callable.php_type != PhpType::Callable)
        });
    if !selects {
        return HashSet::new();
    }
    let emitted = emitted_class_method_keys(module);
    module.class_infos.iter()
        .filter(|(name, info)| {
            info.static_method_impl_classes.iter()
                .any(|(method, owner)| emitted.contains(&(owner.clone(), method.clone(), true)))
                && class_metadata_supported_for_dynamic_instanceof(name, module, &emitted)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// Returns interface names safe to include in dynamic lookup metadata for the current EIR slice.
pub(in crate::codegen) fn dynamic_instanceof_interface_names(module: &Module) -> HashSet<String> {
    module
        .interface_infos
        .keys()
        .filter(|name| {
            interface_metadata_supported_for_dynamic_instanceof(name, &module.interface_infos)
        })
        .cloned()
        .collect()
}

/// Returns true when class metadata can be emitted for dynamic `instanceof` lookup.
pub(in crate::codegen) fn class_metadata_supported_for_dynamic_instanceof(
    class_name: &str,
    module: &Module,
    emitted_methods: &HashSet<(String, String, bool)>,
) -> bool {
    let mut seen = HashSet::new();
    let mut current = Some(class_name);
    while let Some(name) = current {
        if !seen.insert(name.to_string()) {
            return false;
        }
        let Some(class_info) = module.class_infos.get(name) else {
            return false;
        };
        if !class_interfaces_supported_for_dynamic_instanceof(class_info, &module.interface_infos) {
            return false;
        }
        if !class_method_symbols_supported(
            class_info,
            name,
            false,
            &class_info.vtable_methods,
            &class_info.method_impl_classes,
            emitted_methods,
        ) {
            return false;
        }
        if !class_method_symbols_supported(
            class_info,
            name,
            true,
            &class_info.static_vtable_methods,
            &class_info.static_method_impl_classes,
            emitted_methods,
        ) {
            return false;
        }
        current = class_info.parent.as_deref();
    }
    true
}

/// Returns class-method symbols emitted by the EIR backend.
pub(in crate::codegen) fn emitted_class_method_keys(module: &Module) -> HashSet<(String, String, bool)> {
    #[cfg(test)]
    EMITTED_KEY_BUILDS.with(|count| count.set(count.get() + 1));
    let mut keys = eir_class_method_keys(module);
    for wrapper in intrinsic_method_wrapper_specs(module) {
        keys.insert((wrapper.class_name, wrapper.method_key, wrapper.is_static));
    }
    keys
}

/// Returns class-method symbols backed by actual lowered EIR functions.
pub(in crate::codegen) fn eir_class_method_keys(module: &Module) -> HashSet<(String, String, bool)> {
    module
        .class_methods
        .iter()
        .filter_map(|function| {
            let (class_name, method_name) = function.name.rsplit_once("::")?;
            Some((
                class_name.to_string(),
                crate::names::php_symbol_key(method_name),
                function.flags.is_static,
            ))
        })
        .collect()
}

/// Returns true when all vtable methods resolve to emitted EIR method symbols.
pub(in crate::codegen) fn class_method_symbols_supported(
    class_info: &ClassInfo,
    fallback_class: &str,
    is_static: bool,
    methods: &[String],
    impl_classes: &HashMap<String, String>,
    emitted_methods: &HashSet<(String, String, bool)>,
) -> bool {
    methods.iter().all(|method_name| {
        // A slot retired by a widening override is backed by the adapter EIR always lowers
        // beside its method, so it is supported exactly when the method's own slot is.
        let method_name = class_info
            .narrowed_slots(is_static)
            .get(method_name)
            .map_or(method_name, |slot| &slot.method);
        let impl_class = impl_classes
            .get(method_name)
            .map(String::as_str)
            .unwrap_or(fallback_class);
        let key = (impl_class.to_string(), method_name.clone(), is_static);
        emitted_methods.contains(&key)
            || (!is_static
                && class_info.methods.contains_key(method_name)
                && emitted_methods.contains(&(impl_class.to_string(), method_name.clone(), false)))
    })
}

/// Returns true when implemented interfaces do not require missing method wrappers.
pub(in crate::codegen) fn class_interfaces_supported_for_dynamic_instanceof(
    class_info: &ClassInfo,
    interfaces: &HashMap<String, InterfaceInfo>,
) -> bool {
    class_info
        .interfaces
        .iter()
        .all(|name| interface_metadata_supported_for_dynamic_instanceof(name, interfaces))
}

/// Returns true when interface metadata does not require wrapper symbols missing from EIR output.
pub(in crate::codegen) fn interface_metadata_supported_for_dynamic_instanceof(
    interface_name: &str,
    interfaces: &HashMap<String, InterfaceInfo>,
) -> bool {
    let mut seen = HashSet::new();
    let mut stack = vec![interface_name];
    while let Some(name) = stack.pop() {
        if !seen.insert(name.to_string()) {
            continue;
        }
        let Some(interface_info) = interfaces.get(name) else {
            return false;
        };
        if !interface_info.method_order.is_empty() {
            return false;
        }
        stack.extend(interface_info.parents.iter().map(String::as_str));
    }
    true
}

/// Adds parent classes needed by runtime class-id tables.
pub(in crate::codegen) fn expand_class_dependencies(names: &mut HashSet<String>, classes: &HashMap<String, ClassInfo>) {
    loop {
        let mut changed = false;
        let snapshot = names.iter().cloned().collect::<Vec<_>>();
        for class_name in snapshot {
            if let Some(parent) = classes
                .get(&class_name)
                .and_then(|class_info| class_info.parent.as_ref())
            {
                changed |= names.insert(parent.clone());
            }
        }
        if !changed {
            break;
        }
    }
}

/// Adds parent interfaces needed by runtime interface matching tables.
pub(in crate::codegen) fn expand_interface_dependencies(
    names: &mut HashSet<String>,
    interfaces: &HashMap<String, InterfaceInfo>,
) {
    loop {
        let mut changed = false;
        let snapshot = names.iter().cloned().collect::<Vec<_>>();
        for interface_name in snapshot {
            if let Some(interface_info) = interfaces.get(&interface_name) {
                for parent in &interface_info.parents {
                    changed |= names.insert(parent.clone());
                }
            }
        }
        if !changed {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::codegen::platform::Target;

    /// Builds a program with `classes` classes, static properties, and a dynamic `instanceof`.
    fn program(classes: usize) -> String {
        let mut source = String::from("<?php\ninterface Marker {}\n");
        for index in 0..classes {
            source.push_str(&format!(
                "class K{index} implements Marker {{ public static int $n = {index}; public function id(): int {{ return {index}; }} }}\n"
            ));
        }
        source.push_str("function probe(object $o, string $cls): bool { return $o instanceof $cls; }\n");
        source.push_str("var_dump(probe(new K0, 'Marker'), K0::$n);\n");
        source
    }

    /// Generates user assembly for `source` and returns how often the referenced-class set was
    /// computed and how often the emitted-method key table was built while doing so.
    fn scans(source: &str) -> (usize, usize) {
        let mut module = crate::ir_lower::tests::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse("linux-x86_64").expect("supported target"),
        );
        crate::ir_passes::optimize_module(&mut module);
        let classes_before = super::class_name_computations();
        let keys_before = super::emitted_key_builds();
        crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("assembly");
        (
            super::class_name_computations() - classes_before,
            super::emitted_key_builds() - keys_before,
        )
    }

    /// The referenced-class set is computed once per generation however many emitters ask for it,
    /// and the emitted-method table behind dynamic `instanceof` is built once, not once per class.
    #[test]
    fn class_scans_run_once_per_module() {
        let (few_classes, few_keys) = scans(&program(3));
        let (many_classes, many_keys) = scans(&program(24));
        assert_eq!(few_classes, 1, "the referenced-class set is computed once");
        assert_eq!(many_classes, 1);
        assert_eq!(few_keys, many_keys, "key-table builds must not grow with the class count");
    }
}
