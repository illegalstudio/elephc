//! Purpose:
//! Pins the size of runtime-name property ladders on a base class with many subclasses.
//!
//! Called from:
//! - AST-to-EIR emitter CI for all five supported targets.
//!
//! Key details:
//! - Counter-based, never time or memory: a ladder over a base class with N subclasses must grow
//!   linearly with N, not with N x N (one arm per name per class).

/// Lowers `source` for `target` and returns the user assembly.
fn ladder_assembly(source: &str, target: &str) -> String {
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap()
}

/// Source of a typed base class whose runtime-name write and removal sites face `classes`
/// subclasses, each declaring a private property of its own name and sharing one public one.
fn base_with_subclasses(classes: usize) -> String {
    let mut source = String::from(
        "<?php\nclass Base { public int $shared = 0;\n\
         public function set(string $n, mixed $v): void { $this->$n = $v; }\n\
         public function drop(string $n): void { unset($this->$n); } }\n",
    );
    for index in 0..classes {
        source.push_str(&format!(
            "class Sub{index} extends Base {{ private int $own{index} = {index}; }}\n"
        ));
    }
    source.push_str("$b = new Sub0(); $b->set('shared', 1); $b->drop('shared');\n");
    source
}

/// Number of assembly lines of the method labelled `symbol` up to the next global directive.
fn method_lines(assembly: &str, symbol: &str) -> usize {
    let (_, tail) = assembly.split_once(&format!("{symbol}:\n")).expect("method body");
    tail.split(".globl").next().unwrap().lines().count()
}

/// Adding subclasses that only hold a private name of their own adds no name x class arms.
fn verify_runtime_name_ladders_grow_linearly(target: &str) {
    for method in ["set", "drop"] {
        let symbol = crate::names::method_symbol("Base", method);
        let small = method_lines(&ladder_assembly(&base_with_subclasses(8), target), &symbol);
        let large = method_lines(&ladder_assembly(&base_with_subclasses(32), target), &symbol);
        // Four times the classes: a linear ladder is about four times larger, a quadratic one
        // about sixteen times. The bound leaves room for the fixed prologue and epilogue.
        assert!(
            large < small * 6,
            "{target}: Base::{method} grew from {small} to {large} lines for 8 -> 32 subclasses"
        );
    }
}

supported_target_cases!(runtime_name_ladders_grow_linearly, verify_runtime_name_ladders_grow_linearly);

/// Source of `classes` siblings under one base with a protected member, each with a private and a
/// protected property of its own, whose methods read, write and remove a runtime-named property of
/// a boxed receiver.
fn scoped_helpers_program(classes: usize) -> String {
    let mut source = String::from("<?php\nclass Base { protected int $bag = 1; }\n");
    for index in 0..classes {
        source.push_str(&format!(
            "class Sub{index} extends Base {{ private int $own{index} = {index}; protected int $peer{index} = 1;\n\
             public function read(mixed $o, string $n): mixed {{ return $o->$n; }}\n\
             public function write(mixed $o, string $n, mixed $v): void {{ $o->$n = $v; }}\n\
             public function drop(mixed $o, string $n): void {{ unset($o->$n); }} }}\n"
        ));
    }
    source.push_str("$s = new Sub0(); $s->read($s, 'bag'); $s->write($s, 'bag', 2); $s->drop($s, 'bag');\n");
    source
}

/// Scoped runtime-name helpers of sibling classes share their family part, so a program with four
/// times the classes is about four times larger, not sixteen.
fn verify_scoped_helpers_share_family_pairs(target: &str) {
    let small = ladder_assembly(&scoped_helpers_program(8), target).lines().count();
    let large = ladder_assembly(&scoped_helpers_program(32), target).lines().count();
    assert!(
        large < small * 7,
        "{target}: program grew from {small} to {large} lines for 8 -> 32 sibling scopes"
    );
}

supported_target_cases!(scoped_helpers_share_family_pairs, verify_scoped_helpers_share_family_pairs);
