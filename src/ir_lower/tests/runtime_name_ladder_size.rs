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

/// Source of a typed base class whose runtime-name write faces `classes` subclasses, each declaring a
/// nullable-int property and a string property of its own.
fn typed_set_program(classes: usize) -> String {
    let mut source = String::from(
        "<?php\nabstract class Base { public int $shared = 0;\n\
         public function typedSet(Base $o, string $k, int $v): void { $o->$k = $v; } }\n",
    );
    for index in 0..classes {
        source.push_str(&format!(
            "class Sub{index} extends Base {{ public ?int $pub{index} = null; public string $name{index} = 'n'; }}\n"
        ));
    }
    source.push_str("$b = new Sub0(); $b->typedSet($b, 'pub0', 1);\n");
    source
}

/// The coercion arms of a typed-property store live in one helper per declared type, so the receiver's
/// method keeps a call per property row and grows by a bounded number of lines per class.
fn verify_typed_receiver_set_rows_are_bounded(target: &str) {
    let symbol = crate::names::method_symbol("Base", "typedset");
    let lines_of = |source: &str, target: &str, symbol: &str| {
        let assembly = ladder_assembly(source, target);
        assembly.split_once(&format!("{symbol}:\n")).expect("method body").1
            .split(".globl").next().unwrap().to_string()
    };
    let lines = |classes: usize| {
        let body = lines_of(&typed_set_program(classes), target, &symbol);
        assert!(body.contains("typed_prop_coerce"), "{target}: the site must call the coercion helper");
        for inline in ["__rt_str_to_number", "__rt_str_numeric_value"] {
            assert!(!body.contains(inline), "{target}: coercion arm `{inline}` is back at the store site");
        }
        body.lines().count()
    };
    let (small, large) = (lines(8), lines(32));
    // A site with enough rows answers them from a data table, so 32 classes can come out SMALLER than
    // 8 (the short ladder keeps its inline probes): only growth is bounded.
    let per_class = large.saturating_sub(small) / 24;
    // Two property rows per class (about 50 lines each: dispatch, one store call, the slot store).
    // Before the shared coercion helper and the module tail a class cost 230 lines.
    assert!(per_class <= 140, "{target}: {per_class} lines per class (8 -> {small}, 32 -> {large})");
    // The per-class hash arm lives in the module-wide tail, not at the site.
    assert!(!lines_of(&typed_set_program(32), target, &symbol).contains("dyn_prop_set_hash_"),
        "{target}: a per-class hash arm is back at the store site");
}

supported_target_cases!(typed_receiver_set_rows_are_bounded, verify_typed_receiver_set_rows_are_bounded);
