//! Purpose:
//! Pins that the metadata-aware optimizer keeps a guarded call to a pure callee observable,
//! and a typed `int` local store that can overflow inside its `try`.
//!
//! Called from:
//! - The optimizer DCE unit tests.
//!
//! Key details:
//! - The optimizer is driven the way an embedder would, with no guard sites installed by
//!   hand: `PostTypecheckOptimizer::new_with_type_metadata` takes them from the check result.
//! - The same sites mark arithmetic stored into a declared `int` local, which throws on overflow.

use super::*;

/// A `mixed` null bound to a pure callee's `string` parameter throws `TypeError` at run time, so
/// neither the call nor its `catch (TypeError)` may be removed.
#[test]
fn test_metadata_optimizer_keeps_guarded_pure_call_and_its_catch() {
    let source = r#"<?php
function box(mixed $v): mixed { return $v; }
function pure(string $s): void {}
$null = box(null);
try { pure($null); } catch (TypeError $e) { echo 'caught'; }
"#;
    let tokens = crate::lexer::tokenize(source).unwrap();
    let program = crate::parser::parse(&tokens).unwrap();
    let checked = crate::types::check(&program).unwrap();
    assert!(!checked.scalar_guard_arg_sites.is_empty(), "the checker records the guarded argument");
    let keeps_catch = |sites: &std::collections::HashSet<crate::span::Span>| {
        let optimizer = PostTypecheckOptimizer::new_with_type_metadata(
            &program, &checked.functions, &checked.classes, &checked.interfaces, sites,
        );
        let result = optimizer.eliminate_dead_code(
            program.clone(), checked.local_binding_decision_spans(), checked.branch_boxed_store_sites.clone(),
            checked.nullable_property_read_sites.clone(),
        );
        result.iter().any(|stmt| matches!(&stmt.kind,
            StmtKind::Try { catches, .. } if catches.iter().any(|catch|
                catch.exception_types.iter().any(|name| name == "TypeError"))))
    };
    assert!(keeps_catch(&checked.scalar_guard_arg_sites));
    // Without the sites the call is pure and its handler unreachable: this is what a driver that
    // forgot to install them by hand used to get.
    assert!(!keeps_catch(&Default::default()));
}

/// `new self($v)`, `new parent($v)` and `new static($v)` bind a `mixed` null to the selected
/// constructor's `string` parameter through the same runtime check, so the optimizer keeps their
/// `catch (TypeError)` even when the constructor body cannot throw (`new self` lost it: the
/// guarded-argument lookup ignored scoped construction).
#[test]
fn test_metadata_optimizer_keeps_the_catch_of_a_guarded_scoped_construction() {
    for (label, body) in [
        ("self", "try { new self($v); } catch (TypeError $e) { echo 'caught'; }"),
        ("parent", "try { new parent($v); } catch (TypeError $e) { echo 'caught'; }"),
        ("static", "try { new static($v); } catch (TypeError $e) { echo 'caught'; }"),
    ] {
        let source = format!(
            "<?php\nclass P {{ public function __construct(string $s) {{}} }}\n\
             class A extends P {{ public function __construct(string $s) {{}}\n\
             public static function m(mixed $v): void {{ {body} }} }}\nA::m(null);\n"
        );
        let tokens = crate::lexer::tokenize(&source).unwrap();
        let program = crate::parser::parse(&tokens).unwrap();
        let checked = crate::types::check(&program).unwrap();
        assert!(!checked.scalar_guard_arg_sites.is_empty(), "{label}: the checker records the guarded argument");
        let optimizer = PostTypecheckOptimizer::new_with_type_metadata(
            &program, &checked.functions, &checked.classes, &checked.interfaces, &checked.scalar_guard_arg_sites,
        );
        let result = optimizer.eliminate_dead_code(
            program.clone(), checked.local_binding_decision_spans(), checked.branch_boxed_store_sites.clone(),
            checked.nullable_property_read_sites.clone(),
        );
        assert!(format!("{result:?}").contains("\"TypeError\""), "{label}: the catch (TypeError) was removed");
    }
}

/// Arithmetic stored into a declared `int` local throws `TypeError` on overflow, so pruning
/// keeps the store inside its `try` instead of hoisting it as a prefix that cannot throw, and
/// dead-code elimination keeps the `catch (TypeError)`. Covers a reassignment, a compound
/// assignment and a declaration.
#[test]
fn test_metadata_optimizer_keeps_typed_int_local_overflow_inside_its_try() {
    let guarded_tries = |source: &str, with_sites: bool| {
        let tokens = crate::lexer::tokenize(source).unwrap();
        let program = crate::parser::parse(&tokens).unwrap();
        let checked = crate::types::check(&program).unwrap();
        let none = std::collections::HashSet::new();
        let sites = if with_sites { &checked.scalar_guard_arg_sites } else { &none };
        let optimizer = PostTypecheckOptimizer::new_with_type_metadata(
            &program, &checked.functions, &checked.classes, &checked.interfaces, sites,
        );
        let pruned = optimizer.prune(program.clone(), checked.local_binding_decision_spans());
        let result = optimizer.eliminate_dead_code(
            pruned, checked.local_binding_decision_spans(), checked.branch_boxed_store_sites.clone(),
            checked.nullable_property_read_sites.clone(),
        );
        let tries = result.iter().filter(|stmt| matches!(&stmt.kind,
            StmtKind::Try { try_body, catches, .. } if !try_body.is_empty()
                && catches.iter().any(|catch| catch.exception_types.iter().any(|name| name == "TypeError"))))
            .count();
        (checked.scalar_guard_arg_sites.len(), tries)
    };
    let source = r#"<?php
int $value = 0;
try { $value = PHP_INT_MAX + $argc; } catch (TypeError $e) { echo 'reassigned'; }
try { $value += $argc; } catch (TypeError $e) { echo 'compound'; }
try { int $other = PHP_INT_MAX * $argc; } catch (TypeError $e) { echo 'declared'; }
echo $value;
"#;
    assert_eq!(guarded_tries(source, true), (3, 3), "the checker records each stored value");
    // Without the sites a store looks unable to throw: it is hoisted and its handler dropped.
    // Its operands are a literal and a cast, which no `+`/`*` array operand rule can reach.
    let scalar_operands = r#"<?php
int $value = 0;
try { $value = 9223372036854775807 + (int) $argc; } catch (TypeError $e) { echo 'reassigned'; }
try { int $other = 9223372036854775807 * (int) $argc; } catch (TypeError $e) { echo 'declared'; }
echo $value;
"#;
    assert_eq!(guarded_tries(scalar_operands, true), (2, 2));
    assert_eq!(guarded_tries(scalar_operands, false), (2, 0));
}

/// A pure builtin's checked argument can throw `TypeError`, so an unused call and its `catch`
/// survive; a statically well-typed argument records nothing and both still go away.
#[test]
fn test_metadata_optimizer_keeps_a_refusable_builtin_call_and_its_catch() {
    for (argument, kept) in [("box([])", true), ("65", false)] {
        let source = format!(
            "<?php\nfunction box(mixed $v): mixed {{ return $v; }}\n\
             try {{ chr({argument}); }} catch (TypeError $e) {{ echo 'caught'; }}\n",
        );
        let tokens = crate::lexer::tokenize(&source).unwrap();
        let program = crate::parser::parse(&tokens).unwrap();
        let checked = crate::types::check(&program).unwrap();
        assert_eq!(!checked.scalar_guard_arg_sites.is_empty(), kept, "{argument}");
        let optimizer = PostTypecheckOptimizer::new_with_type_metadata(
            &program, &checked.functions, &checked.classes, &checked.interfaces,
            &checked.scalar_guard_arg_sites,
        );
        let result = optimizer.eliminate_dead_code(
            program.clone(), checked.local_binding_decision_spans(), checked.branch_boxed_store_sites.clone(),
            checked.nullable_property_read_sites.clone(),
        );
        let has_try = result.iter().any(|stmt| matches!(&stmt.kind, StmtKind::Try { .. }));
        assert_eq!(has_try, kept, "{argument}");
    }
}
