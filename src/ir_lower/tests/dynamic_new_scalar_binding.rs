//! Purpose:
//! EIR shape coverage for `new $class(...)` binding its arguments per candidate class.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Each class arm carries its own constructor's scalar binding (`ScalarParamGuard` for a plain
//!   scalar, `ScalarParamBind` for `?int`), naming that class in the `TypeError` message; the
//!   guard's mode letter is the declared type (lowercase in coercive mode).

use crate::ir::{Immediate, Op};

/// Returns the data string of every scalar-binding instruction of `{main}` with `op`.
fn binding_messages(module: &crate::ir::Module, op: Op) -> Vec<String> {
    let main = module.functions.iter().find(|function| function.name == "{main}").expect("main");
    main.instructions.iter()
        .filter(|inst| inst.op == op)
        .filter_map(|inst| match inst.immediate {
            Some(Immediate::Data(id)) => module.data.strings.get(id.as_raw() as usize).cloned(),
            _ => None,
        })
        .collect()
}

/// Verifies one dynamic `new` with a string argument gets one binding per candidate class,
/// each with that class's declared type, while a class whose constructor accepts the value
/// unchanged (untyped `$v`) gets none.
#[test]
fn dynamic_new_binds_each_candidate_constructor_with_its_own_signature() {
    let module = super::lower_source(
        r#"<?php
class P { function __construct(public int $n) {} }
class F { function __construct(public float $f) {} }
class N { function __construct(public ?int $v) {} }
class U { function __construct(public $v) {} }
$c = $argv[0];
$s = "7" . $c;
var_dump(new $c($s));
"#,
    );
    let guards = binding_messages(&module, Op::ScalarParamGuard);
    let binds = binding_messages(&module, Op::ScalarParamBind);
    let has = |messages: &[String], mode: &str, prefix: &str| messages.iter()
        .any(|message| message.starts_with(mode) && message.contains(prefix));
    assert!(has(&guards, "i\u{1f}", "P::__construct(): Argument #1 ($n) must be of type int, "), "{guards:?}");
    assert!(has(&guards, "f\u{1f}", "F::__construct(): Argument #1 ($f) must be of type float, "), "{guards:?}");
    assert!(has(&binds, "w\u{1f}in\u{1f}", "N::__construct(): Argument #1 ($v) must be of type ?int, "), "{binds:?}");
    assert!(!guards.iter().chain(&binds).any(|message| message.contains("U::__construct")));
    assert_eq!(guards.len(), 2, "{guards:?}");
    assert_eq!(binds.len(), 1, "{binds:?}");
}

/// Verifies a site whose arguments already match every candidate's declared types keeps the
/// generic dynamic-new opcode alone (no per-class arms, no binding).
#[test]
fn dynamic_new_with_matching_arguments_keeps_the_generic_opcode() {
    let module = super::lower_source(
        r#"<?php
class P { function __construct(public int $n) {} }
class T { function __construct(public string $s, public int $n) {} }
$c = $argv[0];
var_dump(new $c(strlen($c)), new $c(5));
"#,
    );
    let main = module.functions.iter().find(|function| function.name == "{main}").expect("main");
    assert!(main.instructions.iter().all(|inst| inst.op != Op::ObjectNew));
    assert!(binding_messages(&module, Op::ScalarParamGuard).is_empty());
}
