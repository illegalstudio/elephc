//! Purpose:
//! Implements the checker driver init phase.
//! Owns one ordered step in building checker state and validating the program before optimization/codegen.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl()`
//!
//! Key details:
//! - Phase order controls diagnostics, available declarations, required libraries, and function-local environments.

use crate::types::predefined_constants::{php_type_of, registered_constants};
use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::codegen::platform::Target;
use crate::types::pcntl_constants::pcntl_int_constants;
use crate::types::token_constants::TOKEN_INT_CONSTANTS;
use crate::types::PhpType;

use super::super::Checker;

impl Checker {
    /// Constructs a new `Checker` with pre-populated builtin constants and empty declaration tables.
    ///
    /// Initializes the global constant map from the shared catalog, which owns every
    /// unconditionally predefined name, plus the two families it cannot: the target-aware PCNTL
    /// signal/errno table and the profile-aware `T_*` tokenizer table. All other tables
    /// (function declarations, classes, interfaces, enums, etc.) are initialized empty.
    ///
    /// # Arguments
    /// * `target` - The full compilation target, stored for platform- and Apple-variant-specific
    ///   type checks and library requirements.
    ///
    /// # Returns
    /// A `Checker` instance ready for the program to be loaded into.
    pub(crate) fn new(target: Target) -> Self {
        // Every unconditionally registered constant comes from the shared catalog; only its
        // TYPE is declared here, the value is baked per compilation by
        // `codegen_support::prescan::collect_constants`.
        let mut constants = HashMap::default();
        for constant in registered_constants() {
            constants.insert(constant.name.to_string(), php_type_of(constant.value));
        }
        for (name, _) in pcntl_int_constants(target) {
            constants.insert(name.to_string(), PhpType::Int);
        }
        // `T_*` is profile-dependent, so it cannot live in the shared catalog; `prescan`
        // registers the same table for codegen.
        for (name, _values) in TOKEN_INT_CONSTANTS {
            constants.insert((*name).to_string(), PhpType::Int);
        }

        Self {
            target,
            fn_decls: HashMap::default(),
            function_variant_groups: HashMap::default(),
            failed_variant_contracts: HashMap::default(),
            completed_function_signatures: HashSet::default(),
            functions: HashMap::default(),
            resolving_functions: HashSet::default(),
            recursive_param_widenings: HashMap::default(),
            functions_called_directly: HashSet::default(),
            constants,
            closure_return_types: HashMap::default(),
            callable_sigs: HashMap::default(),
            static_property_callable_sigs: HashMap::default(),
            callable_param_names: HashSet::default(),
            callable_param_sigs: HashMap::default(),
            callable_param_site_sigs: HashMap::default(),
            failed_function_body_errors: HashMap::default(),
            rewalk_failed_body_at_next_call: HashSet::default(),
            refreshed_inferred_callees: None,
            function_name_indices: Default::default(),
            closure_param_hints: HashMap::default(),
            strict_types: false,
            internal_callback_binding: false,
            param_specialization_seen: HashSet::default(),
            constructor_param_sites_seen: HashSet::default(),
            class_children_index: None,
            method_impl_users_index: None,
            property_sharers_index: None,
            interface_method_boxed_params: HashSet::default(),
            requested_instantiations: Vec::new(),
            generic_call_sites: HashMap::default(),
            doc_return_sites: HashMap::default(),
            doc_inline_sites: HashMap::default(),
            doc_overlays_present: false,
            requested_promotable_clones: Vec::new(),
            class_templates: Vec::new(),
            method_templates: crate::fast_hash::FastMap::default(),
            requested_method_instantiations: Vec::new(),
            generic_method_sites: crate::fast_hash::FastMap::default(),
            requested_class_instantiations: Vec::new(),
            generic_new_sites: HashMap::default(),
            unspecialized_seed_params: HashSet::default(),
            recursive_mixed_methods: HashSet::default(),
            instanceof_tested_params: HashSet::default(),
            callable_return_sigs: HashMap::default(),
            callable_array_return_sigs: HashMap::default(),
            callable_captures: HashMap::default(),
            callable_array_targets: HashMap::default(),
            callable_array_target_versions: HashMap::default(),
            next_callable_array_target_version: 0,
            first_class_callable_targets: HashMap::default(),
            reflection_class_targets: HashMap::default(),
            interfaces: HashMap::default(),
            interface_doc_comments: HashMap::default(),
            classes: crate::fast_hash::FastMap::default(),
            operator_classes: std::cell::Cell::new(None),
            method_owners: std::cell::RefCell::new(None),
            named_methods: std::cell::RefCell::new((usize::MAX, Default::default())),
            subtype_dispatch_cache: std::cell::RefCell::new((0, Default::default())),
            descendant_classes_cache: std::cell::RefCell::new((0, Default::default())),
            interface_implementers_cache: std::cell::RefCell::new((0, Default::default())),
            declared_classes: HashSet::default(),
            declared_class_parents: HashMap::default(),
            declared_class_interfaces: HashMap::default(),
            internal_class_decls: HashSet::default(),
            internal_function_decls: HashSet::default(),
            enums: HashMap::default(),
            declared_interfaces: HashSet::default(),
            declared_traits: HashSet::default(),
            unresolved_catch_types: HashSet::default(),
            declared_trait_methods: HashMap::default(),
            declared_trait_constants: HashMap::default(),
            trait_imported_properties: HashMap::default(),
            trait_imported_constructors: HashSet::default(),
            trait_method_requirements: HashMap::default(),
            trait_property_origins: Default::default(),
            current_class: None,
            current_method: None,
            current_function: None,
            tolerate_runtime_faults: false,
            demotable_runtime_faults: false,
            tolerating_runtime_faults_in: None,
            tolerable_fault_spans: HashSet::default(),
            body_tolerated_faults: Vec::new(),
            tolerated_runtime_faults: Vec::new(),
            current_method_is_static: false,
            current_by_ref_return: false,
            closure_depth: 0,
            closure_bound_this_class: None,
            extern_functions: HashMap::default(),
            extern_classes: HashMap::default(),
            packed_classes: HashMap::default(),
            declared_native_records: HashSet::default(),
            extern_globals: HashMap::default(),
            required_libraries: Vec::new(),
            top_level_env: Default::default(),
            active_ref_params: HashSet::default(),
            untyped_ref_params: HashSet::default(),
            active_external_ref_bindings: HashSet::default(),
            active_globals: HashSet::default(),
            // Filled by `check_types_impl` from the whole program before the first walk; an empty
            // set here just means "no `global` declaration is known", which is the safe default
            // for the handful of tests that build a `Checker` directly.
            program_global_names: HashSet::default(),
            active_statics: HashSet::default(),
            mixed_static_locals: HashSet::default(),
            foreach_key_locals: HashSet::default(),
            packed_loop_counter: None,
            eval_barrier_active: false,
            // Filled by `check_types_impl` from the whole program before the first walk, like
            // `program_global_names` above. `false` here means "this program cannot conjure a
            // class at run time", which is the conservative answer for the handful of tests that
            // build a `Checker` directly: it keeps the compile-time diagnostic.
            program_defers_unknown_classes: false,
            program_has_interpreted_callers: false,
            eval_native_callables_reachable: false,
            flow_typed_returns: HashMap::default(),
            family_return_widenings: HashMap::default(),
            method_exists_guards: crate::fast_hash::FastSet::default(),
            flow_typed_property_accesses: HashMap::default(),
            effect_assignment_types: HashMap::default(),
            effect_pass_depth: 0,
            resolving_param_types: Vec::new(),
            null_probe_scope_is_top_level: false,
            pending_null_probe_roots: Vec::new(),
            null_probe_depth: 0,
            break_continue_depth: 0,
            loop_stmt_depth: 0,
            loop_break_envs: Vec::new(),
            finally_break_continue_bases: Vec::new(),
            current_loop_storage_scope: crate::types::TOP_LEVEL_SCOPE.to_string(),
            declared_local_types: HashMap::default(),
            warnings: Vec::new(),
            foreach_warnings: HashMap::default(),
            reference_property_promotions: HashSet::default(),
            reference_property_bindings: Vec::new(),
            loop_flow_frames: Vec::new(),
            finally_flow_frames: Vec::new(),
            finally_assigned_value_types: HashMap::default(),
            exception_analysis: None,
            pending_class_parents: HashMap::default(),
            declared_class_ancestry: HashMap::default(),
            method_property_refinements: None,
            clone_override_destinations: Default::default(),
            dynamic_property_write_destinations: Default::default(),
            property_unset_destinations: Default::default(),
            method_worklist: Default::default(),
            scope_dynamic_mutation_targets: Default::default(),
            throw_access_sites: HashMap::default(),
            function_decl_spans: HashMap::default(),
            binding_position: 0,
            builtin_call_types: HashMap::default(),
            closure_generator_spans: HashSet::default(),
            array_push_property_plans: HashMap::default(),
            member_receiver_types: HashMap::default(),
            member_receiver_analysis_scopes: Vec::new(),
            boxed_reference_outputs: HashMap::default(),
            boxed_reference_promotion_sites: HashMap::default(),
            first_class_builtin_call_types: HashMap::default(),
            loop_storage_types: HashMap::default(),
            loop_storage_scope_spans: HashMap::default(),
            string_incdec_locals: HashSet::default(),
            pointer_word_locals: HashSet::default(),
            by_ref_local_storage_types: HashMap::default(),
            forced_mixed_cells: HashSet::default(),
            ref_alias_pairs: HashSet::default(),
            cell_widen_pending: false,
            cell_widen_walkers: 0,
            typed_property_ref_locals: HashSet::default(),
            non_variable_ref_targets: HashSet::default(),
            cell_birth_types: HashMap::default(),
            current_capture_refs: HashSet::default(),
            capture_links: HashSet::default(),
            ref_param_escaping_callees: HashSet::default(),
            property_bound_ref_params: HashSet::default(),
            property_bound_promotion_sites: HashSet::default(),
            by_ref_call_result_sites: HashSet::default(),
            bcmath_operator_sites: HashSet::default(),
            stdclass_by_ref_walk_sites: HashSet::default(),
            iterator_by_ref_foreach_sites: HashMap::default(),
            iterator_by_ref_inner_spans: HashSet::default(),
            program_names_array_iterators: false,
            runtime_define_names: HashSet::default(),
            runtime_define_values: Default::default(),
            undefined_constant_reads: HashSet::default(),
            widened_ref_params: HashSet::default(),
            widened_ref_param_decls: Vec::new(),
            string_suffix_locals: HashMap::default(),
            dynamic_ref_local_types: HashMap::default(),
            lint_warnings: false,
            strict_locals: false,
            local_conditional_depth: 0,
            local_binding_depth: HashMap::default(),
            narrowed_local_origins: HashMap::default(),
            binding_widened_views: HashMap::default(),
            ref_aliased_locals: HashSet::default(),
            non_builtin_ref_aliased_locals: HashSet::default(),
            ref_assign_aliased_locals: HashSet::default(),
            array_push_capture_sites: HashMap::default(),
            ref_bound_locals: HashSet::default(),
            by_ref_capture_boxed_locals: HashSet::default(),
            boxed_ref_aliased_locals: HashSet::default(),
            conditional_boxed_ref_invalidations: Vec::new(),
            static_local_names: HashSet::default(),
            local_parameter_names: HashSet::default(),
            boxed_parameter_locals: HashSet::default(),
            numeric_region_sites: HashMap::default(),
            numeric_region_retypes: HashSet::default(),
            numeric_region_dependents: HashMap::default(),
            typed_local_names: HashMap::default(),
            local_bind_kill_sites: HashMap::default(),
            local_ref_detach_sites: HashMap::default(),
            retired_ref_detach_sites: HashSet::default(),
            local_retype_sites: HashMap::default(),
            statement_position_expr: None,
            body_contains_eval: false,
            program_contains_eval: false,
            mixed_storage_locals: HashSet::default(),
            retyped_boxed_storage_locals: HashSet::default(),
            guarded_union_types: HashMap::default(),
            mixed_storage_store_sites: HashMap::default(),
            buffer_read_observations: HashMap::default(),
            binding_type_error_sites: HashSet::default(),
            binding_decision_warnings: HashMap::default(),
            retired_mixed_storage_store_sites: HashSet::default(),
            user_filters_reachable: true,
            user_filter_registered: None,
            array_append_element_types: HashMap::default(),
            local_value_read_types: HashMap::default(),
            declared_reference_bindings: HashMap::default(),
            definitely_bound_locals: HashSet::default(),
            next_guard_binding_revision: 0,
            by_ref_captured_locals: HashSet::default(),
            sparse_key_write_sites: HashMap::default(),
            promotable_arrays: Default::default(),
            promotable_array_candidates: Default::default(),
            promotable_raw_sites: HashSet::default(),
            promotable_params: HashSet::default(),
            promotable_returning: HashSet::default(),
            pending_promotable_reresolutions: Vec::new(),
            pending_promotable_call_args: Vec::new(),
            promotable_callee_candidates: HashMap::default(),
            promotable_view_reads: HashSet::default(),
            promotable_walk_locals: HashSet::default(),
            promotable_view_denied: HashSet::default(),
            pending_ref_capture_invalidations: HashSet::default(),
        }
    }
}
