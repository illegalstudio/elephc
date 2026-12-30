#![allow(unused_imports, dead_code)]

mod tests {
    use crate::codegen_support::runtime_features::*;

    /// Parses a source string and returns the runtime features discovered after name resolution.
    fn features_for(source: &str) -> RuntimeFeatures {
        let tokens = crate::lexer::tokenize(source).expect("tokenize failed");
        let ast = crate::parser::parse(&tokens).expect("parse failed");
        let ast = crate::name_resolver::resolve(ast).expect("name resolve failed");
        runtime_features_for_program_and_classes_opt(&ast, None)
    }

    /// Type-checks a source string and returns class-aware runtime features.
    fn checked_features_for(source: &str) -> RuntimeFeatures {
        let tokens = crate::lexer::tokenize(source).expect("tokenize failed");
        let ast = crate::parser::parse(&tokens).expect("parse failed");
        let ast = crate::name_resolver::resolve(ast).expect("name resolve failed");
        let check_result =
            crate::types::check_with_target(&ast, crate::codegen_support::platform::Target::detect_host())
                .expect("typecheck failed");
        runtime_features_for_program_and_classes(&ast, &check_result.classes)
    }

    /// Verifies ordinary programs do not require the optional regex runtime helpers.
    #[test]
    fn test_runtime_features_omit_regex_for_plain_program() {
        assert_eq!(
            features_for("<?php echo \"plain\";"),
            RuntimeFeatures::none()
        );
        assert_eq!(
            checked_features_for("<?php echo \"plain\";"),
            RuntimeFeatures::none()
        );
    }

    /// Verifies direct preg builtin calls enable regex runtime helpers.
    #[test]
    fn test_runtime_features_include_regex_for_preg_call() {
        assert_eq!(
            features_for("<?php echo preg_match(\"/a/\", \"cat\");"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies regex features emit one managed PCRE2 requirement without raw library names.
    #[test]
    fn test_regex_runtime_features_require_managed_pcre2() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }),
            vec![LinkRequirement::NativePackage("pcre2")]
        );
        assert!(link_requirements_for_runtime_features(RuntimeFeatures::none()).is_empty());
    }

    /// Verifies eval requests Magician, the runtime-bridge libraries (`elephc_random`) and the
    /// shared scalar bridges without an unused MIME provider.
    #[test]
    fn test_eval_runtime_features_require_magician_and_bcmath_bridges() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                eval_bridge: true,
                ..RuntimeFeatures::none()
            }),
            vec![
                LinkRequirement::Bridge("elephc_magician"),
                LinkRequirement::Bridge("elephc_bcmath"),
                LinkRequirement::Bridge("elephc_random"),
                LinkRequirement::Bridge("elephc_mbstring")
            ]
        );
    }

    /// Native reference coordination links its Rust owner without enabling the eval runtime.
    #[test]
    fn test_native_reference_validation_selects_an_independent_bridge_and_cache_bit() {
        let features = RuntimeFeatures { native_reference_validation: true, ..RuntimeFeatures::none() };
        assert!(!features.eval_bridge);
        assert_eq!(features.cache_key_bits(), 1 << 16);
        let expected = vec![LinkRequirement::Bridge("elephc_reference")];
        assert_eq!(link_requirements_for_runtime_features(features), expected);
        assert_eq!(link_requirements_for_runtime_features(RuntimeFeatures {
            descriptor_invoker: true, ..features
        }), vec![LinkRequirement::Bridge("elephc_crypto"), LinkRequirement::Bridge("elephc_reference")],
            "native coordination does not carry the interpreter's crypto dependency");
        let combined = link_requirements_for_runtime_features(RuntimeFeatures {
            eval_bridge: true, ..features
        });
        assert_eq!(combined.iter().filter(|entry| **entry == LinkRequirement::Bridge("elephc_reference")).count(), 1);
    }

    /// Verifies eval plus regex requests PCRE2, the eval bridge archives and the runtime-bridge
    /// libraries.
    #[test]
    fn test_eval_with_regex_requires_managed_pcre2_and_magician_bridge() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                regex: true,
                eval_bridge: true,
                ..RuntimeFeatures::none()
            }),
            vec![
                LinkRequirement::NativePackage("pcre2"),
                LinkRequirement::Bridge("elephc_magician"),
                LinkRequirement::Bridge("elephc_bcmath"),
                LinkRequirement::Bridge("elephc_random"),
                LinkRequirement::Bridge("elephc_mbstring")
            ]
        );
    }

    /// Verifies eval scope-only support no longer pulls the dynamic eval bridge libraries.
    #[test]
    fn test_eval_scope_runtime_features_omit_bridge_libraries() {
        assert!(link_requirements_for_runtime_features(RuntimeFeatures {
            eval_scope: true,
            ..RuntimeFeatures::none()
        })
        .is_empty());
    }

    /// Verifies literal callback dispatch to preg builtins enables regex helpers.
    #[test]
    fn test_runtime_features_include_regex_for_call_user_func_literal() {
        assert_eq!(
            features_for("<?php echo call_user_func(\"preg_match\", \"/a/\", \"cat\");"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
        assert_eq!(
            features_for("<?php echo call_user_func_array(\"preg_split\", [\"/,/\", \"a,b\"]);"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies first-class callable references to regex builtins enable regex helpers.
    #[test]
    fn test_runtime_features_include_regex_for_first_class_callable() {
        assert_eq!(
            features_for("<?php $cb = preg_replace_callback(...);"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies dynamic class targets enable regex helpers for builtin class method emission.
    #[test]
    fn test_runtime_features_include_regex_for_dynamic_instanceof() {
        assert_eq!(
            features_for("<?php echo $value instanceof $className;"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies RegexIterator usage enables regex helpers for generated SPL methods.
    #[test]
    fn test_runtime_features_include_regex_for_regex_iterator() {
        assert_eq!(
            features_for("<?php $it = new RegexIterator(new ArrayIterator([\"a\"]), \"/a/\");"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies class-aware filesystem emission requests PHAR libraries without regex helpers.
    #[test]
    fn test_runtime_features_include_phar_for_spl_filesystem_class_expansion() {
        assert_eq!(
            checked_features_for("<?php $file = new SplTempFileObject();"),
            RuntimeFeatures {
                phar_archive: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies class-aware PHAR emission requests the PHAR bridge libraries.
    #[test]
    fn test_runtime_features_include_phar_for_phar_class_expansion() {
        assert_eq!(
            checked_features_for("<?php $phar = new Phar(\"archive.phar\");"),
            RuntimeFeatures {
                phar_archive: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies plain programs do not request the dynamic builtin dispatcher.
    #[test]
    fn test_runtime_features_omit_descriptor_invoker_for_plain_program() {
        assert!(!features_for("<?php echo \"hi\";").descriptor_invoker);
    }

    /// Verifies a dynamic `call_user_func()` callback requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_dynamic_call_user_func() {
        assert!(
            features_for("<?php $cb = \"strlen\"; echo call_user_func($cb, \"hi\");")
                .descriptor_invoker
        );
    }

    /// Verifies a direct dynamic string call requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_direct_dynamic_call() {
        assert!(features_for("<?php $cb = \"strlen\"; echo $cb(\"hi\");").descriptor_invoker);
    }

    /// Verifies `new Fiber($cb)` with a dynamic callable requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_fiber_dynamic_callable() {
        assert!(features_for("<?php $cb = \"job\"; $f = new Fiber($cb);").descriptor_invoker);
    }

    /// Verifies `iterator_apply()` with a dynamic callback requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_iterator_apply() {
        assert!(
            features_for("<?php $cb = \"cb\"; iterator_apply(new ArrayIterator([1]), $cb);")
                .descriptor_invoker
        );
    }

    /// Verifies `preg_replace_callback()` with a runtime string callback requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_preg_replace_callback_runtime_string() {
        assert!(
            features_for("<?php $cb = \"cb\"; echo preg_replace_callback(\"/a/\", $cb, \"a\");")
                .descriptor_invoker
        );
    }

    /// Literal regex callbacks still need the dispatcher that adapts their declared array parameter.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_preg_replace_callback_literal() {
        assert!(features_for(
            "<?php function replace_match(array $matches): string { return 'x'; } echo preg_replace_callback('/a/', 'replace_match', 'a');"
        ).descriptor_invoker);
    }

    /// Verifies every static reference form for the custom session-handler API keeps
    /// the runtime callable dispatcher needed by its callback methods.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_session_save_handler_references() {
        assert!(
            features_for("<?php session_set_save_handler('o', 'c', 'r', 'w', 'd', 'g');")
                .descriptor_invoker
        );
        assert!(
            features_for("<?php echo function_exists('session_set_save_handler');")
                .descriptor_invoker
        );
        assert!(
            features_for("<?php $setter = session_set_save_handler(...);").descriptor_invoker
        );
    }

    /// Verifies the dynamic dispatcher feature requests the typed crypto bridge.
    #[test]
    fn test_descriptor_invoker_runtime_features_require_elephc_crypto_bridge() {
        assert!(link_requirements_for_runtime_features(RuntimeFeatures {
            descriptor_invoker: true,
            ..RuntimeFeatures::none()
        })
        .iter()
        .any(|requirement| requirement == &LinkRequirement::Bridge("elephc_crypto")));
        assert!(!link_requirements_for_runtime_features(RuntimeFeatures::none())
            .iter()
            .any(|requirement| requirement == &LinkRequirement::Bridge("elephc_crypto")));
    }

    /// Verifies Magician supplies its embedded crypto dependency without a duplicate archive.
    #[test]
    fn test_eval_descriptor_invoker_omits_standalone_crypto_bridge() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                descriptor_invoker: true,
                eval_bridge: true,
                ..RuntimeFeatures::none()
            }),
            vec![
                LinkRequirement::Bridge("elephc_magician"),
                LinkRequirement::Bridge("elephc_bcmath"),
                LinkRequirement::Bridge("elephc_random"),
                LinkRequirement::Bridge("elephc_mbstring")
            ]
        );
    }

    /// Keeps ordinary mbstring independent while MIME output requests its dedicated provider.
    #[test]
    fn test_mbstring_runtime_features_require_mime_provider() {
        let features = RuntimeFeatures { mbstring: true, ..RuntimeFeatures::none() };
        assert_eq!(link_requirements_for_runtime_features(features), vec![
            LinkRequirement::Bridge("elephc_mbstring"),
        ]);
        assert!(!features.regex);
        assert_eq!(link_requirements_for_runtime_features(RuntimeFeatures {
            mbstring: true,
            mbstring_mime: true,
            ..RuntimeFeatures::none()
        }), vec![
            LinkRequirement::NativePackage("pcre2"), LinkRequirement::Bridge("elephc_mbstring"),
        ]);
    }

}
