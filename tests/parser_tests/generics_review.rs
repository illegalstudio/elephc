//! Purpose:
//! Preserves the null-only property annotation introduced by the review fixes.
//!
//! Called from:
//! - The parser integration test harness.
//!
//! Key details:
//! - Null and void share the runtime sentinel, but their declaration rules differ.

use super::{parse, tokenize, StmtKind};
use elephc::parser::ast::TypeExpr;

/// The parser retains null's spelling for both ordinary and promoted properties.
#[test]
fn test_generics_review_null_property_retains_its_declaration() {
    for source in [
        "<?php class C { public null $v; }",
        "<?php class C { public function __construct(public null $v) {} }",
    ] {
        let tokens = tokenize(source).expect("lex null property");
        let program = parse(&tokens).expect("parse null property");
        let StmtKind::ClassDecl { properties, .. } = &program[0].kind else {
            panic!("expected class");
        };
        assert!(matches!(properties[0].type_expr.as_ref(), Some(TypeExpr::Named(name)) if name.as_str() == "null"));
    }
}

/// A `<` or `<>` after `new Name` without parentheses is a comparison unless a whole type
/// argument list follows.
#[test]
fn test_parenthesis_free_new_followed_by_a_comparison_is_not_generic() {
    for source in [
        "<?php $r = new S < $x;",
        "<?php $r = new S < 5;",
        "<?php $r = new S < CONST_A;",
        "<?php $r = new S < strlen('x');",
        "<?php $r = new S <> $x;",
    ] {
        let _ = super::parse_source(source);
    }
    let _ = super::parse_source("<?php $r = new Box<int>(); $s = new Box<int>;");
    assert!(super::parse_fails("<?php $r = new Box<>(1);"));
}
