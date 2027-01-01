//! Purpose:
//! Preserves the owners of an `ArrayAccess` subscript read on every supported target.
//!
//! Called from:
//! - The AST-to-EIR ownership regression suite.
//!
//! Key details:
//! - The read is an untyped runtime call whose string result is caller-owned.
//! - An owned offset stays rooted while a user `offsetGet()` can throw.

use crate::ir::Op;

/// The returned string has a real release and the boxed offset is rooted across the call.
#[test]
fn array_access_reads_release_results_and_root_offsets_on_all_targets() {
    let source = r#"<?php
class OwnerBag implements ArrayAccess {
    public function offsetExists(mixed $key): bool { return true; }
    public function offsetGet(mixed $key): string { return "v" . $key; }
    public function offsetSet(mixed $key, mixed $value): void {}
    public function offsetUnset(mixed $key): void {}
}
function ownerKey(int $n): mixed { return $n; }
function dropOwnerRead(OwnerBag $bag): void { $bag[ownerKey(1)]; }
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "dropOwnerRead").unwrap();
        let read = function.instructions.iter().position(|inst| inst.is_runtime_subscript_read())
            .expect("the subscript lowers to an untyped runtime read");
        let result = function.instructions[read].result.unwrap();
        assert!(!function.instructions[read].string_release_is_noop(),
            "{target}: the returned string owns releasable storage");
        assert!(function.instructions[read + 1..].iter().any(|inst|
            inst.op == Op::Release && inst.operands == [result]),
            "{target}: a discarded result is released");
        assert!(function.instructions[..read].iter().any(|inst| inst.op == Op::PushCallOperandOwner),
            "{target}: the owned offset is rooted before the call");
        assert!(function.instructions[read + 1..].iter().any(|inst| inst.op == Op::PopCallOperandOwner),
            "{target}: the offset root is detached after the call");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let body = assembly.split("dropOwnerRead").skip(1).collect::<String>();
        assert!(body.contains("__rt_heap_free_safe"), "{target}: the release reaches the heap");
    }
}
