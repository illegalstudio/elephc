//! Purpose:
//! Pins that the module's class table does not keep a second copy of every method body.
//!
//! Called from:
//! - The all-target AST-to-EIR call regression suite.
//!
//! Key details:
//! - Each `ClassInfo::method_decls` entry owns its method's AST body; the module's clone used to
//!   carry them all through lowering (a second copy of the framework's method ASTs). Lowering reads
//!   bodies from the checker's table, so the module keeps only `__debugInfo` and one-statement
//!   `return $this->property;` getters, which later passes still read.
//! - The assertions count statements, never bytes.

/// A class whose methods have large, small and getter bodies lowers with only the readable ones kept.
fn verify_module_class_table_drops_method_bodies(target: &str) {
    let source = r#"<?php
class Holder {
    private int $value = 3;
    public function getValue() { return $this->value; }
    public function work(int $n): int { $a = $n + 1; $b = $a * 2; return $b - 1; }
    public function __debugInfo() { $x = 1; return ['x' => $x]; }
}
$h = new Holder();
echo $h->getValue() + $h->work(2);
var_dump($h);
"#;
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    let info = module.class_infos.get("Holder").expect("Holder class info");
    let body_len = |name: &str| info.method_decls.iter()
        .find(|method| method.name.eq_ignore_ascii_case(name)).map(|method| method.body.len());
    assert_eq!(body_len("work"), Some(0), "{target}: an ordinary body is not kept in the module");
    assert_eq!(body_len("getValue"), Some(1), "{target}: a direct getter body stays readable");
    assert_eq!(body_len("__debugInfo"), Some(2), "{target}: __debugInfo keeps its body");
    assert!(info.method_decls.iter().any(|method| method.name == "work"),
        "{target}: the declaration itself (name, parameters) stays");
}

supported_target_cases!(module_class_table_drops_method_bodies, verify_module_class_table_drops_method_bodies);

/// Cloning a checked class table shares every method declaration: the checker clones its whole
/// class table at the start of each method pass and keeps several of those clones, which used to
/// duplicate every method body each time.
#[test]
fn cloning_the_class_table_shares_method_declarations() {
    let source = "<?php class Holder { public function work(int $n): int { $a = $n + 1; return $a * 2; } }\n$h = new Holder();\necho $h->work(2);\n";
    let tokens = crate::lexer::tokenize(source).expect("tokenize");
    let program = crate::parser::parse(&tokens).expect("parse");
    let checked = crate::types::checker::check_types(&program,
        crate::codegen::platform::Target::parse("macos-aarch64").unwrap()).expect("check");
    let original = checked.classes.get("Holder").expect("Holder");
    let copy = original.clone();
    assert!(!original.method_decls.is_empty());
    for (left, right) in original.method_decls.iter().zip(&copy.method_decls) {
        assert!(std::sync::Arc::ptr_eq(left, right), "a cloned class table must not copy method bodies");
    }
}
