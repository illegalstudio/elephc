//! Purpose:
//! Supplies PHP's tokenizer functions and PhpToken through declarations built as AST.
//!
//! Called from:
//! - The compilation pipeline and codegen harness before name resolution.
//!
//! Key details:
//! - The optional Rust bridge owns PHP lexing and TOKEN_PARSE validation.
//! - This prelude owns PHP arrays, objects, exceptions and snapshot lifetime on all targets.
//! - The shared usage scan covers names, imports, dynamic callables and opaque eval.

mod build;

use crate::parser::ast::{Program, Stmt};

/// Builds the declaration-only tokenizer surface.
///
/// It carries the program's compiled heap capacity because a tokenizer-only program has no
/// Core INI state; that capacity is the fallback `memory_limit`.
pub(crate) fn tokenizer_declarations(heap_size: usize, ini_source: IniMemorySource) -> Program {
    build::declarations(heap_size, ini_source)
}

/// Injects tokenizer and accounts for the web prelude's Core INI state.
pub fn inject_if_used_with_web(
    program: Program,
    force: bool,
    heap_size: usize,
    web: bool,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        let used = force || program_uses_surface(&program);
        if !used { return program; }
        let mut declarations =
            tokenizer_declarations(heap_size, ini_memory_source(&program, web));
        inventory.record_program("tokenizer", &declarations);
        declarations.extend(program);
        declarations
    })
}

/// How the tokenizer prelude can read PHP's active `memory_limit`.
pub(crate) enum IniMemorySource {
    /// The shared Core INI prelude provides the allocator-backed value.
    Core,
    /// No Core INI surface, so the compiled heap capacity is the only limit.
    None,
}

/// Uses the internal Core INI store when the CLI or web prelude provides it.
fn ini_memory_source(program: &[Stmt], web: bool) -> IniMemorySource {
    if web
        || program.iter().any(|stmt| {
            stmt.source_mode == crate::source::SourceMode::Internal
                && matches!(
                    &stmt.kind,
                    crate::parser::ast::StmtKind::FunctionDecl { name, .. }
                        if name == "__elephc_memory_limit_raw"
                )
        })
    {
        return IniMemorySource::Core;
    }
    IniMemorySource::None
}

/// Detects tokenizer references in entry files and the probed autoload closure.
///
/// Returns whether the program needs the tokenizer prelude, dynamic callers included.
pub(crate) fn program_uses_surface(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.introspects || usage.dynamic_function_call || usage.constructs_dynamic_class
        || ["token_get_all", "token_name"].iter().any(|name| usage.references(name) || usage.literals.contains(*name))
        || usage.classes.contains("phptoken") || usage.literals.contains("phptoken")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses a declaration-only program the way the prelude injector does.
    fn internal_program(source: &str) -> Program {
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        crate::parser::parse_internal(&tokens).expect("parse")
    }

    /// The built declarations are the parse of the PHP reference, for both limit sources.
    #[test]
    fn built_declarations_match_the_php_reference() {
        let reference = include_str!("../tests/fixtures/preludes/tokenizer.php");
        let core = "$limit = __elephc_memory_limit_raw();
            if ($limit === '' || $limit === '-1') { return -1; }
            return __elephc_ini_quantity($limit);";
        for (ini_source, body) in [
            (IniMemorySource::Core, core),
            (IniMemorySource::None, "return 134217728;"),
        ] {
            crate::synthetic_class::oracle::assert_matches_php(
                &tokenizer_declarations(134_217_728, ini_source),
                &reference.replace("__ELEPHC_TOKENIZER_MEMORY_LIMIT_BODY__", body),
                crate::source::SourceMode::Internal,
            );
        }
    }

    /// The memory guard chooses the shared limit for CLI and web INI state.
    #[test]
    fn memory_guard_reads_core_ini_for_every_injected_ini_surface() {
        let core = internal_program(
            "<?php function __elephc_memory_limit_raw(): string { return '4M'; } token_get_all('<?php ');",
        );
        assert!(matches!(ini_memory_source(&core, false), IniMemorySource::Core));

        let none = internal_program("<?php echo 1;");
        assert!(matches!(ini_memory_source(&none, false), IniMemorySource::None));
        assert!(matches!(ini_memory_source(&none, true), IniMemorySource::Core));

        // A computed tokenizer call still reaches the injected prelude at runtime, so the
        // guard must keep reading the declared Core INI surface.
        let dynamic = internal_program(
            "<?php function __elephc_memory_limit_raw(): string { return '4M'; } eval($code);",
        );
        assert!(matches!(ini_memory_source(&dynamic, false), IniMemorySource::Core));
    }
}
