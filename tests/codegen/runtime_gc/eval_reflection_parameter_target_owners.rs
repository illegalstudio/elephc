//! Purpose:
//! Heap-clean regressions for `ReflectionParameter` built from an array callable inside eval.
//!
//! Called from:
//! - The runtime GC integration suite.
//!
//! Key details:
//! - Each case runs twenty constructions in a fresh process and requires a clean heap.
//! - The `[class, method]` target array yields an index and an element lease per read; the
//!   success path, the object receiver path and the `ReflectionException` path must retire both.

use crate::support::compile_and_run_with_heap_debug_per_argv;

/// Array-callable parameter targets retire their index and element leases on every exit.
#[test]
fn test_dynamic_eval_reflection_parameter_array_target_releases_owners() {
    let program = r#"<?php
class OwnerFixture {
    public function method(int $value = 1): string { return 'result'; }
}
eval($argv[1]);
"#;
    let cases = [
        ("for ($i=0;$i<20;$i++) { $p=new ReflectionParameter(['OwnerFixture', 'method'], 0); echo $p->getName(), '|'; unset($p); }", "value|".repeat(20)),
        ("$receiver=new OwnerFixture(); for ($i=0;$i<20;$i++) { $p=new ReflectionParameter([$receiver, 'method'], 0); echo $p->getName(), '|'; unset($p); } unset($receiver);", "value|".repeat(20)),
        ("for ($i=0;$i<20;$i++) { try { new ReflectionParameter(['OwnerFixture', 'method'], 99); } catch (ReflectionException $e) { echo 'caught|'; unset($e); } }", "caught|".repeat(20)),
    ];
    let arguments = cases.iter().map(|(source, _)| vec![*source]).collect::<Vec<_>>();
    let argvs = arguments.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let outputs = compile_and_run_with_heap_debug_per_argv(program, &argvs);
    for (output, (source, expected)) in outputs.iter().zip(cases) {
        assert!(output.success, "{source}\n{}", output.stderr);
        assert_eq!(output.stdout, expected, "{source}");
        assert!(output.stderr.contains("leak summary: clean"), "{source}\n{}", output.stderr);
    }
}
