//! Purpose:
//! Orchestrates the type-checker pipeline after parsing and name resolution.
//! Sequences initialization, declaration collection, top-level checking, externs, and function bodies.
//!
//! Called from:
//! - `crate::types::check()`
//!
//! Key details:
//! - Ordering is semantic: schemas and builtin metadata must exist before bodies and call sites are validated.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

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
    program_may_register_user_filter, program_stores_non_int_throwable_code,
    program_stores_non_string_throwable_message,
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
use super::builtin_stdclass::inject_builtin_core_object_classes;
use super::builtin_user_filter::inject_builtin_user_filter;
use super::schema::{
    build_class_info_recursive, build_enum_info, build_interface_info_recursive,
    collect_global_constants, declaration_positions, declaration_statement_positions,
    drop_unresolvable_attribute_arg_refs, position_of, validate_deferred_class_constants,
    validate_deferred_declaration_defaults, validate_trait_requirements,
    expand_enum_interfaces, validate_enum_interface_contracts,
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

/// How a check that must run again with a larger guard-site seed does so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RestartStrategy {
    /// Discards the pass and checks the whole program again under the new seed.
    FullRestart,
}

impl RestartStrategy {
    /// The strategy a normal compile uses.
    pub(super) fn active() -> Self {
        Self::FullRestart
    }
}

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
    strategy: RestartStrategy,
) -> Result<(Checker, TypeEnv), CompileError> {
    let mut seed: HashSet<crate::span::Span> = HashSet::default();
    // Kept only for the diagnostic that compares a restart's final state with the discarded one.
    let mut previous: Option<Checker> = None;
    loop {
        // Held across the pass: the summaries are built under it, and the checker also
        // evaluates directly invoked closure bodies through it while it walks a `try`.
        let _installed = crate::optimize::install_scalar_guard_arg_sites(seed.clone());
        let mut checker = Checker::new(target);
        crate::optimize::reset_body_probes();
        // The query log only feeds the restart diagnostic, so it costs nothing unless asked for.
        if std::env::var_os("ELEPHC_TYPECHECK_TIMES").is_some() {
            crate::optimize::start_guard_query_log();
        }
        let result = check_types_pass(&mut checker, program, options, generics);
        let queried = crate::optimize::take_guard_query_log();
        if checker.entered_exception_region
            && !checker.summary_scalar_guard_arg_sites.is_subset(&seed)
        {
            let added: HashSet<crate::span::Span> =
                checker.summary_scalar_guard_arg_sites.difference(&seed).copied().collect();
            seed.extend(checker.summary_scalar_guard_arg_sites.iter().copied());
            if std::env::var_os("ELEPHC_TYPECHECK_TIMES").is_some() {
                let asked = added.iter().filter(|span| queried.contains(span)).count();
                let differing = checker.exception_analysis.as_ref().map(|old| {
                    let _under_new_seed = crate::optimize::install_scalar_guard_arg_sites(seed.clone());
                    let fresh = crate::optimize::CheckerExceptionAnalysis::new(program, &checker.exception_registered_parents);
                    old.differing_summaries(&fresh)
                });
                eprintln!("[elephc-typecheck] restart: {} guarded arg sites ({} new, {} queried by the checker, {} of {} spans asked, summaries differing: {:?})",
                    seed.len(), added.len(), asked, asked, queried.len(), differing);
                let moved = differing.is_none_or(|count| count > 0);
                eprintln!("[elephc-typecheck] restart dependents: methods {}/{}, functions {}/{}, top level {}",
                    checker.method_worklist.units_depending_on(&added, moved).len(),
                    checker.method_worklist.len(),
                    checker.function_probes.values().filter(|probes| probes.depends_on(&added, moved)).count(),
                    checker.function_probes.len(),
                    checker.top_level_probes.depends_on(&added, moved));
            }
            if std::env::var_os("ELEPHC_TYPECHECK_TIMES").is_some() { previous = Some(checker); }
            match strategy {
                RestartStrategy::FullRestart => continue,
            }
        }
        if let Some(old) = previous.take() {
            // Which facts the discarded pass derived under the smaller seed that the restart
            // does not: the state a warm restart would have had to retract.
            eprintln!("[elephc-typecheck] restart state: classes equal={} functions equal={} view_denied old/new={}/{} (old subset of new: {}) scope_dynamic sites old/new={}/{} guard sites old/new={}/{}",
                old.classes == checker.classes, old.functions == checker.functions,
                old.promotable_view_denied.len(), checker.promotable_view_denied.len(),
                old.promotable_view_denied.is_subset(&checker.promotable_view_denied),
                old.scope_dynamic_site_count(), checker.scope_dynamic_site_count(),
                old.scalar_guard_arg_sites.len(), checker.scalar_guard_arg_sites.len());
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
    // The 19 s of "Checking types" has never been split, and it is ten documented phases with a
    // fixed point in the middle and a top-level pass run twice. `ELEPHC_TYPECHECK_TIMES=1`
    // prints where the time is before anything is changed on a guess.
    let trace = std::env::var("ELEPHC_TYPECHECK_TIMES").is_ok();
    let start = std::time::Instant::now();
    let mut mark = std::time::Instant::now();
    let lap = |label: &str, mark: &mut std::time::Instant| {
        if trace {
            eprintln!(
                "[elephc-typecheck] {label}={:.2}s",
                mark.elapsed().as_secs_f64()
            );
        }
        // The footprint at every phase end names the phase that holds the checker's transient.
        crate::mem_stats::mark(&format!("check: {label}"));
        *mark = std::time::Instant::now();
    };
    checker.lint_warnings = options.lint;
    checker.strict_locals = options.strict_locals;
    checker.tolerate_runtime_faults = options.tolerate_runtime_faults;
    checker.demotable_runtime_faults = options.demotable_runtime_faults;
    // Installed BEFORE any body is walked, because `new Box(5)` is resolved while walking one.
    // Empty on every path that does not run `generics::monomorphize`, which is what makes those
    // paths behave exactly as they did before this feature.
    checker.class_templates = generics.class_templates.clone();
    checker.method_templates = generics.method_templates.clone();
    checker.doc_overlays_present = generics
        .method_templates
        .keys()
        .any(|(_, method)| crate::generics::methods::is_doc_twin(method));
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
    // Program-wide and computed once, for the same reason as the line above and with an even
    // sharper need: both routes that let a class appear at run time can sit textually BELOW the
    // `new` that needs them. `spl_autoload_register(...)` in a bootstrap and the `new` inside a
    // function called afterwards is the ordinary Symfony shape, and a point-in-time flag walking
    // top to bottom would still be `false` at the `new`.
    //
    // The two routes, and why each is here. `includes_runtime_php` is an `include`/`require`
    // whose path is not a literal: the file is chosen at run time and its declarations are
    // executed by the interpreter. `spl_autoload_register` is the loader itself. `introspects` is
    // NOT consulted wholesale — it also covers `get_defined_functions`, which supplies no class,
    // and deferring on it would give up a real compile-time diagnostic for nothing. A literal
    // `eval()` needs nothing here either: `eval_barrier_active` already covers the code AFTER it,
    // and code BEFORE it is refused by PHP too.
    // Published for the class-family gates below, which ask the same question of the same slice.
    let published_usage = crate::prelude_prune::usage::publish(program);
    let program_usage = published_usage.usage();
    checker.program_defers_unknown_classes = program_usage.includes_runtime_php
        || options.registers_autoloader
        // The register call that the autoload collector REJECTED is still in the program, and it
        // is still an autoloader as far as the runtime is concerned: it reaches the interpreter's
        // SPL callback chain instead of the compile-time rule list. Both forms have to count.
        || program_usage.references("spl_autoload_register");
    // A transparent literal fragment reaches builtins only and cannot call back into the
    // program, so it does not widen anything; every other eval still does.
    checker.program_has_interpreted_callers =
        checker.program_defers_unknown_classes || program_usage.opaque_eval;
    // `instanceof` intersections name the compiled classes satisfying both halves, which only
    // holds when no class can arrive at run time. A build without the interpreter compiles every class (its runtime
    // includes answer from the compiled table and its non-literal `eval` is a runtime error).
    crate::types::instanceof_intersection::set_open_world(
        !crate::no_interpreter::is_enabled() && checker.program_has_interpreted_callers,
    );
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
    checker.internal_function_decls = program
        .iter()
        .filter(|stmt| stmt.source_mode == crate::source::SourceMode::Internal)
        .filter_map(|stmt| match &stmt.kind {
            StmtKind::FunctionDecl { name, .. } => Some(crate::names::php_symbol_key(name)),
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
    let mut class_map = HashMap::default();
    for class in flattened_classes.iter().filter(|class| !rejected.contains(&class.span)) {
        class_map.insert(class.name.clone(), class.clone());
    }
    let mut interface_map: HashMap<String, InterfaceDeclInfo> = HashMap::default();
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
            if interface_map
                .keys()
                .any(|existing| existing.eq_ignore_ascii_case(name))
                || class_map
                    .keys()
                    .any(|existing| existing.eq_ignore_ascii_case(name))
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
            if let Some(doc_comment) = crate::parser::classlike_doc_comment(stmt.span, name) {
                checker.interface_doc_comments.insert(name.clone(), doc_comment);
            }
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
    // php's `Throwable::$code` is untyped; the raw integer slot widens to `mixed` only for a
    // program that stores something else in it (see `program_stores_non_int_throwable_code`).
    // Source the compiler cannot see (an opaque `eval`, a runtime include, a class file handed to the
    // runtime autoloader, a literal `eval`) can store anything in either slot of a compiled exception,
    // and the raw word would read it back wrong: a program that links the interpreter boxes both.
    // `unserialize` likewise builds an exception whose properties come from outside the program.
    let interpreter_may_write_throwables = program_usage.references("eval")
        || program_usage.references("unserialize")
        || (!crate::no_interpreter::is_enabled() && checker.program_has_interpreted_callers);
    let throwable_code_mixed = program_stores_non_int_throwable_code(program) || interpreter_may_write_throwables;
    // php's `Throwable::$message` is untyped as well; same widening for a program that stores a non-string
    // in it or takes a reference to it (see `program_stores_non_string_throwable_message`).
    let throwable_message_mixed =
        program_stores_non_string_throwable_message(program) || interpreter_may_write_throwables;
    crate::codegen_support::set_throwable_message_boxed(throwable_message_mixed);
    // Fiber and FiberError ride in the same set because `inject_builtin_throwables` owns their
    // declarations. Nothing raises a FiberError without a Fiber, so one answer covers both.
    if program_may_reference_fiber(program) {
        wanted_throwables.insert("Fiber".to_string());
        wanted_throwables.insert("FiberError".to_string());
    }
    if let Err(error) =
        inject_builtin_throwables(
            &mut interface_map,
            &mut class_map,
            &wanted_throwables,
            throwable_code_mixed,
            throwable_message_mixed,
        )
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
    if let Err(error) = inject_builtin_core_object_classes(&mut class_map) {
        errors.extend(error.flatten());
    }
    // PHP's only way to write a stream filter is a class extending this one, which spells the
    // name; `stream_filter_register` is consulted as well.
    checker.user_filters_reachable = program_may_register_user_filter(program);
    checker.user_filter_registered =
        crate::types::checker::builtin_class_gate::user_filter_registered_classes(program);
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
    checker.declared_class_parents = class_map
        .iter()
        .map(|(name, class)| (name.clone(), class.extends.clone()))
        .collect();
    checker.declared_class_interfaces = class_map
        .iter()
        .map(|(name, class)| (name.clone(), class.implements.clone()))
        .collect();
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
    let mut building_interfaces = HashSet::default();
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
        let result = build_interface_info_recursive(
            &interface_name,
            &interface_map,
            &class_map,
            &mut checker,
            &mut next_interface_id,
            &mut building_interfaces,
        );
        building_interfaces.clear();
        if let Err(error) = result {
            let link_order = (
                interface_map.get(&interface_name).is_some_and(|interface| !interface.extends.is_empty()),
                position_of(&positions, &interface_name),
            );
            link_errors(
                &mut linked,
                interfaces_start,
                &errors,
                error.within_declaration(interface_name.as_str()).flatten(),
                link_order,
            );
        }
    }

    let mut next_class_id = 0u64;
    let mut building = HashSet::default();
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
    let mut class_build_errors: HashMap<String, usize> = HashMap::default();
    for class_name in class_names {
        let result = build_class_info_recursive(
            &class_name,
            &class_map,
            &mut checker,
            &mut next_class_id,
            &mut building,
        );
        building.clear();
        if let Err(error) = result {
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
    let mut global_constants = HashMap::default();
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
        if let Err(error) = validate_enum_interface_contracts(&mut checker, enum_unit) {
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

    patch_builtin_exception_signatures(&mut checker, throwable_code_mixed, throwable_message_mixed);
    patch_builtin_fiber_signatures(&mut checker);
    patch_builtin_json_signatures(&mut checker);
    patch_builtin_reflection_signatures(&mut checker);
    patch_builtin_generator_signatures(&mut checker);
    patch_builtin_spl_storage_signatures(&mut checker);
    patch_magic_method_signatures(&mut checker);

    // Every class, interface and enum is registered, and no body has been checked: a violated
    // bound is reported now, alone, instead of as whatever the instantiated body trips over.
    if let Err(error) =
        checker.verify_class_type_argument_bounds_before_bodies(&generics.class_type_argument_bounds)
    {
        errors.extend(error.flatten());
        return Err(CompileError::from_many(errors));
    }

    // Property layout is an input to inferred returns, not a late EIR-only adjustment. Do this
    // before the first free-function body is resolved so its callers see the same array ABI.
    for class_info in checker.classes.values_mut() {
        class_info.normalize_untyped_array_property_storage();
    }

    // Runs before ANY body is walked, and has to: a declared by-reference parameter the callee
    // widens needs a boxed cell on BOTH sides of every call, and the walk order below does not
    // guarantee the callee is reached first — the top level is checked before
    // `resolve_unchecked_functions` ever touches a free function's body. See
    // `Checker::scan_widened_ref_params`.
    lap("declarations", &mut mark);
    check_bodies(checker, program, errors, &flattened_classes, &flattened_enums, &class_map, trace, start, mark)
}

/// The body phase of one checker pass: everything after the declarations are registered.
///
/// Widened by-reference parameters, the exception summaries, the first top-level walk, free
/// function bodies, the method fixpoint to stability, and the final top-level walk, ending in
/// the diagnostics. `errors` carries what the setup phase collected so far.
#[allow(clippy::too_many_arguments)]
fn check_bodies(
    checker: &mut Checker,
    program: &Program,
    mut errors: Vec<CompileError>,
    flattened_classes: &[FlattenedClass],
    flattened_enums: &HashMap<String, FlattenedClass>,
    class_map: &HashMap<String, FlattenedClass>,
    trace: bool,
    start: std::time::Instant,
    mut mark: std::time::Instant,
) -> Result<TypeEnv, CompileError> {
    let mut checker = checker;
    let lap = |label: &str, mark: &mut std::time::Instant| {
        if trace {
            eprintln!(
                "[elephc-typecheck] {label}={:.2}s",
                mark.elapsed().as_secs_f64()
            );
        }
        crate::mem_stats::mark(&format!("check: {label}"));
        *mark = std::time::Instant::now();
    };
    checker.scan_widened_ref_params(program, flattened_classes);
    lap("widened_ref_scan", &mut mark);
    checker.widen_referenced_untyped_statics(program);
    {
        let usage = crate::prelude_prune::usage::collect_shared(program);
        checker.program_names_array_iterators = ["arrayobject", "arrayiterator"]
            .iter()
            .any(|name| usage.classes.iter().any(|used| used.trim_start_matches('\\').eq_ignore_ascii_case(name)));
    }

    // Exception summaries need valid inheritance, and still precede all callable bodies.
    // Schema errors retain conservative exception flow rather than analyzing invalid cycles.
    if errors.is_empty() {
        let registered_parents: Vec<_> = class_map.iter().filter_map(|(name, class)|
            class.extends.as_ref().map(|parent| (name.clone(), parent.clone()))).collect();
        checker.exception_analysis = Some(crate::optimize::CheckerExceptionAnalysis::new(program, &registered_parents));
        checker.exception_registered_parents = registered_parents;
    }
    let (_, initial_top_level_errors) = checker.check_top_level_program(program);
    lap("top_level_first", &mut mark);

    checker.resolve_unchecked_functions(&mut errors);
    lap("unchecked_functions", &mut mark);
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
    let mut methods_to_check = flattened_classes.to_vec();
    methods_to_check.extend(flatten_enum_methods(program, flattened_enums));
    lap("collect_method_units", &mut mark);
    checker.type_check_methods_until_stable(&methods_to_check, &mut errors)?;
    // A free function is resolved at its first call, BEFORE any method body is checked, so a
    // function returning a method's result (`function f(Fluent $f) { return $f->name; }` over
    // `__get`) kept the method's placeholder `int` as its own return type and handed its caller
    // a boxed pointer as an integer. Re-resolve those returns now that method types are settled,
    // and recheck the methods when one moved.
    // A map walk may visit every caller before its callee, so each round advances only one
    // forwarding edge. Allow the full declaration chain instead of leaving longer chains on
    // their scalar seeds after three rounds. Stable programs still exit as soon as nothing moves.
    let return_round_limit = checker.fn_decls.len().saturating_add(1).max(3);
    for _ in 0..return_round_limit {
        let returns_before: HashMap<String, crate::types::PhpType> = checker
            .functions
            .iter()
            .map(|(name, sig)| (name.clone(), sig.return_type.clone()))
            .collect();
        if !checker.reinfer_undeclared_function_returns() {
            break;
        }
        // Re-resolving narrows a return back to what its call-site parameter types imply, which
        // undid the dynamic-only widening above: `function opt($b = null) { return $b; }` called
        // as `opt()` and through `call_user_func('opt', "probe")` returned `Str`, and `opt()`
        // printed `""` instead of `NULL`. Re-apply it before the methods see the new returns.
        checker.widen_dynamic_only_passthrough_returns();
        let moved: Vec<String> = checker
            .functions
            .iter()
            .filter(|(name, sig)| returns_before.get(*name) != Some(&sig.return_type))
            .map(|(name, _)| name.clone())
            .collect();
        checker.method_worklist.functions_moved(moved.iter().map(String::as_str));
        checker.type_check_methods_until_stable(&methods_to_check, &mut errors)?;
    }
    checker.recheck_foreach_warning_functions(&mut errors);
    lap("methods_until_stable", &mut mark);
    checker.publish_unspecialized_method_param_seeds();
    patch_builtin_spl_storage_signatures(&mut checker);
    apply_implicit_stringable_interfaces(&mut checker.classes);
    // The implicit `Stringable` implementations just added change which classes satisfy an interface
    // receiver, so no dispatch answer memoized before this point may be reused.
    checker.subtype_dispatch_cache.borrow_mut().1.clear();
    checker.descendant_classes_cache.borrow_mut().1.clear();
    checker.interface_implementers_cache.borrow_mut().1.clear();
    lap("post_passes", &mut mark);
    let failed_body_errors = checker.recheck_failed_function_bodies(&initial_top_level_errors);

    let (final_global_env, final_top_level_errors) = checker.check_top_level_program(program);
    lap("top_level_final", &mut mark);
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
        // A refused program goes back to the pipeline with its tolerated faults among the errors,
        // which is what it would have met without tolerance: `runtime_faults::demote` reads them.
        errors.extend(std::mem::take(&mut checker.tolerated_runtime_faults));
        return Err(CompileError::from_many(errors));
    }

    // Every diagnostic that reads a declared by-reference parameter type has now run, so the
    // signature can stop describing the declaration and start describing the CELL — which for a
    // parameter the callee widens is boxed on both sides of the call. See
    // `Checker::publish_widened_ref_param_signatures`.
    checker.publish_widened_ref_param_signatures();
    if trace {
        eprintln!(
            "[elephc-typecheck] total={:.2}s",
            start.elapsed().as_secs_f64()
        );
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
mod complexity_tests;

#[cfg(test)]
mod tests {
    fn foreach_warnings(source: &str) -> Vec<String> {
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let program = crate::parser::parse(&tokens).expect("parse");
        crate::types::checker::check_types(
            &program,
            crate::codegen_support::platform::Target::new(
                crate::codegen_support::platform::Platform::MacOS,
                crate::codegen_support::platform::Arch::AArch64,
            ),
        )
        .expect("check")
        .warnings
        .into_iter()
        .filter(|warning| warning.message.starts_with("foreach() argument"))
        .map(|warning| warning.message)
        .collect()
    }

    /// Declared void functions also need their loop diagnostics refreshed after methods settle.
    #[test]
    fn foreach_warning_uses_settled_forward_method_return() {
        let warnings = foreach_warnings(r#"<?php
class EntrySource {
    private $entries = ['one', 'two'];
    public function values() { return $this->entries; }
}
function walk(EntrySource $source): void {
    $entries = $source->values();
    foreach ($entries as $value) { echo $value; }
}
walk(new EntrySource());
"#);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// Callable-array narrowing must not retain a diagnostic emitted against the method seed.
    #[test]
    fn foreach_warning_uses_settled_indirect_method_return() {
        let warnings = foreach_warnings(r#"<?php
class Registry {
    private $entries = ['a' => ['one', 'two']];
    public function getEntries() { return $this->entries; }
    public function load($name) {}
}
function visit(array $callbacks): void {
    foreach ($callbacks as $callback) {
        if (is_array($callback) && $callback[0] instanceof Registry) {
            foreach ($callback[0]->getEntries() as $prefix => $items) {
                echo $prefix, ':', implode(',', $items);
            }
        }
    }
}
visit([[new Registry(), 'load']]);
"#);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// A nested closure has its own storage scope but must refresh with its enclosing function.
    #[test]
    fn foreach_warning_refreshes_nested_closure_subjects() {
        let warnings = foreach_warnings(r#"<?php
class EntrySource {
    private $entries = ['one', 'two'];
    public function values() { return $this->entries; }
}
function walk(EntrySource $source): void {
    $visit = function () use ($source): void {
        foreach ($source->values() as $value) { echo $value; }
    };
    $visit();
}
walk(new EntrySource());
"#);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// The diagnostic refresh must follow free-function return reinference as well as methods.
    #[test]
    fn foreach_warning_uses_settled_free_function_wrapper() {
        let warnings = foreach_warnings(r#"<?php
class EntrySource {
    private $entries = ['one', 'two'];
    public function values() { return $this->entries; }
}
function entries(EntrySource $source) { return $source->values(); }
function walk(EntrySource $source): void {
    foreach (entries($source) as $value) { echo $value; }
}
walk(new EntrySource());
"#);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// A long forwarding chain must settle even when the map walk visits callers first.
    #[test]
    fn foreach_warning_uses_settled_deep_function_chain() {
        let mut source = String::from(r#"<?php
class EntrySource {
    private $entries = ['one', 'two'];
    public function values() { return $this->entries; }
}
function entries0(EntrySource $source) { return $source->values(); }
"#);
        for index in 1..32 {
            source.push_str(&format!(
                "function entries{index}(EntrySource $source) {{ return entries{}($source); }}\n",
                index - 1,
            ));
        }
        source.push_str(r#"
function walk(EntrySource $source): void {
    foreach (entries31($source) as $value) { echo $value; }
}
walk(new EntrySource());
"#);
        let warnings = foreach_warnings(&source);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// Rewalking for diagnostics must not narrow a return widened for dynamic callers.
    #[test]
    fn foreach_warning_preserves_dynamic_return_widening() {
        let tokens = crate::lexer::tokenize(r#"<?php
class EntrySource {
    private $entries = ['one', 'two'];
    public function values() { return $this->entries; }
}
function opt($value = null) {
    $source = new EntrySource();
    foreach ($source->values() as $entry) { echo $entry; }
    return $value;
}
opt();
$callback = 'opt';
call_user_func($callback, 'probe');
"#).expect("tokenize");
        let program = crate::parser::parse(&tokens).expect("parse");
        let result = crate::types::checker::check_types(
            &program,
            crate::codegen_support::platform::Target::new(
                crate::codegen_support::platform::Platform::MacOS,
                crate::codegen_support::platform::Arch::AArch64,
            ),
        ).expect("typecheck");
        assert_eq!(result.functions["opt"].return_type, crate::types::PhpType::Mixed);
        assert!(!result.warnings.iter().any(|warning| warning.message.starts_with("foreach() argument")));
    }

    /// Method rounds and both top-level walks replace their own provisional loop diagnostics.
    #[test]
    fn foreach_warning_uses_settled_method_and_top_level_subjects() {
        let warnings = foreach_warnings(r#"<?php
class Consumer {
    public function walk(EntrySource $source): void {
        foreach ($source->values() as $value) { echo $value; }
    }
}
class EntrySource {
    private $entries = ['one', 'two'];
    public function values() { return $this->entries; }
}
$source = new EntrySource();
foreach ($source->values() as $value) { echo $value; }
(new Consumer())->walk($source);
"#);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// Refreshing speculative diagnostics must keep real scalar loops, including uncalled bodies.
    #[test]
    fn foreach_warning_keeps_real_scalar_sites() {
        let warnings = foreach_warnings(r#"<?php
class ScalarSource { public function value() { return 42; } }
function walk(ScalarSource $source): void {
    foreach ($source->value() as $value) { echo $value; }
}
function uncalled(): void { foreach (false as $value) { echo $value; } }
walk(new ScalarSource());
foreach ('text' as $value) { echo $value; }
"#);
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        for kind in ["int", "false", "string"] {
            assert!(warnings.iter().any(|warning| warning.contains(&format!("{kind} given"))), "{warnings:?}");
        }
    }

    /// Every enum `inject_builtin_enums` registers for a target is a builtin pointer target for
    /// that target and no other name is, so the list the packed and extern prescan consults
    /// (`is_builtin_enum_name`) cannot drift from the injection, including the macOS-only
    /// `Pcntl\QosClass`.
    #[test]
    fn builtin_enum_pointer_targets_match_the_injected_enums() {
        use crate::fast_hash::FastSet as HashSet;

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

    /// Abstract enum method declarations retain their status in parallel class metadata.
    #[test]
    fn enum_metadata_records_abstract_instance_and_static_methods() {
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
            None,
            Vec::new(),
            &[],
            &[method("instance", false), method("statik", true)],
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
        assert!(class.abstract_methods.contains("instance"));
        assert!(class.abstract_static_methods.contains("statik"));
        assert!(!class.method_impl_classes.contains_key("instance"));
        assert!(!class.static_method_impl_classes.contains_key("statik"));
        assert_eq!(class.method_declaring_classes.get("instance").map(String::as_str), Some("State"));
        assert_eq!(class.static_method_declaring_classes.get("statik").map(String::as_str), Some("State"));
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
    let mut order = HashMap::default();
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
