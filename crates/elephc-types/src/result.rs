//! The `check*` entry points live here (they call `checker`); the `CheckResult` data types
//! moved to `elephc_core::check_result` in split step 67.

pub use elephc_core::check_result::*;

use elephc_codegen_support::platform::Target;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::Program;


/// Runs type checking using the host platform (auto-detected from the build environment).
/// Returns `Ok(CheckResult)` on success, or `Err(CompileError)` if type checking fails.
/// The `CheckResult` carries the resolved type environment, function signatures, class
/// metadata, warnings, and any required native libraries for linking.
/// Delegates to `check_with_options` with default `CheckOptions`.
#[allow(dead_code)]
pub fn check(program: &Program) -> Result<CheckResult, CompileError> {
    check_with_options(program, super::checker::CheckOptions::default())
}

/// Runs type checking using the host platform with explicit `CheckOptions`
/// (e.g. `--strict-locals`). Returns `Ok(CheckResult)` on success, or
/// `Err(CompileError)` if type checking fails.
#[allow(dead_code)]
pub fn check_with_options(
    program: &Program,
    options: super::checker::CheckOptions,
) -> Result<CheckResult, CompileError> {
    check_with_options_and_bounds(program, options, &elephc_resolver::generics::GenericContext::default())
}

/// Runs type checking on the host platform, answering the bound obligations that generic class
/// instantiation left behind.
///
/// The host-target counterpart of [`check_with_target_and_bounds`]; see it for why the
/// obligations travel separately from the program.
pub fn check_with_options_and_bounds(
    program: &Program,
    options: super::checker::CheckOptions,
    generics: &elephc_resolver::generics::GenericContext,
) -> Result<CheckResult, CompileError> {
    super::checker::check_types_with_options(program, Target::detect_host(), options, generics)
}

/// Runs type checking targeting a specific platform (e.g., Linux instead of the host macOS).
/// Returns `Ok(CheckResult)` on success, or `Err(CompileError)` if type checking fails.
/// The target affects FFI metadata, required library resolution, and platform-specific type behavior.
/// Delegates to `check_with_target_and_options` with default `CheckOptions`.
///
/// No longer called by the compile pipeline directly (it now threads `CheckOptions`
/// via `check_with_target_and_options`), so this is dead code outside of tests.
#[allow(dead_code)]
pub fn check_with_target(program: &Program, target: Target) -> Result<CheckResult, CompileError> {
    check_with_target_and_options(
        program,
        target,
        super::checker::CheckOptions::default(),
        &elephc_resolver::generics::GenericContext::default(),
    )
}

/// Runs type checking targeting a specific platform, answering the bound obligations that
/// generic class instantiation left behind.
///
/// The entry point for a caller driving [`elephc_resolver::generics::monomorphize`] by hand: instantiating
/// `Box<User>` is syntax, but deciding that `User` satisfies `T : Entity` needs this checker's
/// class table, so the obligations travel from the one pass to the other.
#[allow(dead_code)]
pub fn check_with_target_and_bounds(
    program: &Program,
    target: Target,
    generics: &elephc_resolver::generics::GenericContext,
) -> Result<CheckResult, CompileError> {
    check_with_target_and_options(
        program,
        target,
        super::checker::CheckOptions::default(),
        generics,
    )
}

/// Runs type checking targeting a specific platform with explicit `CheckOptions`
/// (e.g. `--strict-locals`). Returns `Ok(CheckResult)` on success, or
/// `Err(CompileError)` if type checking fails.
pub fn check_with_target_and_options(
    program: &Program,
    target: Target,
    options: super::checker::CheckOptions,
    generics: &elephc_resolver::generics::GenericContext,
) -> Result<CheckResult, CompileError> {
    super::checker::check_types_with_options(program, target, options, generics)
}

#[cfg(test)]
mod tests {
    use super::*;
    use elephc_codegen_support::platform::Platform;
    use elephc_codegen_support::platform::{Arch, Target};

    /// Parses PHP source text into an AST for use in tests.
    fn parse_program(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("tokenize failed");
        elephc_chopper::syntax::parser::parse(&tokens).expect("parse failed")
    }

    /// Verifies that hashing builtins (here `md5`) require the pure-Rust
    /// `elephc_crypto` bridge on EVERY target after the Phase 2 migration off
    /// CommonCrypto/libcrypto — not the old linux-only system `crypto` library
    /// (which previously left macOS with no required library).
    #[test]
    fn test_hash_builtin_requires_elephc_crypto_on_all_targets() {
        let program = parse_program("<?php echo md5(\"abc\");");

        let linux = check_with_target(&program, Target::new(Platform::Linux, Arch::AArch64))
            .expect("linux type check failed");
        assert_eq!(linux.required_libraries, vec!["elephc_crypto"]);

        let mac = check_with_target(&program, Target::new(Platform::MacOS, Arch::AArch64))
            .expect("mac type check failed");
        assert_eq!(mac.required_libraries, vec!["elephc_crypto"]);
    }

    /// Verifies enum class metadata preserves flattened trait relation data for runtime reflection.
    #[test]
    fn test_enum_class_info_preserves_trait_metadata() {
        let program = parse_program(
            r#"<?php
trait EnumMetaTrait {
    public function original() {}
}
enum EnumMetaTarget {
    use EnumMetaTrait {
        original as aliasOriginal;
    }
    case Ready;
}
"#,
        );

        let result = check(&program).expect("type check failed");
        let enum_class = result
            .classes
            .get("EnumMetaTarget")
            .expect("missing enum class metadata");

        assert_eq!(enum_class.used_traits, vec!["EnumMetaTrait"]);
        assert_eq!(
            enum_class.trait_aliases,
            vec![(
                "aliasOriginal".to_string(),
                "EnumMetaTrait::original".to_string()
            )]
        );
    }
}

