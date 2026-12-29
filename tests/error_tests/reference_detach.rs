//! Purpose:
//! Checks the authorization boundary for detaching promoted reference bindings.
//!
//! Called from:
//! - The diagnostic integration test root.
//!
//! Key details:
//! - Detachment ends an ordinary local alias and permits a fresh binding with a new type.
//! - Conditional, global, static, declared and eval-visible bindings retain their existing handling.

use super::*;

/// Compiler-generated spans cannot authorize detachment at unrelated synthetic unset sites.
#[test]
fn test_reference_detach_at_a_dummy_span_is_not_recorded() {
    use elephc::parser::ast::{ExprKind, StmtKind};
    let source = "<?php $text = 'x'; $saved = function() use (&$text) { return $text; }; unset($text);";
    let mut program = parse(&tokenize(source).unwrap()).unwrap();
    let StmtKind::ExprStmt(expr) = &mut program.last_mut().unwrap().kind else { panic!("unset statement"); };
    let ExprKind::FunctionCall { args, .. } = &mut expr.kind else { panic!("unset call"); };
    args[0].span = elephc::span::Span::dummy();
    let result = types::check(&program).expect("the synthetic unset must remain valid");
    assert!(result.local_ref_detach_sites.is_empty());
}

/// A trailing unconditional unset detaches a captured local first assigned inside a loop.
#[test]
fn test_reference_detach_is_recorded_and_permits_a_fresh_binding() {
    let result = check_source_full(r#"<?php
for ($i = 0; $i < 4; $i++) {
    $text = str_repeat("x", $i + 1);
    $saved = function() use (&$text): string { return $text; };
    echo $saved();
}
unset($text);
"#).expect("the captured-loop fixture must type-check");
    assert_eq!(result.local_ref_detach_sites.len(), 1);
    let (span, names) = result.local_ref_detach_sites.iter().next().unwrap();
    assert!(span.identifies_a_node());
    assert_eq!(names, &HashSet::from(["text".to_string()]));
    assert!(result.local_binding_decision_spans().contains(span));
    assert!(!result.local_bind_kill_sites.values().any(|names| names.contains("text")));
    expect_no_error(
        "<?php $text = 'x'; $saved = function() use (&$text): string { return $text; }; unset($text); $text = 1;",
    );
}

/// Conditional flow and name-addressed shared storage do not authorize slot abandonment.
#[test]
fn test_reference_detach_rejects_conditional_and_shared_storage() {
    for source in [
        "<?php $text = 'x'; $saved = function() use (&$text) { return $text; }; if ($argc > 1) { unset($text); } echo $saved();",
        "<?php $text = 'x'; $saved = function() use (&$text) { return $text; }; for ($i = 0; $i < 2; $i++) { unset($text); } echo $saved();",
        "<?php $text = 'x'; $saved = function() use (&$text) { return $text; }; $result = $argc > 1 ? unset($text) : null; echo $saved();",
        "<?php $text = 'x'; $saved = function() use (&$text) { return $text; }; eval('return null;'); unset($text); echo $saved();",
        "<?php function shared() { global $text; } $text = 'x'; $saved = function() use (&$text) { return $text; }; unset($text); echo $saved();",
        "<?php $text = 'x'; function shared() { global $text; $saved = function() use (&$text) { return $text; }; unset($text); echo $saved(); } shared();",
        "<?php function shared() { static $text = 'x'; $saved = function() use (&$text) { return $text; }; unset($text); echo $saved(); } shared();",
        "<?php string $text = 'x'; $saved = function() use (&$text) { return $text; }; unset($text); echo $saved();",
        "<?php $values = ['x']; foreach ($values as &$text) { $saved = function() use (&$text) { return $text; }; unset($text); echo $saved(); }",
    ] {
        let result = check_source_full(source)
            .unwrap_or_else(|error| panic!("{}\n{source}", error.message));
        assert!(result.local_ref_detach_sites.is_empty(), "{source}: {:?}", result.local_ref_detach_sites);
    }
}

/// An incoming by-reference parameter can detach its callee-local name from caller storage.
#[test]
fn test_reference_detach_accepts_incoming_reference_storage() {
    let result = check_source_full(
        "<?php function borrowed(string &$text) { $saved = function() use (&$text) { return $text; }; unset($text); $text = 1; echo $saved(); } $text = 'x'; borrowed($text);",
    )
    .expect("the detached parameter must accept a fresh local binding");
    assert_eq!(result.local_ref_detach_sites.len(), 1);
    assert!(
        result
            .local_ref_detach_sites
            .values()
            .any(|names| names.contains("text"))
    );
}

/// Every scanned alias component records its storage decision explicitly.
///
/// Straight-line publication must not box a concrete cell, a conditional write needs the boxed
/// layout on every path, and parameter/eval storage keeps the legacy lowering. In particular, an
/// unsupported straight-line component must not disappear from the map and fall back to Publish.
#[test]
fn test_reference_alias_publication_decisions_cover_supported_and_legacy_storage() {
    for (source, expected) in [
        (
            "<?php function straight(): void { $c = null; $r =& $c; $r = 1; }",
            types::RefAliasGroupDecision::Publish,
        ),
        (
            "<?php class AliasObject {} $o = null; $p =& $o; $p = new AliasObject(); var_dump($o instanceof AliasObject);",
            types::RefAliasGroupDecision::Publish,
        ),
        (
            "<?php function clobber(mixed &$value): void { $value = 42; } function straight_byref(): void { $c = null; $r =& $c; clobber($r); }",
            types::RefAliasGroupDecision::Publish,
        ),
        (
            "<?php function conditional($flag): void { $c = null; $r =& $c; if ($flag) { $r = 1; } }",
            types::RefAliasGroupDecision::PublishConditional,
        ),
        (
            "<?php function clobber(mixed &$value): void { $value = 42; } function conditional_byref($flag): void { $c = null; $r =& $c; if ($flag) { $r = null; } clobber($r); }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function parameter(?string $x): void { $alias =& $x; if ($x === null) { echo 'n'; } }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function eval_body(): void { $c = null; $r =& $c; eval('return null;'); $r = 1; }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function expression(): void { $c = null; $r =& $c; $x = ($r = 1); }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function ternary($flag): void { $c = null; $r =& $c; $x = $flag ? ($r = 1) : ($r = 2); }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function coalesce(): void { $c = null; $r =& $c; $x = ($r = 1) ?? 2; }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function match_arm($flag): void { $c = null; $r =& $c; $x = match ($flag) { true => ($r = 1), default => ($r = 2) }; }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function short_and($flag): void { $c = null; $r =& $c; $x = $flag && ($r = 1); }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function short_or($flag): void { $c = null; $r =& $c; $x = $flag || ($r = 1); }",
            types::RefAliasGroupDecision::Legacy,
        ),
        (
            "<?php function formation_elseif($flag): void { $c = null; $r = null; if ($flag) {} elseif ($flag) { $r =& $c; } }",
            types::RefAliasGroupDecision::LegacyConditional,
        ),
        (
            "<?php function formation_switch($flag): void { $c = null; $r = null; switch ($flag) { case 1: $r =& $c; } }",
            types::RefAliasGroupDecision::LegacyConditional,
        ),
        (
            "<?php function formation_try(): void { $c = null; $r = null; try { $r =& $c; } catch (Exception $e) {} }",
            types::RefAliasGroupDecision::LegacyConditional,
        ),
        (
            "<?php function formation_foreach(): void { $c = null; $r = null; foreach ([1] as $value) { $r =& $c; } }",
            types::RefAliasGroupDecision::LegacyConditional,
        ),
    ] {
        let result = check_source_full(source)
            .unwrap_or_else(|error| panic!("{}\n{source}", error.message));
        assert_eq!(result.ref_alias_group_decisions.decisions.len(), 1, "{source}");
        assert_eq!(
            result.ref_alias_group_decisions.decisions.values().next(),
            Some(&expected),
            "{source}"
        );
    }
}

/// An include-once guard is a real conditional boundary: formation inside it stays
/// LegacyConditional, while a write inside it after an unconditional formation needs the boxed
/// conditional layout.
#[test]
fn test_reference_alias_include_once_guard_formation_and_write_decisions() {
    use elephc::parser::ast::{Stmt, StmtKind};

    for (form_inside_guard, expected) in [
        (true, types::RefAliasGroupDecision::LegacyConditional),
        (false, types::RefAliasGroupDecision::PublishConditional),
    ] {
        let source = "<?php function guarded(): void { $c = null; $r = null; $r =& $c; $r = 1; }";
        let mut program = parse(&tokenize(source).unwrap()).unwrap();
        let StmtKind::FunctionDecl { body, .. } = &mut program.first_mut().unwrap().kind else {
            panic!("function declaration");
        };
        if form_inside_guard {
            let alias = body.remove(2);
            let write = body.pop().unwrap();
            let span = write.span;
            body.push(Stmt::new(
                StmtKind::IncludeOnceGuard {
                    label: "reference_alias_test".to_string(),
                    body: vec![alias, write],
                },
                span,
            ));
        } else {
            let write = body.pop().unwrap();
            let span = write.span;
            body.push(Stmt::new(
                StmtKind::IncludeOnceGuard {
                    label: "reference_alias_test".to_string(),
                    body: vec![write],
                },
                span,
            ));
        }

        let result = types::check(&program)
            .unwrap_or_else(|error| panic!("{}\nform_inside_guard={form_inside_guard}", error.message));
        assert_eq!(result.ref_alias_group_decisions.decisions.len(), 1);
        assert_eq!(
            result.ref_alias_group_decisions.decisions.values().next(),
            Some(&expected),
            "form_inside_guard={form_inside_guard}"
        );
    }
}

/// Identical local names in two bodies never share an alias-publication authorization.
#[test]
fn test_reference_alias_publication_decisions_are_scoped_to_their_body() {
    let result = check_source_full(
        "<?php function scope_a($flag): void { $r = null; $c =& $r; if ($flag) { $r = 's'; } } function scope_b($flag): void { $r = null; if ($flag) { $alias =& $r; } }",
    )
    .expect("both alias components must type-check");
    assert_eq!(result.ref_alias_group_decisions.decisions.len(), 2);
    let a = result
        .ref_alias_group_decisions
        .decisions.iter()
        .find(|((scope, _, target, source), _)| {
            scope == "scope_a" && target == "c" && source == "r"
        })
        .map(|(_, decision)| *decision);
    let b = result
        .ref_alias_group_decisions
        .decisions.iter()
        .find(|((scope, _, target, source), _)| {
            scope == "scope_b" && target == "alias" && source == "r"
        })
        .map(|(_, decision)| *decision);
    assert_eq!(a, Some(types::RefAliasGroupDecision::PublishConditional));
    assert_eq!(b, Some(types::RefAliasGroupDecision::LegacyConditional));
}

/// The same source span in two distinct body scopes is not an ambiguous alias decision.
#[test]
fn test_reference_alias_publication_allows_the_same_span_in_distinct_body_scopes() {
    use elephc::parser::ast::StmtKind;

    let source = "<?php function scope_a(): void { $c = null; $r =& $c; $r = 1; } function scope_b(): void { $c = null; $r =& $c; $r = 1; }";
    let mut program = parse(&tokenize(source).unwrap()).unwrap();
    let StmtKind::FunctionDecl { body: first, .. } = &program.first().unwrap().kind else {
        panic!("first function declaration");
    };
    let first_alias_span = first[1].span;
    let StmtKind::FunctionDecl { body: second, .. } = &mut program.last_mut().unwrap().kind else {
        panic!("second function declaration");
    };
    second[1].span = first_alias_span;

    let result = types::check(&program).expect("scope-distinct alias sites must type-check");
    let mut scopes = result
        .ref_alias_group_decisions
        .decisions.keys()
        .map(|(scope, _, _, _)| scope.as_str())
        .collect::<Vec<_>>();
    scopes.sort_unstable();
    assert_eq!(scopes, ["scope_a", "scope_b"]);
    assert!(
        result
            .ref_alias_group_decisions
            .decisions.values()
            .all(|decision| *decision == types::RefAliasGroupDecision::Publish)
    );
}

/// Two plain-local alias nodes with one decision key are rejected, not lowered as a re-bind.
#[test]
fn test_reference_alias_publication_rejects_an_ambiguous_decision_key() {
    use elephc::parser::ast::StmtKind;

    let source = "<?php function f($flag) { $c = null; $r =& $c; $r =& $c; if ($flag) { $r = 1; } }";
    let mut program = parse(&tokenize(source).unwrap()).unwrap();
    let StmtKind::FunctionDecl { body, .. } = &mut program.first_mut().unwrap().kind else {
        panic!("function declaration");
    };
    body[2].span = body[1].span;
    let error = types::check(&program).expect_err("duplicate alias decision keys must be refused");
    assert!(
        error.message.contains("Cannot publish reference alias $r =& $c")
            && error.message.contains("body scope `f`")
            && error.message.contains("source identity"),
        "unexpected diagnostic: {}",
        error.message
    );
}

/// A bare by-ref call keeps the existing reference-output publication path even in a branch.
/// Scalar runtime behavior is pinned in `codegen::references`; static object publication remains
/// the separately tracked #2954 limitation rather than being reclassified without evidence.
#[test]
fn test_reference_alias_conditional_byref_call_keeps_publication_path() {
    let result = check_source_full(
        "<?php function clobber(mixed &$value): void { $value = 42; } function conditional_call($flag): void { $c = null; $r =& $c; if ($flag) { clobber($r); } }",
    )
    .expect("the existing by-ref output path must remain accepted");
    assert_eq!(result.ref_alias_group_decisions.decisions.len(), 1);
    assert_eq!(
        result.ref_alias_group_decisions.decisions.values().next(),
        Some(&types::RefAliasGroupDecision::Publish)
    );
}

/// Rebinding creates independent planning generations. A parameter in the old generation keeps
/// that generation Legacy without contaminating the new frame-owned cell, including when the
/// new cell has a conditional write.
#[test]
fn test_reference_alias_rebinding_generations_are_independent() {
    let result = check_source_full(
        "<?php function f($p) { $c = null; $r =& $p; $r =& $c; $r = 1; }",
    )
    .expect("straight-line rebinding must type-check");
    assert_eq!(result.ref_alias_group_decisions.decisions.len(), 2);
    let decision_for = |source: &str| {
        result
            .ref_alias_group_decisions
            .decisions.iter()
            .find(|((_, _, target, candidate), _)| target == "r" && candidate == source)
            .map(|(_, decision)| *decision)
    };
    assert_eq!(decision_for("p"), Some(types::RefAliasGroupDecision::Legacy));
    assert_eq!(decision_for("c"), Some(types::RefAliasGroupDecision::Publish));
    assert!(result.ref_alias_mixed_storage_store_sites.is_empty());

    let conditional = check_source_full(
        "<?php function f($p, $flag) { $c = null; $r =& $p; $r =& $c; if ($flag) { $r = 1; } }",
    )
    .expect("independent conditional generations must type-check");
    assert_eq!(conditional.ref_alias_group_decisions.decisions.len(), 2);
    let conditional_decision_for = |source: &str| {
        conditional
            .ref_alias_group_decisions
            .decisions.iter()
            .find(|((_, _, target, candidate), _)| target == "r" && candidate == source)
            .map(|(_, decision)| *decision)
    };
    assert_eq!(
        conditional_decision_for("p"),
        Some(types::RefAliasGroupDecision::Legacy)
    );
    assert_eq!(
        conditional_decision_for("c"),
        Some(types::RefAliasGroupDecision::PublishConditional)
    );
    assert_eq!(conditional.ref_alias_mixed_storage_store_sites.len(), 2);
    let names: HashSet<_> = conditional
        .ref_alias_mixed_storage_store_sites
        .iter()
        .map(|(_, _, name)| name.as_str())
        .collect();
    assert_eq!(names, HashSet::from(["c", "r"]));
}

/// Generic clones preserve the template spans but own independent scoped derived-store keys.
#[test]
fn test_reference_alias_generic_conditional_stores_are_scoped() {
    let result = check_source_full(
        r#"<?php
function f<T>(T $value, bool $flag): void {
    $c = null;
    $r =& $c;
    if ($flag) { $r = 1; }
    var_dump($c, $r);
}
f(1, true);
f("s", false);
"#,
    )
    .expect("generic conditional alias instantiations must type-check");
    let decisions: Vec<_> = result.ref_alias_group_decisions.decisions.iter().collect();
    assert_eq!(decisions.len(), 2, "{decisions:?}");
    let first_key = decisions[0].0;
    let first_span = first_key.1;
    let first_scope = &first_key.0;
    assert!(decisions.iter().all(|((_, span, target, source), decision)| {
        *span == first_span
            && target == "r"
            && source == "c"
            && **decision == types::RefAliasGroupDecision::PublishConditional
    }));
    assert_ne!(first_scope, &decisions[1].0.0);
    assert_eq!(result.ref_alias_mixed_storage_store_sites.len(), 4);
    for (key, _) in &decisions {
        let scope = &key.0;
        let stores: Vec<_> = result
            .ref_alias_mixed_storage_store_sites
            .iter()
            .filter(|(candidate, _, _)| candidate == scope)
            .collect();
        assert_eq!(stores.len(), 2, "scope {scope}: {stores:?}");
        let names: HashSet<_> = stores.iter().map(|(_, _, name)| name.as_str()).collect();
        assert_eq!(names, HashSet::from(["c", "r"]));
        for (_, span, name) in stores {
            assert!(span.identifies_a_node());
            assert!(
                !result
                    .mixed_storage_store_sites
                    .get(span)
                    .is_some_and(|ordinary| ordinary.contains(name)),
                "derived store leaked into the span-only map: {scope} {span:?} {name}"
            );
        }
    }
}

/// Two ordinary stores with one scoped derived key are refused even though the set itself
/// deduplicates the key; the ambiguity tally must still see both AST nodes.
#[test]
fn test_reference_alias_derived_store_rejects_duplicate_within_one_scope() {
    use elephc::parser::ast::StmtKind;

    let source = "<?php function f($flag) { $c = null; $r =& $c; if ($flag) { $r = 1; } else { $r = \"s\"; } }";
    let mut program = parse(&tokenize(source).unwrap()).unwrap();
    let StmtKind::FunctionDecl { body, .. } = &mut program.first_mut().unwrap().kind else {
        panic!("function declaration");
    };
    let StmtKind::If { then_body, else_body, .. } = &mut body[2].kind else {
        panic!("conditional writes");
    };
    let span = then_body[0].span;
    else_body.as_mut().unwrap()[0].span = span;
    let error = types::check(&program).expect_err("duplicate derived stores must be refused");
    assert!(
        error.message.contains("Cannot box $r")
            && error.message.contains("body scope `f`")
            && error.message.contains("source identity"),
        "unexpected diagnostic: {}",
        error.message
    );
}

/// An incompatible store through a name rebound onto a concretely typed cell is refused at
/// compile time instead of reaching lowering: the rebound name keeps the new cell type after
/// the rebind, so the ordinary merge rejects the retype exactly like the straight-line path
/// (#2700 review; before the position-aware absorption this compiled and segfaulted writing a
/// boxed payload into the raw cell).
#[test]
fn test_reference_alias_rebind_onto_typed_cell_refuses_incompatible_store() {
    let error = check_source_full(
        "<?php function f(int $p, $flag) { $c = null; $r =& $c; if ($flag) { $r = 1; } else { $r = \"s\"; } $r =& $p; $r = \"hello\"; var_dump($p, $c); }",
    )
    .expect_err("an incompatible post-rebind store into a typed cell must be refused");
    assert!(
        error.message.contains("cannot reassign $r from int to string"),
        "unexpected diagnostic: {}",
        error.message
    );
}
