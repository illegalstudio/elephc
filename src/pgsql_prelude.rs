//! Purpose:
//! Injects PostgreSQL procedural functions over the managed libpq bridge.
//!
//! Called from:
//! - The pipeline and its Composer autoload prelude probe.
//!
//! Key details:
//! - Ordinary PHP calls, objects and extern calls go through EIR on all targets.

mod advanced;
mod advanced_async;
mod advanced_copy;
mod advanced_lob;
mod build;
mod fetch_object;
pub(crate) mod ini;
mod ini_accessors;
mod metadata;
mod legacy;
mod handles;
mod relational;
mod signatures;

use crate::optimize::reachability::PreludeInventory;
use crate::parser::ast::{Program, Stmt};

/// Detects references in the user program, including literal reflection and callable probes.
/// The second flag retains declarations a runtime enumeration can return.
pub(crate) fn usage_flags(program: &[Stmt]) -> (bool, bool) {
    let usage = crate::prelude_prune::usage::collect(program);
    let pg_function = |name: &String| {
        elephc_builtin_contract::lookup(name)
            .is_some_and(|c| c.module == elephc_builtin_contract::PhpModule::Pgsql)
    };
    let pg_class = |name: &String| {
        matches!(
            name.as_str(),
            "pgsql\\connection" | "pgsql\\result" | "pgsql\\lob"
        )
    };
    let reflects_module = usage.literals.contains("pgsql")
        && (["extension_loaded", "get_extension_funcs", "phpversion"]
            .iter()
            .any(|n| usage.functions.contains(*n))
            || usage.classes.contains("reflectionextension"));
    let reflects_function = usage.literals.iter().any(pg_function)
        && (usage.classes.contains("reflectionfunction")
            || [
                "function_exists",
                "is_callable",
                "call_user_func",
                "call_user_func_array",
            ]
            .iter()
            .any(|n| usage.functions.contains(*n)));
    let reflects_class = usage.literals.iter().any(pg_class)
        && (usage.classes.contains("reflectionclass") || usage.functions.contains("class_exists"));
    let reflects_constant = ["defined", "constant"]
        .iter()
        .any(|n| usage.functions.contains(*n))
        && usage.literals.iter().any(|n| {
            n.starts_with("pgsql_")
                && elephc_builtin_contract::lookup_constant(&n.to_ascii_uppercase())
                    .is_some_and(|c| c.module == elephc_builtin_contract::PhpModule::Pgsql)
        });
    let reflective = reflects_module || reflects_function || reflects_class || reflects_constant;
    let reads_settings = (usage.functions.contains("ini_get_all")
        && usage.literals.contains("pgsql"))
        || (["ini_get", "ini_set", "ini_alter", "ini_restore"]
            .iter()
            .any(|n| usage.functions.contains(*n))
            && usage.literals.iter().any(|s| s.starts_with("pgsql.")));
    let direct = reads_settings
        || usage
            .functions
            .iter()
            .chain(&usage.callable_slot_literals)
            .any(pg_function)
        || usage.classes.iter().any(pg_class)
        || usage.constants.iter().any(|n| {
            elephc_builtin_contract::lookup_constant(n)
                .is_some_and(|c| c.module == elephc_builtin_contract::PhpModule::Pgsql)
        });
    (direct || reflective, reflective)
}

/// Reports pgsql usage to the Composer and test-harness probes.
pub(crate) fn program_uses_surface(program: &[Stmt]) -> bool {
    usage_flags(program).0
}

/// Installs the PHP surface and registers its declarations with the reachability pass.
pub fn inject_if_used(program: Program, force: bool, inventory: &mut PreludeInventory) -> Program {
    if !force && !program_uses_surface(&program) {
        return program;
    }
    inject(
        program,
        crate::php_version::PhpVersion::default(),
        &[],
        inventory,
    )
}

/// Builds the API for the selected PHP profile after detecting it on user source.
pub(crate) fn inject(
    mut program: Program,
    version: crate::php_version::PhpVersion,
    overrides: &[(String, String)],
    inventory: &mut PreludeInventory,
) -> Program {
    let mut declarations = crate::synthetic_class::with_synthetic_spans(|| {
        crate::synthetic_class::internal_declarations(|| {
            let mut declarations = public_declarations(version, overrides);
            advanced::allow_dynamic_copy_rows(&mut declarations, version);
            if version == crate::php_version::PhpVersion::Php80 {
                legacy::declarations(declarations)
            } else {
                handles::declarations(declarations)
            }
        })
    });
    inventory.record_program("pgsql", &declarations);
    declarations.append(&mut program);
    declarations
}

/// Constructs the extension declarations before adapting their PHP parameter checks
/// to the runtime representation of a resource, object or iterable.
pub(crate) fn public_declarations(
    version: crate::php_version::PhpVersion,
    overrides: &[(String, String)],
) -> Program {
    let mut declarations = build::declarations(version);
    signatures::add_attributes(&mut declarations, version);
    for stmt in &mut declarations {
        if let crate::parser::ast::StmtKind::FunctionDecl { name, body, .. } =
            &mut stmt.kind
        {
            if name.starts_with("pg_") {
                use crate::synthetic_class::*;
                let call = s_expr(e_call("__elephc_pg_emit_notices", vec![e_str(name)]));
                let guarded = s_try(std::mem::take(body), vec![], Some(vec![call]));
                body.push(guarded);
            }
        }
    }
    declarations.extend(ini::declarations(overrides));
    // Injection follows the user source's magic-constant pass. Resolve aliases
    // in their public scope before the PHP 8.0 resource wrappers rename them.
    crate::magic_constants::substitute_file_and_scope_constants(
        declarations, std::path::Path::new("pgsql"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::StmtKind;
    use crate::php_version::PhpVersion;
    use std::collections::BTreeSet;

    /// Every published pgsql function, including legacy spellings, has one PHP implementation.
    #[test]
    fn pgsql_profile_catalog_matches_injected_functions() {
        for profile in PhpVersion::ALL {
            let declarations = build::declarations(profile);
            let actual: Vec<_> = declarations
                .iter()
                .filter_map(|stmt| match &stmt.kind {
                    StmtKind::FunctionDecl { name, .. } if name.starts_with("pg_") => {
                        Some(name.as_str())
                    }
                    _ => None,
                })
                .collect();
            let unique: BTreeSet<_> = actual.iter().copied().collect();
            assert_eq!(
                unique.len(),
                actual.len(),
                "duplicate pgsql declaration for {profile:?}"
            );
            let expected: BTreeSet<_> = elephc_builtin_contract::contracts()
                .iter()
                .filter(|contract| {
                    contract.module == elephc_builtin_contract::PhpModule::Pgsql
                        && contract.since.is_none_or(|since| since <= profile)
                })
                .map(|contract| contract.name)
                .collect();
            assert_eq!(unique, expected, "pgsql declarations for {profile:?}");
        }
    }

    /// Detection distinguishes explicit reflection and calls from ordinary PDO use.
    #[test]
    fn pgsql_literal_probes_and_pdo_are_distinct() {
        for (source, expected) in [
            ("<?php pg_query($db, 'SELECT 1');", (true, false)),
            ("<?php new ReflectionFunction('pg_query');", (true, true)),
            ("<?php get_extension_funcs('pgsql');", (true, true)),
            ("<?php new PDO('pgsql:dbname=test');", (false, false)),
            ("<?php echo 'pg_query';", (false, false)),
            ("<?php ini_get('pgsql.max_links');", (true, false)),
            ("<?php ini_get_all('pgsql');", (true, false)),
        ] {
            let tokens = crate::lexer::tokenize(source).unwrap();
            let program = crate::parser::parse(&tokens).unwrap();
            assert_eq!(usage_flags(&program), expected, "{source}");
        }
    }
}
