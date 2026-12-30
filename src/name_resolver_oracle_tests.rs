#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]
//! Oracle tests for the extracted `elephc-resolver::name_resolver` module: they run
//! in the root crate so the builtin-registry hooks and `optimize` passes are available.

mod symbols_tests {

    use crate::parser::ast::{ExprKind, StmtKind};

    /// Resolves and target-folds a standalone file, then reads its final function call bindings.
    fn resolved_calls(source: &str) -> Vec<String> {
        let tokens = crate::lexer::tokenize(source).unwrap();
        let program = crate::parser::parse(&tokens).unwrap();
        let resolved = crate::name_resolver::resolve(program).unwrap();
        let target = crate::codegen_support::platform::Target::new(
            crate::codegen_support::platform::Platform::Linux,
            crate::codegen_support::platform::Arch::X86_64,
        );
        crate::optimize::fold_constants_for_target(resolved, target)
            .into_iter()
            .filter_map(|stmt| {
                let StmtKind::ExprStmt(expr) = stmt.kind else { return None; };
                let ExprKind::FunctionCall { name, .. } = expr.kind else { return None; };
                Some(name.as_canonical())
            })
            .collect()
    }

    /// Prelude names have global PHP fallback even when the file declares no prelude itself.
    #[test]
    fn prelude_function_fallback_without_injected_declarations() {
        let _strict = crate::strict_php::scoped_enable();
        assert_eq!(
            resolved_calls("<?php namespace App; Mt_SrAnD(42); lcg_value(); getrandmax();"),
            ["mt_srand", "lcg_value", "getrandmax"],
        );
    }

    /// Local declarations, function imports, and explicit namespace references keep precedence.
    #[test]
    fn prelude_function_fallback_preserves_explicit_and_local_bindings() {
        assert_eq!(
            resolved_calls(r"<?php namespace App;
                use function Vendor\lcg_value;
                function mt_srand(int $seed): void {}
                mt_srand(42); lcg_value(); namespace\getrandmax(); Other\getrandmax();"),
            ["App\\mt_srand", "Vendor\\lcg_value", "App\\getrandmax", "App\\Other\\getrandmax"],
        );
    }

    /// Global fallback excludes internal helpers and extensions hidden by strict PHP.
    #[test]
    fn prelude_function_fallback_respects_contract_visibility() {
        let source = "<?php namespace App; read_exif_data('photo.jpg'); __elephc_array_rand([1]);";
        assert_eq!(resolved_calls(source), ["read_exif_data", "App\\__elephc_array_rand"]);
        let _strict = crate::strict_php::scoped_enable();
        assert_eq!(resolved_calls(source), ["App\\read_exif_data", "App\\__elephc_array_rand"]);
    }

}
