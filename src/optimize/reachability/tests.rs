//! Purpose:
//! Unit tests for declaration usage scanning, graph reachability, AST pruning, and checker reconcile.
//!
//! Called from:
//! - `cargo test --lib optimize::reachability::tests` through Rust's test harness.
//!
//! Key details:
//! - Fixtures parse directly and use the real type checker for metadata reconciliation coverage.

use crate::fast_hash::FastSet as HashSet;

use crate::names::{php_symbol_key, property_hook_get_method, property_hook_set_method};
use crate::parser::ast::{Expr, ExprKind, Program, Stmt, StmtKind};
use crate::span::Span;

use super::usage::scan_program;
use super::{prune_unreachable_declarations, PreludeInventory, PruneOptions};

/// A literal expression-call target contributes one exact edge instead of a global hazard.
#[test]
fn prune_literal_expression_calls_keep_exact_targets() {
    let source = r#"<?php
function retainedTarget(): int { return 1; }
function unusedTarget(): int { return 2; }
echo ("RETAINEDTARGET")();
"#;
    let usage = scan_program(&parse(source));
    assert!(usage.functions.contains(&php_symbol_key("retainedTarget")));
    assert!(!usage.hazards.dynamic_function);
    assert!(!usage.hazards.dynamic_method);
    let (program, _) = prune(source);
    assert!(has_function(&program, "retainedTarget"));
    assert!(!has_function(&program, "unusedTarget"));
}

/// A literal callable array names its method without preserving unrelated declarations.
#[test]
fn prune_literal_array_expression_calls_keep_exact_methods() {
    for call in [
        "echo (['LiteralArrayBox', 'ping'])();",
        "eval('echo ([\"LiteralArrayBox\", \"ping\"])();');",
    ] {
        let source = format!(r#"<?php
function unusedArrayTarget(): int {{ return 2; }}
class LiteralArrayBox {{
    public static function ping(): int {{ return 1; }}
    public static function other(): int {{ return 3; }}
}}
class UnrelatedArrayBox {{ public static function other(): int {{ return 4; }} }}
{call}
"#);
        let usage = scan_program(&parse(&source));
        assert!(!usage.hazards.dynamic_function, "{call}");
        assert!(!usage.hazards.dynamic_method, "{call}");
        assert!(!usage.hazards.dynamic_class, "{call}");
        let (program, _) = prune(&source);
        assert!(has_method(&program, "LiteralArrayBox", "ping"), "{call}");
        // Literal eval keeps a named class's complete interpreter metadata, while
        // an ordinary native callable needs only the exact method edge.
        assert_eq!(has_method(&program, "LiteralArrayBox", "other"), call.starts_with("eval("), "{call}");
        assert!(!has_function(&program, "unusedArrayTarget"), "{call}");
        assert!(!has_class(&program, "UnrelatedArrayBox"), "{call}");
    }
}

/// Runtime expression-call targets retain conservative lookup, including inside literal eval.
#[test]
fn scan_runtime_expression_calls_keep_lookup_hazards() {
    for source in [
        "<?php ($argv[1])();",
        "<?php eval('($argv[1])();');",
    ] {
        let usage = scan_program(&parse(source));
        assert!(usage.hazards.dynamic_function, "{source}");
        assert!(usage.hazards.dynamic_method, "{source}");
    }
}

/// Folded class-name strings keep runtime static-callable targets without rooting unrelated classes.
#[test]
fn prune_keeps_runtime_static_callable_class_after_class_constant_folding() {
    let program = crate::optimize::fold_constants(parse(r#"<?php
class Formatter { public static function join(string $value): string { return $value; } }
class Unrelated { public static function other(): string { return "unused"; } }
function choose_name(string $value): string { return $value; }
$class = choose_name(Formatter::class);
$method = choose_name("join");
echo call_user_func([$class, $method], "value");
"#));
    let mut check = crate::types::check(&program).expect("folded fixture must type check");
    let inventory = PreludeInventory::new();
    let roots = HashSet::default();
    let program = prune_unreachable_declarations(
        program,
        &mut check,
        PruneOptions {
            inventory: &inventory,
            forced_groups: &roots,
            exported_functions: &roots,
            eval_forced: false,
        },
    );
    assert!(has_class(&program, "Formatter"));
    assert!(has_method(&program, "Formatter", "join"));
    assert!(check.classes["Formatter"].static_methods.contains_key("join"));
    assert!(!has_class(&program, "Unrelated"));
    assert!(!check.classes.contains_key("Unrelated"));
}

/// Ordinary Reflection-looking text adds no discovery hazards or unrelated declaration roots.
#[test]
fn prune_ordinary_reflection_strings_keeps_unused_declarations_pruned() {
    for literal in [r#""reflection""#, r#""Reflection failed""#, r#""App\\ReflectionText""#] {
        let source = format!("<?php function unused(): int {{ return 1; }} class Unused {{ public function hidden(): int {{ return 2; }} }} echo {literal};");
        let usage = scan_program(&parse(&source));
        assert!(!usage.hazards.dynamic_function, "{literal}");
        assert!(!usage.hazards.dynamic_method, "{literal}");
        assert!(!usage.hazards.dynamic_class, "{literal}");
        let (program, check) = prune(&source);
        assert!(!has_function(&program, "unused"), "{literal}");
        assert!(!has_class(&program, "Unused"), "{literal}");
        assert!(!check.functions.contains_key("unused"), "{literal}");
        assert!(!check.classes.contains_key("Unused"), "{literal}");
    }
}

/// A folded Reflection-prefixed class name keeps its exact class edge without discovery.
#[test]
fn scan_folded_reflection_class_string_records_only_the_class_edge() {
    let program = crate::optimize::fold_constants(parse("<?php class ReflectionHelper {} echo ReflectionHelper::class;"));
    let usage = scan_program(&program);
    assert!(usage.classes.contains(&php_symbol_key("ReflectionHelper")));
    assert!(!usage.hazards.dynamic_function);
    assert!(!usage.hazards.dynamic_method);
    assert!(!usage.hazards.dynamic_class);
}

/// Parses one PHP fixture without running resolution or optimization passes.
fn parse(source: &str) -> Program {
    let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
    crate::parser::parse(&tokens).expect("fixture must parse")
}

/// Prunes one self-contained fixture using the real checker and no compiler-owned roots.
fn prune(source: &str) -> (Program, crate::types::CheckResult) {
    let program = parse(source);
    let mut check = crate::types::check(&program).expect("fixture must type check");
    let inventory = PreludeInventory::new();
    let roots = HashSet::default();
    let program = prune_unreachable_declarations(
        program,
        &mut check,
        PruneOptions {
            inventory: &inventory,
            forced_groups: &roots,
            exported_functions: &roots,
            eval_forced: false,
        },
    );
    (program, check)
}

/// Prunes one fixture after name resolution and static class-alias collection.
fn prune_resolved(source: &str) -> (Program, crate::types::CheckResult) {
    let program = crate::name_resolver::resolve(parse(source)).expect("fixture must resolve");
    let mut check = crate::types::check(&program).expect("fixture must type check");
    let inventory = PreludeInventory::new();
    let roots = HashSet::default();
    let program = prune_unreachable_declarations(
        program,
        &mut check,
        PruneOptions {
            inventory: &inventory,
            forced_groups: &roots,
            exported_functions: &roots,
            eval_forced: false,
        },
    );
    (program, check)
}

/// Returns whether a top-level function declaration survives.
fn has_function(program: &[crate::parser::ast::Stmt], name: &str) -> bool {
    program.iter().any(|statement| {
        matches!(&statement.kind, StmtKind::FunctionDecl { name: candidate, .. } if php_symbol_key(candidate) == php_symbol_key(name))
    })
}

/// Returns whether a top-level class declaration survives.
fn has_class(program: &[crate::parser::ast::Stmt], name: &str) -> bool {
    program.iter().any(|statement| {
        matches!(&statement.kind, StmtKind::ClassDecl { name: candidate, .. } if php_symbol_key(candidate) == php_symbol_key(name))
    })
}

/// Returns whether one method remains on a top-level class declaration.
fn has_method(program: &[crate::parser::ast::Stmt], class: &str, method: &str) -> bool {
    program.iter().any(|statement| match &statement.kind {
        StmtKind::ClassDecl { name, methods, .. }
            if php_symbol_key(name) == php_symbol_key(class) => methods
                .iter()
                .any(|candidate| php_symbol_key(&candidate.name) == php_symbol_key(method)),
        _ => false,
    })
}

/// Verifies direct function, class, instance-method, and static-method references are recorded.
#[test]
fn scan_records_function_and_method_and_class() {
    let program = parse(
        "<?php $pdo = new PDO('sqlite::memory:'); $pdo->query('select 1'); PDO::getAvailableDrivers(); pdo_drivers();",
    );
    let usage = scan_program(&program);
    assert!(usage.classes.contains(&php_symbol_key("PDO")));
    assert!(usage.methods.contains(&(
        php_symbol_key("PDO"),
        php_symbol_key("query"),
        false
    )));
    assert!(usage.methods.contains(&(
        php_symbol_key("PDO"),
        php_symbol_key("getAvailableDrivers"),
        true
    )));
    assert!(usage.functions.contains(&php_symbol_key("pdo_drivers")));
    assert!(!usage.hazards.dynamic_function);
}

/// Verifies conditional assignments accumulate every statically known receiver class.
#[test]
fn scan_unions_receiver_classes_across_assignments() {
    let usage = scan_program(&parse(
        "<?php class A { public function foo(): string { return 'A'; } } class B { public function foo(): string { return 'B'; } } $x = new A(); if ($argc) { $x = new B(); } $x->foo();",
    ));
    for class in ["A", "B"] {
        assert!(usage.methods.contains(&(
            php_symbol_key(class),
            php_symbol_key("foo"),
            false,
        )));
    }
}

/// Verifies a nullable typed local keeps its declared class and refines nullsafe dispatch.
#[test]
fn scan_uses_typed_local_hint_without_new_expression() {
    let usage = scan_program(&parse(
        "<?php class Box { public function label($value): string { return $value; } } ?Box $box = null; echo $box?->label('ok') ?? 'none';",
    ));
    assert!(usage.classes.contains(&php_symbol_key("Box")));
    assert!(usage.methods.contains(&(
        php_symbol_key("Box"),
        php_symbol_key("label"),
        false,
    )));
}

/// Verifies opaque writes and binding forms turn later receiver dispatch into a wildcard.
#[test]
fn scan_invalidates_receiver_classes_after_opaque_bindings() {
    for source in [
        "<?php class A { public function foo(): int { return 1; } } class B { public function foo(): int { return 2; } } $x = new A(); if ($argc) { $x = $candidate; } else { $x = new B(); } $x->foo();",
        "<?php class A { public function foo(): int { return 1; } } $x = new A(); foreach ($items as $key => $x) {} $x->foo();",
        "<?php class A { public function foo(): int { return 1; } } $x = new A(); [$x] = $items; $x->foo();",
        "<?php class A { public function foo(): int { return 1; } } $x = new A(); $x =& $other; $x->foo();",
        "<?php class A { public function foo(): int { return 1; } } class B {} $source = new A(); $alias =& $source; $alias = new B(); $source->foo();",
        "<?php class A { public function foo(): int { return 1; } } $x = new A(); try {} catch (Exception $x) {} $x->foo();",
        "<?php class A { public function foo(): int { return 1; } } function read_global(): void { $x = new A(); global $x; $x->foo(); } read_global();",
        "<?php class A { public function foo(): int { return 1; } } function read_static(): void { $x = new A(); static $x = null; $x->foo(); } read_static();",
        "<?php class A { public function foo(): int { return 1; } } $x = new A(); $x++; $x->foo();",
    ] {
        let usage = scan_program(&parse(source));
        assert!(
            usage
                .wildcard_methods
                .contains(&(php_symbol_key("foo"), false)),
            "opaque receiver binding must widen method dispatch for: {source}"
        );
    }
}

/// Verifies supported array references are scanned and property writes invalidate receiver facts.
#[test]
fn scan_invalidates_receiver_classes_after_reference_container_writes() {
    let reference_usage = scan_program(&parse("<?php $refs = ['session' => &$_SESSION];"));
    assert!(!reference_usage.hazards.dynamic_method);

    for source in [
        "<?php class A { public function foo(): int { return 1; } } class Holder { public static array $items = []; } $x = new A(); Holder::$items[0] = &$x; $x->foo();",
        "<?php class A { public function foo(): int { return 1; } } class Holder { public A $item; } $x = new A(); $holder = new Holder(); $holder->item =& $x; $x->foo();",
    ] {
        let usage = scan_program(&parse(source));
        assert!(
            usage
                .wildcard_methods
                .contains(&(php_symbol_key("foo"), false)),
            "reference container write must widen later dispatch for: {source}",
        );
    }
}

/// Verifies dynamic static-property and scoped-constant forms retain their receiver class.
#[test]
fn scan_records_dynamic_static_receivers() {
    let usage = scan_program(&parse(
        "<?php class Holder { public static int $slot = 0; public const FLAG = 1; } $name = 'slot'; Holder::${$name} = 1; echo Holder::${$name}; $class = 'Holder'; echo $class::FLAG;",
    ));
    assert!(usage.classes.contains(&php_symbol_key("Holder")));
    assert!(!usage.hazards.dynamic_class);
}

/// Verifies a reachable global alias widens same-named receiver dispatch across scopes.
#[test]
fn prune_reachable_global_alias_keeps_runtime_receiver_method() {
    let (program, _) = prune(
        "<?php class A { public function foo(): string { return 'A'; } } class B extends A { public function foo(): string { return 'B'; } } function later(): void { global $x; $x = new B(); } $x = new A(); later(); echo $x->foo();",
    );
    assert!(has_method(&program, "A", "foo"));
    assert!(has_method(&program, "B", "foo"));
}

/// Verifies a literal `$GLOBALS` slot aliases the same top-level receiver storage.
#[test]
fn prune_reachable_globals_array_alias_keeps_runtime_receiver_method() {
    let (program, _) = prune(
        "<?php class A { public function foo(): string { return 'A'; } } class B extends A { public function foo(): string { return 'B'; } } function later(): void { $GLOBALS['x'] = new B(); } $x = new A(); later(); echo $x->foo();",
    );
    assert!(has_method(&program, "A", "foo"));
    assert!(has_method(&program, "B", "foo"));
}

/// Verifies a dynamic `$GLOBALS` key widens receiver dispatch for every variable name.
#[test]
fn prune_dynamic_globals_array_alias_widens_all_receiver_names() {
    let (program, _) = prune(
        "<?php class A { public function foo(): string { return 'A'; } } class B extends A { public function foo(): string { return 'B'; } } function later(string $name): void { $GLOBALS[$name] = new B(); } $receiver = new A(); later('receiver'); echo $receiver->foo();",
    );
    assert!(has_method(&program, "A", "foo"));
    assert!(has_method(&program, "B", "foo"));
}

/// Verifies an internally constructed dynamic `$GLOBALS` key widens every variable name.
#[test]
fn scan_synthetic_dynamic_globals_array_alias_widens_all_receiver_names() {
    let statement = Stmt::new(
        StmtKind::ArrayAssign {
            array: "GLOBALS".to_string(),
            index: Expr::new(ExprKind::Variable("name".to_string()), Span::dummy()),
            value: Expr::new(ExprKind::Null, Span::dummy()),
        },
        Span::dummy(),
    );
    let usage = scan_program(&[statement]);
    assert!(usage.dynamic_global_alias);
}

/// Verifies a direct by-ref call invalidates the caller variable even under a different name.
#[test]
fn prune_by_ref_argument_keeps_runtime_receiver_method() {
    let (program, _) = prune(
        "<?php class A { public function foo(): string { return 'A'; } } class B extends A { public function foo(): string { return 'B'; } } function replace(&$slot): void { $slot = new B(); } $receiver = new A(); replace(slot: $receiver); echo $receiver->foo();",
    );
    assert!(has_method(&program, "A", "foo"));
    assert!(has_method(&program, "B", "foo"));
}

/// Verifies aliases in unreachable function bodies do not widen executable receiver dispatch.
#[test]
fn prune_ignores_global_alias_in_unreachable_function() {
    let (program, _) = prune(
        "<?php class A { public function foo(): string { return 'A'; } } class B extends A { public function foo(): string { return 'B'; } } function never_called(): void { global $x; $x = new B(); } $x = new A(); echo $x->foo();",
    );
    assert!(has_method(&program, "A", "foo"));
    assert!(!has_class(&program, "B"));
}

/// Verifies expression-call conservatism deliberately retains methods on every live class.
#[test]
fn prune_expr_call_keeps_methods_on_live_classes() {
    let (program, _) = prune(
        "<?php class A { public function alpha(): int { return 1; } } class B { public function beta(): int { return 2; } } new A(); new B(); $callback = function(): void {}; ($callback)();",
    );
    assert!(has_method(&program, "A", "alpha"));
    assert!(has_method(&program, "B", "beta"));
}

/// Verifies PDO's internal initializer builtin retains the private method called by its backend lowering.
#[test]
fn scan_records_pdo_initializer_backend_method_edge() {
    let usage = scan_program(&parse(
        "<?php __elephc_initialize_pdo_statement($statement, 1, 2, 2, 'select 1');",
    ));
    assert!(usage.classes.contains(&php_symbol_key("PDOStatement")));
    assert!(usage.methods.contains(&(
        php_symbol_key("PDOStatement"),
        php_symbol_key("__elephcInitialize"),
        false,
    )));
}

/// Verifies registry-declared callback parameters retain literal function targets.
#[test]
fn scan_records_builtin_callback_parameters() {
    for (source, expected) in [
        ("<?php usort($values, 'compare_values');", "compare_values"),
        ("<?php array_map('map_value', $values);", "map_value"),
        (
            "<?php array_map(array: $values, callback: 'named_map_value');",
            "named_map_value",
        ),
        (
            "<?php preg_replace_callback('/x/', 'replace_value', 'x');",
            "replace_value",
        ),
        (
            "<?php pcntl_signal(signal: SIGALRM, handler: 'handle_alarm');",
            "handle_alarm",
        ),
        ("<?php array_walk($values, 'walk_value');", "walk_value"),
        ("<?php ob_start('output_handler');", "output_handler"),
    ] {
        let usage = scan_program(&parse(source));
        assert!(
            usage.functions.contains(&php_symbol_key(expected)),
            "builtin callback target {expected} must be recorded"
        );
    }
}

/// Verifies a positive `is_array()` guard suppresses impossible Iterator dispatch.
#[test]
fn scan_array_guard_avoids_iterator_protocol_wildcard() {
    let usage = scan_program(&parse(
        "<?php function copy_values(mixed $source): array { $copy = []; if (is_array($source)) { foreach ($source as $value) { $copy[] = $value; } } return $copy; } copy_values([]);",
    ));
    assert!(!usage
        .wildcard_methods
        .contains(&(php_symbol_key("rewind"), false)));
}

/// Verifies an unguarded opaque foreach receiver still widens Iterator dispatch.
#[test]
fn scan_opaque_foreach_keeps_iterator_protocol_wildcard() {
    let usage = scan_program(&parse(
        "<?php function copy_values(mixed $source): array { $copy = []; foreach ($source as $value) { $copy[] = $value; } return $copy; }",
    ));
    assert!(usage
        .wildcard_methods
        .contains(&(php_symbol_key("rewind"), false)));
}

/// Verifies a reachable function keeps classes referenced only by parameter attributes.
#[test]
fn prune_scans_function_parameter_attributes() {
    let (program, _) = prune(
        "<?php #[Attribute] class FunctionParamTag { public function __construct(public string $name = '') {} } function tagged(#[FunctionParamTag('value')] int $value): int { return $value; } echo tagged(1);",
    );
    assert!(has_class(&program, "FunctionParamTag"));
    assert!(has_method(&program, "FunctionParamTag", "__construct"));
}

/// Verifies a reachable method keeps classes referenced only by parameter attributes.
#[test]
fn prune_scans_method_parameter_attributes() {
    let (program, _) = prune(
        "<?php #[Attribute] class MethodParamTag { public function __construct(public string $name = '') {} } class TaggedTarget { public function run(#[MethodParamTag('value')] int $value): int { return $value; } } echo (new TaggedTarget())->run(1);",
    );
    assert!(has_class(&program, "MethodParamTag"));
    assert!(has_method(&program, "MethodParamTag", "__construct"));
}

/// Verifies a user function's typed callable parameter retains a literal free-function target.
#[test]
fn prune_keeps_callable_bound_to_typed_user_parameter() {
    let (program, _) = prune(
        "<?php function format_value(): string { return 'ok'; } function invoke(callable $handler): string { return $handler(); } echo invoke(handler: 'format_value');",
    );
    assert!(has_function(&program, "invoke"));
    assert!(has_function(&program, "format_value"));
}

/// Verifies property reads and writes retain the parser-generated hook method bodies.
#[test]
fn prune_keeps_property_hook_accessors() {
    let (program, _) = prune(
        "<?php class Name { public string $value { get => $this->value; set => trim($value); } } $name = new Name(); $name->value = ' Ada '; echo $name->value;",
    );
    assert!(has_method(
        &program,
        "Name",
        &property_hook_get_method("value")
    ));
    assert!(has_method(
        &program,
        "Name",
        &property_hook_set_method("value")
    ));
}

/// Verifies reflection-style class-string builtins keep the inspected source class metadata.
#[test]
fn prune_keeps_class_named_by_attribute_introspection() {
    let (program, _) = prune(
        "<?php class Author { public function __construct(public string $name) {} } #[Author('Ada')] class Greeter {} foreach (class_attribute_names(class_name: 'Greeter') as $name) { echo $name; }",
    );
    assert!(has_class(&program, "Greeter"));
    assert!(has_class(&program, "Author"));
    assert!(has_method(&program, "Author", "__construct"));
}

/// Verifies a class-string size query keeps its extern-class layout metadata.
#[test]
fn prune_keeps_extern_class_named_by_ptr_sizeof() {
    let (program, check) = prune(
        "<?php extern class Point { public int $x; public int $y; } echo ptr_sizeof('Point');",
    );
    assert!(program.iter().any(|statement| {
        matches!(&statement.kind, StmtKind::ExternClassDecl { name, .. } if php_symbol_key(name) == php_symbol_key("Point"))
    }));
    assert!(check
        .extern_classes
        .keys()
        .any(|name| php_symbol_key(name) == php_symbol_key("Point")));
}

/// Verifies an extern class named only through `ptr<T>` types keeps its layout metadata, so a
/// field access through a pointer an extern function returned can still find the struct.
#[test]
fn prune_keeps_extern_class_named_only_by_pointer_types() {
    let (program, check) = prune(
        "<?php extern class Rect { public i32 $x; } extern function make(): ptr<Rect>; $r = make(); echo $r->x;",
    );
    assert!(program.iter().any(|statement| {
        matches!(&statement.kind, StmtKind::ExternClassDecl { name, .. } if php_symbol_key(name) == php_symbol_key("Rect"))
    }));
    assert!(check
        .extern_classes
        .keys()
        .any(|name| php_symbol_key(name) == php_symbol_key("Rect")));
}

/// Verifies a literal stream protocol registration retains every runtime-dispatched method.
#[test]
fn prune_keeps_registered_stream_wrapper_protocol() {
    let (program, _) = prune(
        "<?php class Wrapper { public function stream_open($path, $mode, $options, &$opened): bool { return true; } public function stream_read($count): string { return ''; } public function stream_close(): void {} public function ordinary(): void {} } stream_wrapper_register('test', 'Wrapper'); fopen('test://value', 'r');",
    );
    for method in ["stream_open", "stream_read", "stream_close", "ordinary"] {
        assert!(
            has_method(&program, "Wrapper", method),
            "dynamic runtime protocol registration must retain {method}"
        );
    }
}

/// Verifies PDO's validated dynamic statement allocation keeps only compatible subclasses.
#[test]
fn prune_constrains_pdo_prepare_dynamic_allocation_to_statement_subclasses() {
    let (program, _) = prune(
        "<?php class PDOStatement {} class CustomStatement extends PDOStatement { public function __construct() {} } class Unrelated { public function __construct() {} } class PDO { public function prepare(string $class): mixed { return __elephc_new_without_constructor($class); } } echo (new PDO())->prepare('CustomStatement');",
    );
    assert!(has_class(&program, "PDOStatement"));
    assert!(has_class(&program, "CustomStatement"));
    assert!(has_method(&program, "CustomStatement", "__construct"));
    assert!(!has_class(&program, "Unrelated"));
}

/// Verifies a literal `function_exists` probe adds one edge without widening dynamic calls.
#[test]
fn scan_literal_function_exists_is_a_reference_not_a_hazard() {
    let usage = scan_program(&parse(
        "<?php echo function_exists('pdo_drivers') ? 'y' : 'n';",
    ));
    assert!(usage.functions.contains(&php_symbol_key("pdo_drivers")));
    assert!(!usage.hazards.dynamic_function);
}

/// Verifies a runtime-sourced eval widens every hazard because its source can name anything.
#[test]
fn scan_runtime_eval_is_dynamic_function() {
    let usage = scan_program(&parse("<?php eval($argv[1]);"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
    assert!(usage.hazards.dynamic_class);
    assert!(!usage.hazards.literal_eval);
}

/// Verifies a literal eval is scanned as the inline code it is: its names are recorded and no
/// dynamic hazard is raised, while the interpreter marker is set.
#[test]
fn scan_literal_eval_records_its_names_without_widening() {
    let usage = scan_program(&parse(
        "<?php eval('echo strlen(\"x\"); $o = new ArrayObject([]); echo $o->count();');",
    ));
    assert!(!usage.hazards.dynamic_function);
    assert!(!usage.hazards.dynamic_method);
    assert!(!usage.hazards.dynamic_class);
    assert!(usage.hazards.literal_eval);
    assert!(usage.functions.contains(&php_symbol_key("strlen")));
    assert!(usage.classes.contains(&php_symbol_key("ArrayObject")));
    assert!(usage.instantiated_classes.contains(&php_symbol_key("ArrayObject")));
}

/// Verifies the hazards a literal fragment carries itself still widen: a computed call, a
/// runtime include, a nested runtime eval, and source that does not parse.
#[test]
fn scan_literal_eval_keeps_the_fragments_own_hazards() {
    for source in [
        "<?php eval('include \"part.php\";');",
        "<?php eval('eval($argv[1]);');",
        "<?php eval('this is not php');",
        "<?php eval(\"echo $argv[1];\");",
    ] {
        let usage = scan_program(&parse(source));
        assert!(usage.hazards.dynamic_function, "{source}");
        assert!(usage.hazards.dynamic_method, "{source}");
        assert!(usage.hazards.dynamic_class, "{source}");
    }
    // A computed call inside the fragment widens the function and method hazards like inline
    // code, and the class hazard on top: the interpreter dispatches `"Hidden::ping"()` to a class
    // the string alone names. Inline, the same call leaves the class hazard untouched.
    let usage = scan_program(&parse("<?php eval('$f = \"strlen\"; echo $f(\"x\");');"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
    assert!(usage.hazards.dynamic_class);
    let usage = scan_program(&parse("<?php $f = \"strlen\"; echo $f(\"x\");"));
    assert!(usage.hazards.dynamic_function);
    assert!(!usage.hazards.dynamic_class);
}

/// Verifies a runtime-shaped callable inside a literal fragment widens the class hazard too:
/// the interpreter resolves `Hidden::ping` out of the string, so a class nothing else names
/// must survive pruning. Inline, the same callable keeps the class hazard untouched.
#[test]
fn scan_literal_eval_runtime_callable_widens_the_class_hazard() {
    for source in [
        "<?php eval('echo call_user_func($argv[1]);');",
        "<?php eval('$f = $argv[1]; echo $f();');",
        "<?php eval('echo ($argv[1])();');",
        "<?php eval('echo call_user_func_array($argv[1], []);');",
        "<?php eval('echo is_callable($argv[1]) ? \"yes\" : \"no\";');",
        "<?php eval('$items = [2, 1]; usort($items, $argv[1]);');",
        "<?php eval('$c = Closure::fromCallable($argv[1]); echo $c();');",
        "<?php eval('echo array_map($argv[1], [1])[0];');",
    ] {
        let usage = scan_program(&parse(source));
        assert!(usage.hazards.dynamic_function, "{source}");
        assert!(usage.hazards.dynamic_method, "{source}");
        assert!(usage.hazards.dynamic_class, "{source}");
    }
    let usage = scan_program(&parse("<?php echo call_user_func($argv[1]);"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
    assert!(!usage.hazards.dynamic_class);
}

/// Verifies an array callable whose class the fragment does not spell widens the class hazard
/// too, while a literal pair keeps narrowing to the class it names.
#[test]
fn scan_literal_eval_runtime_array_callable_widens_the_class_hazard() {
    for source in [
        "<?php eval('echo call_user_func([$argv[1], $argv[2]]);');",
        "<?php eval('echo call_user_func([$argc > 0 ? $argv[1] : \"Missing\", \"ping\"]);');",
        "<?php eval('$items = [2, 1]; usort($items, [$argv[1], \"cmp\"]);');",
        "<?php eval('$c = Closure::fromCallable([$argv[1], $argv[2]]); echo $c();');",
    ] {
        let usage = scan_program(&parse(source));
        assert!(usage.hazards.dynamic_class, "{source}");
    }
    let usage = scan_program(&parse(
        "<?php eval('echo call_user_func([\"Hidden\", \"ping\"]);');",
    ));
    assert!(!usage.hazards.dynamic_class);
    assert!(usage.classes.contains(&php_symbol_key("Hidden")));
}

/// Verifies a runtime include EXPRESSION inside a fragment widens every hazard like the include
/// statement does, and that a function the fragment declares keeps a native declaration of the
/// same name alive so the interpreter can refuse the duplicate.
#[test]
fn scan_literal_eval_include_values_and_declared_functions() {
    let usage = scan_program(&parse("<?php eval('$result = require \"part.php\";');"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
    assert!(usage.hazards.dynamic_class);
    let usage = scan_program(&parse(
        "<?php function hidden(): int { return 1; } eval('function hidden(): int { return 2; }');",
    ));
    assert!(!usage.hazards.dynamic_function);
    assert!(usage.functions.contains(&php_symbol_key("hidden")));
    // A parameter attribute on a fragment-declared function names its class, as inline.
    let usage = scan_program(&parse(
        "<?php #[Attribute] class OnlyOnParam {} eval('function f(#[OnlyOnParam] int $x): int { return $x; }');",
    ));
    assert!(!usage.hazards.dynamic_class);
    assert!(usage.classes.contains(&php_symbol_key("OnlyOnParam")));
}

/// Verifies a literal eval nested in a literal eval is scanned through as inline code too.
#[test]
fn scan_nested_literal_eval_records_names() {
    let usage = scan_program(&parse("<?php eval('eval(\\'echo hidden();\\');');"));
    assert!(!usage.hazards.dynamic_function);
    assert!(usage.functions.contains(&php_symbol_key("hidden")));
}

/// Verifies a resolver-preserved runtime include widens reachability like opaque eval source.
#[test]
fn scan_runtime_dynamic_include_is_eval_hazard() {
    let usage = scan_program(&parse(
        "<?php __elephc_dynamic_include($path, false, true);",
    ));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
    assert!(usage.hazards.dynamic_class);
}

/// Verifies an unresolved include statement widens reachability for its opaque runtime source.
#[test]
fn scan_unresolved_include_statement_is_eval_hazard() {
    let usage = scan_program(&parse("<?php require $path;"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
    assert!(usage.hazards.dynamic_class);
}

/// Verifies a variable callable can dispatch to either a free function or an object method.
#[test]
fn scan_variable_callable_widens_function_and_method_hazards() {
    let usage = scan_program(&parse("<?php $callback = $argv[1]; $callback();"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
}

/// Verifies a computed expression callable may resolve to a function or an array method callable.
#[test]
fn scan_computed_expr_callable_widens_function_and_method_hazards() {
    let usage = scan_program(&parse(
        "<?php ([make_prefixer(), choose_method('wrap')])(suffix: '?');",
    ));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
}

/// Verifies dynamic method dispatch and unserialize produce their respective hazards.
#[test]
fn scan_dynamic_method_and_unserialize_hazards() {
    let usage = scan_program(&parse(
        "<?php $m = 'query'; $pdo->$m(); unserialize($argv[1]);",
    ));
    assert!(usage.hazards.dynamic_method);
    assert!(usage.hazards.dynamic_class);
}

/// Verifies dynamic function and class names widen their independent declaration domains.
#[test]
fn scan_dynamic_function_and_class_hazards() {
    let usage = scan_program(&parse("<?php $fn = $argv[1]; $fn(); $class = $argv[2]; new $class();"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_class);
}

/// Verifies declared-symbol enumeration widens the complete class-like declaration domain.
#[test]
fn scan_declared_class_queries_are_dynamic_class_hazards() {
    for source in [
        "<?php get_declared_classes();",
        "<?php get_declared_interfaces();",
        "<?php get_declared_traits();",
    ] {
        assert!(scan_program(&parse(source)).hazards.dynamic_class);
    }
}

/// Verifies function enumeration keeps declarations without widening dynamic callability.
#[test]
fn scan_core_introspection_records_only_required_hazards() {
    let defined = scan_program(&parse("<?php get_defined_functions();")).hazards;
    assert!(defined.enumerates_functions);
    assert!(!defined.dynamic_function);
    assert!(!defined.dynamic_method);
    assert!(!defined.dynamic_class);

    let methods = scan_program(&parse("<?php get_class_methods($value);")).hazards;
    assert!(!methods.dynamic_function);
    assert!(methods.dynamic_method);
    assert!(methods.dynamic_class);
}

/// Verifies function enumeration preserves otherwise unused user declarations for the inventory.
#[test]
fn prune_get_defined_functions_keeps_user_declarations() {
    let (program, check) = prune(
        "<?php function visible_but_unused(): int { return 1; } get_defined_functions();",
    );
    assert!(has_function(&program, "visible_but_unused"));
    assert!(check.functions.contains_key("visible_but_unused"));
}

/// Verifies an unpacked builtin callback that cannot be identified widens callable reachability.
#[test]
fn scan_dynamic_spread_builtin_callback_is_a_hazard() {
    let usage = scan_program(&parse("<?php usort(...$args);"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
}

/// Verifies ordinary two-element data arrays do not become dynamic-method hazards.
#[test]
fn scan_two_element_data_array_is_not_a_callable_hazard() {
    let usage = scan_program(&parse("<?php $error = ['HY000', 0]; echo $error[0];"));
    assert!(!usage.hazards.dynamic_method);
}

/// Verifies literal class probes retain only the named class without a dynamic-class hazard.
#[test]
fn scan_literal_class_exists_is_a_reference_not_a_hazard() {
    let usage = scan_program(&parse("<?php echo class_exists('Visible') ? 'y' : 'n';"));
    assert!(usage.classes.contains(&php_symbol_key("Visible")));
    assert!(!usage.hazards.dynamic_class);
}

/// Verifies reordered named class-probe arguments are normalized instead of widening hazards.
#[test]
fn scan_normalizes_named_class_exists_arguments() {
    let usage = scan_program(&parse(
        "<?php echo class_exists(autoload: true, class: 'Visible') ? 'y' : 'n';",
    ));
    assert!(usage.classes.contains(&php_symbol_key("Visible")));
    assert!(!usage.hazards.dynamic_class);
}

/// Verifies a literal `property_exists` class target retains exact class metadata.
#[test]
fn scan_literal_property_exists_class_is_a_reference_not_a_hazard() {
    let usage = scan_program(&parse(
        "<?php echo property_exists('Visible', 'property') ? 'y' : 'n';",
    ));
    assert!(usage.classes.contains(&php_symbol_key("Visible")));
    assert!(!usage.hazards.dynamic_class);
}

/// Verifies named `method_exists` arguments are mapped by signature rather than source order.
#[test]
fn scan_normalizes_named_method_exists_arguments() {
    let usage = scan_program(&parse(
        "<?php echo method_exists(method: 'hidden', object_or_class: 'Visible') ? 'y' : 'n';",
    ));
    assert!(usage.classes.contains(&php_symbol_key("Visible")));
    assert!(usage.methods.contains(&(
        php_symbol_key("Visible"),
        php_symbol_key("hidden"),
        false,
    )));
    assert!(!usage.hazards.dynamic_class);
    assert!(!usage.hazards.dynamic_method);
}

/// Verifies a dynamic method probe still roots its literal target before widening methods.
#[test]
fn prune_dynamic_method_exists_keeps_literal_target_methods() {
    let (program, _) = prune(
        "<?php class Visible { public static function hidden(): int { return 1; } } $method = $argc > 0 ? 'hidden' : 'missing'; echo method_exists('Visible', $method) ? 'y' : 'n';",
    );
    assert!(has_class(&program, "Visible"));
    assert!(has_method(&program, "Visible", "hidden"));
}

/// Verifies Reflection references conservatively widen functions, methods, and classes.
#[test]
fn scan_reflection_reference_widens_all_declaration_hazards() {
    let usage = scan_program(&parse("<?php $reflection = new ReflectionClass('Visible');"));
    assert!(usage.hazards.dynamic_function);
    assert!(usage.hazards.dynamic_method);
    assert!(usage.hazards.dynamic_class);
}

/// Verifies Reflection retains checker-synthesized enum methods absent from the source AST.
#[test]
fn prune_keeps_synthetic_enum_methods_for_reflection() {
    let (_, check) = prune(
        "<?php enum Pure { case Ready; } enum Backed: string { case Ready = 'ready'; } new ReflectionClass(Pure::class); new ReflectionClass(Backed::class);",
    );
    let pure = check.classes.get("Pure").expect("Pure metadata must survive");
    assert!(pure.static_methods.contains_key("cases"));
    let backed = check
        .classes
        .get("Backed")
        .expect("Backed metadata must survive");
    for method in ["cases", "from", "tryfrom"] {
        assert!(
            backed.static_methods.contains_key(method),
            "synthetic enum method {method} must survive Reflection"
        );
    }
}

/// Verifies fixed-point pruning keeps a called function and removes an unused sibling.
#[test]
fn prune_drops_unused_function_and_keeps_called_one() {
    let (program, check) = prune(
        "<?php function used(): int { return 1; } function unused(): int { return 2; } echo used();",
    );
    assert!(has_function(&program, "used"));
    assert!(!has_function(&program, "unused"));
    assert!(check.functions.contains_key("used"));
    assert!(!check.functions.contains_key("unused"));
}

/// Verifies pruning source declarations leaves checker-injected runtime class metadata intact.
///
/// Split in two because registration is now PAY-FOR-USE. The throwables below are seeded
/// unconditionally — `ALWAYS_REGISTERED_THROWABLES` mirrors the codegen seeder, since a runtime
/// helper can raise `DivisionByZeroError` or `JsonException` with no class reference in the
/// source to hang an id off. Everything else, `ReflectionClass` and `DateTime` included, arrives
/// only when the program can reach it, so a program that never mentions them has nothing to
/// preserve and asserting otherwise would pin the absence of that gate rather than this pass.
///
/// What this test is about is unchanged: pruning SOURCE declarations must not take
/// checker-injected metadata with it.
#[test]
fn prune_preserves_synthetic_checker_classes() {
    let (program, check) = prune(
        "<?php class UnusedSourceClass { public function unused(): int { return 1; } } echo 1;",
    );
    assert!(!has_class(&program, "UnusedSourceClass"));
    for class in ["Exception", "Error", "TypeError"] {
        assert!(
            check
                .classes
                .keys()
                .any(|candidate| php_symbol_key(candidate) == php_symbol_key(class)),
            "unconditional throwable {class} must survive source declaration pruning"
        );
    }

    // The gated half: mentioned by the program, so registered.
    //
    // `UnusedSourceClass` SURVIVES here, and that is not a weaker assertion — it is the pruner
    // being right. `new ReflectionClass($name)` can name any class at run time, so a program
    // holding one gives the pass nothing it may drop. Pinning the survival is what would catch a
    // future pruner that got clever about reflection.
    let (program, check) = prune(
        "<?php class UnusedSourceClass { public function unused(): int { return 1; } } \
         $r = new ReflectionClass(\"Exception\"); $d = new DateTime(); $f = new SplFixedArray(1); echo 1;",
    );
    assert!(
        has_class(&program, "UnusedSourceClass"),
        "a reflection construct must keep source classes reachable"
    );
    for class in ["ReflectionClass", "DateTime", "SplFixedArray"] {
        assert!(
            check
                .classes
                .keys()
                .any(|candidate| php_symbol_key(candidate) == php_symbol_key(class)),
            "synthetic checker class {class} must survive source declaration pruning"
        );
    }
}

/// Verifies the fixed point follows calls made from a newly live function body.
#[test]
fn prune_follows_callee_body_edges() {
    let (program, _) = prune(
        "<?php function inner(): int { return 3; } function outer(): int { return inner(); } function unused(): int { return inner(); } echo outer();",
    );
    assert!(has_function(&program, "outer"));
    assert!(has_function(&program, "inner"));
    assert!(!has_function(&program, "unused"));
}

/// Verifies class reachability removes an unused sibling class.
#[test]
fn prune_drops_unused_class_keeps_used_class() {
    let (program, _) = prune(
        "<?php class Keep { public function f(): int { return 1; } } class Drop { public function g(): int { return 2; } } echo (new Keep())->f();",
    );
    assert!(has_class(&program, "Keep"));
    assert!(!has_class(&program, "Drop"));
}

/// Verifies eval retains the declaration its literal source names although no static edge does.
#[test]
fn eval_keeps_otherwise_unused_function() {
    let (program, _) = prune(
        "<?php function hidden(): int { return 1; } eval('echo hidden();');",
    );
    assert!(has_function(&program, "hidden"));
}

/// Verifies a literal eval no longer keeps every declaration: the ones its source does not name
/// are pruned, the one it names and the one it declares a subclass of survive.
#[test]
fn literal_eval_prunes_declarations_its_source_does_not_name() {
    let (program, check) = prune(
        "<?php function hidden(): int { return 1; } function unrelated(): int { return 2; } class Base { public function tag(): string { return 'b'; } } class Unused {} eval('class Child extends Base {} echo hidden(), (new Child())->tag();');",
    );
    assert!(has_function(&program, "hidden"));
    assert!(!has_function(&program, "unrelated"));
    assert!(has_class(&program, "Base"));
    assert!(has_method(&program, "Base", "tag"));
    assert!(!has_class(&program, "Unused"));
    assert!(!check.functions.contains_key("unrelated"));
}

/// Verifies a class a literal eval fragment names (here: subclasses) stays whole, with every
/// method of it and of its parent, because the interpreter resolves inherited members, hooks
/// and abstract/final checks from runtime metadata rather than from member references.
#[test]
fn literal_eval_keeps_named_classes_whole() {
    let (program, check) = prune(
        "<?php class Root { public function __construct() {} public function __destruct() {} public function __clone(): void {} public function keep(): int { return 1; } public function other(): int { return 2; } public static ?int $slot = null; } class Mid extends Root { protected function tag(): string { return 'm'; } } class Unused { public function gone(): int { return 3; } } eval('class Leaf extends Mid {} $l = new Leaf(); echo $l->keep();');",
    );
    for method in ["__construct", "__destruct", "__clone", "keep", "other"] {
        assert!(has_method(&program, "Root", method), "{method}");
    }
    assert!(has_method(&program, "Mid", "tag"));
    assert!(!has_class(&program, "Unused"));
    let root = check.classes.get("Root").expect("Root metadata must survive");
    assert!(root.methods.contains_key("other"));
}

/// Verifies a runtime-sourced eval still keeps every declaration.
#[test]
fn runtime_eval_keeps_every_declaration() {
    let (program, _) = prune(
        "<?php function hidden(): int { return 1; } class Unused {} eval($argv[1]);",
    );
    assert!(has_function(&program, "hidden"));
    assert!(has_class(&program, "Unused"));
}

/// Verifies a live class drops an unreferenced ordinary method while retaining a called one.
#[test]
fn prune_drops_unused_method() {
    let (program, check) = prune(
        "<?php class T { public function keep(): int { return 1; } public function drop(): int { return 2; } } $t = new T(); echo $t->keep();",
    );
    assert!(has_method(&program, "T", "keep"));
    assert!(!has_method(&program, "T", "drop"));
    let class = check.classes.get("T").expect("T metadata must survive");
    assert!(class.methods.contains_key("keep"));
    assert!(!class.methods.contains_key("drop"));
    assert_eq!(
        class.vtable_slots.len(),
        class.vtable_methods.len(),
        "vtable slots must be rebuilt for exactly the surviving methods"
    );
    for (slot, method) in class.vtable_methods.iter().enumerate() {
        assert_eq!(class.vtable_slots.get(method), Some(&slot));
    }
}

/// Verifies a live interface contract retains its concrete implementation but not a sibling method.
#[test]
fn prune_keeps_interface_method() {
    let (program, _) = prune(
        "<?php interface I { public function need(): int; } class C implements I { public function need(): int { return 1; } public function extra(): int { return 2; } } function take(I $x): int { return $x->need(); } echo take(new C());",
    );
    assert!(has_method(&program, "C", "need"));
    assert!(!has_method(&program, "C", "extra"));
}

/// A call through a typed (promoted) property keeps the method on the property type's
/// implementations, a subclass's inherited one included, and not on an unrelated live class that
/// declares the same name; nor does the interface's contract keep it there.
#[test]
fn prune_keeps_a_typed_property_receiver_method_on_its_family_only() {
    let (program, _) = prune(
        "<?php interface Renderer { public function render(): string; }
         class Html implements Renderer { public function render(): string { return 'h'; } }
         abstract class Base implements Renderer { public function render(): string { return 'b'; } }
         class Text extends Base {}
         class Unrelated { public function render(): string { return 'u'; } public function hi(): string { return 'hi'; } }
         class Page { public function __construct(private Renderer $renderer) {} public function show(): string { return $this->renderer->render(); } }
         echo (new Unrelated())->hi(), (new Page(new Html()))->show(), (new Page(new Text()))->show();",
    );
    assert!(has_method(&program, "Html", "render"));
    assert!(has_method(&program, "Base", "render"), "Text inherits Base's body");
    assert!(!has_method(&program, "Unrelated", "render"), "an unrelated class keeps no same-named method");
}

/// A method called on the declared return of another keeps it on that return type's family only.
#[test]
fn prune_keeps_a_declared_return_receiver_method_on_its_family_only() {
    let (program, _) = prune(
        "<?php class Engine { public function start(): string { return 'go'; } }
         class Toy { public function start(): string { return 'toy'; } public function hi(): string { return 'hi'; } }
         class Car { public function engine(): Engine { return new Engine(); } }
         echo (new Toy())->hi(), (new Car())->engine()->start();",
    );
    assert!(has_method(&program, "Engine", "start"));
    assert!(!has_method(&program, "Toy", "start"));
}

/// Inside a closure `$this` may be any object `Closure::bind()` gives it, so a call through it
/// keeps the method name on every class.
#[test]
fn prune_keeps_a_closure_this_method_on_every_class() {
    let (program, _) = prune(
        "<?php class Target { public function secret(): string { return 's'; } }
         class Maker { public function make(): Closure { return function () { return $this->secret(); }; } public function secret(): string { return 'm'; } }
         $f = (new Maker())->make(); $t = new Target(); $g = Closure::bind($f, $t, Target::class); echo get_class($t);",
    );
    assert!(has_method(&program, "Target", "secret"), "the bound closure calls Target::secret");
}

/// Verifies instantiating a child retains inherited constructor and destructor implementations.
#[test]
fn prune_keeps_inherited_magic_methods() {
    let (program, _) = prune(
        "<?php class ParentType { public function __construct() {} public function __destruct() {} public function unused(): int { return 1; } } class ChildType extends ParentType {} $child = new ChildType();",
    );
    assert!(has_method(&program, "ParentType", "__construct"));
    assert!(has_method(&program, "ParentType", "__destruct"));
    assert!(!has_method(&program, "ParentType", "unused"));
}

/// Verifies a private override remains as a descendant vtable hole after its metadata stops inheriting.
#[test]
fn prune_keeps_private_override_vtable_hole_on_descendant() {
    let (_, check) = prune(
        "<?php class SlotBase { public function __construct() {} public function later(): string { return 'later'; } } class SlotParent extends SlotBase { private function __construct() { parent::__construct(); } public static function build(): self { return new self(); } } class SlotChild extends SlotParent {} function through_base(SlotBase $value): string { return $value->later(); } class_exists('SlotChild'); echo through_base(SlotParent::build());",
    );
    let parent = check
        .classes
        .get("SlotParent")
        .expect("private override metadata must survive");
    let child = check
        .classes
        .get("SlotChild")
        .expect("descendant metadata must survive");

    assert!(!child.methods.contains_key("__construct"));
    assert_eq!(
        parent.vtable_slots.get("__construct"),
        child.vtable_slots.get("__construct")
    );
    assert_eq!(
        parent.vtable_slots.get("later"),
        child.vtable_slots.get("later")
    );
}

/// Verifies `parent::method()` retains a non-static parent implementation.
#[test]
fn prune_keeps_parent_scoped_instance_method() {
    let (program, _) = prune(
        "<?php class ParentType { public function value(): int { return 1; } } class ChildType extends ParentType { public function read(): int { return parent::value(); } } echo (new ChildType())->read();",
    );
    assert!(has_method(&program, "ChildType", "read"));
    assert!(has_method(&program, "ParentType", "value"));
}

/// Verifies a scoped parent call does not retain an unrelated live class's same-named method.
#[test]
fn prune_parent_scoped_method_edge_is_class_specific() {
    let (program, _) = prune(
        "<?php class ParentType { protected function value(): int { return 1; } } class ChildType extends ParentType { public function read(): int { return parent::value(); } } class OtherType { public function value(): int { return 2; } public function keep(): int { return 3; } } echo (new ChildType())->read(); echo (new OtherType())->keep();",
    );
    assert!(has_method(&program, "ParentType", "value"));
    assert!(has_method(&program, "ChildType", "read"));
    assert!(has_method(&program, "OtherType", "keep"));
    assert!(!has_method(&program, "OtherType", "value"));
}

/// Verifies a scoped parent edge keeps overriding descendant slots without widening to siblings.
#[test]
fn prune_parent_scoped_method_keeps_descendant_vtable_slots_aligned() {
    let (program, check) = prune(
        "<?php class SlotBase { public function shadowed(): string { return 'base'; } public function later(): string { return 'later'; } } class SlotChild extends SlotBase { public function shadowed(): string { return 'child'; } public function boot(): string { return parent::shadowed(); } } class SlotSibling { public function shadowed(): string { return 'sibling'; } public function keep(): string { return 'keep'; } } function through_base(SlotBase $value): string { return $value->later(); } $child = new SlotChild(); $child->boot(); echo through_base($child); echo (new SlotSibling())->keep();",
    );
    assert!(has_method(&program, "SlotBase", "shadowed"));
    assert!(has_method(&program, "SlotChild", "shadowed"));
    assert!(!has_method(&program, "SlotSibling", "shadowed"));

    let parent = check
        .classes
        .get("SlotBase")
        .expect("parent metadata must survive");
    let child = check
        .classes
        .get("SlotChild")
        .expect("child metadata must survive");
    assert_eq!(
        parent.vtable_slots.get("shadowed"),
        child.vtable_slots.get("shadowed")
    );
    assert_eq!(
        parent.vtable_slots.get("later"),
        child.vtable_slots.get("later")
    );
}

/// Verifies a mid-chain `parent::` edge cannot desynchronize the grandparent vtable.
#[test]
fn prune_parent_scoped_method_keeps_grandparent_vtable_slots_aligned() {
    let (program, check) = prune(
        "<?php class SlotRoot { public function shadowed(): string { return 'root'; } public function later(): string { return 'later'; } } class SlotMid extends SlotRoot { public function shadowed(): string { return 'mid'; } } class SlotLeaf extends SlotMid { public function boot(): string { return parent::shadowed(); } } function through_root(SlotRoot $value): string { return $value->later(); } $leaf = new SlotLeaf(); $leaf->boot(); echo through_root($leaf);",
    );
    assert!(has_method(&program, "SlotRoot", "shadowed"));
    assert!(has_method(&program, "SlotMid", "shadowed"));
    assert!(has_method(&program, "SlotLeaf", "boot"));

    let root = check
        .classes
        .get("SlotRoot")
        .expect("grandparent metadata must survive");
    let mid = check
        .classes
        .get("SlotMid")
        .expect("mid metadata must survive");
    let leaf = check
        .classes
        .get("SlotLeaf")
        .expect("leaf metadata must survive");
    assert_eq!(
        root.vtable_slots.get("shadowed"),
        mid.vtable_slots.get("shadowed")
    );
    assert_eq!(
        root.vtable_slots.get("later"),
        mid.vtable_slots.get("later")
    );
    assert_eq!(
        mid.vtable_slots.get("later"),
        leaf.vtable_slots.get("later")
    );
}

/// Verifies a mid-chain `parent::` edge cannot desynchronize an abstract grandparent vtable.
#[test]
fn prune_parent_scoped_method_keeps_abstract_grandparent_vtable_slots_aligned() {
    let (program, check) = prune(
        "<?php abstract class SlotRoot { abstract public function shadowed(): string; public function later(): string { return 'later'; } } class SlotMid extends SlotRoot { public function shadowed(): string { return 'mid'; } } class SlotLeaf extends SlotMid { public function boot(): string { return parent::shadowed(); } } function through_root(SlotRoot $value): string { return $value->later(); } $leaf = new SlotLeaf(); $leaf->boot(); echo through_root($leaf);",
    );
    assert!(has_method(&program, "SlotMid", "shadowed"));
    assert!(has_method(&program, "SlotLeaf", "boot"));

    let root = check
        .classes
        .get("SlotRoot")
        .expect("abstract grandparent metadata must survive");
    let mid = check
        .classes
        .get("SlotMid")
        .expect("mid metadata must survive");
    assert_eq!(
        root.vtable_slots.get("shadowed"),
        mid.vtable_slots.get("shadowed")
    );
    assert_eq!(
        root.vtable_slots.get("later"),
        mid.vtable_slots.get("later")
    );
}

/// Verifies a mid-chain static `parent::` edge cannot desynchronize late-bound static slots.
#[test]
fn prune_parent_scoped_method_keeps_grandparent_static_vtable_slots_aligned() {
    let (program, check) = prune(
        "<?php class StaticSlotRoot { public static function shadowed(): string { return 'root'; } public static function dispatch(): string { return static::later(); } public static function later(): string { return 'later'; } } class StaticSlotMid extends StaticSlotRoot { public static function shadowed(): string { return 'mid'; } } class StaticSlotLeaf extends StaticSlotMid { public static function boot(): string { return parent::shadowed(); } } StaticSlotLeaf::boot(); echo StaticSlotLeaf::dispatch();",
    );
    assert!(has_method(&program, "StaticSlotRoot", "shadowed"));
    assert!(has_method(&program, "StaticSlotMid", "shadowed"));
    assert!(has_method(&program, "StaticSlotLeaf", "boot"));

    let root = check
        .classes
        .get("StaticSlotRoot")
        .expect("static grandparent metadata must survive");
    let mid = check
        .classes
        .get("StaticSlotMid")
        .expect("static mid metadata must survive");
    let leaf = check
        .classes
        .get("StaticSlotLeaf")
        .expect("static leaf metadata must survive");
    assert_eq!(
        root.static_vtable_slots.get("shadowed"),
        mid.static_vtable_slots.get("shadowed")
    );
    assert_eq!(
        root.static_vtable_slots.get("later"),
        mid.static_vtable_slots.get("later")
    );
    assert_eq!(
        mid.static_vtable_slots.get("later"),
        leaf.static_vtable_slots.get("later")
    );
}

/// Verifies scoped parent retention also preserves matching static-vtable entries on descendants.
#[test]
fn prune_parent_scoped_method_keeps_descendant_static_vtable_slots_aligned() {
    let (program, check) = prune(
        "<?php class StaticSlotBase { public static function shadowed(): string { return 'base'; } public static function dispatch(): string { return static::later(); } public static function later(): string { return 'later'; } } class StaticSlotChild extends StaticSlotBase { public static function shadowed(): string { return 'child'; } public static function boot(): string { return parent::shadowed(); } } StaticSlotChild::boot(); echo StaticSlotChild::dispatch();",
    );
    assert!(has_method(&program, "StaticSlotBase", "shadowed"));
    assert!(has_method(&program, "StaticSlotChild", "shadowed"));

    let parent = check
        .classes
        .get("StaticSlotBase")
        .expect("static parent metadata must survive");
    let child = check
        .classes
        .get("StaticSlotChild")
        .expect("static child metadata must survive");
    assert_eq!(
        parent.static_vtable_slots.get("shadowed"),
        child.static_vtable_slots.get("shadowed")
    );
    assert_eq!(
        parent.static_vtable_slots.get("later"),
        child.static_vtable_slots.get("later")
    );
}

/// Verifies inherited dispatch follows the implementation owner recorded by the checker.
#[test]
fn prune_keeps_checker_resolved_inherited_method() {
    let (program, check) = prune(
        "<?php class ParentType { public function value(): int { return 7; } public function unused(): int { return 0; } } class ChildType extends ParentType {} echo (new ChildType())->value();",
    );
    assert!(has_method(&program, "ParentType", "value"));
    assert!(!has_method(&program, "ParentType", "unused"));
    let child = check
        .classes
        .get("ChildType")
        .expect("ChildType metadata must survive");
    assert_eq!(
        child.method_impl_classes.get("value").map(String::as_str),
        Some("ParentType")
    );
}

/// Verifies flattened trait bodies are scanned in the consuming class context.
#[test]
fn prune_keeps_flattened_trait_body_dependencies() {
    let (program, check) = prune(
        "<?php function helper(): int { return 42; } trait ValueTrait { public function value(): int { return helper(); } public function unused(): int { return 0; } } class UsesValue { use ValueTrait; } echo (new UsesValue())->value();",
    );
    assert!(has_function(&program, "helper"));
    let class = check
        .classes
        .get("UsesValue")
        .expect("UsesValue metadata must survive");
    assert!(class.method_decls.iter().any(|method| method.name == "value"));
    assert!(class.method_decls.iter().all(|method| method.name != "unused"));
}

/// Verifies `$this`, `self`, and `parent` references retain their concrete method owners.
#[test]
fn prune_resolves_scoped_method_context() {
    let (program, _) = prune(
        "<?php class Base { protected static function baseValue(): int { return 40; } } class Child extends Base { private static function increment(): int { return 1; } private function one(): int { return 1; } public function value(): int { return parent::baseValue() + self::increment() + $this->one(); } public function unused(): int { return 0; } } echo (new Child())->value();",
    );
    assert!(has_method(&program, "Base", "baseValue"));
    assert!(has_method(&program, "Child", "increment"));
    assert!(has_method(&program, "Child", "one"));
    assert!(has_method(&program, "Child", "value"));
    assert!(!has_method(&program, "Child", "unused"));
}

/// Verifies bridge requirements owned only by a pruned builtin call disappear from checker metadata.
#[test]
fn prune_recomputes_builtin_required_libraries() {
    let (_, check) = prune(
        "<?php function unused(): string { return hash('sha256', 'value'); } echo 1;",
    );
    assert!(
        check
            .required_libraries
            .iter()
            .all(|library| library != "elephc_crypto")
    );
}

/// Verifies a pruned call that needed the mbstring runtime stops enabling it while a live
/// native UTF-8 check keeps the library linked for extension identity.
#[test]
fn prune_drops_runtime_bridge_owned_only_by_dead_calls() {
    let (_, check) = prune(
        "<?php function unused(string $text): void { echo mb_convert_encoding($text, 'UTF-8', 'SJIS'); } function valid(string $text): bool { return mb_check_encoding($text, 'UTF-8'); } var_dump(valid('Caffe'));",
    );
    assert!(
        check.required_libraries.iter().any(|library| library == "elephc_mbstring"),
        "the live native check keeps mbstring linked for extension identity"
    );
    assert!(
        check.runtime_bridge_libraries.iter().all(|library| library != "elephc_mbstring"),
        "only the pruned conversion reached the mbstring runtime"
    );
}

/// Verifies a live call that needs the mbstring runtime keeps it after dead-call pruning.
#[test]
fn prune_keeps_runtime_bridge_of_live_calls() {
    let (_, check) = prune(
        "<?php function unused(string $text): bool { return mb_check_encoding($text, 'UTF-8'); } echo mb_convert_encoding('Caffe', 'UTF-8', 'SJIS');",
    );
    assert!(
        check.runtime_bridge_libraries.iter().any(|library| library == "elephc_mbstring"),
        "the live conversion still reaches the mbstring runtime"
    );
}

/// Verifies a builtin returned as a declared `callable` literal keeps its bridge runtime next
/// to a dead direct call; invoking it through a variable is a dynamic call, which keeps every
/// function and so the direct call too.
#[test]
fn prune_keeps_runtime_bridge_of_returned_builtin_callable() {
    let (_, check) = prune(
        "<?php function unused(string $text): void { echo mb_convert_encoding($text, 'UTF-8', 'SJIS'); } function valid(string $text): bool { return mb_check_encoding($text, 'UTF-8'); } function pick(): callable { return 'mb_strlen'; } $f = pick(); var_dump(valid('Caffe'), $f('abc'));",
    );
    assert!(
        check.runtime_bridge_libraries.iter().any(|library| library == "elephc_mbstring"),
        "the live callable wrapper still reaches the mbstring runtime"
    );
}

/// Verifies a builtin string callback keeps its bridge linked when the only direct call that
/// required the same library is pruned.
#[test]
fn prune_keeps_library_of_builtin_string_callback() {
    let (_, check) = prune(
        "<?php function unused(string $text): int { return mb_strlen($text); } print_r(array_map('mb_strtoupper', ['a', 'b']));",
    );
    assert!(
        check.required_libraries.iter().any(|library| library == "elephc_mbstring"),
        "the live string callback still links mbstring"
    );
    assert!(
        check.runtime_bridge_libraries.iter().any(|library| library == "elephc_mbstring"),
        "the live string callback still reaches the mbstring runtime"
    );
}

/// Verifies named builtin arguments preserve a live conditional bridge after dead-call pruning.
#[test]
fn prune_normalizes_builtin_arguments_before_recomputing_libraries() {
    let (_, check) = prune(
        "<?php function unused(): void { fopen('https://example.com/dead', 'rb'); } fopen(mode: 'rb', filename: 'https://example.com/live');",
    );
    assert!(
        check
            .required_libraries
            .iter()
            .any(|library| library == "elephc_tls"),
        "the surviving named fopen call still requires the TLS bridge"
    );
}

/// Verifies `new static` retains an overriding constructor on a runtime-selected subclass.
#[test]
fn prune_new_static_keeps_descendant_constructor() {
    let (program, _) = prune(
        "<?php class BaseFactory { public static function make(): static { return new static(); } } class ChildFactory extends BaseFactory { public function __construct() { echo 'child'; } } ChildFactory::make();",
    );
    assert!(has_class(&program, "ChildFactory"));
    assert!(has_method(&program, "ChildFactory", "__construct"));
}

/// Verifies a dynamic method name retains every method on each live class.
#[test]
fn prune_keeps_all_methods_when_dynamic_method_hazard() {
    let (program, _) = prune(
        "<?php class T { public function keep(): int { return 1; } public function drop(): int { return 2; } } $t = new T(); $m = $argv[1]; echo $t->$m();",
    );
    assert!(has_method(&program, "T", "keep"));
    assert!(has_method(&program, "T", "drop"));
}

/// Verifies a dynamic dispatch hidden in a dead method does not retain live-class siblings.
#[test]
fn prune_ignores_dynamic_method_hazard_in_unreachable_method() {
    let (program, _) = prune(
        "<?php class T { public function keep(): int { return 1; } public function deadDispatch(string $name) { return $this->$name(); } public function drop(): int { return 2; } } $t = new T(); echo $t->keep();",
    );
    assert!(has_method(&program, "T", "keep"));
    assert!(!has_method(&program, "T", "deadDispatch"));
    assert!(!has_method(&program, "T", "drop"));
}

/// Verifies a dynamic dispatch in a reachable method still retains every live-class method.
#[test]
fn prune_propagates_dynamic_method_hazard_from_reachable_method() {
    let (program, _) = prune(
        "<?php class T { public function dispatch(string $name) { return $this->$name(); } public function target(): int { return 1; } public function sibling(): int { return 2; } } $t = new T(); echo $t->dispatch('target');",
    );
    assert!(has_method(&program, "T", "dispatch"));
    assert!(has_method(&program, "T", "target"));
    assert!(has_method(&program, "T", "sibling"));
}

/// Verifies a compiler-invoked protocol body still applies its dynamic-method hazard.
#[test]
fn prune_countable_protocol_body_propagates_dynamic_method_hazard() {
    let (program, _) = prune(
        "<?php class Items implements Countable { public function count(): int { $name = 'target'; $this->$name(); return 1; } public function target(): int { return 1; } public function unused(): int { return 2; } } echo count(new Items());",
    );
    assert!(has_method(&program, "Items", "count"));
    assert!(
        has_method(&program, "Items", "target"),
        "count() lowering executes count(), so $this->$name() must keep target"
    );
}

/// Verifies foreach-invoked Iterator methods still apply dynamic lookup in their bodies.
#[test]
fn prune_iterator_protocol_body_propagates_dynamic_method_hazard() {
    let (program, _) = prune(
        "<?php class Items implements Iterator { public function rewind(): void { $name = 'target'; $this->$name(); } public function current(): mixed { return 1; } public function key(): mixed { return 0; } public function next(): void {} public function valid(): bool { return false; } public function target(): void {} public function unused(): int { return 2; } } foreach (new Items() as $value) {}",
    );
    assert!(has_method(&program, "Items", "rewind"));
    assert!(
        has_method(&program, "Items", "target"),
        "foreach lowering executes rewind(), so $this->$name() must keep target"
    );
}

/// Verifies a live class retains methods required by compiler-injected interface contracts.
#[test]
fn prune_keeps_builtin_interface_method_on_live_class() {
    let (program, _) = prune(
        "<?php class Items implements Countable { public function count(): int { return 1; } public function unused(): int { return 2; } } new Items();",
    );
    assert!(has_method(&program, "Items", "count"));
    assert!(!has_method(&program, "Items", "unused"));
}

/// Verifies structural interface retention follows static edges without activating dynamic hazards.
#[test]
fn prune_structural_interface_method_does_not_widen_hazards() {
    let (program, _) = prune(
        "<?php function helper(): int { return 1; } interface Runner { public function run(string $name): int; } class T implements Runner { public function run(string $name): int { helper(); return $this->$name(); } public function unused(): int { return 2; } } new T();",
    );
    assert!(has_function(&program, "helper"));
    assert!(has_method(&program, "T", "run"));
    assert!(!has_method(&program, "T", "unused"));
}

/// Verifies a recorded backend-required prelude function survives without an AST reference.
#[test]
fn prune_keeps_recorded_backend_required_prelude_function() {
    let source = r#"<?php
function __elephc_array_rand(array $array, int $num = 1): mixed { return $num; }
function unused_prelude_helper(): int { return 1; }
echo "array_rand";
"#;
    let program = parse(source);
    let mut check = crate::types::check(&program).expect("fixture must type check");
    let mut inventory = PreludeInventory::new();
    inventory.record_program("random", &program);
    inventory.record_required_function("random", "__elephc_array_rand");
    let roots = HashSet::default();
    let program = prune_unreachable_declarations(
        program,
        &mut check,
        PruneOptions {
            inventory: &inventory,
            forced_groups: &roots,
            exported_functions: &roots,
            eval_forced: false,
        },
    );
    assert!(has_function(&program, "__elephc_array_rand"));
    assert!(!has_function(&program, "unused_prelude_helper"));
}

/// Verifies the same helper is pruned when no prelude records it as backend-required.
#[test]
fn prune_drops_unreferenced_prelude_function_without_a_required_record() {
    let source = r#"<?php
function __elephc_array_rand(array $array, int $num = 1): mixed { return $num; }
echo "array_rand";
"#;
    let program = parse(source);
    let mut check = crate::types::check(&program).expect("fixture must type check");
    let mut inventory = PreludeInventory::new();
    inventory.record_program("random", &program);
    let roots = HashSet::default();
    let program = prune_unreachable_declarations(
        program,
        &mut check,
        PruneOptions {
            inventory: &inventory,
            forced_groups: &roots,
            exported_functions: &roots,
            eval_forced: false,
        },
    );
    assert!(!has_function(&program, "__elephc_array_rand"));
}

/// Verifies explicitly marked compiler-owned closure dispatch does not pin sibling methods.
#[test]
fn prune_ignores_internal_prelude_closure_dispatch_hazard() {
    let program = parse(
        "<?php class T { public function dispatch(callable $callback) { return $callback(); } public function sibling(): int { return 2; } } $t = new T(); echo $t->dispatch(fn() => 1);",
    );
    let mut check = crate::types::check(&program).expect("fixture must type check");
    let mut inventory = PreludeInventory::new();
    inventory.record_program("test", &program);
    inventory.record_internal_callable_method("test", "T", "dispatch", false);
    let roots = HashSet::default();
    let program = prune_unreachable_declarations(
        program,
        &mut check,
        PruneOptions {
            inventory: &inventory,
            forced_groups: &roots,
            exported_functions: &roots,
            eval_forced: false,
        },
    );
    assert!(has_method(&program, "T", "dispatch"));
    assert!(!has_method(&program, "T", "sibling"));
}

/// Verifies a forced, array-iterating prelude body does not root the iterator protocol by name.
///
/// A `foreach` over an untyped parameter normally keeps every live class's `getIterator()`,
/// `current()`, ... because the value might be a user `Traversable`. A compiler-owned helper
/// declared `array_iteration_only` walks arrays, so its loop must not pin them.
#[test]
fn prune_array_iteration_only_prelude_does_not_root_iterator_protocol() {
    let prelude = parse("<?php function walk_rows($rows) { foreach ($rows as $row) { echo $row; } }");
    let user = parse(
        "<?php class Box { public function getIterator() { return 1; } public function other() { return 2; } } $box = new Box(); echo $box->other();",
    );
    let run = |array_only: bool| {
        let mut program = prelude.clone();
        program.extend(user.clone());
        let mut check = crate::types::check(&program).expect("fixture must type check");
        let mut inventory = PreludeInventory::new();
        inventory.record_program("test", &prelude);
        if array_only {
            inventory.record_array_iteration_only("test");
        }
        let forced: HashSet<String> = ["test".to_string()].into_iter().collect();
        let roots = HashSet::default();
        prune_unreachable_declarations(
            program,
            &mut check,
            PruneOptions {
                inventory: &inventory,
                forced_groups: &forced,
                exported_functions: &roots,
                eval_forced: false,
            },
        )
    };
    assert!(
        has_method(&run(false), "Box", "getIterator"),
        "an untyped foreach in a forced body must keep the protocol surface by name"
    );
    let pruned = run(true);
    assert!(!has_method(&pruned, "Box", "getIterator"));
    assert!(has_method(&pruned, "Box", "other"));
}

/// Verifies `method_exists` observes static declarations as well as instance methods.
#[test]
fn prune_keeps_static_method_for_literal_method_exists() {
    let (program, _) = prune(
        "<?php class T { public static function hidden(): int { return 1; } } echo method_exists('T', 'hidden') ? 'y' : 'n';",
    );
    assert!(has_method(&program, "T", "hidden"));
}

/// Verifies a static class alias retains its target's inherited callable surface for opaque code.
#[test]
fn prune_keeps_class_alias_target_method_hierarchy() {
    let (program, _) = prune_resolved(
        "<?php class ParentTarget { public function inherited(): int { return 1; } } class Target extends ParentTarget { public static function config(array $config): array { return $config; } } class_alias('Target', 'AliasTarget'); echo 'ok';",
    );
    assert!(has_method(&program, "Target", "config"));
    assert!(has_method(&program, "ParentTarget", "inherited"));
}

/// Verifies aliases declared in deferred methods still retain their target's callable hierarchy.
#[test]
fn prune_keeps_class_alias_target_methods_from_deferred_method() {
    let (program, _) = prune_resolved(
        "<?php class ParentTarget { public function inherited(): int { return 1; } } class Target extends ParentTarget { public static function config(array $config): array { return $config; } } class AliasRegistrar { public static function register(): void { class_alias('Target', 'AliasTarget'); } } echo 'ok';",
    );
    assert!(has_method(&program, "Target", "config"));
    assert!(has_method(&program, "ParentTarget", "inherited"));
}

/// Verifies a ReflectionClass class constant roots the reflected class's methods.
#[test]
fn prune_keeps_reflection_class_constant_target_methods() {
    let (program, _) = prune_resolved(
        "<?php class Target { public static function config(array $config): array { return $config; } } $reflection = new ReflectionClass(Target::class); echo $reflection->getMethod('config')->getName();",
    );
    assert!(has_method(&program, "Target", "config"));
}

/// Verifies instantiated classes retain static magic hooks such as `__set_state`.
#[test]
fn prune_keeps_static_magic_method_on_instantiated_class() {
    let (program, _) = prune(
        "<?php class T { public static function __set_state(array $values): T { return new T(); } public static function unused(): int { return 1; } } new T();",
    );
    assert!(has_method(&program, "T", "__set_state"));
    assert!(!has_method(&program, "T", "unused"));
}

/// Verifies any live class keeps its dynamic instance and static call hooks.
#[test]
fn prune_keeps_dynamic_call_magic_on_live_class() {
    let (program, _) = prune(
        "<?php class T { public function __call(string $name, array $args): string { return $name; } public static function __callStatic(string $name, array $args): string { return $name; } } echo T::missing();",
    );
    assert!(has_method(&program, "T", "__call"));
    assert!(has_method(&program, "T", "__callStatic"));
}

/// Verifies vtable-slot family seeding keeps the same methods on a lineage that mixes an
/// interface contract, a trait, an abstract parent and two concrete leaves.
///
/// This is the retained-set characterization pin for the `lineage root -> descendants` index that
/// replaced the per-pair `class_is_or_descends_from` scan in `graph::seed_vtable_slot_families`:
/// every live class sharing the slot keeps its override, and a method outside the lineage that
/// nothing calls is still pruned.
#[test]
fn prune_keeps_vtable_slot_family_across_interface_trait_and_abstract_parent() {
    let (program, _) = prune(
        "<?php interface Speaks { public function speak(): string; } trait Loud { public function shout(): string { return 'HI'; } } abstract class Animal implements Speaks { use Loud; public function speak(): string { return 'generic'; } } class Dog extends Animal { public function speak(): string { return 'woof'; } } class Cat extends Animal { public function speak(): string { return 'meow'; } } class Unrelated { public function speak(): string { return 'nope'; } public function unused(): string { return 'gone'; } } function greet(Animal $a): string { return $a->speak(); } echo greet(new Dog()); echo greet(new Cat()); $other = new Unrelated(); echo $other->speak();",
    );
    assert!(
        has_method(&program, "Dog", "speak"),
        "the called override survives",
    );
    assert!(
        has_method(&program, "Cat", "speak"),
        "the sibling sharing the same vtable slot survives",
    );
    assert!(
        has_method(&program, "Unrelated", "speak"),
        "an unrelated live receiver keeps the method it is called for",
    );
    assert!(
        !has_method(&program, "Unrelated", "unused"),
        "a method outside the lineage that nothing calls is still pruned",
    );
}

/// Verifies the curl prelude's dynamic-dispatch sites are exactly the two USER-callable ones.
///
/// THE CURL PRELUDE IS THE LARGEST DECLARATION SET THIS PASS IS EVER HANDED, and it is the
/// one prelude that registers NOTHING with `PreludeInventory::record_internal_callable_method`.
/// PDO registers four methods whose generic callable syntax only ever invokes closure
/// descriptors the prelude itself created, so clearing their dynamic hazards cannot delete a
/// user declaration. Curl's two sites are the opposite: `curl_setopt()` asks
/// `is_callable($value)` about the USER'S value, and `__elephc_curl_sync_read_slot`'s internal
/// dispatcher `call_user_func()`s the user's read callback. Their hazards are load-bearing —
/// see `curl_prelude::reachability_tests::a_string_named_curl_callback_survives_pruning` for
/// the callback that only they keep alive.
///
/// This list is the justification for that empty registration set, so it is checked rather
/// than remembered. A new `$callback()`, `$this->$name()` or `call_user_func()` in the prelude
/// fails here, which is the moment to ask PDO's question: does the site invoke only closures
/// the prelude created (register it) or a value the user supplied (leave the hazard alone)?
///
/// It also pins that NO curl class method carries a dynamic hazard at all. The registration
/// API is method-only, so a method-free hazard set is what makes "nothing to register" the
/// complete answer rather than a partial one.
#[test]
fn curl_prelude_dispatches_only_user_callables() {
    let program = parse("<?php $ch = curl_init('https://example.com'); echo curl_exec($ch);");
    let program = crate::autoload::collect_aliases(program).expect("alias collection failed");
    let mut inventory = PreludeInventory::new();
    let program = crate::curl_prelude::inject_if_used(program, true, &mut inventory);
    // The curl prelude's OpenBaseDir guard reads ini_get; the ini surface ships with the
    // injection the production pipeline adds for a program that references it.
    let program = crate::opcache_prelude::inject_ini_wrappers(
        program,
        crate::php_version::PhpVersion::default(),
        &[],
        &mut inventory,
    );
    let program = crate::name_resolver::resolve(program).expect("fixture must resolve");
    let program = crate::func_args::desugar(program).expect("fixture must desugar");
    let program = crate::optimize::fold_constants(program);
    let check = crate::types::check(&program).expect("fixture must type check");
    let signatures = super::usage::CallSignatureIndex::from_check_result(&check);

    let mut hazardous_functions: Vec<&str> = Vec::new();
    let mut hazardous_methods: Vec<String> = Vec::new();
    for statement in &program {
        match &statement.kind {
            StmtKind::FunctionDecl { name, .. } => {
                if has_dynamic_hazard(&super::usage::scan_function(statement, &signatures)) {
                    hazardous_functions.push(name.as_str());
                }
            }
            StmtKind::ClassDecl { name, methods, .. } => {
                for method in methods {
                    let usage = super::usage::scan_method(method, name, None, &signatures);
                    if has_dynamic_hazard(&usage) {
                        hazardous_methods.push(format!("{name}::{}", method.name));
                    }
                }
            }
            _ => {}
        }
    }

    hazardous_functions.sort_unstable();
    assert_eq!(
        hazardous_functions,
        [
            "__elephc_curl_push_invoke",
            "__elephc_curl_sync_read_slot",
            "curl_multi_setopt",
            "curl_setopt",
        ],
        "the curl prelude's dynamic-dispatch sites changed. `__elephc_curl_push_invoke` \
         dispatches the CURLMOPT_PUSHFUNCTION callable through `call_user_func()`, exactly \
         like the read dispatcher; `curl_multi_setopt` is listed because its \
         CURLMOPT_PUSHFUNCTION validation calls `is_callable()`, which the scanner treats \
         conservatively as a dynamic-function hazard."
    );
    assert!(
        hazardous_methods.is_empty(),
        "a curl class method now dispatches dynamically: {hazardous_methods:?} — \
         `record_internal_callable_method` registers METHODS, so this is the case that \
         would need one",
    );
}

/// Returns whether one scanned declaration widened any dynamic lookup class.
fn has_dynamic_hazard(usage: &super::usage::Usage) -> bool {
    usage.hazards.dynamic_function || usage.hazards.dynamic_method || usage.hazards.dynamic_class
}

/// A method call with no known receiver class asks for every class's signature of that method.
/// The answer comes from a per-name index in class order and shares the indexed signatures:
/// the previous form scanned the whole method table and deep-cloned each match per call site.
#[test]
fn receiverless_method_signatures_come_from_the_name_index() {
    let program = parse(
        "<?php class B { public function run(int $x) {} } class A { public function run(callable $f) {} public static function run2() {} }",
    );
    let program = crate::name_resolver::resolve(program).expect("fixture must resolve");
    let check = crate::types::check(&program).expect("fixture must type check");
    let signatures = super::usage::CallSignatureIndex::from_check_result(&check);

    let first = signatures.method(&HashSet::default(), "run", false);
    let second = signatures.method(&HashSet::default(), "run", false);
    assert_eq!(first.len(), 2);
    assert!(matches!(first[0].params[0].1, crate::types::PhpType::Callable | crate::types::PhpType::DeclaredCallable), "class `a` sorts first: {:?}", first[0].params);
    assert!(first.iter().zip(&second).all(|(left, right)| std::sync::Arc::ptr_eq(left, right)));
    assert!(signatures.method(&HashSet::default(), "run", true).is_empty());
    assert_eq!(signatures.method(&HashSet::default(), "run2", true).len(), 1);
}

/// The vtable-family walk is incremental: a method reached in a later fixed-point round, while
/// the live classes stay the same, is walked once, not once per remaining round. Here the
/// classes are live from the first round and `m1`, `m2`, `m3` are reached one round apart, so a
/// full walk per round would walk the early methods again each round. Every reachability test
/// also checks the incremental walk against a full one (`reach_verify` is always on in tests).
#[test]
fn prune_walks_each_vtable_method_once_while_the_classes_stay_the_same() {
    let source = r#"<?php
class Base { public function m1() { return $this->m2(); } public function m2() { return $this->m3(); } public function m3() { return 1; } }
class Child extends Base { public function m1() { return 2; } public function m2() { return 3; } public function m3() { return 4; } }
$o = $argc > 5 ? new Base() : new Child();
echo $o->m1();
"#;
    super::graph::VTABLE_WALKS.with(|walks| walks.set(0));
    let (program, _) = prune(source);
    let walks = super::graph::VTABLE_WALKS.with(|walks| walks.get());
    for method in ["m1", "m2", "m3"] {
        assert!(has_method(&program, "Base", method), "Base::{method}");
        assert!(has_method(&program, "Child", method), "Child::{method}");
    }
    eprintln!("VTABLE_WALKS={walks}");
    assert!(walks <= 6, "{walks} vtable walks for six methods");
}

/// A class that goes live in a later round is walked against the methods already walked, and
/// only it is: `Late` is instantiated from inside `Base::m1`, a round after `Base` and `Child`.
/// The incremental walk must still keep `Late`'s overrides (checked against a full walk by
/// `reach_verify` too).
#[test]
fn prune_walks_only_the_new_classes_for_methods_already_walked() {
    let source = r#"<?php
class Base { public function m1() { $late = new Late(); echo $late->m3(); return $this->m2(); } public function m2() { return 1; } public function m3() { return 7; } }
class Child extends Base { public function m1() { return 2; } public function m2() { return 3; } public function m3() { return 8; } }
class Late extends Base { public function m1() { return 5; } public function m2() { return 6; } public function m3() { return 9; } }
$o = $argc > 5 ? new Base() : new Child();
echo $o->m1();
"#;
    super::graph::VTABLE_WALKS.with(|walks| walks.set(0));
    let (program, _) = prune(source);
    let walks = super::graph::VTABLE_WALKS.with(|walks| walks.get());
    for class in ["Base", "Child", "Late"] {
        for method in ["m1", "m2", "m3"] {
            assert!(has_method(&program, class, method), "{class}::{method}");
        }
    }
    eprintln!("VTABLE_WALKS_LATE={walks}");
    assert!(walks <= 12, "{walks} vtable walks");
}

/// Every member of one vtable family shares a lineage root, so the family is walked once per
/// round, not once per member: eight overrides of `m` reached together cost one walk, where
/// walking each member found the same eight pairs eight times (a family of n cost n * n).
#[test]
fn prune_walks_a_vtable_family_once_not_once_per_member() {
    let mut source = String::from("<?php\nclass C0 { public function m() { return 0; } }\n");
    for index in 1..8 {
        source.push_str(&format!(
            "class C{index} extends C{} {{ public function m() {{ return {index}; }} }}\n",
            index - 1
        ));
    }
    source.push_str("$o = match ($argc) {");
    for index in 0..8 {
        source.push_str(&format!(" {index} => new C{index}(),"));
    }
    source.push_str(" default => new C0() };\necho $o->m();\n");
    super::graph::VTABLE_WALKS.with(|walks| walks.set(0));
    let (program, _) = prune(&source);
    let walks = super::graph::VTABLE_WALKS.with(|walks| walks.get());
    for index in 0..8 {
        assert!(has_method(&program, &format!("C{index}"), "m"), "C{index}::m");
    }
    eprintln!("VTABLE_WALKS_FAMILY={walks}");
    assert!(walks <= 3, "{walks} vtable walks for one family of eight members");
}

/// Object-only class probes do not retain unrelated classes through a dynamic-name hazard.
#[test]
fn scan_object_class_probes_preserve_class_pruning() {
    for source in [
        "<?php echo is_a($object, 'A');",
        "<?php echo is_a($object, 'A', false);",
        "<?php echo is_subclass_of($object, 'A', false);",
        "<?php $object = new A(); echo is_subclass_of($object, 'A');",
        "<?php echo is_a(new A(), 'A', true);",
        "<?php class A { public function check(): bool { return is_subclass_of($this, 'A'); } }",
        "<?php echo is_a(allow_string: false, class: 'A', object_or_class: $object);",
    ] {
        let usage = scan_program(&parse(source));
        assert!(!usage.hazards.dynamic_class, "{source}");
        assert!(usage.classes.contains(&php_symbol_key("A")), "{source}");
    }
    for probe in ["is_a($object, 'A')", "is_subclass_of($object, 'A')"] {
        let source = format!("<?php class A {{}} class Unused {{}} $object = new A(); var_dump({probe});");
        let (program, _) = prune(&source);
        assert!(!has_class(&program, "Unused"), "{probe}");
    }
}

/// String-enabled probes still conservatively retain dynamically selected class declarations.
#[test]
fn scan_string_class_probes_keep_dynamic_lookup_hazards() {
    for source in [
        "<?php echo is_a($argv[1], 'A', true);",
        "<?php echo is_subclass_of($argv[1], 'A');",
    ] {
        assert!(scan_program(&parse(source)).hazards.dynamic_class, "{source}");
    }
    let usage = scan_program(&parse("<?php echo is_a('Child', 'Base', true);"));
    assert!(!usage.hazards.dynamic_class);
    assert!(usage.classes.contains(&php_symbol_key("Child")));
    assert!(usage.classes.contains(&php_symbol_key("Base")));
}

/// Verifies a `$f(...)` call through a variable bound only to known callables keeps those
/// targets and prunes an unrelated declared function.
#[test]
fn prune_closure_call_through_known_bindings_keeps_only_its_targets() {
    for source in [
        "<?php function kept($x) { return $x; } function unrelated() { return 1; } $f = kept(...); echo $f(1);",
        "<?php function kept($x) { return $x; } function unrelated() { return 1; } $f = kept(...); $g = $f; echo $g(1);",
        "<?php function kept($x) { return $x; } function other($x) { return $x; } function unrelated() { return 1; } $f = $argc > 1 ? kept(...) : other(...); echo $f(1);",
        "<?php function unrelated() { return 1; } $f = function ($x) { return $x; }; echo $f(1);",
    ] {
        let (program, _) = prune(source);
        assert!(!has_function(&program, "unrelated"), "{source}");
    }
    let (program, _) = prune(
        "<?php function kept($x) { return $x; } function unrelated() { return 1; } $f = kept(...); echo $f(1);",
    );
    assert!(has_function(&program, "kept"));
}

/// Verifies a `$f(...)` call whose variable has an opaque binding, is a parameter, is passed to
/// another call, or can be rebound from another scope keeps every declared function.
#[test]
fn prune_closure_call_through_opaque_bindings_keeps_every_function() {
    for source in [
        "<?php function unrelated() { return 1; } $f = $argv[1]; echo $f(1);",
        "<?php function unrelated() { return 1; } function run($cb) { return $cb(1); } echo run('strlen');",
        "<?php function unrelated() { return 1; } $f = strlen(...); $f = $argv[1]; echo $f('x');",
        "<?php function unrelated() { return 1; } $f = strlen(...); $g = $argv[1]; $f = $g; echo $f('x');",
        "<?php function unrelated() { return 1; } $f = strlen(...); extract($_GET); echo $f('x');",
        "<?php function unrelated() { return 1; } function rebind() { global $f; $f = $_GET['f']; } $f = strlen(...); rebind(); echo $f('x');",
        "<?php function unrelated() { return 1; } function rebind() { $GLOBALS['f'] = $_GET['f']; } $f = strlen(...); rebind(); echo $f('x');",
        "<?php function unrelated() { return 1; } $f = strlen(...); $swap = function (&$slot) { $slot = $_GET['f']; }; $swap($f); echo $f('x');",
    ] {
        let (program, _) = prune(source);
        assert!(has_function(&program, "unrelated"), "{source}");
    }
}
