//! Purpose:
//! Orchestrates the type-checker pipeline after parsing and name resolution.
//! Sequences initialization, declaration collection, top-level checking, externs, and function bodies.
//!
//! Called from:
//! - `crate::types::check()`
//!
//! Key details:
//! - Ordering is semantic: schemas and builtin metadata must exist before bodies and call sites are validated.

use std::collections::{HashMap, HashSet};

use crate::codegen::platform::Target;
use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Program, StmtKind};
use crate::types::{
    traits::{final_abstract_import_overrides, flatten_classes, FlattenedClass},
    TypeEnv,
};

use super::builtin_class_gate::{
    program_may_reference_fiber, program_may_reference_generator, program_may_reference_user_filter,
    throwables_to_register,
};
use super::builtin_types::{
    inject_builtin_date_period, inject_builtin_datetime, inject_builtin_reflection,
    program_may_reference_datetime, program_may_reference_reflection,
    inject_builtin_throwables,
    patch_builtin_exception_signatures,
    patch_builtin_fiber_signatures, patch_builtin_reflection_signatures,
    patch_magic_method_signatures, InterfaceDeclInfo,
};
use super::builtin_enums::inject_builtin_enums;
use super::builtin_interfaces::{apply_implicit_stringable_interfaces, inject_builtin_interfaces};
use super::builtin_iterators::{inject_builtin_iterators, patch_builtin_generator_signatures};
use super::builtin_json::{inject_builtin_json_interfaces, patch_builtin_json_signatures};
use super::builtin_spl_classes::{
    inject_builtin_spl_classes, patch_builtin_spl_storage_signatures,
};
use super::builtin_spl_exceptions::inject_builtin_spl_exceptions;
use super::builtin_stdclass::inject_builtin_stdclass;
use super::builtin_user_filter::inject_builtin_user_filter;
use super::schema::{
    build_class_info_recursive, build_enum_info, build_interface_info_recursive,
    collect_global_constants, declaration_positions, declaration_statement_positions,
    drop_unresolvable_attribute_arg_refs, position_of, validate_deferred_class_constants,
    validate_deferred_declaration_defaults, validate_trait_requirements,
    expand_enum_interfaces, reject_forbidden_magic_methods, validate_enum_interface_contracts,
    validate_trait_property_defaults, EnumBuildError, LinkOrder,
};
use super::yield_validation::validate_yield_contexts;
use super::{CheckOptions, Checker};

mod constants;
mod declaration_metadata;
mod externs;
mod functions;
mod init;
mod redeclarations;
mod top_level;

use declaration_metadata::{
    collect_declared_trait_constants, collect_declared_trait_methods,
    collect_declared_trait_names, flatten_enum_methods,
    substitute_relative_class_types_in_constants,
    substitute_relative_class_types_in_flattened,
    substitute_relative_class_types_in_flattened_enums,
    substitute_relative_class_types_in_methods,
};

/// Orchestrates the full type-checker pipeline after parsing and name resolution.
///
/// Initializes the `Checker` and `TypeEnv`, then runs in order:
/// 1. Yield-context validation
/// 2. Function-declaration collection
/// 3. Class/interface map construction (including builtins via injection)
/// 4. Recursive class/interface info building
/// 5. Enum declaration processing
/// 6. Builtin signature patching
/// 7. Extern declaration prescanning
/// 8. Top-level program checking (twice: initial pass for errors that stabilize, then final)
/// 9. Method body type-checking to stability
/// 10. Implicit Stringable interface application
/// 11. Re-walk of function bodies whose initial errors the final pass would drop as stale
///
/// Returns `Ok((Checker, TypeEnv))` on success or `Err(CompileError)` if any phase reports errors.
/// The `Checker` carries resolved class/interface/enum/function metadata; `TypeEnv` holds the global type environment.
/// `options` is copied onto the constructed `Checker` (e.g. `strict_locals`) before any phase runs.
///
/// The callee exception summaries the checker routes `try`/`catch` flow with are built before
/// any body is checked, but which arguments get a runtime scalar-parameter check (and so can
/// throw `TypeError`) is only known once bodies are typed. When a pass that entered a `try`
/// recorded, inside a callable body, guarded arguments its summaries did not include, the
/// whole check runs again with those arguments installed, until no new one appears. The
/// recorded set only grows, so this terminates. A program without such arguments, or without
/// any `try`, is checked once: a top-level guarded call is in no callee summary, and a `try`
/// sees its own guarded calls through the sites recorded so far in the same pass.
pub(super) fn check_types_impl(
    program: &Program,
    target: Target,
    options: CheckOptions,
    generics: &crate::generics::GenericContext,
) -> Result<(Checker, TypeEnv), CompileError> {
    let mut seed: HashSet<crate::span::Span> = HashSet::new();
    loop {
        // Held across the pass: the summaries are built under it, and the checker also
        // evaluates directly invoked closure bodies through it while it walks a `try`.
        let _installed = crate::optimize::install_scalar_guard_arg_sites(seed.clone());
        let mut checker = Checker::new(target);
        let result = check_types_pass(&mut checker, program, options, generics);
        if checker.entered_exception_region
            && !checker.summary_scalar_guard_arg_sites.is_subset(&seed)
        {
            seed.extend(checker.summary_scalar_guard_arg_sites.iter().copied());
            continue;
        }
        return result.map(|global_env| (checker, global_env));
    }
}

/// One checker pass of [`check_types_impl`] over a fresh `checker`.
fn check_types_pass(
    checker: &mut Checker,
    program: &Program,
    options: CheckOptions,
    generics: &crate::generics::GenericContext,
) -> Result<TypeEnv, CompileError> {
    let mut checker = checker;
    checker.strict_locals = options.strict_locals;
    // Installed BEFORE any body is walked, because `new Box(5)` is resolved while walking one.
    // Empty on every path that does not run `generics::monomorphize`, which is what makes those
    // paths behave exactly as they did before this feature.
    checker.class_templates = generics.class_templates.clone();
    checker.method_templates = generics.method_templates.clone();
    // Program-wide and computed once, BEFORE any body is walked: the top-level `unset` that has to
    // consult it can sit textually above the `function w() { global $a; }` that makes the name
    // program-global. Shared with EIR lowering's `all_global_var_names` so the two sides cannot
    // drift — see `crate::global_decls`, whose preamble also records the measured reason the veto
    // must NOT see further than lowering does.
    checker.program_global_names = crate::global_decls::collect_global_var_names(program);
    // Which functions a callback can reach without a visible call, known before any body is
    // walked for the same reason: a callable parameter's record must account for every
    // caller, and a caller can sit textually after the body it feeds.
    let reach_usage = crate::optimize::reachability::usage::scan_program(program);
    // Interpreted code reaches a compiled function only by name, and a literal fragment that
    // parses names what it calls (`indirect_functions` holds those). What stays global is code
    // whose names are unreadable (an eval of a runtime string) and Reflection that can run a
    // function with an argument list nothing visible built; merely using Reflection to
    // inspect does not count.
    checker.callbacks_reach_from_unseen_code = reach_usage.hazards.unseen_callers
        || (reach_usage.hazards.reflection_callable_class
            && reach_usage.hazards.reflection_invoke_name);
    checker.indirect_function_names = reach_usage.indirect_functions;
    let mut errors = Vec::new();

    errors.extend(validate_yield_contexts(program));
    errors.extend(validate_trait_property_defaults(program));

    constants::prescan(&mut checker, program);
    checker.collect_function_decls(program, &mut errors);

    // The errors PHP raises while it compiles (an early-bound class, a parentless interface) or
    // declares (every other class, interface, trait and enum) a declaration, each with when PHP
    // reports it, sorted once every declaration is linked so the first is PHP's. It starts with
    // the declarations that reuse a name PHP binds to another one, which every pass below skips.
    let redeclarations::Redeclarations { rejected, errors: redeclaration_errors } =
        redeclarations::redeclarations(program);
    let order = declaration_order(program, &rejected);
    let positions = declaration_positions(program, &rejected);
    let statement_positions = declaration_statement_positions(program);
    let mut linked: Vec<(LinkOrder, CompileError)> = redeclaration_errors;
    let (mut flattened_classes, mut flattened_enums, flatten_errors, final_abstract_imports) =
        flatten_classes(program, &rejected);
    errors.extend(flatten_errors);
    (checker.trait_imported_properties, checker.trait_imported_constructors) =
        super::schema::collect_trait_default_origins(program, &flattened_classes);
    checker.trait_method_requirements =
        super::schema::collect_trait_method_requirements(program, &flattened_classes);
    checker.trait_property_origins = super::schema::collect_trait_property_origins(program);
    // A prelude parsed from PHP text gives its classes real spans, so the statement's source
    // mode is what tells them apart from the program's own classes (`ClassInfo::is_internal`).
    checker.internal_class_decls = program
        .iter()
        .filter(|stmt| stmt.source_mode == crate::source::SourceMode::Internal)
        .filter_map(|stmt| match &stmt.kind {
            StmtKind::ClassDecl { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    // Resolve the relative class types `self`/`static`/`parent` in every member type annotation
    // now that inheritance and trait flattening have settled the concrete enclosing class. This
    // single pass feeds the schema signatures, the body-check pass, and codegen (which all read
    // the flattened method/property declarations), so no later stage sees a symbolic `self`.
    substitute_relative_class_types_in_flattened(&mut flattened_classes);
    substitute_relative_class_types_in_flattened_enums(&mut flattened_enums);
    let declared_traits = collect_declared_trait_names(program);
    let declared_trait_methods = collect_declared_trait_methods(program);
    let declared_trait_constants = collect_declared_trait_constants(program);
    let mut class_map = HashMap::new();
    for class in flattened_classes.iter().filter(|class| !rejected.contains(&class.span)) {
        class_map.insert(class.name.clone(), class.clone());
    }
    let mut interface_map: HashMap<String, InterfaceDeclInfo> = HashMap::new();
    checker.declared_classes = class_map.keys().cloned().collect();
    for stmt in program.iter().filter(|stmt| !rejected.contains(&stmt.span)) {
        if let StmtKind::InterfaceDecl {
            generics: _,
            name,
            extends,
            properties,
            methods,
            constants,
        } = &stmt.kind
        {
            // A clash among the program's own declarations is already decided; this catches a
            // class the program declares elsewhere (not at the top level).
            let interface_key = php_symbol_key(name);
            if interface_map
                .keys()
                .any(|existing| php_symbol_key(existing) == interface_key)
                || class_map
                    .keys()
                    .any(|existing| php_symbol_key(existing) == interface_key)
            {
                linked.push((
                    (true, statement_positions.get(&stmt.span).copied().unwrap_or(usize::MAX)),
                    CompileError::new(
                        stmt.span,
                        &format!("Duplicate interface declaration: {}", name),
                    ),
                ));
                continue;
            }
            // An interface has no single parent class, so `self`/`static` resolve to the interface
            // itself; `parent` is left untouched (it is meaningless in an interface contract).
            let mut interface_methods = methods.clone();
            let mut interface_constants = constants.clone();
            substitute_relative_class_types_in_methods(&mut interface_methods, name, None);
            substitute_relative_class_types_in_constants(&mut interface_constants, name, None);
            interface_map.insert(
                name.clone(),
                InterfaceDeclInfo {
                    name: name.clone(),
                    extends: extends
                        .iter()
                        .map(|name| name.as_str().to_string())
                        .collect(),
                    properties: properties.clone(),
                    methods: interface_methods,
                    span: stmt.span,
                    constants: interface_constants,
                },
            );
        }
    }
    // Both surface gates are pure functions of the program, and the throwable gate needs their
    // answers: SPL container helpers throw five exceptions by id and the Reflection helpers throw
    // ReflectionException, none of them naming a class any scan of the source can see. They are
    // computed here and reused at their own injection sites below.
    let register_spl = crate::types::checker::builtin_spl_classes::program_may_reference_spl(program);
    let register_reflection = program_may_reference_reflection(program);
    let mut wanted_throwables = throwables_to_register(program, register_spl, register_reflection);
    // Fiber and FiberError ride in the same set because `inject_builtin_throwables` owns their
    // declarations. Nothing raises a FiberError without a Fiber, so one answer covers both.
    if program_may_reference_fiber(program) {
        wanted_throwables.insert("Fiber".to_string());
        wanted_throwables.insert("FiberError".to_string());
    }
    if let Err(error) =
        inject_builtin_throwables(&mut interface_map, &mut class_map, &wanted_throwables)
    {
        errors.extend(error.flatten());
        return Err(CompileError::from_many(errors));
    }
    // The tz_prelude (injected upstream only when the program uses timezone
    // introspection) declares `timezone_location_get`. Its presence gates the
    // three `DateTimeZone` introspection methods, which reference the elephc_tz
    // bridge and must not be added — and linked — for every DateTimeZone program.
    let uses_tz_introspection = checker.has_function_decl_folded("timezone_location_get");
    // Pay-for-use, on the same reasoning and with the same loud failure mode as the SPL and
    // Reflection gates below: fifteen classes and an interface that the checker flattens,
    // patches and validates for a program that never writes a date type, each class also
    // claiming a slot in every dense `_class_*` metadata table — 76% of the type-check phase of
    // a trivial program. `program_may_reference_datetime` carries the measurement.
    // Gated at the call site rather than inside, because this injection has no redeclaration
    // check to keep running — it inserts only names the program has not already declared.
    let register_datetime = program_may_reference_datetime(program);
    if register_datetime {
        inject_builtin_datetime(&mut interface_map, &mut class_map, uses_tz_introspection);
    }
    if let Err(error) = inject_builtin_interfaces(&mut interface_map, &mut class_map) {
        errors.extend(error.flatten());
    }
    // DatePeriod implements Iterator (registered just above) and references DateTime/DateInterval,
    // so it can only be registered when they are.
    if register_datetime {
        inject_builtin_date_period(&mut class_map);
    }
    // Pay-for-use like the families around it, but per-class rather than all-or-nothing: naming
    // one of these registers it and its ancestors, and nothing else. Eight of the thirteen have
    // no producer anywhere in elephc, so a program that never writes the name cannot reach them.
    if let Err(error) =
        inject_builtin_spl_exceptions(&mut interface_map, &mut class_map, &wanted_throwables)
    {
        errors.extend(error.flatten());
    }
    // A `yield` materializes a Generator no source line names; that, and spelling the type, are
    // the only two routes to it. See `program_may_reference_generator`.
    if let Err(error) = inject_builtin_iterators(
        &mut interface_map,
        &mut class_map,
        program_may_reference_generator(program),
    ) {
        errors.extend(error.flatten());
    }
    if let Err(error) = inject_builtin_json_interfaces(&mut interface_map, &mut class_map) {
        errors.extend(error.flatten());
    }
    // Pay-for-use, because the checker's walk over these 41 classes is 27 ms — 54% of the
    // type-check phase of a trivial program. See `program_may_reference_spl` for the measurement
    // and for why under-detecting here is a readable compile error rather than a miscompile.
    // The redeclaration check inside runs regardless of the decision. (`register_spl` is computed
    // above, because the throwable gate needs it too.)
    if let Err(error) = inject_builtin_spl_classes(&mut interface_map, &mut class_map, register_spl)
    {
        errors.extend(error.flatten());
    }
    if let Err(error) = inject_builtin_stdclass(&mut class_map) {
        errors.extend(error.flatten());
    }
    // PHP's only way to write a stream filter is a class extending this one, which spells the
    // name; `stream_filter_register` is consulted as well.
    if let Err(error) =
        inject_builtin_user_filter(&mut class_map, program_may_reference_user_filter(program))
    {
        errors.extend(error.flatten());
    }
    // Pay-for-use, on the same reasoning and with the same loud failure mode as the SPL gate
    // above: a program that never names a Reflection type should not pay for the checker to
    // flatten, patch and validate fourteen of them. `program_may_reference_reflection` carries
    // the measurement. The redeclaration check inside runs regardless of the decision.
    // (`register_reflection` is computed above, because the throwable gate needs it too.)
    if let Err(error) = inject_builtin_reflection(
        &interface_map,
        &mut class_map,
        &declared_traits,
        register_reflection,
    ) {
        errors.extend(error.flatten());
    }
    // Abstract `as final` trait imports meet their ancestors once builtin parents are known too.
    checker.final_abstract_binding_failures =
        final_abstract_import_overrides(&final_abstract_imports, &mut class_map);
    checker.declared_classes = class_map.keys().cloned().collect();
    checker.declared_interfaces = interface_map.keys().cloned().collect();
    checker.declared_traits = declared_traits.clone();
    checker.declared_trait_methods = declared_trait_methods;
    checker.declared_trait_constants = declared_trait_constants;
    // Enum names must resolve as types in member positions (property and
    // promoted-constructor-param types), which are checked during the class
    // schema pass — before the enum-processing phase populates `enums`. Pre-
    // declare them alongside classes (mirrors the later insert in `schema::enums`).
    for stmt in program {
        if let StmtKind::EnumDecl { name, .. } = &stmt.kind {
            checker.declared_classes.insert(name.clone());
        }
    }
    // Packed and extern classes are types that class members name too: `public buffer<Vec2> $data`,
    // `public ptr<Point> $p`, a method parameter, or a generic argument (`Store<Vec2>` substitutes
    // `buffer<T>` into a member). Their layouts must therefore exist before the interface and
    // class schema passes below resolve member signatures. Duplicate detection against ordinary
    // classes reads `declared_classes`, which is already complete here.
    checker.prescan_extern_decls(program, &mut errors);

    let mut next_interface_id = 0u64;
    let mut building_interfaces = HashSet::new();
    // Sorted: `interface_map` is a HashMap, whose iteration order is randomized per
    // process. Interface ids are handed out in this order and are baked into the
    // generated assembly, so an unsorted walk makes two compilations of the SAME
    // source produce different output — which defeats any content-addressed cache.
    // Nothing below depends on the order: `build_interface_info_recursive` pulls its own
    // parents, so the walk decides numbering and nothing else.
    let mut interface_names: Vec<String> = interface_map.keys().cloned().collect();
    interface_names.sort();
    // An interface without parents is linked while PHP compiles the file, any other when PHP
    // declares it.
    let interfaces_start = linked.len();
    for interface_name in interface_names {
        if let Err(error) = build_interface_info_recursive(
            &interface_name,
            &interface_map,
            &class_map,
            &mut checker,
            &mut next_interface_id,
            &mut building_interfaces,
        ) {
            let link_order = (
                interface_map.get(&interface_name).is_some_and(|interface| !interface.extends.is_empty()),
                position_of(&positions, &interface_name),
            );
            link_errors(&mut linked, interfaces_start, &errors, error.flatten(), link_order);
        }
    }

    let mut next_class_id = 0u64;
    let mut building = HashSet::new();
    // Sorted for the same reason as `interface_names` above: class ids are assigned in
    // this walk order and end up as immediates and `.quad` values in the emitted
    // assembly, so a HashMap-ordered walk is a reproducibility hole. They also reach the
    // `_class_*` metadata tables and the object header each `new` stamps.
    let mut class_names: Vec<String> = class_map.keys().cloned().collect();
    class_names.sort();
    checker.declared_class_ancestry = class_map
        .iter()
        .map(|(name, class)| (name.clone(), (class.extends.clone(), class.implements.clone())))
        .collect();
    // Enums are built after every class, so a class method may return an enum that only its
    // declaration can relate to the interface the parent method returns. Every enum also
    // implements `UnitEnum`, and a backed one `BackedEnum`, as `build_enum_info` publishes.
    for stmt in program.iter().filter(|stmt| !rejected.contains(&stmt.span)) {
        if let StmtKind::EnumDecl { name, implements, backing_type, .. } = &stmt.kind {
            let implements = implements
                .iter()
                .map(|name| name.as_str().to_string())
                .chain(std::iter::once("UnitEnum".to_string()))
                .chain(backing_type.as_ref().map(|_| "BackedEnum".to_string()))
                .collect();
            checker.declared_class_ancestry.entry(name.clone()).or_insert((None, implements));
        }
    }
    // PHP compiles the class declarations in source order before it links any class, and while
    // compiling one it rejects its early-bound parent (a final class, an interface, a readonly
    // mismatch) and its private final constants. Those errors precede every diagnostic raised
    // when PHP declares a class, and the class builds below do not report them again.
    linked.extend(class_compile_errors(
        &order,
        &flattened_classes,
        &class_map,
        &checker,
        &positions,
        &statement_positions,
    ));
    // Where each class's own build error starts in `linked`, so a used trait's own requirement
    // incompatibility can take its place (`validate_trait_requirements`). A class whose build
    // only repeats an error reported before the class builds (its own compile error, or its
    // parent's) has none.
    let builds_start = linked.len();
    let mut class_build_errors: HashMap<String, usize> = HashMap::new();
    for class_name in class_names {
        if let Err(error) = build_class_info_recursive(
            &class_name,
            &class_map,
            &mut checker,
            &mut next_class_id,
            &mut building,
        ) {
            let link_order = (
                !class_map
                    .get(&class_name)
                    .is_some_and(|class| is_early_bound(class, &order, &class_map, &checker)),
                position_of(&positions, &class_name),
            );
            // A parent's error repeated by the child keeps one copy, which is also where the
            // child's own build error starts, so a used trait's incompatibility replaces it.
            if let Some(index) =
                link_errors(&mut linked, builds_start, &errors, error.flatten(), link_order)
            {
                class_build_errors.insert(php_symbol_key(&class_name), index);
            }
        }
    }
    checker.declared_class_ancestry.clear();
    if let Err(error) = inject_builtin_enums(program, &mut checker, &mut next_class_id) {
        errors.extend(error.flatten());
    }
    // Backed enum case values may name source `const` declarations (PHP 8.2 constant expressions).
    let mut global_constants = HashMap::new();
    collect_global_constants(program, &mut global_constants);
    // Backed case value errors, which PHP raises when an enum's cases are first used, after
    // every declaration it links.
    let mut case_value_errors = Vec::new();
    for stmt in program.iter().filter(|stmt| !rejected.contains(&stmt.span)) {
        if let StmtKind::EnumDecl {
            name,
            backing_type,
            cases,
            implements,
            methods,
            constants,
            ..
        } = &stmt.kind
        {
            // At this enum's own statement, which a redeclared enum does not share.
            let link_order = (
                true,
                statement_positions
                    .get(&stmt.span)
                    .copied()
                    .unwrap_or_else(|| position_of(&positions, name)),
            );
            let enum_methods = flattened_enums
                .get(name)
                .map(|flattened| flattened.methods.as_slice())
                .unwrap_or(methods.as_slice());
            let enum_constants = flattened_enums
                .get(name)
                .map(|flattened| flattened.constants.as_slice())
                .unwrap_or(constants.as_slice());
            let enum_used_traits = flattened_enums
                .get(name)
                .map(|flattened| flattened.used_traits.as_slice())
                .unwrap_or(&[]);
            let enum_trait_aliases = flattened_enums
                .get(name)
                .map(|flattened| flattened.trait_aliases.as_slice())
                .unwrap_or(&[]);
            match build_enum_info(
                name,
                backing_type.as_ref(),
                cases,
                implements,
                enum_methods,
                methods,
                enum_constants,
                constants,
                enum_used_traits,
                enum_trait_aliases,
                &stmt.attributes,
                stmt.span,
                stmt.source_mode == crate::source::SourceMode::Internal,
                &global_constants,
                &mut checker,
                &mut next_class_id,
            ) {
                Ok(()) => {}
                Err(EnumBuildError::Declaration(error)) => {
                    linked.extend(error.flatten().into_iter().map(|error| (link_order, error)));
                }
                Err(EnumBuildError::CaseValue(error)) => case_value_errors.extend(error.flatten()),
            }
        }
    }
    // Publish all transitive interfaces before validating hints that mention another enum.
    let mut enum_units: Vec<_> = flattened_enums.values()
        .filter(|unit| checker.enums.contains_key(&unit.name)).collect();
    enum_units.sort_by(|left, right| left.name.cmp(&right.name));
    let enum_link_order = |name: &str| -> LinkOrder { (true, position_of(&positions, name)) };
    let mut expanded = Vec::new();
    for enum_unit in enum_units {
        match expand_enum_interfaces(&mut checker, enum_unit) {
            Ok(()) => expanded.push(enum_unit),
            Err(error) => {
                let link_order = enum_link_order(&enum_unit.name);
                linked.extend(error.flatten().into_iter().map(|error| (link_order, error)));
            }
        }
    }
    for enum_unit in &expanded {
        if let Err(error) = validate_enum_interface_contracts(&mut checker, enum_unit)
            .and_then(|()| reject_forbidden_magic_methods(&enum_unit.name, &enum_unit.methods))
        {
            let link_order = enum_link_order(&enum_unit.name);
            linked.extend(error.flatten().into_iter().map(|error| (link_order, error)));
        }
    }
    // A trait requirement that another trait's method or the class's own method satisfied is
    // gone from the flattened class, but that method must still be compatible with it.
    validate_trait_requirements(
        &checker,
        program,
        &rejected,
        &flattened_classes,
        &expanded,
        &mut linked,
        &class_build_errors,
    );
    linked.sort_by_key(|(link_order, _)| *link_order);
    errors.extend(linked.into_iter().map(|(_, error)| error));
    errors.extend(case_value_errors);
    checker.box_untyped_interface_method_params();
    report_class_id_inventory(&checker);
    // A method default (`Stringable $s = new Text()`) is validated here, before the builtin
    // signatures below are patched.
    apply_implicit_stringable_interfaces(&mut checker.classes);
    errors.extend(validate_deferred_declaration_defaults(
        &mut checker,
        &flattened_classes,
        program,
    ));
    errors.extend(validate_deferred_class_constants(
        &mut checker,
        &flattened_classes,
        &interface_map,
        &flattened_enums,
        program,
    ));
    // All class/interface/enum metadata now exists, so deferred symbolic
    // attribute-argument references can be checked for resolvability. Drop any
    // the EIR backend cannot lower (e.g. built-in `Attribute::TARGET_CLASS`) so
    // the attribute still compiles, just without reflectable arguments.
    drop_unresolvable_attribute_arg_refs(&mut checker);

    patch_builtin_exception_signatures(&mut checker);
    patch_builtin_fiber_signatures(&mut checker);
    patch_builtin_json_signatures(&mut checker);
    patch_builtin_reflection_signatures(&mut checker);
    patch_builtin_generator_signatures(&mut checker);
    patch_builtin_spl_storage_signatures(&mut checker);
    patch_magic_method_signatures(&mut checker);
    // Again before any body is checked, now with the patched builtin and magic signatures: an
    // object passed or returned as `Stringable` must already satisfy it, or the first pass
    // reports an error the final pass cannot withdraw.
    apply_implicit_stringable_interfaces(&mut checker.classes);

    // Every class, interface and enum is registered, and no body has been checked: a violated
    // bound is reported now, alone, instead of as whatever the instantiated body trips over.
    if let Err(error) =
        checker.verify_class_type_argument_bounds_before_bodies(&generics.class_type_argument_bounds)
    {
        errors.extend(error.flatten());
        return Err(CompileError::from_many(errors));
    }

    // Exception summaries need valid inheritance, and still precede all callable bodies.
    // Schema errors retain conservative exception flow rather than analyzing invalid cycles.
    if errors.is_empty() {
        let registered_parents: Vec<_> = class_map.iter().filter_map(|(name, class)|
            class.extends.as_ref().map(|parent| (name.clone(), parent.clone()))).collect();
        checker.exception_analysis = Some(crate::optimize::CheckerExceptionAnalysis::new(program, &registered_parents));
    }
    let (_, initial_top_level_errors) = checker.check_top_level_program(program);

    checker.resolve_unchecked_functions(&mut errors);
    if checker.eval_native_callables_reachable {
        if let Err(error) = checker.promote_eval_native_variadic_containers() {
            errors.extend(error.flatten());
        }
    }
    // After every function has a signature and every direct call has been seen, so the pass can
    // tell a function the program only ever reaches dynamically from one a call site taught real
    // parameter types to (issue #576).
    checker.widen_dynamic_only_passthrough_returns();
    // Enum method bodies are not part of `flattened_classes` (enums are registered separately via
    // the enum schema pass), so they would otherwise skip body checking entirely. Flatten them
    // into method-checkable units here — their signatures already live in `checker.classes`.
    let mut methods_to_check = flattened_classes.clone();
    methods_to_check.extend(flatten_enum_methods(program, &flattened_enums));
    checker.type_check_methods_until_stable(&methods_to_check, &mut errors)?;
    patch_builtin_spl_storage_signatures(&mut checker);
    apply_implicit_stringable_interfaces(&mut checker.classes);
    let failed_body_errors = checker.recheck_failed_function_bodies(&initial_top_level_errors);

    let (final_global_env, final_top_level_errors) = checker.check_top_level_program(program);
    for (initial_errors, final_errors) in initial_top_level_errors
        .into_iter()
        .zip(final_top_level_errors.into_iter())
    {
        if !final_errors.is_empty() {
            errors.extend(final_errors);
            continue;
        }
        if !Checker::can_suppress_initial_top_level_errors(&initial_errors) {
            errors.extend(initial_errors);
        }
    }
    // A body error an unsuppressed initial statement already reported is not repeated.
    for error in checker.unresolved_rechecked_body_errors(failed_body_errors) {
        if !errors.iter().any(|seen| {
            seen.span == error.span && seen.file == error.file && seen.message == error.message
        }) {
            errors.push(error);
        }
    }

    checker.deduplicate_variant_signature_errors(&mut errors);
    if !errors.is_empty() {
        return Err(CompileError::from_many(errors));
    }

    Ok(final_global_env)
}

/// Prints every class the checker registered, with its id, when `ELEPHC_CLASS_INVENTORY=1`.
///
/// The dense `_class_*` metadata tables are `max_class_id + 1` entries wide, and every id no
/// emitted class claims costs an 8-byte `-2` sentinel in each of roughly twenty-five tables.
/// Counting those slots in the emitted assembly says HOW MANY are wasted; only this says WHICH
/// classes hold them, which is what decides whether a registration is worth gating.
fn report_class_id_inventory(checker: &Checker) {
    if std::env::var("ELEPHC_CLASS_INVENTORY").as_deref() != Ok("1") {
        return;
    }
    let mut rows: Vec<(u64, &str)> = checker
        .classes
        .iter()
        .map(|(name, class_info)| (class_info.class_id, name.as_str()))
        .collect();
    rows.sort();
    eprintln!("class inventory: {} registered", rows.len());
    for (class_id, name) in rows {
        eprintln!("  {class_id:>3}  {name}");
    }
}

#[cfg(test)]
mod tests {
    /// Every enum `inject_builtin_enums` registers for a target is a builtin pointer target for
    /// that target and no other name is, so the list the packed and extern prescan consults
    /// (`is_builtin_enum_name`) cannot drift from the injection, including the macOS-only
    /// `Pcntl\QosClass`.
    #[test]
    fn builtin_enum_pointer_targets_match_the_injected_enums() {
        use std::collections::HashSet;

        use crate::codegen_support::platform::{AppleVariant, Arch, Platform, Target};
        use crate::types::checker::builtin_enums::{inject_builtin_enums, is_builtin_enum_name};

        let targets = [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new(Platform::Linux, Arch::X86_64),
            Target::new(Platform::Linux, Arch::AArch64),
        ];
        for target in targets {
            let mut checker = super::Checker::new(target);
            let before: HashSet<String> = checker.enums.keys().cloned().collect();
            let mut next_class_id = 1;
            inject_builtin_enums(&Vec::new(), &mut checker, &mut next_class_id)
                .expect("builtin enums inject into an empty program");
            let injected: HashSet<String> = checker
                .enums
                .keys()
                .filter(|name| !before.contains(*name))
                .cloned()
                .collect();
            for name in ["SortDirection", "PropertyHookType", "Pcntl\\QosClass", "Unrelated"] {
                assert_eq!(
                    is_builtin_enum_name(&checker, name),
                    injected.contains(name),
                    "{name} on {target:?}",
                );
            }
        }
    }

    /// Imported abstract factory requirements never replace synthesized concrete metadata.
    #[test]
    fn enum_metadata_keeps_synthesized_factories_concrete() {
        use crate::codegen_support::platform::{Arch, Platform, Target};
        use crate::parser::ast::{ClassMethod, Visibility};
        use crate::span::Span;

        let mut checker = super::Checker::new(Target::new(Platform::MacOS, Arch::AArch64));
        let method = |name: &str, is_static: bool| ClassMethod {
            name: name.to_string(),
            visibility: Visibility::Public,
            is_static,
            is_abstract: true,
            is_final: false,
            has_body: false,
            type_params: Vec::new(),
            params: Vec::new(),
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            by_ref_return: false,
            body: Vec::new(),
            span: Span::dummy(),
            attributes: Vec::new(),
        };
        let mut next_class_id = 1;
        crate::types::checker::schema::insert_enum_metadata(
            "State",
            Some(crate::types::PhpType::Int),
            Vec::new(),
            &[],
            &[method("from", true), method("tryFrom", true)],
            &[],
            &[],
            &[],
            Span::dummy(),
            false,
            &mut checker,
            &mut next_class_id,
        )
        .expect("record enum metadata");
        let class = checker.classes.get("State").expect("enum class metadata");
        assert!(class.abstract_methods.is_empty());
        assert!(class.abstract_static_methods.is_empty());
        for name in ["from", "tryfrom"] {
            assert_eq!(class.static_method_impl_classes.get(name).map(String::as_str), Some("State"));
            assert_eq!(class.static_method_declaring_classes.get(name).map(String::as_str), Some("State"));
            assert_eq!(class.static_methods[name].params[0].1, crate::types::PhpType::Int);
            assert!(!class.method_decls.iter().any(|decl| decl.name.eq_ignore_ascii_case(name)));
        }
    }

    /// The outer method/function/top-level fixpoint must converge when a method's untyped
    /// variadic is both promoted to the descriptor container (a first-class callable inside a
    /// method body) and called with a string from the top level.
    ///
    /// The method pass promoted `is`'s collector to `array<mixed>`, the top-level re-check joined
    /// the `'api/*'` call site back into `array<string>` (`Str` absorbs `Mixed` in the coercion
    /// join), and the two alternated until the round budget ran out; on Laravel that budget is
    /// thousands of rounds. The collector must end as the wider `array<mixed>`, the only type the
    /// descriptor invoker and both call sites agree on.
    #[test]
    fn promoted_method_variadic_is_not_narrowed_back_by_a_top_level_call() {
        let source = r#"<?php
class Req {
    public function is(...$patterns) {
        foreach ($patterns as $p) { if ($p === "api/x") return true; }
        return false;
    }
}
class Mw {
    public function check(Req $r) {
        $f = $r->is(...);
        return $f("api/x");
    }
}
$g = fn (Req $r) => $r->is('api/*');
var_dump($g(new Req()));
var_dump((new Mw())->check(new Req()));
"#;
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let program = crate::parser::parse(&tokens).expect("parse");
        let program = crate::name_resolver::resolve(program).expect("name resolve");
        let checked = crate::types::checker::check_types(
            &program,
            crate::codegen_support::platform::Target::new(
                crate::codegen_support::platform::Platform::MacOS,
                crate::codegen_support::platform::Arch::AArch64,
            ),
        )
        .expect("check");
        let is_sig = checked
            .classes
            .get("Req")
            .and_then(|class| class.methods.get("is"))
            .expect("Req::is signature");
        assert_eq!(
            is_sig.params.last().map(|(_, ty)| ty.clone()),
            Some(crate::types::PhpType::Array(Box::new(crate::types::PhpType::Mixed))),
            "the promoted collector must stay array<mixed>"
        );
    }

    /// Class ids must not depend on HashMap iteration order.
    ///
    /// THIS TEST CANNOT BE WRITTEN AS "check the same source twice and compare". Rust seeds its
    /// hasher once per PROCESS, so two checks inside one test observe the same iteration order
    /// and agree whether or not the driver sorts — the bug this guards was only visible by
    /// running the compiler binary twice. So it asserts the property directly instead: classes
    /// with no inheritance between them take ids in sorted name order. Eight of them make an
    /// accidental pass a 1-in-40320 event.
    ///
    /// Declared in reverse so that "ids follow declaration order" fails it too.
    #[test]
    fn unrelated_classes_take_ids_in_a_stable_order() {
        let source = "<?php class Hotel {} class Golf {} class Foxtrot {} class Echo_ {} \
                      class Delta {} class Charlie {} class Bravo {} class Alpha {}";
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let program = crate::parser::parse(&tokens).expect("parse");
        let checked = crate::types::checker::check_types(
            &program,
            crate::codegen_support::platform::Target::new(
                crate::codegen_support::platform::Platform::MacOS,
                crate::codegen_support::platform::Arch::AArch64,
            ),
        )
        .expect("check");

        let mut declared: Vec<(u64, &str)> = [
            "Alpha", "Bravo", "Charlie", "Delta", "Echo_", "Foxtrot", "Golf", "Hotel",
        ]
        .iter()
        .map(|name| {
            let class_info = checked
                .classes
                .get(*name)
                .unwrap_or_else(|| panic!("{name} should be registered"));
            (class_info.class_id, *name)
        })
        .collect();
        declared.sort();

        let by_id: Vec<&str> = declared.iter().map(|(_, name)| *name).collect();
        assert_eq!(
            by_id,
            vec!["Alpha", "Bravo", "Charlie", "Delta", "Echo_", "Foxtrot", "Golf", "Hotel"],
            "class ids should follow sorted names, not hash or declaration order"
        );
    }
    /// Builds the checker state a fill-fact invalidation test starts from.
    fn checker_with_fill_fact() -> super::Checker {
        use crate::codegen_support::platform::{Arch, Platform, Target};
        use crate::types::checker::filled_arrays::FilledArrayFact;

        let mut checker = super::Checker::new(Target::new(Platform::Linux, Arch::AArch64));
        checker.filled_array_facts = Some(FilledArrayFact {
            counter: "i".to_string(),
            bound: crate::parser::ast::Expr::int_lit(4),
            inclusive: false,
            arrays: std::collections::HashSet::from(["x".to_string()]),
        });
        checker
    }

    /// A call on an assignment's right-hand side can mutate a filled array by reference even
    /// when the assignment target is unrelated, so it must clear the fill fact.
    #[test]
    fn assignment_rhs_call_invalidates_the_fill_fact() {
        use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
        use crate::span::Span;

        let mut checker = checker_with_fill_fact();
        let argument = Expr::new(ExprKind::Variable("x".to_string()), Span::dummy());
        let call = Expr::new(
            ExprKind::FunctionCall {
                name: "array_pop".into(),
                args: vec![argument],
            },
            Span::dummy(),
        );
        let stmt = Stmt::new(
            StmtKind::Assign {
                name: "removed".to_string(),
                value: call,
            },
            Span::dummy(),
        );
        checker.invalidate_filled_arrays(&stmt);
        assert!(checker.filled_array_facts.is_none());
    }

    /// A call in a `switch` case expression runs inside the fill proof's scope and clears it.
    #[test]
    fn switch_case_call_invalidates_the_fill_fact() {
        use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
        use crate::span::Span;

        let mut checker = checker_with_fill_fact();
        let argument = Expr::new(ExprKind::Variable("x".to_string()), Span::dummy());
        let call = Expr::new(
            ExprKind::FunctionCall {
                name: "array_pop".into(),
                args: vec![argument],
            },
            Span::dummy(),
        );
        let stmt = Stmt::new(
            StmtKind::Switch {
                subject: Expr::int_lit(1),
                cases: vec![(vec![call], Vec::new())],
                default: None,
            },
            Span::dummy(),
        );
        checker.invalidate_filled_arrays(&stmt);
        assert!(checker.filled_array_facts.is_none());
    }

    /// A whole-array rebind nested in an assignment's value replaces the filled storage even
    /// though the statement's target is an unrelated local.
    #[test]
    fn expression_level_array_rebind_invalidates_the_fill_fact() {
        use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
        use crate::span::Span;

        let mut checker = checker_with_fill_fact();
        let rebind = Expr::new(
            ExprKind::Assignment {
                target: Box::new(Expr::new(
                    ExprKind::Variable("x".to_string()),
                    Span::dummy(),
                )),
                value: Box::new(Expr::new(
                    ExprKind::ArrayLiteral(Vec::new()),
                    Span::dummy(),
                )),
                result_target: None,
                prelude: Vec::new(),
                conditional_value_temp: None,
            },
            Span::dummy(),
        );
        let stmt = Stmt::new(
            StmtKind::Assign {
                name: "removed".to_string(),
                value: rebind,
            },
            Span::dummy(),
        );
        checker.invalidate_filled_arrays(&stmt);
        assert!(checker.filled_array_facts.is_none());
    }

    /// A call-free assignment keeps a fact that no other statement invalidated.
    #[test]
    fn call_free_assignment_keeps_the_fill_fact() {
        use crate::parser::ast::{Expr, Stmt, StmtKind};
        use crate::span::Span;

        let mut checker = checker_with_fill_fact();
        let stmt = Stmt::new(
            StmtKind::Assign {
                name: "sum".to_string(),
                value: Expr::int_lit(1),
            },
            Span::dummy(),
        );
        checker.invalidate_filled_arrays(&stmt);
        assert!(checker.filled_array_facts.is_some());
    }

}

/// The errors PHP raises while compiling the class declarations, in source order and each with its
/// `LinkOrder`: for each class, its private final constants (PHP compiles the class body first),
/// then, when PHP
/// early-binds the class (see [`is_compile_bound`]), a parent that is a trait, an interface or a
/// final class, or that differs in `readonly`. The messages are those of the class schema build
/// (`validate_parent_constraints`, `resolve_parent_info`), which reports them again at the class
/// span. A class that uses traits or implements interfaces, or whose parent is declared later,
/// is linked later, so its parent errors stay with the class schema build.
fn class_compile_errors(
    order: &HashMap<String, usize>,
    classes: &[FlattenedClass],
    class_map: &HashMap<String, FlattenedClass>,
    checker: &Checker,
    positions: &HashMap<String, usize>,
    statement_positions: &HashMap<crate::span::Span, usize>,
) -> Vec<(LinkOrder, CompileError)> {
    let mut errors = Vec::new();
    for class in classes {
        // At this declaration's own statement, which a redeclared class does not share.
        let position = statement_positions.get(&class.span).copied();
        let link_order = (false, position.unwrap_or_else(|| position_of(positions, &class.name)));
        for constant in &class.constants {
            if constant.is_final && constant.visibility == crate::parser::ast::Visibility::Private {
                errors.push((link_order, CompileError::new(
                    constant.span,
                    &format!(
                        "Private constant {}::{} cannot be final",
                        class.name, constant.name
                    ),
                )));
            }
        }
        // A redeclaration is never early-bound: the name is taken (`redeclarations`).
        let kept = class_map.get(&class.name).is_some_and(|kept| kept.span == class.span);
        if !kept || !is_early_bound(class, order, class_map, checker) {
            continue;
        }
        let Some(parent_name) = class.extends.as_deref() else {
            continue;
        };
        if let Some(message) = super::schema::parent_kind_error(&class.name, parent_name, class_map, checker) {
            errors.push((link_order, CompileError::new(class.span, &message)));
        } else if let Some(parent) = class_map.get(parent_name) {
            if parent.is_final {
                errors.push((link_order, CompileError::new(
                    class.span,
                    &format!("Class {} cannot extend final class {}", class.name, parent_name),
                )));
            } else if class.is_readonly_class != parent.is_readonly_class {
                let relation = if class.is_readonly_class {
                    "readonly class cannot extend non-readonly parent"
                } else {
                    "non-readonly class cannot extend readonly parent"
                };
                errors.push((link_order, CompileError::new(
                    class.span,
                    &format!("{}: {} extends {}", relation, class.name, parent_name),
                )));
            }
        }
    }
    errors
}

/// Adds the errors one declaration's build reported to `linked` at `link_order`, each once. An
/// error reported before (in `reported`, or in `linked` before `start`) is skipped, and one
/// already linked from `start` on (a parent's, repeated by its child) keeps the earlier order.
/// Returns the index of the declaration's first error linked from `start` on.
fn link_errors(
    linked: &mut Vec<(LinkOrder, CompileError)>,
    start: usize,
    reported: &[CompileError],
    errors: Vec<CompileError>,
    link_order: LinkOrder,
) -> Option<usize> {
    let mut first = None;
    for error in errors {
        let same = |other: &CompileError| other.span == error.span && other.message == error.message;
        if reported.iter().any(same) || linked[..start].iter().any(|(_, other)| same(other)) {
            continue;
        }
        let index = match linked[start..].iter().position(|(_, other)| same(other)) {
            Some(offset) => {
                let index = start + offset;
                linked[index].0 = linked[index].0.min(link_order);
                index
            }
            None => {
                linked.push((link_order, error));
                linked.len() - 1
            }
        };
        first.get_or_insert(index);
    }
    first
}

/// Whether PHP links `class` while it compiles the file (early binding): a top-level class that
/// uses no trait, implements no interface, and extends nothing or a parent bound before it
/// (see [`is_compile_bound`]). Every other class is linked when PHP runs the file.
fn is_early_bound(
    class: &FlattenedClass,
    order: &HashMap<String, usize>,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &Checker,
) -> bool {
    let Some(position) = order.get(&php_symbol_key(&class.name)).copied() else {
        return false;
    };
    class.used_traits.is_empty()
        && class.implements.is_empty()
        && class.extends.as_deref().is_none_or(|parent| {
            is_compile_bound(parent, position, order, class_map, checker, 0)
        })
}

/// The source position of each top-level class, interface, trait and enum declaration of
/// `program`, keyed by `php_symbol_key`: for a redeclared name, the declaration PHP keeps (the
/// first one not in `rejected`).
fn declaration_order(program: &Program, rejected: &HashSet<crate::span::Span>) -> HashMap<String, usize> {
    let mut order = HashMap::new();
    for (position, stmt) in program.iter().enumerate() {
        if let StmtKind::ClassDecl { name, .. }
        | StmtKind::InterfaceDecl { name, .. }
        | StmtKind::TraitDecl { name, .. }
        | StmtKind::EnumDecl { name, .. } = &stmt.kind
        {
            if !rejected.contains(&stmt.span) {
                order.entry(php_symbol_key(name)).or_insert(position);
            }
        }
    }
    order
}

/// Whether PHP has bound the class-like `name` when it compiles the declaration at `before`, so
/// a child there can early-bind to it. A built-in is always bound. A source declaration must
/// come earlier, and is bound when it is a trait, an interface without parent interfaces, or a
/// class that uses no traits, implements no interface, and has either no parent or a parent
/// bound the same way (`zend_compile_class_decl` only early-binds classes without interfaces
/// and traits). `depth` stops parent cycles.
fn is_compile_bound(
    name: &str,
    before: usize,
    order: &HashMap<String, usize>,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &Checker,
    depth: usize,
) -> bool {
    let dummy = crate::span::Span::dummy();
    let interface = checker.interfaces.get(name);
    let class = class_map.get(name);
    if interface.is_some_and(|interface| interface.declaration_span == dummy)
        || class.is_some_and(|class| class.span == dummy || checker.internal_class_decls.contains(&class.name))
        || (class.is_none() && super::schema::final_internal_class(name).is_some())
    {
        return true;
    }
    let Some(position) = order.get(&php_symbol_key(name)).copied() else {
        return false;
    };
    if position >= before || depth > order.len() {
        return false;
    }
    if let Some(interface) = interface {
        return interface.parents.is_empty();
    }
    let Some(class) = class else {
        return checker.declared_traits.iter().any(|declared| php_symbol_key(declared) == php_symbol_key(name));
    };
    if !class.used_traits.is_empty() || !class.implements.is_empty() {
        return false;
    }
    match class.extends.as_deref() {
        None => true,
        Some(parent) => is_compile_bound(parent, position, order, class_map, checker, depth + 1),
    }
}
