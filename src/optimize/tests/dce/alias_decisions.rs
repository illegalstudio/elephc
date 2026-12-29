//! Purpose:
//! Pins that the reference-alias publication decisions chained into
//! `CheckResult::local_binding_decision_spans()` and
//! `CheckResult::mixed_storage_local_names()` reach the post-typecheck optimizer
//! passes that clone AST nodes (#2700 review R5, finding P2-4).
//!
//! Called from:
//! - The optimizer DCE unit tests.
//!
//! Key details:
//! - The optimizer is driven the way an embedder would: every set comes from the
//!   check result of a real parsed program, never from a hand-built AST.
//! - DCE tail-sinking asks the same decision walker
//!   (`control::binding_decisions::stmts_carry_local_binding_decision`) before
//!   sinking a tail into a branch, so the switch veto below exercises that shared
//!   guard end to end.

use super::*;

/// Parses and checks a function whose unconditionally formed alias generation
/// takes a conditional store, which the checker decides `PublishConditional`.
fn checked_alias_program(body: &str) -> (Program, crate::types::CheckResult) {
    let source = format!("<?php\nfunction f(bool $flag): void {{\n{body}\n}}\n");
    let tokens = crate::lexer::tokenize(&source).expect("tokenize alias fixture");
    let program = crate::parser::parse(&tokens).expect("parse alias fixture");
    let checked = crate::types::check(&program).expect("check alias fixture");
    (program, checked)
}

/// The single-case switch rewrite materializes the DEFAULT body into both
/// branches of the synthesized `if` with its original spans. When that body
/// holds the conditional alias store, its span carries a checker decision, so
/// the rewrite must veto while the decision spans are installed — and proceed
/// without them.
#[test]
fn test_alias_store_span_vetoes_the_single_case_switch_rewrite() {
    let (program, checked) = checked_alias_program(
        "$c = \"hello\";\n$r =& $c;\nswitch ($flag) {\ncase true:\n    echo \"hit\";\n    break;\ndefault:\n    if ($flag) { $r = 1; }\n}\nvar_dump($r);",
    );
    assert!(
        checked
            .ref_alias_group_decisions
            .decisions
            .values()
            .any(|decision| *decision == crate::types::RefAliasGroupDecision::PublishConditional),
        "the generation is PublishConditional",
    );
    let spans = checked.local_binding_decision_spans();
    assert!(
        !spans.is_empty(),
        "the alias decisions chain into the optimizer span set",
    );
    let optimizer = PostTypecheckOptimizer::new_with_type_metadata(
        &program,
        &checked.functions,
        &checked.classes,
        &checked.interfaces,
        &HashSet::new(),
    );
    let kept = optimizer.prune(program.clone(), spans);
    assert!(
        format!("{kept:?}").contains("Switch"),
        "the rewrite vetoed: the switch survives with the decision spans installed",
    );
    let rewritten = optimizer.prune(program.clone(), HashSet::new());
    assert!(
        !format!("{rewritten:?}").contains("Switch"),
        "control: without the decision spans the single-case rewrite proceeds",
    );
}

/// `mixed_storage_local_names()` unions the PublishConditional generation's
/// members, so constant propagation never substitutes a literal for a boxed
/// alias name. The source name joins only through that membership: its own
/// store predates the generation's membership window, so no derived store site
/// records it.
#[test]
fn test_publish_conditional_members_reach_the_propagation_name_set() {
    let (program, checked) = checked_alias_program(
        "$c = \"hello\";\n$r =& $c;\nif ($flag) { $r = 1; } else { $r = \"x\"; }\nvar_dump($c, $r);",
    );
    assert!(
        checked
            .ref_alias_group_decisions
            .decisions
            .values()
            .any(|decision| *decision == crate::types::RefAliasGroupDecision::PublishConditional),
        "the generation is PublishConditional",
    );
    let names = checked.mixed_storage_local_names();
    assert!(names.contains("r"), "the alias target is a boxed name");
    assert!(
        names.contains("c"),
        "the alias source joins through its PublishConditional membership",
    );
    let optimizer = PostTypecheckOptimizer::new_with_type_metadata(
        &program,
        &checked.functions,
        &checked.classes,
        &checked.interfaces,
        &HashSet::new(),
    );
    let propagated = optimizer.propagate(program, names, HashSet::new());
    let debug = format!("{propagated:?}");
    assert!(
        debug.contains("var_dump"),
        "propagation keeps the var_dump call",
    );
    // Greptile PR #2706 issue 3 (P2): the old assertion only checked that var_dump
    // survives — a stale literal substituted for $c or $r would still pass. Assert the
    // call's arguments remain variable reads of the boxed names.
    assert!(
        debug.contains("Variable(") && debug.contains("\"c\"") && debug.contains("\"r\""),
        "propagation keeps variable reads of the boxed names, not stale literals: {debug}",
    );
}
