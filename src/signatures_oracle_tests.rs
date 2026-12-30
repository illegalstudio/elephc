#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]

    use elephc_core::signatures::*;
use elephc_core::builtin_semantics::FunctionSig;
use elephc_chopper::syntax::parser::ast::TypeExpr;
use elephc_core::value_model::PhpType;

    /// Mixed callable returns have independent box owners; raw and reference returns can transfer.
    #[test]
    fn boxed_callable_returns_do_not_transfer_the_argument_descriptor() {
        let mut sig = variadic_sig(vec![("callback".to_string(), PhpType::Callable)]);
        sig.variadic = None;
        assert!(sig.returned_parameter_has_independent_owner(0));
        assert!(!sig.returned_parameter_has_independent_owner(1));
        sig.return_type = PhpType::Str;
        assert!(sig.returned_parameter_has_independent_owner(0));
        sig.return_type = PhpType::Callable;
        assert!(!sig.returned_parameter_has_independent_owner(0));
        sig.return_type = PhpType::Mixed;
        sig.by_ref_return = true;
        assert!(!sig.returned_parameter_has_independent_owner(0));
    }

    /// Mixed object returns retain the payload in a fresh box; raw and reference returns can transfer.
    #[test]
    fn boxed_object_returns_do_not_transfer_the_argument_payload() {
        let mut sig = variadic_sig(vec![(
            "object".to_string(),
            PhpType::Object("Owner".to_string()),
        )]);
        sig.variadic = None;
        assert!(sig.returned_parameter_has_independent_owner(0));
        assert!(!sig.returned_parameter_has_independent_owner(1));
        sig.return_type = PhpType::Object("Owner".to_string());
        assert!(!sig.returned_parameter_has_independent_owner(0));
        sig.return_type = PhpType::Mixed;
        sig.by_ref_return = true;
        assert!(!sig.returned_parameter_has_independent_owner(0));
    }

    /// Computes the callable signature metadata for variadic.
    fn variadic_sig(params: Vec<(String, PhpType)>) -> FunctionSig {
        FunctionSig {
            defaults: vec![None; params.len()],
            param_type_exprs: vec![None; params.len()],
            param_attributes: vec![Vec::new(); params.len()],
            return_type: PhpType::Mixed,
            declared_return: false,
            by_ref_return: false,
            ref_params: vec![false; params.len()],
            declared_params: vec![false; params.len()],
            params,
            variadic: Some("values".to_string()),
            deprecation: None,
            is_generator: false,
        }
    }

    /// A variadic collector a DESCRIPTOR may fill must be readable through the runtime heap kind.
    ///
    /// The descriptor invoker copies every unconsumed NAME into an associative tail hash, so a
    /// callee compiled for `array<int>` reads that hash's header as indexed storage: the entry
    /// count becomes the length and the insertion-order head slot becomes element 0. The promoted
    /// marker must also be a fixed point, or every further descriptor would re-resolve the body.
    #[test]
    fn an_untyped_variadic_collector_needs_the_descriptor_container() {
        let mut sig = variadic_sig(vec![
            ("head".to_string(), PhpType::Int),
            ("values".to_string(), PhpType::Array(Box::new(PhpType::Int))),
        ]);
        assert!(
            variadic_needs_descriptor_container(&sig),
            "array<int> storage cannot carry a named tail entry",
        );

        sig.params[1].1 = descriptor_variadic_container();
        assert!(
            !variadic_needs_descriptor_container(&sig),
            "the promoted container must be a fixed point",
        );

        sig.params[1].1 = PhpType::Iterable;
        assert!(
            !variadic_needs_descriptor_container(&sig),
            "the iterable marker is already dispatched on the runtime heap kind",
        );

        sig.params[1].1 = PhpType::Array(Box::new(PhpType::Int));
        sig.declared_params[1] = true;
        sig.param_type_exprs[1] = Some(TypeExpr::Int);
        assert!(
            variadic_needs_descriptor_container(&sig),
            "a declared `int ...$values` cannot hold a named tail entry either",
        );
        assert!(
            promote_variadic_to_descriptor_container(&mut sig),
            "the declared collector's STORAGE moves to the descriptor container",
        );
        assert_eq!(
            sig.params[1].1,
            descriptor_variadic_container(),
            "the promoted collector must be hash-capable",
        );
        assert_eq!(
            variadic_source_element_type_expr(&sig),
            Some(&TypeExpr::Int),
            "promotion must not consume the SOURCE element contract direct calls are checked \
             against",
        );
        assert!(
            !promote_variadic_to_descriptor_container(&mut sig),
            "promotion is idempotent",
        );

        sig.params[1].1 = PhpType::Array(Box::new(PhpType::Int));
        sig.declared_params[1] = false;
        sig.param_type_exprs[1] = None;
        sig.ref_params[1] = true;
        assert!(
            !variadic_needs_descriptor_container(&sig),
            "a by-reference variadic is already Mixed",
        );

        sig.ref_params[1] = false;
        sig.variadic = None;
        assert!(
            !variadic_needs_descriptor_container(&sig),
            "a signature without a variadic has no collector to promote",
        );
    }

    /// The STORAGE question and the SOURCE question are answered independently, in both orders.
    ///
    /// This is the whole point of splitting them. A promoted `int ...$values` must answer "yes, a
    /// name fits" to the backend and "yes, elements are ints" to direct-call validation at the
    /// same time: one collector, two contracts, and a helper that consulted `declared_params` to
    /// decide the storage question (or the storage type to decide the element question) would
    /// collapse them into one wrong answer. The `iterable` marker is asserted next to
    /// `array<mixed>` because the invoker resolves both to a Mixed element, so the gate that
    /// admits a named tail has to admit both too.
    #[test]
    fn the_storage_and_source_halves_of_the_contract_stay_independent() {
        let mut sig = variadic_sig(vec![
            ("head".to_string(), PhpType::Int),
            ("values".to_string(), PhpType::Array(Box::new(PhpType::Int))),
        ]);
        sig.declared_params[1] = true;
        sig.param_type_exprs[1] = Some(TypeExpr::Int);

        assert!(
            !variadic_storage_accepts_named_entries(&sig),
            "an indexed `array<int>` collector cannot hold a string key, declared or not",
        );
        assert_eq!(
            variadic_source_element_type_expr(&sig),
            Some(&TypeExpr::Int),
            "the source element contract is readable BEFORE promotion",
        );

        assert!(promote_variadic_to_descriptor_container(&mut sig));
        assert!(
            variadic_storage_accepts_named_entries(&sig),
            "the promoted collector is what admits a named tail entry",
        );
        assert_eq!(
            variadic_source_element_type_expr(&sig),
            Some(&TypeExpr::Int),
            "and the source element contract is still `int` AFTER it",
        );

        sig.params[1].1 = PhpType::Iterable;
        assert!(
            variadic_storage_accepts_named_entries(&sig),
            "the iterable marker is the other heap-kind-dispatched storage the invoker fills",
        );

        sig.params[1].1 = PhpType::Mixed;
        assert!(
            !variadic_storage_accepts_named_entries(&sig),
            "a collector that is not a container at all admits nothing",
        );

        let undeclared = variadic_sig(vec![(
            "values".to_string(),
            descriptor_variadic_container(),
        )]);
        assert!(
            variadic_storage_accepts_named_entries(&undeclared),
            "an UNDECLARED promoted collector admits a named tail entry as well",
        );
        assert_eq!(
            variadic_source_element_type_expr(&undeclared),
            None,
            "and it has no source element contract to preserve",
        );
    }

    /// The collector is addressed by NAME, so a hidden trailing slot cannot shift the answer.
    ///
    /// `crate::func_args` synthesizes a hidden `__elephc_func_argc` parameter for a body that
    /// calls `func_get_args()`, and it lands in the REGULAR parameter list, ahead of the
    /// collector. The contract does not depend on that: every helper here, and the invoker's
    /// element-type decision, finds the collector through `variadic_param_index`, which is what
    /// this pins. Asserting the index rather than the type is deliberate, because a `params.last()`
    /// rule passes a type assertion by accident whenever the hidden slot happens to sit first.
    #[test]
    fn the_collector_is_addressed_by_name_past_a_hidden_parameter() {
        let mut sig = variadic_sig(vec![
            ("head".to_string(), PhpType::Int),
            (
                crate::func_args::HIDDEN_ARGC_PARAM.to_string(),
                PhpType::Int,
            ),
            ("values".to_string(), PhpType::Array(Box::new(PhpType::Int))),
        ]);

        assert_eq!(
            variadic_param_index(&sig),
            Some(2),
            "the collector is the slot NAMED by `variadic`, not simply the last one",
        );
        assert!(variadic_needs_descriptor_container(&sig));
        assert!(promote_variadic_to_descriptor_container(&mut sig));
        assert_eq!(
            sig.params[2].1,
            descriptor_variadic_container(),
            "promotion moved the collector, not the hidden count slot",
        );
        assert_eq!(
            sig.params[1].1,
            PhpType::Int,
            "the hidden argc slot keeps its Int storage",
        );

        sig.variadic = None;
        assert_eq!(
            variadic_param_index(&sig),
            None,
            "a signature with no collector has no slot to address",
        );
    }

    /// Builds the parameter metadata for callable wrapper sig retypes existing non array variadic.
    #[test]
    fn callable_wrapper_sig_retypes_existing_non_array_variadic_param() {
        let sig = variadic_sig(vec![
            ("format".to_string(), PhpType::Str),
            ("values".to_string(), PhpType::Mixed),
        ]);

        let wrapper_sig = callable_wrapper_sig(&sig);

        assert_eq!(wrapper_sig.params.len(), 2);
        assert_eq!(
            wrapper_sig.params[1],
            (
                "values".to_string(),
                PhpType::Array(Box::new(PhpType::Mixed)),
            )
        );
        assert_eq!(wrapper_sig.defaults.len(), 2);
        assert_eq!(wrapper_sig.ref_params.len(), 2);
        assert_eq!(wrapper_sig.declared_params.len(), 2);
    }

    /// Builds the parameter metadata for callable wrapper sig appends missing variadic.
    #[test]
    fn callable_wrapper_sig_appends_missing_variadic_param() {
        let sig = variadic_sig(vec![("format".to_string(), PhpType::Str)]);

        let wrapper_sig = callable_wrapper_sig(&sig);

        assert_eq!(wrapper_sig.params.len(), 2);
        assert_eq!(
            wrapper_sig.params[1],
            (
                "values".to_string(),
                PhpType::Array(Box::new(PhpType::Mixed)),
            )
        );
        assert_eq!(wrapper_sig.defaults.len(), 2);
        assert_eq!(wrapper_sig.ref_params.len(), 2);
        assert_eq!(wrapper_sig.declared_params.len(), 2);
    }

    /// Verifies compiler-resident constructs expose their concrete EIR result types.
    #[test]
    fn compiler_resident_constructs_have_precise_return_types() {
        assert_eq!(
            builtin_call_sig("empty").expect("empty signature").return_type,
            PhpType::Bool,
        );
        assert_eq!(
            builtin_call_sig("isset").expect("isset signature").return_type,
            PhpType::Bool,
        );
        assert_eq!(
            builtin_call_sig("unset").expect("unset signature").return_type,
            PhpType::Void,
        );
        assert_eq!(
            builtin_call_sig("exit").expect("exit signature").return_type,
            PhpType::Void,
        );
    }
