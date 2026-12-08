//! Purpose: inject PHP's System V IPC classes and host functions.
//! Called from: the pipeline, Composer prelude probe and codegen harness.
//! Key details: all three PHP modules share one optional bridge.

use crate::optimize::reachability::PreludeInventory;
use crate::parser::ast::{Program, Stmt};
use elephc_builtin_contract::BuiltinRequirement;

/// Recognizes functions provided by the host-only bridge.
pub(crate) fn is_host_function(name: &str) -> bool {
    elephc_builtin_contract::lookup(name).is_some_and(|c| {
        c.requirements
            .contains(&BuiltinRequirement::Bridge("elephc_sysv"))
    })
}

/// Collects exact class, function and callable references before prelude injection.
pub fn program_uses_surface(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    let probes_extension = usage.functions.contains("extension_loaded")
        && usage.literals.iter().any(|literal| {
            matches!(
                literal.to_ascii_lowercase().as_str(),
                "sysvmsg" | "sysvsem" | "sysvshm"
            )
        });
    probes_extension
        || usage
            .functions
            .iter()
            .chain(&usage.callable_slot_literals)
            .any(|name| is_host_function(name))
        || usage.classes.iter().any(|name| {
            matches!(
                name.as_str(),
                "sysvmessagequeue" | "sysvsemaphore" | "sysvsharedmemory"
            )
        })
}

/// Builds declarations in internal source mode for access to binary-safe runtime helpers.
pub(crate) fn declarations(basedir: &str, init_mem: i64) -> Program {
    use crate::parser::ast::TypeExpr;
    use crate::synthetic_class::{e_int, e_str, function, internal_declarations, s_return};
    let source_id = crate::span::Span::fresh_source_id();
    crate::span::Span::register_source_path(source_id, "<elephc-prelude:sysv>");
    let tokens = crate::lexer::tokenize_with_mode_and_source_id(
        include_str!("sysv_prelude/surface.php"),
        crate::source::SourceMode::Php,
        source_id,
    )
    .expect("System V prelude tokens");
    let mut surface =
        crate::parser::parse_internal(&tokens).expect("System V prelude declarations");
    surface.extend(internal_declarations(|| {
        vec![
            function("__elephc_sysv_basedir")
                .returns(TypeExpr::Str)
                .body(vec![s_return(e_str(basedir))])
                .build(),
            function("__elephc_sysv_init_mem")
                .returns(TypeExpr::Int)
                .body(vec![s_return(e_int(init_mem))])
                .build(),
        ]
    }));
    surface
}

/// Prepends and records declarations after host availability has been checked.
pub(crate) fn inject(
    program: Program,
    basedir: &str,
    init_mem: i64,
    inventory: &mut PreludeInventory,
) -> Program {
    let mut surface = declarations(basedir, init_mem);
    inventory.record_program("sysv", &surface);
    // Magician consults this declaration for extension_loaded(), including in literal eval
    // fragments where reachability can discard the other IPC functions.
    inventory.record_required_function("sysv", "msg_queue_exists");
    surface.extend(program);
    surface
}

/// Mirrors pipeline injection in host codegen harnesses.
pub fn inject_if_used(program: Program, inventory: &mut PreludeInventory) -> Program {
    if program_uses_surface(&program) {
        inject(program, "", 10000, inventory)
    } else {
        program
    }
}
