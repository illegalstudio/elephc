//! Purpose:
//! Integration or regression tests for parser AST coverage of class declarations, including class decl, new object, and class decl with extends.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP snippets are parsed and assertions inspect AST shape, precedence, or expected parse failures.

use super::*;

/// Verifies that `<?php class Point { public $x; private $y = 1; ... }` parses to a `ClassDecl`
/// with two properties (public and private), two methods (one static), and no extends/implements.
#[test]
fn test_parse_class_decl() {
    let stmts = parse_source("<?php class Point { public $x; private $y = 1; public function get() { return $this->x; } public static function origin() { return new Point(); } }");
    match &stmts[0].kind {
        StmtKind::ClassDecl {
            name,
            extends,
            implements,
            is_abstract,
            trait_uses,
            properties,
            methods,
            ..
        } => {
            assert_eq!(name, "Point");
            assert_eq!(extends, &None);
            assert!(implements.is_empty());
            assert!(!is_abstract);
            assert!(trait_uses.is_empty());
            assert_eq!(properties.len(), 2);
            assert_eq!(properties[0].name, "x");
            assert_eq!(properties[0].visibility, Visibility::Public);
            assert_eq!(properties[1].name, "y");
            assert_eq!(properties[1].visibility, Visibility::Private);
            assert!(properties[1].default.is_some());
            assert_eq!(methods.len(), 2);
            assert_eq!(methods[0].name, "get");
            assert!(!methods[0].is_static);
            assert_eq!(methods[1].name, "origin");
            assert!(methods[1].is_static);
        }
        _ => panic!("Expected ClassDecl"),
    }
}

/// Verifies PHP 8.3 class-constant types are retained in the parsed AST while
/// a semi-reserved constant name followed by `=` remains untyped.
#[test]
fn test_parse_typed_class_constant_metadata() {
    let statements = parse_source(
        "<?php class Limits { public const int|string VALUE = 1; const string = 'name'; }",
    );
    let StmtKind::ClassDecl { constants, .. } = &statements[0].kind else {
        panic!("Expected ClassDecl");
    };
    assert_eq!(constants.len(), 2);
    assert_eq!(
        constants[0].type_expr,
        Some(TypeExpr::Union(vec![TypeExpr::Int, TypeExpr::Str]))
    );
    assert_eq!(constants[0].name, "VALUE");
    assert_eq!(constants[1].type_expr, None);
    assert_eq!(constants[1].name, "string");
}

/// Verifies keyword-named class constants and methods retain exact declaration spelling.
#[test]
fn test_parse_keyword_named_members_preserve_spelling() {
    let statements = parse_source(
        "<?php class Keywords { const Match = 1; const MATCH = 2; public function Default() {} }",
    );
    let StmtKind::ClassDecl {
        constants, methods, ..
    } = &statements[0].kind
    else {
        panic!("Expected ClassDecl");
    };
    assert_eq!(constants[0].name, "Match");
    assert_eq!(constants[1].name, "MATCH");
    assert_eq!(methods[0].name, "Default");
}

/// Verifies that `clone`, a PHP operator keyword, is still accepted as a method name.
#[test]
fn test_parse_clone_named_method() {
    let stmts =
        parse_source("<?php class Image { public function clone(): Image { return $this; } }");
    match &stmts[0].kind {
        StmtKind::ClassDecl { methods, .. } => {
            assert_eq!(methods.len(), 1);
            assert_eq!(methods[0].name, "clone");
        }
        _ => panic!("Expected ClassDecl"),
    }
}

/// Verifies that `<?php $p = new Point(1, 2);` parses `new` expression with constructor args
/// into `StmtKind::Assign` wrapping `ExprKind::NewObject` with class name and argument list.
#[test]
fn test_parse_new_object() {
    let stmts = parse_source("<?php $p = new Point(1, 2);");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewObject { class_name, args } => {
                assert_eq!(class_name, "Point");
                assert_eq!(args.len(), 2);
            }
            _ => panic!("Expected NewObject"),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `<?php $p = new Point;` parses `new` without constructor parentheses
/// into `ExprKind::NewObject` with empty args, matching PHP's optional-parens rule.
#[test]
fn test_parse_new_object_no_parens() {
    let stmts = parse_source("<?php $p = new Point;");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewObject { class_name, args } => {
                assert_eq!(class_name, "Point");
                assert!(args.is_empty());
            }
            _ => panic!("Expected NewObject"),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `<?php $o = new $cls(1, 2);` parses dynamic instantiation into
/// `ExprKind::NewDynamic` whose `name_expr` is the class-name variable, with the
/// constructor argument list captured.
#[test]
fn test_parse_new_dynamic_object() {
    let stmts = parse_source("<?php $o = new $cls(1, 2);");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                assert_eq!(name_expr.kind, ExprKind::Variable("cls".to_string()));
                assert_eq!(args.len(), 2);
            }
            _ => panic!("Expected NewDynamic"),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `<?php new Point(1, 2);` parses as an expression statement.
#[test]
fn test_parse_new_object_expression_statement() {
    let stmts = parse_source("<?php new Point(1, 2);");
    match &stmts[0].kind {
        StmtKind::ExprStmt(expr) => match &expr.kind {
            ExprKind::NewObject { class_name, args } => {
                assert_eq!(class_name, "Point");
                assert_eq!(args.len(), 2);
            }
            other => panic!("Expected NewObject, got {:?}", other),
        },
        other => panic!("Expected ExprStmt, got {:?}", other),
    }
}

/// Verifies that `<?php new $className();` parses as a dynamic-new expression statement.
#[test]
fn test_parse_new_dynamic_expression_statement() {
    let stmts = parse_source("<?php new $className();");
    match &stmts[0].kind {
        StmtKind::ExprStmt(expr) => match &expr.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                assert!(matches!(&name_expr.kind, ExprKind::Variable(name) if name == "className"));
                assert!(args.is_empty());
            }
            other => panic!("Expected NewDynamic, got {:?}", other),
        },
        other => panic!("Expected ExprStmt, got {:?}", other),
    }
}

/// Verifies that `new $this->className($arg)` parses the property-access chain as the
/// dynamic class-name expression, with the constructor argument captured separately.
#[test]
fn test_parse_new_dynamic_this_property_chain() {
    let stmts = parse_source("<?php $o = new $this->className($arg);");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                match &name_expr.kind {
                    ExprKind::PropertyAccess { object, property } => {
                        assert_eq!(property, "className");
                        assert!(matches!(&object.kind, ExprKind::This));
                    }
                    other => panic!("Expected PropertyAccess class name, got {:?}", other),
                }
                assert_eq!(args.len(), 1);
            }
            other => panic!("Expected NewDynamic, got {:?}", other),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `new $classes[0]` parses the array-access chain as the dynamic
/// class-name expression with no constructor arguments.
#[test]
fn test_parse_new_dynamic_array_access() {
    let stmts = parse_source("<?php $o = new $classes[0];");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                match &name_expr.kind {
                    ExprKind::ArrayAccess { array, index } => {
                        assert!(matches!(&array.kind, ExprKind::Variable(name) if name == "classes"));
                        assert!(matches!(&index.kind, ExprKind::IntLiteral(0)));
                    }
                    other => panic!("Expected ArrayAccess class name, got {:?}", other),
                }
                assert!(args.is_empty());
            }
            other => panic!("Expected NewDynamic, got {:?}", other),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies the box-project case: `new $this->constraintMap[$constraintName]($this)`
/// parses the full property+array chain as the class-name expression and `($this)`
/// as the constructor arguments.
#[test]
fn test_parse_new_dynamic_this_property_array_chain() {
    let stmts = parse_source("<?php $o = new $this->constraintMap[$constraintName]($this);");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                match &name_expr.kind {
                    ExprKind::ArrayAccess { array, index } => {
                        assert!(matches!(&index.kind, ExprKind::Variable(name) if name == "constraintName"));
                        match &array.kind {
                            ExprKind::PropertyAccess { object, property } => {
                                assert_eq!(property, "constraintMap");
                                assert!(matches!(&object.kind, ExprKind::This));
                            }
                            other => panic!("Expected PropertyAccess, got {:?}", other),
                        }
                    }
                    other => panic!("Expected ArrayAccess class name, got {:?}", other),
                }
                assert_eq!(args.len(), 1);
                assert!(matches!(&args[0].kind, ExprKind::This));
            }
            other => panic!("Expected NewDynamic, got {:?}", other),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `new $var->prop[0]($arg)` parses a chained property+array class-name
/// expression rooted at a plain variable.
#[test]
fn test_parse_new_dynamic_variable_property_array_chain() {
    let stmts = parse_source("<?php $o = new $factory->map[0]($arg);");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                match &name_expr.kind {
                    ExprKind::ArrayAccess { array, .. } => {
                        match &array.kind {
                            ExprKind::PropertyAccess { object, property } => {
                                assert_eq!(property, "map");
                                assert!(matches!(&object.kind, ExprKind::Variable(name) if name == "factory"));
                            }
                            other => panic!("Expected PropertyAccess, got {:?}", other),
                        }
                    }
                    other => panic!("Expected ArrayAccess class name, got {:?}", other),
                }
                assert_eq!(args.len(), 1);
            }
            other => panic!("Expected NewDynamic, got {:?}", other),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `new ($factory->className)($arg)` parses the parenthesized expression
/// as the dynamic class name.
#[test]
fn test_parse_new_dynamic_parenthesized_expr() {
    let stmts = parse_source("<?php $o = new ($factory->className)($arg);");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                match &name_expr.kind {
                    ExprKind::PropertyAccess { object, property } => {
                        assert_eq!(property, "className");
                        assert!(matches!(&object.kind, ExprKind::Variable(name) if name == "factory"));
                    }
                    other => panic!("Expected PropertyAccess class name, got {:?}", other),
                }
                assert_eq!(args.len(), 1);
            }
            other => panic!("Expected NewDynamic, got {:?}", other),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `new self::$className($arg)` parses the static-property access through
/// the scoped receiver as the dynamic class-name expression.
#[test]
fn test_parse_new_dynamic_scoped_static_property() {
    let stmts = parse_source("<?php $o = new self::$className($arg);");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                match &name_expr.kind {
                    ExprKind::StaticPropertyAccess { receiver, property } => {
                        assert_eq!(property, "className");
                        assert!(matches!(receiver, StaticReceiver::Self_));
                    }
                    other => panic!("Expected StaticPropertyAccess class name, got {:?}", other),
                }
                assert_eq!(args.len(), 1);
            }
            other => panic!("Expected NewDynamic, got {:?}", other),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `new Foo::$className($arg)` parses the static-property access through
/// a named class as the dynamic class-name expression.
#[test]
fn test_parse_new_dynamic_named_static_property() {
    let stmts = parse_source("<?php $o = new Foo::$className($arg);");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewDynamic { name_expr, args } => {
                match &name_expr.kind {
                    ExprKind::StaticPropertyAccess { receiver, property } => {
                        assert_eq!(property, "className");
                        assert!(matches!(receiver, StaticReceiver::Named(_)));
                    }
                    other => panic!("Expected StaticPropertyAccess class name, got {:?}", other),
                }
                assert_eq!(args.len(), 1);
            }
            other => panic!("Expected NewDynamic, got {:?}", other),
        },
        _ => panic!("Expected Assign"),
    }
}

/// Verifies that `<?php class Child extends Base { ... }` parses to `ClassDecl` with the
/// extends name set and the subclass body (method count, name) correctly captured.
#[test]
fn test_parse_class_decl_with_extends() {
    let stmts =
        parse_source("<?php class Child extends Base { public function run() { return 1; } }");
    match &stmts[0].kind {
        StmtKind::ClassDecl {
            name,
            extends,
            methods,
            ..
        } => {
            assert_eq!(name, "Child");
            assert_eq!(extends.as_deref(), Some("Base"));
            assert_eq!(methods.len(), 1);
            assert_eq!(methods[0].name, "run");
        }
        _ => panic!("Expected ClassDecl"),
    }
}

/// Verifies that class methods preserve `&...$items` as by-reference variadic metadata.
#[test]
fn test_parse_method_by_ref_variadic_param() {
    let stmts = parse_source("<?php class Box { public function collect(&...$items) {} }");
    match &stmts[0].kind {
        StmtKind::ClassDecl { methods, .. } => {
            assert_eq!(methods.len(), 1);
            assert_eq!(methods[0].name, "collect");
            assert_eq!(methods[0].variadic.as_deref(), Some("items"));
            assert!(methods[0].variadic_by_ref);
        }
        _ => panic!("Expected ClassDecl"),
    }
}

/// Verifies that `<?php interface Named extends Renderable, Jsonable { public function name(); }`
/// parses to `InterfaceDecl` with multiple extends names, one abstract method (no body),
/// and confirms `is_abstract` and `has_body` flags are set correctly.
#[test]
fn test_parse_interface_decl() {
    let stmts = parse_source(
        "<?php interface Named extends Renderable, Jsonable { public function name(); }",
    );
    match &stmts[0].kind {
        StmtKind::InterfaceDecl {
            name,
            extends,
            methods,
            ..
        } => {
            assert_eq!(name, "Named");
            assert_eq!(
                extends,
                &vec!["Renderable".to_string(), "Jsonable".to_string()]
            );
            assert_eq!(methods.len(), 1);
            assert_eq!(methods[0].name, "name");
            assert!(methods[0].is_abstract);
            assert!(!methods[0].has_body);
            assert!(methods[0].body.is_empty());
        }
        _ => panic!("Expected InterfaceDecl"),
    }
}

/// Verifies that `<?php interface HasName { public string $name { get; set; } }` parses an
/// interface property with explicit getter/setter hooks into `InterfaceDecl` with the hooks
/// flags set on the property entry.
#[test]
fn test_parse_interface_property_hooks() {
    let stmts = parse_source(
        "<?php interface HasName { public string $name { get; set; } }",
    );
    match &stmts[0].kind {
        StmtKind::InterfaceDecl {
            name,
            properties,
            ..
        } => {
            assert_eq!(name, "HasName");
            assert_eq!(properties.len(), 1);
            assert_eq!(properties[0].name, "name");
            assert!(properties[0].is_abstract);
            assert!(properties[0].hooks.get);
            assert!(properties[0].hooks.set);
        }
        other => panic!("Expected InterfaceDecl, got {:?}", other),
    }
}

/// Verifies that `<?php echo new self();` parses `new self` into `ExprKind::NewScopedObject`
/// with `StaticReceiver::Self_` and no constructor arguments.
#[test]
fn test_parse_new_self() {
    let stmts = parse_source("<?php echo new self();");
    match echoed_expr(&stmts) {
        ExprKind::NewScopedObject {
            receiver: StaticReceiver::Self_,
            args,
        } => assert!(args.is_empty()),
        other => panic!("expected NewScopedObject Self_, got {:?}", other),
    }
}

/// Verifies that `<?php echo new self;` parses `new self` without parentheses into
/// `ExprKind::NewScopedObject` with `StaticReceiver::Self_` and empty args.
#[test]
fn test_parse_new_self_no_parens() {
    let stmts = parse_source("<?php echo new self;");
    match echoed_expr(&stmts) {
        ExprKind::NewScopedObject {
            receiver: StaticReceiver::Self_,
            args,
        } => assert!(args.is_empty()),
        other => panic!("expected NewScopedObject Self_, got {:?}", other),
    }
}

/// Verifies that `<?php echo new static();` parses `new static` into `ExprKind::NewScopedObject`
/// with `StaticReceiver::Static` and no constructor arguments.
#[test]
fn test_parse_new_static() {
    let stmts = parse_source("<?php echo new static();");
    match echoed_expr(&stmts) {
        ExprKind::NewScopedObject {
            receiver: StaticReceiver::Static,
            args,
        } => assert!(args.is_empty()),
        other => panic!("expected NewScopedObject Static, got {:?}", other),
    }
}

/// Verifies that `<?php echo new static;` parses `new static` without parentheses into
/// `ExprKind::NewScopedObject` with `StaticReceiver::Static` and empty args.
#[test]
fn test_parse_new_static_no_parens() {
    let stmts = parse_source("<?php echo new static;");
    match echoed_expr(&stmts) {
        ExprKind::NewScopedObject {
            receiver: StaticReceiver::Static,
            args,
        } => assert!(args.is_empty()),
        other => panic!("expected NewScopedObject Static, got {:?}", other),
    }
}

/// Verifies that `<?php echo new parent(1, 2);` parses `new parent` with positional args into
/// `ExprKind::NewScopedObject` with `StaticReceiver::Parent` and two constructor arguments.
#[test]
fn test_parse_new_parent_with_args() {
    let stmts = parse_source("<?php echo new parent(1, 2);");
    match echoed_expr(&stmts) {
        ExprKind::NewScopedObject {
            receiver: StaticReceiver::Parent,
            args,
        } => assert_eq!(args.len(), 2),
        other => panic!("expected NewScopedObject Parent, got {:?}", other),
    }
}

/// Verifies that `<?php echo new parent;` parses `new parent` without parentheses into
/// `ExprKind::NewScopedObject` with `StaticReceiver::Parent` and empty args.
#[test]
fn test_parse_new_parent_no_parens() {
    let stmts = parse_source("<?php echo new parent;");
    match echoed_expr(&stmts) {
        ExprKind::NewScopedObject {
            receiver: StaticReceiver::Parent,
            args,
        } => assert!(args.is_empty()),
        other => panic!("expected NewScopedObject Parent, got {:?}", other),
    }
}

/// Verifies that `<?php echo new $cls;` parses `new $cls` without parentheses into
/// `ExprKind::NewDynamic` with empty args.
#[test]
fn test_parse_new_dynamic_no_parens() {
    let stmts = parse_source("<?php echo new $cls;");
    match echoed_expr(&stmts) {
        ExprKind::NewDynamic { args, .. } => assert!(args.is_empty()),
        other => panic!("expected NewDynamic, got {:?}", other),
    }
}

// --- Static closures ---

/// Verifies that `self`, `static`, and `parent` parse as named type expressions in method
/// return position, kept symbolic for the checker to resolve to the enclosing class later.
#[test]
fn test_parse_relative_class_return_types() {
    let stmts = parse_source(
        "<?php class C { public function a(): self {} public static function b(): static {} public function c(): parent {} }",
    );
    match &stmts[0].kind {
        StmtKind::ClassDecl { methods, .. } => {
            assert_eq!(
                methods[0].return_type,
                Some(TypeExpr::Named(Name::unqualified("self")))
            );
            assert_eq!(
                methods[1].return_type,
                Some(TypeExpr::Named(Name::unqualified("static")))
            );
            assert_eq!(
                methods[2].return_type,
                Some(TypeExpr::Named(Name::unqualified("parent")))
            );
        }
        _ => panic!("Expected ClassDecl"),
    }
}

/// Verifies that `self` parses in parameter and (nullable) property type positions.
#[test]
fn test_parse_relative_class_param_and_property_types() {
    let stmts = parse_source(
        "<?php class C { public ?self $next = null; public function link(self $other): void {} }",
    );
    match &stmts[0].kind {
        StmtKind::ClassDecl {
            properties,
            methods,
            ..
        } => {
            assert_eq!(
                properties[0].type_expr,
                Some(TypeExpr::Nullable(Box::new(TypeExpr::Named(
                    Name::unqualified("self")
                ))))
            );
            assert_eq!(
                methods[0].params[0].1,
                Some(TypeExpr::Named(Name::unqualified("self")))
            );
        }
        _ => panic!("Expected ClassDecl"),
    }
}

/// Verifies that `new class { ... }` is rewritten to `new <synthetic>()` and that the class body
/// is hoisted to the program as a synthetic `ClassDecl` whose name marks it as anonymous.
#[test]
fn test_parse_anonymous_class_hoists_declaration() {
    let stmts = parse_source(
        "<?php $o = new class { public function v(): string { return \"x\"; } };",
    );
    // The assignment plus the hoisted synthetic class declaration appended to the program.
    assert_eq!(stmts.len(), 2);
    let synthetic_name = match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewObject { class_name, args } => {
                assert!(args.is_empty());
                assert!(
                    class_name.as_str().starts_with("class@anonymous"),
                    "expected anonymous synthetic name, got {}",
                    class_name.as_str()
                );
                class_name.as_str().to_string()
            }
            other => panic!("Expected NewObject, got {:?}", other),
        },
        other => panic!("Expected Assign, got {:?}", other),
    };
    match &stmts[1].kind {
        StmtKind::ClassDecl { name, methods, .. } => {
            assert_eq!(name, &synthetic_name);
            assert_eq!(methods[0].name, "v");
        }
        other => panic!("Expected hoisted ClassDecl, got {:?}", other),
    }
}

/// Verifies that `new class(args) extends P implements I {}` carries constructor args, the parent,
/// and the interface list onto the hoisted declaration.
#[test]
fn test_parse_anonymous_class_with_ctor_extends_implements() {
    let stmts = parse_source(
        "<?php interface I {} class P {} $o = new class(1, 2) extends P implements I { public function __construct(int $a, int $b) {} };",
    );
    // interface, parent class, the assignment, then the hoisted anonymous class.
    let assign = stmts
        .iter()
        .find(|s| matches!(s.kind, StmtKind::Assign { .. }))
        .expect("assignment present");
    match &assign.kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NewObject { args, .. } => assert_eq!(args.len(), 2),
            other => panic!("Expected NewObject, got {:?}", other),
        },
        _ => unreachable!(),
    }
    let anon = stmts
        .iter()
        .filter_map(|s| match &s.kind {
            StmtKind::ClassDecl {
                name,
                extends,
                implements,
                ..
            } if name.starts_with("class@anonymous") => Some((extends, implements)),
            _ => None,
        })
        .next()
        .expect("hoisted anonymous class present");
    assert_eq!(anon.0.as_deref(), Some("P"));
    assert_eq!(anon.1.len(), 1);
}


/// Verifies a comma-separated PROPERTY list produces one `ClassProperty` per name, all sharing
/// the declaration's type and modifiers while keeping independent defaults (issue #684).
///
/// The mixed-default row is the one the codegen fixtures cannot show: `$b` has no initializer
/// between two that do, so a loop that carried the previous declarator's default forward, or that
/// attached the type to only the first name, fails here and nowhere else.
#[test]
fn test_parse_property_declarator_list_shares_modifiers_and_type() {
    let stmts = parse_source(
        "<?php class C { private static ?int $a = 1, $b, $c = 3; }",
    );
    let StmtKind::ClassDecl { properties, .. } = &stmts[0].kind else {
        panic!("Expected ClassDecl");
    };
    assert_eq!(properties.len(), 3);
    for property in properties {
        assert_eq!(property.visibility, Visibility::Private, "{}", property.name);
        assert!(property.is_static, "{}", property.name);
        assert_eq!(
            property.type_expr,
            Some(TypeExpr::Nullable(Box::new(TypeExpr::Int))),
            "{} did not receive the declaration head's exact type",
            property.name
        );
        assert!(!property.readonly, "{}", property.name);
        assert!(!property.by_ref, "{}", property.name);
        assert!(!property.is_promoted, "{}", property.name);
    }
    assert_eq!(properties[0].name, "a");
    assert!(properties[0].default.is_some());
    assert_eq!(properties[1].name, "b");
    assert!(
        properties[1].default.is_none(),
        "an uninitialized declarator must not inherit its neighbour's default"
    );
    assert_eq!(properties[2].name, "c");
    assert!(properties[2].default.is_some());
}

/// Verifies a comma-separated CONSTANT list produces one `ClassConst` per name, sharing the
/// declared type and visibility while each keeps its own value.
#[test]
fn test_parse_class_constant_declarator_list_shares_type_and_visibility() {
    let stmts = parse_source("<?php class C { protected const int A = 1, B = 2; }");
    let StmtKind::ClassDecl { constants, .. } = &stmts[0].kind else {
        panic!("Expected ClassDecl");
    };
    assert_eq!(constants.len(), 2);
    for constant in constants {
        assert_eq!(constant.visibility, Visibility::Protected, "{}", constant.name);
        assert_eq!(
            constant.type_expr,
            Some(TypeExpr::Int),
            "{} did not receive the declaration head's exact type",
            constant.name
        );
        assert!(!constant.is_final, "{}", constant.name);
    }
    assert_eq!(constants[0].name, "A");
    assert_eq!(constants[1].name, "B");
}

/// Verifies the plain `public int $w = 40, $h = 22` list types BOTH names `int`.
///
/// The two lists above carry a nullable type and a `static` modifier, which makes them the
/// interesting parses but also means neither pins the ordinary spelling. A loop that attached
/// the head's type to the first declarator only would leave `$h` untyped here, and the checker
/// would then infer it from the default instead of enforcing the declaration.
#[test]
fn test_parse_property_declarator_list_types_every_plain_member() {
    let stmts = parse_source("<?php class Box { public int $w = 40, $h = 22; }");
    let StmtKind::ClassDecl { properties, .. } = &stmts[0].kind else {
        panic!("Expected ClassDecl");
    };
    assert_eq!(properties.len(), 2);
    for property in properties {
        assert_eq!(property.visibility, Visibility::Public, "{}", property.name);
        assert_eq!(property.type_expr, Some(TypeExpr::Int), "{}", property.name);
        assert!(!property.is_static, "{}", property.name);
        assert!(property.default.is_some(), "{}", property.name);
    }
    assert_eq!(properties[0].name, "w");
    assert_eq!(properties[1].name, "h");
}

/// Verifies an INTERFACE constant list parses the same way as a class one.
///
/// The interface body has its own parser, and it kept a copy of the single-declarator constant
/// rule after the class parser learned the list — so `interface Limits { const MIN = 1, MAX = 10; }`
/// still reported `Expected ';'`. Both now share one helper; this pins that they stay shared.
#[test]
fn test_parse_interface_constant_declarator_list() {
    let stmts = parse_source("<?php interface Limits { const MIN = 1, MAX = 10; }");
    let StmtKind::InterfaceDecl { constants, .. } = &stmts[0].kind else {
        panic!("Expected InterfaceDecl");
    };
    assert_eq!(constants.len(), 2);
    assert_eq!(constants[0].name, "MIN");
    assert_eq!(constants[1].name, "MAX");
}

/// Verifies an ATTRIBUTE on a declaration list reaches every member of it.
///
/// The attributes are parsed once for the member and then cloned per declarator, so a list that
/// dropped them after the first name would still compile and still run — reflection would simply
/// stop seeing them.
#[test]
fn test_parse_declarator_list_attributes_reach_every_member() {
    let stmts = parse_source(
        "<?php class C { #[Marker] public int $a = 1, $b = 2; #[Marker] const X = 1, Y = 2; }",
    );
    let StmtKind::ClassDecl {
        properties,
        constants,
        ..
    } = &stmts[0].kind
    else {
        panic!("Expected ClassDecl");
    };
    assert_eq!(properties.len(), 2);
    assert_eq!(constants.len(), 2);
    for property in properties {
        assert!(
            !property.attributes.is_empty(),
            "property ${} lost its attribute",
            property.name
        );
    }
    for constant in constants {
        assert!(
            !constant.attributes.is_empty(),
            "constant {} lost its attribute",
            constant.name
        );
    }
}

/// Returns `(line, col, end_line, end_col)` for a span, for compact span assertions.
fn span_coordinates(span: elephc::span::Span) -> (u32, u32, u32, u32) {
    (span.line, span.col, span.end_line, span.end_column())
}

/// Verifies each member of a PROPERTY declarator list carries the span of its own declarator
/// (issue #1140).
///
/// Every member used to carry the span of the declaration's first token, so a diagnostic about
/// `$h` pointed at `public`. Each span now runs from the member's name through its initializer,
/// or covers the bare name when it has none; the end column is exclusive.
#[test]
fn test_parse_property_declarator_list_gives_each_member_its_own_span() {
    let stmts = parse_source("<?php class C {\n    public int $w = 40, $h = 22, $d;\n}");
    let StmtKind::ClassDecl { properties, .. } = &stmts[0].kind else {
        panic!("Expected ClassDecl");
    };
    let spans: Vec<_> = properties
        .iter()
        .map(|property| (property.name.as_str(), span_coordinates(property.span)))
        .collect();
    assert_eq!(
        spans,
        vec![
            ("w", (2, 16, 2, 23)),
            ("h", (2, 25, 2, 32)),
            ("d", (2, 34, 2, 36)),
        ]
    );
}

/// Verifies each member of a CONSTANT declarator list carries the span of its own declarator, in
/// a class body and in an interface body alike (issue #1140).
#[test]
fn test_parse_constant_declarator_list_gives_each_member_its_own_span() {
    for source in [
        "<?php class C {\n    const A = 1, BB = 22;\n}",
        "<?php interface C {\n    const A = 1, BB = 22;\n}",
    ] {
        let stmts = parse_source(source);
        let constants = match &stmts[0].kind {
            StmtKind::ClassDecl { constants, .. } | StmtKind::InterfaceDecl { constants, .. } => {
                constants
            }
            other => panic!("Expected a class-like declaration, got {:?}", other),
        };
        let spans: Vec<_> = constants
            .iter()
            .map(|constant| (constant.name.as_str(), span_coordinates(constant.span)))
            .collect();
        assert_eq!(
            spans,
            vec![("A", (2, 11, 2, 16)), ("BB", (2, 18, 2, 25))],
            "{}",
            source
        );
    }
}
