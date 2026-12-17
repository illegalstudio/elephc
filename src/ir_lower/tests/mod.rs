//! Purpose:
//! Unit coverage for AST-to-EIR lowering and module validation.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Tests run the same frontend/optimizer ordering used by `--emit-ir` and
//!   assert that `lower_program` returns validated printable modules.

use crate::fast_hash::FastSet as HashSet;
use std::path::{Path, PathBuf};

use crate::codegen::platform::Target;
use crate::ir::{print_module, Terminator};

/// Schedules expensive target fixtures independently while keeping all five ABIs covered.
macro_rules! supported_target_cases {
    ($name:ident, $verify:ident) => {
        mod $name {
            /// Verifies the fixture on macOS ARM64.
            #[test]
            fn macos_aarch64() { super::$verify("macos-aarch64"); }
            /// Verifies the fixture on iOS devices.
            #[test]
            fn ios_arm64() { super::$verify("ios-arm64"); }
            /// Verifies the fixture on the iOS ARM64 simulator.
            #[test]
            fn ios_sim_arm64() { super::$verify("ios-sim-arm64"); }
            /// Verifies the fixture on Linux ARM64.
            #[test]
            fn linux_aarch64() { super::$verify("linux-aarch64"); }
            /// Verifies the fixture on Linux x86_64.
            #[test]
            fn linux_x86_64() { super::$verify("linux-x86_64"); }
        }
    };
}

mod aggregate_operand_owners;
mod region_lowering_complexity;
mod boxed_operators;
mod loose_comparison_batch;
mod argument_evaluation_owners;
mod computed_property_update_owners;
mod property_dimension_fetch_modes;
mod alias_call_string_owners;
mod method_receiver_owners;
mod property_foreach_owners;
mod property_unset_owners;
mod native_property_read_leases;
mod runtime_property_setters;
mod indexed_property_protocols;
mod callable_argument_labels;
mod object_property_indices;
mod promoted_constructor_references;
mod native_reference_validators;
mod native_reference_store_modes;
mod native_reference_parameter_leases;
mod source_variadic_calls;
mod class_selection_switch;
mod class_info_bodies;
mod method_call_review;
mod erased_xml_presence;
mod ordinary_prefix_storage;
mod scalar_parameter_owners;
mod mixed_scalar_param_guards;
mod str_nul_guard;
mod global_return_owners;
mod web_superglobal_assignments;
mod conditional_assignment_owners;
mod borrowed_string_reads;
mod mbstring_fast_semantics;
mod buffer_element_updates;
mod ref_local_append;
mod foreach_hash_scalars;
mod element_value_views;
mod settype_foreach;
mod string_offset_lifetime;
mod string_offset_writes;
mod arrays;
mod object_literal_storage;
mod unset_collection;
mod typed_element_refs;
mod list_hash_param_binding;
mod array_edge_guards;
mod sparse_key_writes;
mod assoc_push;
mod append_writes;
mod nullable_array_merges;
mod array_reference_outputs;
mod array_implode;
mod array_membership;
mod call_coercion_owners;
mod integer_destinations;
mod callable_flow_safety;
mod loop_closures;
mod method_loop_counters;
mod nullable_fallback_flow;
mod reused_loop_counters;
mod counter_fast_paths;
mod callable_property_owners;
mod class_introspection_owners;
mod closure_bind_owners;
mod closure_scope_variants;
mod corpus;
mod debug_info;
mod descriptor_ownership;
mod descriptor_reference_layouts;
mod descriptor_unpack_keys;
mod destructor_catch_preservation;
mod dom_html_review;
mod dynamic_spreads;
mod effects;
mod container_store_effects;
mod call_effect_followups;
mod generator_identity;
mod method_receiver_roots;
mod enum_argument_boundaries;
mod enum_review;
mod enum_result_owners;
mod dynamic_call_footprint;
mod string_append;
mod eval_ownership;
mod eval_native_reference_layout;
mod native_reference_outputs;
mod native_reference_mutations;
mod eval_typed_array_boundaries;
mod eval_default_helpers;
mod default_review_boundaries;
mod exhaustive;
mod ownership;
mod property_element_unset;
mod transient_string_claims;
mod strip_tags_review;
mod weak_map_places;
mod backtrace_labels;
mod preg_match_all_review;
mod clone_override_planning;
mod preg_capture_types;
mod php_site_symbol;
mod object_mixed_return_owners;
mod numeric_string_comparisons;
mod packed_record_addresses;
mod fixed_layout_field_narrowing;
mod scalar_load_owners;
mod buffer_lengths;
mod branch_conditions;
mod boxed_array_write_owners;
mod boxed_array_reduce;
mod boxed_array_aggregates;
mod keyed_array_kernels;
mod boxed_array_multisort;
mod builtin_datetime_methods;
mod eval_demand;
mod instanceof_operand_owners;
mod guarded_interface_receivers;
mod guarded_interface_mutations;
mod if_join_divergent_locals;
mod switch_initialization;
mod iter_start_origin;
mod iterator_cleanup;
mod iterator_aggregate_owners;
mod lowering_complexity;
mod frame_density;
mod escaped_callable_locals;
mod magic_call_fallback;
mod boxed_array_predicates;
mod boxed_array_set_comparators;
mod reference_loop_cleanup;
mod static_callable_string_owners;
mod static_nested_updates;
mod reference_cells;
mod reference_detach;
mod reference_property_payload;
mod reflection_mirror_ownership;
mod reflection_static_lifetimes;
mod reflection_branch_targets;
mod reference_return_boundaries;
mod reference_return_siblings;
mod reference_override_results;
mod callable_operand_owners;
mod late_string_argument_owners;
mod native_isset_key_owners;
mod converted_merge_owners;
mod capture_view_owners;
mod static_properties;
mod nested_append_review;
mod property_default_scope;
mod asymmetric_properties;
mod int_property_incdec;
mod magic_set_unwind;
mod static_receiver_writes;
mod synthetic_arrays;
mod throwable_constructors;
mod mixed_throw_errors;
mod hosted_exception_discard;
mod xml_parser_arguments;
mod simplexml_targets;
mod simplexml_reference_arguments;
mod simplexml_target_corpora;
mod instance_dimension_incdec;
mod native_property_child_probes;
mod shared_property_reads;
mod runtime_name_ladder_size;
mod erased_write_helpers;

/// The bodies that hold the lowering of the property writes `function` makes through a receiver that
/// lost its class: the function itself and the shared helpers those writes call
/// (`crate::ir_lower::erased_writes`), whose bodies are the ladders the sites used to inline.
fn with_erased_write_helpers<'m>(
    module: &'m crate::ir::Module, function: &'m crate::ir::Function,
) -> Vec<&'m crate::ir::Function> {
    let mut bodies = vec![function];
    let called = function.instructions.iter()
        .filter(|inst| is_erased_write_call(module, inst))
        .filter_map(|inst| match inst.immediate {
            Some(crate::ir::Immediate::Data(id)) => Some(module.data.function_names[id.as_raw() as usize].as_str()),
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>();
    bodies.extend(module.functions.iter().filter(|candidate| called.contains(candidate.name.as_str())));
    assert_eq!(bodies.len(), called.len() + 1, "{} calls an erased-write helper that has no body", function.name);
    bodies
}

/// The shared helper of one erased property write: `form` is `set`, `setd`, `push`, `assign`,
/// `inc`, `dec` or `op<Operator>` and `property` a lower-case name. A body with that single write
/// lowers inside it exactly as the same statement did inline in the caller.
fn erased_write_helper<'m>(
    module: &'m crate::ir::Module, form: &str, property: &str,
) -> &'m crate::ir::Function {
    let prefix = format!("{}{form}", crate::names::ERASED_WRITE_HELPER_PREFIX);
    let suffix = format!("@{property}");
    module.functions.iter()
        .find(|candidate| candidate.name.starts_with(&prefix) && candidate.name.ends_with(&suffix))
        .unwrap_or_else(|| panic!("no erased write helper {form} of {property}"))
}

/// Whether `inst` is the call of a shared erased-write helper, which is not a call the PHP source wrote.
fn is_erased_write_call(module: &crate::ir::Module, inst: &crate::ir::Instruction) -> bool {
    inst.op == crate::ir::Op::Call && matches!(inst.immediate, Some(crate::ir::Immediate::Data(id))
        if module.data.function_names[id.as_raw() as usize].starts_with(crate::names::ERASED_WRITE_HELPER_PREFIX))
}

/// Whether `function` or a shared erased-write helper it calls holds an instruction `predicate` accepts.
fn any_with_erased_writes(
    module: &crate::ir::Module, function: &crate::ir::Function,
    predicate: impl Fn(&crate::ir::Instruction) -> bool,
) -> bool {
    with_erased_write_helpers(module, function).into_iter()
        .any(|body| body.instructions.iter().any(&predicate))
}

/// Runs frontend, type checking, optimization, and EIR lowering for a source string.
fn lower_source(source: &str) -> crate::ir::Module {
    lower_source_at(source, Path::new("main.php"), Path::new("."))
}

/// Runs frontend, type checking, optimization, and EIR lowering for a file.
fn lower_file(path: &Path) -> crate::ir::Module {
    let source = std::fs::read_to_string(path).expect("failed to read PHP fixture");
    let parent = path.parent().unwrap_or(Path::new("."));
    lower_source_at(&source, path, parent)
}

/// Runs the `--emit-ir` frontend ordering for a source string and base path.
fn lower_source_at(source: &str, main_file_path: &Path, parent: &Path) -> crate::ir::Module {
    lower_source_at_for_target(source, main_file_path, parent, Target::detect_host())
}

/// Runs the corpus frontend for a selected target, including precheck availability folding.
pub(crate) fn lower_source_at_for_target(
    source: &str,
    main_file_path: &Path,
    parent: &Path,
    target: Target,
) -> crate::ir::Module {
    let display = main_file_path.display().to_string();
    try_lower_source_at_for_target(source, main_file_path, parent, target)
        .unwrap_or_else(|error| panic!("EIR lowering failed for {display}: {error:?}"))
}

/// Prelude-inventory group naming the fixture source's own declarations, forced reachable.
const FIXTURE_DECLARATIONS_GROUP: &str = "ir-lower-test-fixture";

/// Runs the same frontend and lowering but hands back the lowering `Result`.
///
/// Refusal tests need the error rather than a panic: `lower_program` reports a shape EIR
/// lowering declines through `LoweringError::Unsupported`, which the CLI prints as an ordinary
/// source diagnostic.
fn try_lower_source_at_for_target(
    source: &str,
    main_file_path: &Path,
    parent: &Path,
    target: Target,
) -> Result<crate::ir::Module, crate::ir_lower::LoweringError> {
    try_lower_source_at_for_target_with_reachability(source, main_file_path, parent, target, false)
}

/// Emits executable corpora after the same declaration reachability pass used in production.
fn lower_reachable_source_at_for_target(
    source: &str, main_file_path: &Path, parent: &Path, target: Target,
) -> crate::ir::Module {
    try_lower_source_at_for_target_with_reachability(source, main_file_path, parent, target, true)
        .unwrap_or_else(|error| panic!("EIR corpus lowering failed for {}: {error:?}", main_file_path.display()))
}

/// Shares frontend setup while declaration-inspection tests retain their unpruned functions.
fn try_lower_source_at_for_target_with_reachability(
    source: &str, main_file_path: &Path, parent: &Path, target: Target, prune: bool,
) -> Result<crate::ir::Module, crate::ir_lower::LoweringError> {
    let source_mode = crate::source::SourceMode::from_path(main_file_path);
    let tokens =
        crate::lexer::tokenize_with_mode(source, source_mode).expect("tokenize failed");
    let parsed =
        crate::parser::parse_with_mode(&tokens, source_mode).expect("parse failed");
    let main_file_path = PathBuf::from(main_file_path);
    let defines = HashSet::default();
    let parsed = crate::source::finalize_physical_program(
        parsed,
        source,
        &main_file_path,
        source_mode,
        &defines,
    )
    .expect("physical-source finalization failed");
    let (autoload_registry, parsed) = crate::autoload::Registry::build(parent, parsed);
    let (ast, _, included_sources) =
        crate::resolver::resolve_collecting_includes_with_defines_and_sources(parsed, parent, &defines)
            .expect("resolver failed");
    let ast = crate::autoload::collect_aliases(ast).expect("alias collection failed");
    let needs_pgsql = crate::pgsql_prelude::program_uses_surface(&ast);
    let mut prelude_inventory = crate::optimize::reachability::PreludeInventory::new();
    // The fixture's own declarations stay lowered whether or not its top level calls them: these
    // tests inspect a named function or method's EIR, and most declare helpers only to lower
    // them. Compiler preludes are still pruned exactly as `pipeline::compile` prunes them.
    prelude_inventory.record_program(FIXTURE_DECLARATIONS_GROUP, &ast);
    let ast = crate::pdo_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    // Same injection order as `pipeline::compile`: mysqli after PDO, so the
    // shared `elephc_pdo` externs are merged in exactly once.
    let ast = crate::mysqli_prelude::inject_if_used(
        ast,
        false,
        crate::php_version::PhpVersion::default(),
        &mut prelude_inventory,
    );
    let ast = crate::tz_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::list_id_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::var_export_prelude::inject_if_used(ast, &mut prelude_inventory);
    let (ast, _) = crate::opcache_prelude::inject_if_used(
        ast,
        crate::php_version::PhpVersion::default(),
        false,
        None,
        &[],
        &[],
        None,
        false,
        false,
        &crate::opcache_prelude::AutoloadedFunctions::default(),
        &mut prelude_inventory,
    );
    let ast = crate::image_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::hash_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    // Mirrors `pipeline::compile`: the URI surface is declared before the core prelude.
    let ast = crate::uri_prelude::inject_if_used_for_version(
        ast,
        false,
        crate::php_version::PhpVersion::default(),
        &mut prelude_inventory,
    );
    let ast = crate::core_prelude::inject_if_used(ast, false, false, &mut prelude_inventory);
    let ast = crate::bcmath_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::gmp_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::sodium_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::password_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::random_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::testing_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    // The array compatibility preludes `pipeline::compile` injects at the same point.
    let ast = crate::array_edge_prelude::inject_if_used(ast, &mut prelude_inventory);
    let ast = crate::array_gradual_prelude::inject_if_used(ast, &mut prelude_inventory);
    let ast = crate::array_ucompare_prelude::inject_if_used(ast, &mut prelude_inventory);
    let ast = crate::curl_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    // The curl prelude's OpenBaseDir guard reads ini_get; the ini surface ships with the
    // injection the production pipeline adds for a program that references it.
    let ast = crate::opcache_prelude::inject_ini_wrappers(
        ast,
        crate::php_version::PhpVersion::default(),
        &[],
        &mut prelude_inventory,
    );
    let ast = crate::xml_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::tidy_prelude::inject_if_used(
        ast,
        false,
        "",
        "",
        false,
        &mut prelude_inventory,
    );
    let ast = crate::zip_prelude::inject_if_used(ast, false, false, &mut prelude_inventory);
    let ast = crate::sysv_prelude::inject_if_used(ast, &mut prelude_inventory);
    let ast = crate::fileinfo_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::ftp_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    // Mirrors `pipeline::compile`: `setlocale()` and `nl_langinfo()` are declared by the locale
    // prelude ahead of Intl, so an example that calls them type-checks here as in the CLI.
    let locale_used = crate::locale_prelude::program_uses_locale(&ast);
    let ast = crate::locale_prelude::inject_if_used(ast, locale_used, target.platform);
    // Same position as `pipeline::compile`: Intl declarations call `pack`, so they must be
    // visible before prelude usage scans. The plain CLI profile has no manifest to force the
    // surface, so usage detection selects it exactly as it does for a standalone script.
    let ast = crate::intl::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::readline_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::tokenizer_prelude::inject_if_used_with_web(ast, false, 134_217_728, false, &mut prelude_inventory);
    let ast = crate::dom_html_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = crate::dom_modern_prelude::inject_if_used(
        ast,
        crate::php_version::PhpVersion::default(),
        false,
        &mut prelude_inventory,
    );
    let ast = crate::version_prelude::inject_if_used(
        ast,
        crate::php_version::PhpVersion::default(),
        &crate::opcache_prelude::AutoloadedFunctions::default(),
        &mut prelude_inventory,
    );
    let ast = crate::pcre_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = if needs_pgsql {
        let ast = crate::pgsql_prelude::inject_if_used(ast, true, &mut prelude_inventory);
        crate::pgsql_prelude::ini::route(ast, &mut prelude_inventory)
    } else {
        ast
    };
    let ast = crate::name_resolver::resolve(ast).expect("name resolution failed");
    let (ast, _, autoload_sources) = crate::autoload::run_collecting_included_with_defines_and_sources(
        ast,
        parent,
        &autoload_registry,
        &defines,
    )
    .expect("autoload failed");
    let ast = crate::dom_html_prelude::inject_after_autoload(ast, &mut prelude_inventory)
        .expect("autoload DOM prelude injection failed");
    // The compatibility preludes `pipeline::compile` injects once the autoloaded classes are
    // spliced in (`compat-preludes` phase): the lowering routes `array_merge`, `array_walk`,
    // `min`/`max`, `filter_var` and friends to these helpers, so a fixture lowered without them
    // takes the bare native path and no longer matches what a real build emits.
    let ast = crate::array_edge_prelude::inject_if_used(ast, &mut prelude_inventory);
    let ast = crate::array_gradual_prelude::inject_if_used(ast, &mut prelude_inventory);
    let ast = crate::array_ucompare_prelude::inject_if_used(ast, &mut prelude_inventory);
    let ast = crate::array_merge_prelude::inject_if_used(ast, &mut prelude_inventory);
    let mut ast = ast;
    crate::globals_dynamic::lower(&mut ast).expect("computed GLOBALS key lowering failed");
    let ast = crate::backend_gap_prelude::inject_if_used(ast, &mut prelude_inventory);
    let ast = crate::object_cast_prelude::inject_if_used(ast, &mut prelude_inventory)
        .expect("object-cast prelude failed");
    // Mirrors `pipeline::compile`, which desugars the `func_get_args()` family between
    // `autoload::run` and constant folding. Without it an example using those functions
    // reaches the checker as an undefined call, so the corpus would fail on valid PHP.
    let ast = crate::func_args::desugar(ast).expect("func_args desugar failed");
    let ast = crate::optimize::fold_constants_for_target(ast, target);
    // Mirrors `pipeline::compile`: checking runs to a generic-instantiation fixpoint. A generic
    // CLASS is instantiated by that driver rather than by the checker, so a plain
    // `check_with_target` here hands the checker a template and reports `Unknown type: T` on an
    // example that compiles perfectly well through the CLI.
    let (ast, mut check_result) = crate::generics::monomorphize(ast, |program, bounds| {
        crate::types::check_with_target_and_bounds(program, target, bounds)
    })
    .expect("type check failed");
    // Mirrors `pipeline::compile`: runtime scalar-parameter guard sites stay observable to
    // every post-typecheck phase.
    let scalar_guard_sites =
        crate::optimize::install_scalar_guard_arg_sites(check_result.scalar_guard_arg_sites.clone());
    let ast = crate::optimize::propagate_constants(ast, check_result.mixed_storage_local_names(), check_result.buffer_read_sites.clone());
    let ast = crate::optimize::prune_constant_control_flow(
        ast,
        check_result.local_binding_decision_spans(),
    );
    let ast = crate::optimize::normalize_control_flow(
        ast,
        check_result.local_binding_decision_spans(),
    );
    let ast = crate::optimize::eliminate_dead_code(
        ast,
        check_result.local_binding_decision_spans(),
        check_result.branch_boxed_store_sites.clone(),
    );
    drop(scalar_guard_sites);
    let ast = if prune {
        let roots = crate::generics::instantiation_roots(&check_result.requested_instantiations)
            .into_iter().collect();
        crate::optimize::prune_unreachable_declarations(ast, &mut check_result,
            crate::optimize::reachability::PruneOptions {
                inventory: &prelude_inventory, forced_groups: &HashSet::default(),
                exported_functions: &roots, eval_forced: false,
            })
    } else { ast };
    let catalog = crate::ir::SourceCatalog::from_units(std::iter::once(crate::resolver::SourceUnit {
        canonical_path: main_file_path.canonicalize().unwrap_or_else(|_| main_file_path.clone()),
        mode: source_mode,
        source: std::sync::Arc::from(source),
    }).chain(included_sources.source_units.into_values())
      .chain(autoload_sources.source_units.into_values()))
        .expect("source catalog construction failed");
    let mut module = crate::ir_lower::lower_program_with_source_catalog(
        &ast, &check_result, target, &main_file_path, false, catalog,
    )?;
    module.declared_class_source_files = autoload_sources.class_likes;
    module.declared_class_source_files.extend(included_sources.class_likes);
    module.declared_function_source_files = autoload_sources.functions;
    module.declared_function_source_files.extend(included_sources.functions);
    drop_internal_comparators(&mut module);
    Ok(module)
}

/// Names of the program-wide comparators every lowered module carries for `__rt_php_compare`.
const INTERNAL_COMPARATORS: [&str; 2] =
    ["__elephc_internal_object_compare", "__elephc_internal_order_compare"];

/// Removes the always-emitted internal comparators from a lowered test module.
///
/// They are runtime support (the shared `__rt_php_compare` calls them), not part of the program a
/// test inspects: their bodies hold calls, loops and synthetic spans that would otherwise count as
/// the fixture's own and make the EIR text depend on how many modules the process lowered before.
pub(super) fn drop_internal_comparators(module: &mut crate::ir::Module) {
    module.functions.retain(|function| !INTERNAL_COMPARATORS.contains(&function.name.as_str()));
}


#[test]
fn lowering_source_catalog_preserves_original_entry() {
    let source = "<?php echo __FILE__;";
    let module = lower_source(source);
    let catalog = module.source_catalog().expect("lowering must retain source inputs");
    let entries: Vec<_> = catalog.iter().collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(&*entries[0].1.source, source);
    assert_eq!(entries[0].1.mode, crate::source::SourceMode::Php);
}

/// Verifies lowering the same program twice gives the same EIR.
///
/// Every std hash map draws its own seed, including two built by the same process, so a pass
/// that emits code in a map's order gives a different body each time. The loop storage contract
/// here holds eight locals, so two runs agreeing by chance is unlikely; it was the order in which
/// `apply_loop_storage_contracts` boxed them, and it made Symfony's assembly differ between builds.
#[test]
fn lowering_is_deterministic_across_runs() {
    let source = r#"<?php
function more(): bool
{
    static $left = 3;
    return --$left > 0;
}

function consume(string $line, int &$cursor): bool
{
    $a = 0;
    $b = 0;
    $c = 0;
    $d = 0;
    $e = 0;
    $g = 0;
    do {
        $n = strspn($line, " ", $cursor);
        $a += $n;
        $b += $n;
        $c += $n;
        $d += $n;
        $e += $n;
        $g += $n;
        $cursor += $n;
        if (isset($line[$cursor])) {
            return 0 < $a + $b + $c + $d + $e + $g;
        }
    } while (more());
    return false;
}

$c = 0;
var_dump(consume("   x", $c), $c);
"#;
    // Compiler-made spans draw their line from one counter for the whole process, which the tests
    // running beside this one advance too. Each is renumbered by first appearance, so the runs must
    // still agree on every instruction, on its order and on which spans are the same one.
    let run = || number_synthetic_spans(&print_module(&lower_source(source)));
    let first = run();
    for _ in 0..3 {
        assert_eq!(run(), first);
    }
}

/// Replaces each compiler-made span line of printed EIR with the rank of its first appearance.
fn number_synthetic_spans(text: &str) -> String {
    let mut ranks: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut pieces = text.split("span: ");
    let mut out = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        let digits = piece.len() - piece.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (line, rest) = piece.split_at(digits);
        out.push_str("span: ");
        // The fixture has a few dozen lines; a larger one is a compiler-made position.
        if line.parse::<u64>().is_ok_and(|line| line > 1_000) {
            let next = ranks.len();
            out.push_str(&format!("#{}", ranks.entry(line).or_insert(next)));
        } else {
            out.push_str(line);
        }
        out.push_str(rest);
    }
    out
}

/// Verifies lowering emits valid EIR for functions, arrays, foreach, and loops.
#[test]
fn lowers_control_flow_arrays_and_functions() {
    let module = lower_source(
        r#"<?php
function inc(int $x): int {
    return $x + 1;
}
$items = [1, 2];
$items[] = inc(2);
foreach ($items as $k => $v) {
    echo $v;
}
while (time()) {
    break;
}
"#,
    );
    let text = print_module(&module);
    assert!(text.contains("function inc"), "missing lowered function: {text}");
    assert!(text.contains("function {main}"), "missing lowered main: {text}");
    assert!(text.contains("array_new"), "missing array construction: {text}");
    assert!(text.contains("iter_start"), "missing foreach iterator: {text}");
}

/// Verifies dead `try.after` joins are terminated as unreachable for heap-returning functions,
/// with and without a `finally` body.
#[test]
fn dead_try_after_joins_are_unreachable() {
    let module = lower_source(
        r#"<?php
final class Conn { public function __construct(public string $dsn) {} }
final class Factory {
    public function create(string $dsn): Conn {
        try { return new Conn($dsn); }
        catch (\Throwable $e) { throw new \RuntimeException('fail'); }
    }
}
final class ArrayFactory {
    public function values(): array {
        try { return [1, 2]; }
        catch (\Throwable $e) { throw new \RuntimeException('fail'); }
        finally { $cleanup = true; }
    }
}
echo (new Factory())->create('pg')->dsn;
echo (new ArrayFactory())->values()[0];
"#,
    );

    let create = module
        .class_methods
        .iter()
        .find(|function| function.name == "Factory::create")
        .expect("missing Factory::create EIR");
    let create_after = create
        .blocks
        .iter()
        .find(|block| block.name == "try.after")
        .expect("missing Factory::create try.after block");
    assert_eq!(create_after.terminator, Some(Terminator::Unreachable));

    let values = module
        .class_methods
        .iter()
        .find(|function| function.name == "ArrayFactory::values")
        .expect("missing ArrayFactory::values EIR");
    let values_after = values
        .blocks
        .iter()
        .find(|block| block.name == "try.after")
        .expect("missing ArrayFactory::values try.after block");
    assert_eq!(values_after.terminator, Some(Terminator::Unreachable));
}

/// Verifies class method declarations are lowered into the class-method table.
#[test]
fn lowers_class_method_bodies() {
    let module = lower_source(
        r#"<?php
class Counter {
    public function value(): int {
        return 7;
    }
}
$counter = new Counter();
echo $counter->value();
"#,
    );
    let text = print_module(&module);
    assert!(
        text.contains("function Counter::value"),
        "missing lowered method body: {text}"
    );
    assert!(text.contains("flags(method)"), "missing method flag: {text}");
}

/// Verifies a native program without Reflection references does not lower the synthetic surface.
#[test]
fn plain_program_omits_unreferenced_builtin_reflection_methods() {
    let module = lower_source("<?php echo 1;");
    assert!(
        module
            .class_methods
            .iter()
            .all(|function| !function.name.starts_with("Reflection")),
        "plain EIR unexpectedly contains builtin Reflection methods"
    );
}

/// A `mixed` receiver's Reflection method resolves only through the Reflection family: the builtin
/// classes and a user class inheriting their bodies. An unrelated class never joins it, which is
/// what lets every mixed call site scan the family instead of the whole class table.
#[test]
fn reflection_family_holds_only_classes_reaching_a_reflection_body() {
    let module = lower_source(
        r#"<?php
class MyReflection extends ReflectionClass {}
class Plain { public function getName(): string { return 'p'; } }
function name(mixed $object): string { return $object->getName(); }
echo name(new MyReflection('Plain')), name(new Plain());
"#,
    );
    let family = super::reflection::reflection_family(&module);
    assert!(family.iter().any(|name| name == "MyReflection"), "{family:?}");
    assert!(family.iter().any(|name| name == "ReflectionClass"), "{family:?}");
    assert!(!family.iter().any(|name| name == "Plain"), "{family:?}");
    assert!(
        module.class_methods.iter().any(|function| function.name.eq_ignore_ascii_case("ReflectionClass::getName")),
        "a mixed getName() call must still lower the Reflection body"
    );
}

/// Signature questions that scan the whole class table run once per program, however many call
/// sites ask: the interface-narrowed and the Mixed-receiver ones used to rescan every class per
/// call site, about half of a Symfony build's lowering phase.
#[test]
fn whole_class_table_signature_questions_scan_once() {
    lower_source(
        r#"<?php
interface Shape { public function area(int $scale = 1); }
class Square implements Shape { public function area(int $scale = 1) { return 4 * $scale; } }
class Circle implements Shape { public function area(int $scale = 1) { return 3 * $scale; } }
function total(Shape $shape): int { return $shape->area() + $shape->area(2) + $shape->area(); }
function any(mixed $shape): int { return $shape->area() + $shape->area(3); }
echo total(new Square()), total(new Circle()), any(new Square());
"#,
    );
    let (scans, answers, narrowed) = super::expr::memoized_signature_stats();
    assert_eq!(scans, answers, "each question scans the class table once");
    assert!(narrowed.iter().any(|(scope, method)| scope == "Shape" && method == "area"), "{narrowed:?}");
}

/// The module's folded-name index finds the same function or closure the linear scan codegen
/// used per direct call found: the first one, functions before closures.
#[test]
fn function_or_closure_index_matches_the_linear_scan() {
    let module = lower_source(
        r#"<?php
function Greet(string $who): string { return "hi $who"; }
function twice(callable $f): string { return $f('a') . $f('b'); }
echo Greet('x'), twice(fn ($v) => strtoupper($v)), twice(function ($v) { return $v; });
"#,
    );
    assert!(!module.closures.is_empty());
    for function in module.functions.iter().chain(module.closures.iter()) {
        let key = crate::names::php_symbol_key(function.name.trim_start_matches('\\'));
        let expected = module
            .functions
            .iter()
            .chain(module.closures.iter())
            .find(|candidate| crate::names::php_symbol_key(candidate.name.trim_start_matches('\\')) == key)
            .map(|candidate| candidate as *const _);
        let found = module.function_or_closure_by_key(&key).map(|candidate| candidate as *const _);
        assert_eq!(found, expected, "{}", function.name);
    }
    assert!(module.function_or_closure_by_key("greet").is_some());
    assert!(module.function_or_closure_by_key("missing").is_none());
}

/// Verifies a native ReflectionClass use retains its constructor and called method body.
#[test]
fn native_reflection_program_lowers_reachable_builtin_methods() {
    let module = lower_source(
        r#"<?php
class Plain {}
$reflection = new ReflectionClass('Plain');
echo $reflection->getName();
"#,
    );
    let method_names = module
        .class_methods
        .iter()
        .map(|function| function.name.as_str())
        .collect::<HashSet<_>>();
    assert!(method_names.contains("ReflectionClass::__construct"));
    assert!(method_names.contains("ReflectionClass::getName"));
}

/// Verifies a user Reflection subclass retains the builtin constructor and inherited methods.
#[test]
fn native_reflection_subclass_lowers_reachable_builtin_methods() {
    let module = lower_source(
        r#"<?php
class ReflectedTarget {}
class UserReflection extends ReflectionClass {
    public function __construct(string $name) { parent::__construct($name); }
}
$reflection = new UserReflection(ReflectedTarget::class);
echo $reflection->getName();
"#,
    );
    let method_names = module
        .class_methods
        .iter()
        .map(|function| function.name.as_str())
        .collect::<HashSet<_>>();
    assert!(method_names.contains("ReflectionClass::__construct"));
    assert!(method_names.contains("ReflectionClass::getName"));
}

/// Verifies mixed float/integer comparisons coerce both operands before `fcmp`.
#[test]
fn float_comparison_coerces_integer_operand() {
    let module = lower_source("<?php $t = microtime(true); if ($t > 1000000000) { echo \"ok\"; }");
    let text = print_module(&module);
    assert!(text.contains("i_to_f"), "missing integer-to-float coercion in {text}");
    assert!(text.contains("fcmp"), "missing float comparison in {text}");
}

/// Verifies registry-backed `strlen` becomes ordinary EIR instead of a name-based builtin call.
#[test]
fn strlen_uses_backend_neutral_eir_graph() {
    let module = lower_source(
        "<?php function length_of(string $value): int { return strlen($value); } echo length_of('abc');",
    );
    let text = print_module(&module);
    assert!(text.contains("str_len"), "missing string-length EIR operation: {text}");
    assert!(
        !text.contains("builtin_call @strlen"),
        "strlen leaked through the legacy name-based backend boundary: {text}"
    );
}

/// Dynamic strlen retires its internal cast after reading the length on every target.
#[test]
fn strlen_releases_only_its_internal_string_cast_on_every_target() {
    use crate::ir::Op;

    let source = r#"<?php
function boxedLength(mixed $value): int { return strlen($value); }
function borrowedLength(string $value): int { return strlen($value); }
echo boxedLength("abc"), borrowedLength("abc");
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."),
            crate::codegen::platform::Target::parse(name).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "boxedLength").unwrap();
        let length_index = function.instructions.iter().position(|inst| inst.op == Op::StrLen).unwrap();
        let string = function.instructions[length_index].operands[0];
        let cast = function.instructions.iter().find(|inst| inst.result == Some(string)).unwrap();
        assert_eq!(cast.op, Op::Cast, "{name}");
        assert!(function.instructions[length_index + 1..].iter().any(|inst| {
            inst.op == Op::Release && inst.operands == [string]
        }), "{name}: the detached string must be released after reading its length");
        let borrowed = module.functions.iter().find(|function| function.name == "borrowedLength").unwrap();
        assert!(!borrowed.instructions.iter().any(|inst| inst.op == Op::Cast), "{name}");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Verifies nested autovivification carries a typed fetch-for-write runtime identity.
#[test]
fn nested_autovivify_uses_typed_fetch_for_write_runtime_call() {
    let module = lower_source(
        "<?php $items = [['x', 'y'], 7]; $items[7][1] = 'patched'; echo $items[7][1];",
    );
    let text = print_module(&module);
    assert!(
        text.contains("runtime.array.fetch_for_write"),
        "missing typed fetch-for-write runtime call: {text}"
    );
}

/// Verifies unary string transforms carry typed runtime identities rather than PHP names.
#[test]
fn unary_string_builtins_use_typed_runtime_calls() {
    let module = lower_source(
        "<?php function transform(string $value): string { return strtolower(urlencode($value)); } echo transform('A B');",
    );
    let text = print_module(&module);
    assert!(
        text.contains("runtime.string.url_encode"),
        "missing typed URL-encode runtime call: {text}"
    );
    assert!(
        text.contains("runtime.string.to_lower"),
        "missing typed lower-case runtime call: {text}"
    );
    assert!(
        !text.contains("builtin_call @urlencode") && !text.contains("builtin_call @strtolower"),
        "unary transform leaked through the legacy PHP-name backend boundary: {text}"
    );
}

/// Verifies positional builtin operands use registry types for explicit EIR coercions.
#[test]
fn unary_string_builtin_coerces_mixed_operand_before_runtime_call() {
    let module = lower_source(
        "<?php $value = json_decode('\"abc\"'); echo strtoupper($value);",
    );
    let text = print_module(&module);
    assert!(
        text.contains("cast") && text.contains("runtime.string.to_upper"),
        "missing Mixed-to-Str coercion before typed runtime call: {text}"
    );
}

/// Verifies a descriptor's result contract reaches the EIR, in both directions.
///
/// A descriptor can be LESS precise than the checker, and `json_encode` is that:
/// the checker knows `int|string`, the runtime hands back a boxed Mixed, and the
/// EIR says `mixed` because that is the representation.
///
/// It can also be MORE precise, and that direction is where the bugs were.
/// `getenv` used to override its `string|false` down to a plain `Str`, which is
/// not a layout fact but a lost answer: an unset variable became `""`,
/// indistinguishable from a real empty string. It now carries the union, and it
/// is asserted here so the override cannot come back unnoticed. (`readline` had
/// the same bug; it is now the readline prelude's PHP function, typed by its
/// declaration.)
///
/// No builtin narrows a falsy union to a scalar any more — a sweep of every
/// `BuiltinResultType::Shared` override found none — so this test has no third
/// example to give, and that emptiness is the point rather than a gap.
#[test]
fn builtin_runtime_calls_use_descriptor_result_representations() {
    let module = lower_source(
        "<?php $encoded = json_encode(INF); $environment = getenv('HOME'); echo $encoded === false; echo $environment === false;",
    );
    let text = print_module(&module);
    assert!(
        text.lines().any(|line| {
            line.contains("Heap(Mixed) php=mixed") && line.contains("runtime.json_encode")
        }),
        "json_encode must retain its boxed string-or-false EIR result: {text}"
    );
    assert!(
        text.lines().any(|line| line.contains("php=string|false") && line.contains("runtime.getenv")),
        "getenv must carry string|false: narrowing it hides an unset variable: {text}"
    );
}

/// Verifies `count` uses its typed runtime operation for concrete and dynamic values.
#[test]
fn count_uses_typed_runtime_lowering() {
    let module = lower_source(
        "<?php function sized(array $value): int { return count($value); } function dynamic($value): int { return count($value); } echo sized([1]); echo dynamic([1]);",
    );
    let text = print_module(&module);
    assert_eq!(
        text.matches("runtime.count").count(),
        2,
        "concrete and dynamic count calls must retain typed runtime semantics: {text}"
    );
    assert!(
        !text.contains("builtin_call @count"),
        "count leaked through the PHP-name backend boundary: {text}"
    );
}

/// Verifies `is_null` is represented by the general EIR predicate rather than a runtime ID.
#[test]
fn is_null_uses_general_eir_predicate() {
    let module = lower_source(
        "<?php function missing($value): bool { return is_null($value); } echo missing(null);",
    );
    let text = print_module(&module);
    assert!(text.contains("is_null"), "missing EIR null predicate: {text}");
    assert!(
        !text.contains("runtime.is_null") && !text.contains("builtin_call @is_null"),
        "is_null leaked through a builtin-specific backend operation: {text}"
    );
}

/// Verifies scalar conversion builtins reuse general EIR casts and truthiness.
#[test]
fn scalar_conversion_builtins_use_general_eir_primitives() {
    let module = lower_source(
        r#"<?php
function as_bool($value): bool { return boolval($value); }
function as_float(string $value): float { return floatval($value); }
function as_int(string $value): int { return intval($value); }
function as_string(int $value): string { return strval($value); }
echo as_bool($argc), as_float("1.5"), as_int("2"), as_string(3);
"#,
    );
    let text = print_module(&module);
    assert!(text.contains("is_truthy"), "missing EIR truthiness predicate: {text}");
    assert!(text.contains("php=float = cast"), "missing EIR float cast: {text}");
    assert!(text.contains("php=int = cast"), "missing EIR integer cast: {text}");
    assert!(
        text.contains("php=string own=maybe_owned = cast"),
        "missing EIR string cast: {text}"
    );
    for builtin in ["boolval", "floatval", "intval", "strval"] {
        assert!(
            !text.contains(&format!("runtime.{builtin}"))
                && !text.contains(&format!("builtin_call @{builtin}")),
            "{builtin} leaked through a builtin-specific backend operation: {text}"
        );
    }
}

/// Verifies scalar and container type checks share one typed EIR predicate operation.
#[test]
fn php_type_builtins_share_the_type_predicate_primitive() {
    let module = lower_source(
        r#"<?php
function checks($value): bool {
    return is_array($value)
        || is_bool($value)
        || is_float($value)
        || is_int($value)
        || is_iterable($value)
        || is_object($value)
        || is_resource($value)
        || is_scalar($value)
        || is_string($value);
}
echo checks($argc);
"#,
    );
    let text = print_module(&module);
    for predicate in [
        "array", "bool", "float", "int", "iterable", "object", "resource", "scalar", "string",
    ] {
        assert!(
            text.lines().any(|line| {
                line.contains("type_predicate") && line.contains(&format!(" {predicate} ;"))
            }),
            "missing {predicate} EIR type predicate: {text}"
        );
        assert!(
            !text.contains(&format!("runtime.is_{predicate}")),
            "{predicate} predicate leaked through a runtime function: {text}"
        );
    }
}
