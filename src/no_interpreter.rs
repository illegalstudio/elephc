//! Purpose:
//! Owns the "link no interpreter" flag: elephc compiles every file natively, and the interpreter is
//! linked only when asked for (`--with-eval`, or `[build] with = ["eval"]` in `elephc.toml`).
//!
//! Called from:
//! - `crate::cli` (`--with-eval`), `crate::pipeline::compile()` (sets the
//!   mode), the lowering of `eval()` and runtime `include`/`require`, and the final bridge check.
//!
//! Key details:
//! - The state is thread-local like `crate::strict_php`: the front end and lowering run on the one
//!   compile thread, and codegen reads the copy the lowered module carries (`Module::no_interpreter`).
//! - While the flag is set a construct that would need the eval bridge either lowers to a native
//!   equivalent (a runtime include over the compiled-source table) or to a runtime error
//!   (`eval()` of a non-literal string, which the build refuses before it gets that far).
//! - The flag is cleared only by `--with-eval`, the toml option and the REPL. A build that still
//!   needs the interpreter fails with the reasons and the hint; nothing is detected and relinked.

use std::cell::Cell;

thread_local! {
    static NO_INTERPRETER: Cell<bool> = const { Cell::new(false) };
}

/// Sets whether the interpreter stays unlinked for the compilation running on this thread.
pub fn set_enabled(enabled: bool) {
    NO_INTERPRETER.with(|cell| cell.set(enabled));
}

/// Whether the compilation running on this thread links no interpreter.
pub fn is_enabled() -> bool {
    NO_INTERPRETER.with(|cell| cell.get())
}

/// Whether a build without the interpreter can never see class-like `name`: it is neither declared in the
/// program (`declared`) nor a builtin class contract. With no autoloader or interpreter to supply
/// it, any run-time use is php's `Error: Class "X" not found`, which a guarded optional
/// dependency (`if (class_exists(...)) { return X::m(...); }`) never reaches.
pub fn class_is_absent(name: &str, declared: impl Fn(&str) -> bool) -> bool {
    let name = name.trim_start_matches('\\');
    is_enabled()
        && !name.is_empty()
        && !declared(name)
        && elephc_builtin_contract::lookup_class(name).is_none()
}

/// Diagnostic knob for the tests that pin the native include table: when set (to anything but
/// `0`), a computed include of the project's own code that cannot be bounded no longer fails the
/// build, so the table's answers (the files the build compiled, php's failed open for the rest)
/// can be observed. Never set outside tests.
pub const NEVER_LINK_ENV: &str = "ELEPHC_NEVER_LINK_INTERPRETER";

/// Whether [`NEVER_LINK_ENV`] asks the build to leave unbounded computed includes unreported.
pub fn never_link_requested() -> bool {
    std::env::var(NEVER_LINK_ENV).is_ok_and(|value| !value.is_empty() && value != "0")
}

/// The hint the build's error carries after the sites of the evals it cannot compile.
pub const ENABLE_EVAL_HINT: &str = "rebuild with --with-eval, or enable eval in elephc.toml ([build] with = [\"eval\"])";

/// Every `eval()` of a computed (non-literal) string in `program`, project or dependency, as
/// sorted, unique `file:line` sites.
///
/// A default build links no interpreter. The project's own sites fail the build with these and
/// [`ENABLE_EVAL_HINT`]; a dependency's sites are compiled to php's runtime `Error` instead
/// (see `crate::autoload::is_dependency_path`). A literal `eval()` is not listed here: the
/// compiler lowers it natively, and lowering itself names one it cannot compile.
pub fn computed_eval_sites(program: &[crate::parser::ast::Stmt]) -> Vec<String> {
    use crate::parser::ast::visit::{walk_nodes, Node};
    use crate::parser::ast::ExprKind;
    let mut sites = std::collections::BTreeSet::new();
    walk_nodes(program, &mut |node| {
        let Node::Expr(expr) = node else { return };
        let ExprKind::FunctionCall { name, args } = &expr.kind else { return };
        if crate::names::php_symbol_key(name.as_str().trim_start_matches('\\')) != "eval" {
            return;
        }
        if matches!(args.first().map(|arg| &arg.kind), Some(ExprKind::StringLiteral(_))) {
            return;
        }
        let path = expr.span.source_path().unwrap_or_else(|| "<entry>".to_string());
        sites.insert(format!("{path}:{}", expr.span.source_line()));
    });
    sites.into_iter().collect()
}

/// The message a non-literal `eval()` raises in a no-interpreter program.
pub const EVAL_UNAVAILABLE_MESSAGE: &str = "eval() is not available in a build without the interpreter";

/// Builds the table a no-interpreter runtime include consults: one record per catalog source.
///
/// - a source the compiler already carries whole (autoloaded or preloaded declaration files)
///   is [`CompiledIncludeKind::Declarations`]: including it again runs nothing;
/// - a source with a compiled unit function runs that function ([`CompiledIncludeKind::Unit`]);
/// - every other source is part of the world but cannot be replayed from an include
///   ([`CompiledIncludeKind::NotCompiled`]); its `_once` guard still answers `true` after the
///   compiler's own inclusion ran it.
pub fn include_table(module: &crate::ir::Module) -> Vec<crate::ir::CompiledInclude> {
    use crate::ir::{CompiledInclude, CompiledIncludeKind};
    let Some(catalog) = module.source_catalog() else {
        return Vec::new();
    };
    let units: crate::fast_hash::FastMap<&std::path::Path, &str> = module
        .include_units
        .iter()
        .filter(|unit| {
            module
                .functions
                .iter()
                .any(|function| function.name.eq_ignore_ascii_case(&unit.function))
        })
        .map(|unit| (unit.canonical_path.as_path(), unit.function.as_str()))
        .collect();
    let mut table: Vec<CompiledInclude> = catalog
        .iter()
        .map(|(_, source)| {
            let kind = if let Some(function) = units.get(source.canonical_path.as_path()) {
                CompiledIncludeKind::Unit((*function).to_string())
            } else if module.preincluded_sources.contains(&source.canonical_path)
                || module.carried_unprimed_sources.contains(&source.canonical_path)
            {
                CompiledIncludeKind::Declarations
            } else {
                CompiledIncludeKind::NotCompiled
            };
            CompiledInclude { canonical_path: source.canonical_path.clone(), kind }
        })
        .collect();
    // A file left out of the program has no catalog entry, yet its unit answers its include: a
    // class file whose parent exists nowhere fails the way php's load of it does.
    let mut unlisted: Vec<(&std::path::Path, &str)> = units
        .iter()
        .filter(|(path, _)| !table.iter().any(|entry| entry.canonical_path == **path))
        .map(|(path, function)| (*path, *function))
        .collect();
    unlisted.sort();
    table.extend(unlisted.into_iter().map(|(path, function)| CompiledInclude {
        canonical_path: path.to_path_buf(),
        kind: CompiledIncludeKind::Unit(function.to_string()),
    }));
    table
}

#[cfg(test)]
mod tests {
    use super::computed_eval_sites;

    /// Parses a fixture program.
    fn parse_php(source: &str) -> Vec<crate::parser::ast::Stmt> {
        let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
        crate::parser::parse_internal(&tokens).expect("fixture must parse")
    }

    /// An include the condition binds to a static path, or any computed include, is no eval: the
    /// build answers it from the compiled sources and lists no eval site (the include shapes
    /// the old computed-include check judged).
    #[test]
    fn computed_and_bound_includes_list_no_eval_site() {
        for source in [
            "<?php\nif (file_exists($maintenance = '/app/storage/framework/maintenance.php')) {\n    require $maintenance;\n}\n",
            "<?php\nif (file_exists($m = '/a.php')) {\n    $m = $argv[1];\n    require $m;\n}\n",
            "<?php\nif (file_exists($m = '/a.php')) {\n}\nrequire $m;\n",
            "<?php\nif (file_exists($m = $argv[1])) {\n    require $m;\n}\n",
            "<?php\nif ($skip || file_exists($m = '/a.php')) {\n    require $m;\n}\n",
            "<?php\nif (file_exists($m = '/a.php')) {\n    [$m] = $argv;\n    require $m;\n}\n",
        ] {
            assert!(computed_eval_sites(&parse_php(source)).is_empty(), "{source}");
        }
    }

    /// An eval of a computed string at the same kinds of site is listed, with its line; a
    /// literal one is not.
    #[test]
    fn computed_eval_at_those_sites_is_listed() {
        for source in [
            "<?php\nif (file_exists($m = '/a.php')) {\n    eval($m);\n}\n",
            "<?php\nif (file_exists($m = '/a.php')) {\n    $m = $argv[1];\n    eval($m);\n}\n",
            "<?php\nif (file_exists($m = $argv[1])) {\n    eval('return ' . $m . ';');\n}\n",
        ] {
            let sites = computed_eval_sites(&parse_php(source));
            assert_eq!(sites.len(), 1, "{source}: {sites:?}");
        }
        assert!(computed_eval_sites(&parse_php("<?php\neval('return 1;');\n")).is_empty());
    }
}
