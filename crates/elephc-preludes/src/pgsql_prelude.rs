//! Purpose:
//! Injects PostgreSQL procedural functions over the managed libpq bridge.
//!
//! Called from:
//! - The pipeline and its Composer autoload prelude probe.
//!
//! Key details:
//! - Ordinary PHP calls, objects and extern calls go through EIR on all targets.

pub mod advanced;
pub mod build;
pub mod ini;
pub mod metadata;
pub mod legacy;
pub mod handles;
pub mod relational;
pub mod signatures;

use elephc_core::prelude_inventory::PreludeInventory;
use elephc_chopper::syntax::parser::ast::{Program, Stmt};

/// Detects references in the user program, including literal reflection and callable probes.
/// The second flag retains declarations a runtime enumeration can return.
pub fn usage_flags(program: &[Stmt]) -> (bool, bool) {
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
pub fn program_uses_surface(program: &[Stmt]) -> bool {
    usage_flags(program).0
}

/// Installs the PHP surface and registers its declarations with the reachability pass.
pub fn inject_if_used(program: Program, force: bool, inventory: &mut PreludeInventory) -> Program {
    if !force && !program_uses_surface(&program) {
        return program;
    }
    inject(
        program,
        elephc_core::php_version::PhpVersion::default(),
        &[],
        inventory,
    )
}

/// Builds the API for the selected PHP profile after detecting it on user source.
pub fn inject(
    mut program: Program,
    version: elephc_core::php_version::PhpVersion,
    overrides: &[(String, String)],
    inventory: &mut PreludeInventory,
) -> Program {
    let mut declarations = crate::synthetic_class::with_synthetic_spans(|| {
        crate::synthetic_class::internal_declarations(|| {
            let mut declarations = public_declarations(version, overrides);
            advanced::allow_dynamic_copy_rows(&mut declarations, version);
            if version == elephc_core::php_version::PhpVersion::Php80 {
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
pub fn public_declarations(
    version: elephc_core::php_version::PhpVersion,
    overrides: &[(String, String)],
) -> Program {
    let mut declarations = build::declarations(version);
    signatures::add_attributes(&mut declarations, version);
    for stmt in &mut declarations {
        if let elephc_chopper::syntax::parser::ast::StmtKind::FunctionDecl { name, body, .. } =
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
    elephc_core::magic_constants::substitute_file_and_scope_constants(
        declarations, std::path::Path::new("pgsql"),
    )
}


