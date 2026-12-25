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
use std::collections::{HashMap, HashSet};

use crate::codegen::platform::Target;
use crate::types::pcntl_constants::pcntl_int_constants;
use crate::types::PhpType;

use super::super::Checker;

impl Checker {
    /// Constructs a new `Checker` with pre-populated builtin constants and empty declaration tables.
    ///
    /// Initializes the global constant map with PHP built-in constants (`PHP_OS`, the
    /// `PHP_VERSION*` / `PHP_SAPI` version surface, `SID`, pathinfo
    /// constants, `ENT_*` HTML-escaping flags, `FNM_*` flags, stream resources, and lock flags),
    /// array, JSON, stream, date, and preg constants, `PHP_SESSION_*`
    /// session-status constants, and `E_*` error-level constants. All other tables (function declarations,
    /// classes, interfaces, enums, etc.) are initialized empty.
    ///
    /// # Arguments
    /// * `target` - The full compilation target, stored for platform- and Apple-variant-specific
    ///   type checks and library requirements.
    ///
    /// # Returns
    /// A `Checker` instance ready for the program to be loaded into.
    pub(super) fn new(target: Target) -> Self {
        // Every unconditionally registered constant comes from the shared catalog; only its
        // TYPE is declared here, the value is baked per compilation by
        // `codegen_support::prescan::collect_constants`.
        let mut constants = HashMap::new();
        for constant in registered_constants() {
            constants.insert(constant.name.to_string(), php_type_of(constant.value));
        }
        for (name, _) in pcntl_int_constants(target) {
            constants.insert(name.to_string(), PhpType::Int);
        }

        Self {
            target,
            fn_decls: HashMap::new(),
            function_variant_groups: HashMap::new(),
            failed_variant_contracts: HashMap::new(),
            completed_function_signatures: HashSet::new(),
            failed_function_body_errors: HashMap::new(),
            rewalk_failed_body_at_next_call: HashSet::new(),
            refreshed_inferred_callees: None,
            functions: HashMap::new(),
            function_name_indices: Default::default(),
            resolving_functions: HashSet::new(),
            functions_called_directly: HashSet::new(),
            constants,
            closure_return_types: HashMap::new(),
            closure_param_hints: HashMap::new(),
            keyed_variadic_closures: HashSet::new(),
            variadic_closures: HashSet::new(),
            callable_value_may_receive_names: false,
            callable_sigs: HashMap::new(),
            callable_param_names: HashSet::new(),
            callable_param_sigs: HashMap::new(),
            indirect_function_names: HashSet::new(),
            callbacks_reach_from_unseen_code: false,
            callable_param_declared_origin: HashSet::new(),
            callable_param_record_events: 0,
            declared_callable_names: std::collections::BTreeSet::new(),
            strict_types: false,
            allow_undefined_method_calls: false,
            internal_callback_binding: false,
            param_specialization_seen: HashSet::new(),
            in_flight_variadic_tails: HashMap::new(),
            function_return_readers: HashMap::new(),
            stale_in_flight_return_readers: HashSet::new(),
            class_children_index: None,
            method_impl_users_index: None,
            property_sharers_index: None,
            interface_method_boxed_params: HashSet::new(),
            requested_instantiations: Vec::new(),
            requested_promotable_clones: Vec::new(),
            by_ref_object_foreach_sites: std::collections::BTreeSet::new(),
            generic_call_sites: HashMap::new(),
            class_templates: Vec::new(),
            method_templates: std::collections::HashMap::new(),
            requested_method_instantiations: Vec::new(),
            generic_method_sites: std::collections::HashMap::new(),
            requested_class_instantiations: Vec::new(),
            generic_new_sites: HashMap::new(),
            callable_return_sigs: HashMap::new(),
            callable_array_return_sigs: HashMap::new(),
            callable_captures: HashMap::new(),
            byref_capture_writeback: HashMap::new(),
            callable_array_targets: HashMap::new(),
            callable_array_target_versions: HashMap::new(),
            next_callable_array_target_version: 0,
            first_class_callable_targets: HashMap::new(),
            reflection_class_targets: HashMap::new(),
            interfaces: HashMap::new(),
            classes: HashMap::new(),
            declared_classes: HashSet::new(),
            internal_class_decls: HashSet::new(),
            enums: HashMap::new(),
            declared_interfaces: HashSet::new(),
            declared_traits: HashSet::new(),
            declared_trait_methods: HashMap::new(),
            declared_trait_constants: HashMap::new(),
            trait_imported_properties: HashMap::new(),
            trait_imported_constructors: HashSet::new(),
            trait_method_requirements: HashMap::new(),
            final_abstract_binding_failures: HashMap::new(),
            trait_property_origins: Default::default(),
            current_class: None,
            current_method: None,
            current_function: None,
            current_method_is_static: false,
            current_by_ref_return: false,
            current_return_declares_callable: false,
            closure_depth: 0,
            extern_functions: HashMap::new(),
            extern_classes: HashMap::new(),
            packed_classes: HashMap::new(),
            declared_native_records: HashSet::new(),
            extern_globals: HashMap::new(),
            required_libraries: Vec::new(),
            runtime_bridge_libraries: Vec::new(),
            callable_builtin_libraries: Vec::new(),
            top_level_env: HashMap::new(),
            active_ref_params: HashSet::new(),
            active_external_ref_bindings: HashSet::new(),
            active_globals: HashSet::new(),
            // Filled by `check_types_impl` from the whole program before the first walk; an empty
            // set here just means "no `global` declaration is known", which is the safe default
            // for the handful of tests that build a `Checker` directly.
            program_global_names: HashSet::new(),
            active_statics: HashSet::new(),
            foreach_key_locals: HashSet::new(),
            proven_local_views: HashMap::new(),
            proof_scope_invalidations: Vec::new(),
            integer_valued_locals: HashSet::new(),
            converting_typed_locals: HashSet::new(),
            body_exit_proofs: None,
            packed_loop_counter: None,
            eval_barrier_active: false,
            eval_native_callables_reachable: false,
            flow_typed_returns: HashMap::new(),
            null_probe_scope_is_top_level: false,
            pending_null_probe_roots: Vec::new(),
            null_probe_depth: 0,
            constructor_arity_deferred: false,
            break_continue_depth: 0,
            loop_flow_frames: Vec::new(),
            loop_event_log: Vec::new(),
            tagged_ref_call_arg_spans: HashSet::new(),
            finally_flow_frames: Vec::new(),
            finally_assigned_value_types: HashMap::new(),
            exception_analysis: None,
            finally_break_continue_bases: Vec::new(),
            current_loop_storage_scope: crate::types::TOP_LEVEL_SCOPE.to_string(),
            warnings: Vec::new(),
            reference_property_promotions: HashSet::new(),
            pending_class_parents: HashMap::new(),
            declared_class_ancestry: HashMap::new(),
            method_property_refinements: None,
            reference_property_storage_widenings: HashSet::new(),
            static_reference_sources: HashMap::new(),
            clone_override_destinations: Default::default(),
            dynamic_property_write_destinations: Default::default(),
            property_unset_destinations: Default::default(),
            scope_dynamic_mutation_targets: Default::default(),
            dynamic_property_creations: Default::default(),
            throw_access_sites: HashMap::new(),
            builtin_call_types: HashMap::new(),
            closure_generator_spans: HashSet::new(),
            array_push_property_plans: HashMap::new(),
            member_receiver_types: HashMap::new(),
            array_append_element_types: HashMap::new(),
            element_value_views: HashMap::new(),
            local_value_read_types: HashMap::new(),
            member_receiver_analysis_scopes: Vec::new(),
            boxed_reference_outputs: HashMap::new(),
            declared_reference_bindings: HashMap::new(),
            boxed_reference_promotion_sites: HashMap::new(),
            first_class_builtin_call_types: HashMap::new(),
            undefined_function_calls: HashMap::new(),
            loop_storage_types: HashMap::new(),
            loop_storage_scope_spans: HashMap::new(),
            string_incdec_locals: HashSet::new(),
            typed_scalar_store_sites: HashMap::new(),
            strict_locals: false,
            local_conditional_depth: 0,
            local_binding_depth: HashMap::new(),
            definitely_bound_locals: HashSet::new(),
            narrowed_local_origins: HashMap::new(),
            regex_output_locals: HashMap::new(),
            current_statement_block: 0,
            statement_block_serial: 0,
            regex_output_rebind_sites: HashSet::new(),
            finite_constants: Default::default(),
            nullable_property_read_sites: HashSet::new(),
            next_guard_binding_revision: 0,
            ref_aliased_locals: HashSet::new(),
            tagged_reference_locals: HashSet::new(),
            property_ref_aliased_locals: HashSet::new(),
            non_builtin_ref_aliased_locals: HashSet::new(),
            ref_assign_aliased_locals: HashSet::new(),
            by_ref_captured_locals: HashSet::new(),
            reference_element_locals: HashSet::new(),
            array_push_capture_sites: HashMap::new(),
            boxed_ref_aliased_locals: HashSet::new(),
            conditional_boxed_ref_invalidations: Vec::new(),
            static_local_names: HashSet::new(),
            local_parameter_names: HashSet::new(),
            boxed_parameter_locals: HashSet::new(),
            numeric_region_sites: HashMap::new(),
            numeric_region_retypes: HashSet::new(),
            numeric_region_dependents: HashMap::new(),
            typed_local_names: HashMap::new(),
            local_bind_kill_sites: HashMap::new(),
            local_ref_detach_sites: HashMap::new(),
            retired_ref_detach_sites: HashSet::new(),
            local_retype_sites: HashMap::new(),
            sparse_key_write_sites: HashMap::new(),
            array_layout_change_sites: HashMap::new(),
            key_sort_alias_sites: Default::default(),
            promotable_arrays: Default::default(),
            promotable_array_candidates: Default::default(),
            promotable_raw_sites: HashSet::new(),
            promotable_params: HashSet::new(),
            promotable_returning: HashSet::new(),
            pending_promotable_reresolutions: Vec::new(),
            pending_promotable_call_args: Vec::new(),
            promotable_callee_candidates: HashMap::new(),
            promotable_view_reads: HashSet::new(),
            promotable_walk_locals: HashSet::new(),
            promotable_view_denied: HashSet::new(),
            statement_position_expr: None,
            body_contains_eval: false,
            reference_entry_locals: HashSet::new(),
            program_contains_eval: false,
            program_can_hydrate_objects: false,
            program_names_unserialize: false,
            promoted_property_arg_seen: HashSet::new(),
            null_written_properties: HashSet::new(),
            native_defined_constants: HashSet::new(),
            mixed_storage_locals: HashSet::new(),
            guarded_union_types: HashMap::new(),
            pending_ref_capture_invalidations: HashSet::new(),
            mixed_storage_store_sites: HashMap::new(),
            buffer_read_observations: HashMap::new(),
            scalar_guard_arg_sites: HashSet::new(),
            summary_scalar_guard_arg_sites: HashSet::new(),
            entered_exception_region: false,
            binding_decision_warnings: HashMap::new(),
            retired_mixed_storage_store_sites: HashSet::new(),
        }
    }
}
