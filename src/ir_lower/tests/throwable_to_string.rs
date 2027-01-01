//! Purpose:
//! Verifies the builtin Throwable `__toString` bodies and the frames their traces need.
//!
//! Called from:
//! - The AST-to-EIR regression tests on every supported target.
//!
//! Key details:
//! - String conversions reach the method symbol, the vtable or `_class_tostring_ptrs`; all of
//!   them need a real body, even in programs that name no exception class.

use super::*;
use crate::ir::{Immediate, Op, RuntimeCallTarget};

const TARGETS: [&str; 5] =
    ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

/// Lowers one fixture for a named target.
fn lower_for(source: &str, name: &str) -> crate::ir::Module {
    lower_source_at_for_target(
        source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
    )
}

/// Both root classes carry one body that returns an owned string, and its symbol is defined.
#[test]
fn builtin_throwables_have_to_string_bodies_on_all_targets() {
    let source = "<?php function show(mixed $v): void { echo $v; } show(new RuntimeException('x'));";
    for name in TARGETS {
        let module = lower_for(source, name);
        for class in ["Error", "Exception"] {
            let owner = format!("{class}::__toString");
            let body = module.class_methods.iter()
                .find(|function| function.name.eq_ignore_ascii_case(&owner))
                .unwrap_or_else(|| panic!("{name}: {owner} has no body"));
            let text = body.instructions.iter().find(|inst| inst.op == Op::RuntimeCall
                && inst.immediate == Some(Immediate::RuntimeCall(RuntimeCallTarget::ThrowableToString)))
                .unwrap_or_else(|| panic!("{name}: {owner} must render the full text"));
            assert!(text.result_ownership.may_require_release(), "{name}: {owner}");
        }
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        for class in ["Error", "Exception"] {
            let symbol = crate::names::method_symbol(class, "__tostring");
            assert!(assembly.contains(&format!("{symbol}:\n")), "{name}: {symbol} is undefined");
        }
        assert!(assembly.contains("__rt_throwable_to_string"), "{name}");
    }
}

/// A program can read a trace through a direct call, a typed conversion, or an unknown value it
/// may have caught or created; throwing alone does not count.
#[test]
fn trace_readers_are_recognized() {
    let guard = "function g(int $n): int { if ($n > 5) { throw new RuntimeException('x'); } return $n; }";
    for (reads, body) in [
        (false, "echo g($argc);"),
        (false, "function m(mixed $v): void { echo $v; } m(g($argc));"),
        (false, "try { g($argc); } catch (Exception $e) { echo $e->getMessage(); }"),
        (true, "try { g($argc); } catch (Exception $e) { echo $e->getTraceAsString(); }"),
        (true, "try { g($argc); } catch (Exception $e) { echo $e; }"),
        (true, "function m(mixed $v): void { echo $v; } try { g($argc); } catch (Exception $e) { m($e); }"),
        (true, "function m(mixed $v): void { echo $v; } m(new Exception('y'));"),
        (true, "try { g($argc); } catch (Exception $e) { printf('%s', $e); }"),
        (true, "try { g($argc); } catch (Exception $e) { vprintf('%s', [$e]); }"),
        (true, "try { g($argc); } catch (Exception $e) { fprintf(STDOUT, '%s', $e); }"),
        (true, "try { g($argc); } catch (Exception $e) { vfprintf(STDOUT, '%s', [$e]); }"),
        (true, "try { g($argc); } catch (Exception $e) { print_r(array_map('strval', [$e])); }"),
        (false, "try { g($argc); } catch (Exception $e) { printf('%s', $e->getMessage()); }"),
        (true, "set_exception_handler(function ($e) { echo $e; }); g($argc);"),
        (true, "function s(Throwable $v): string { return \"$v\"; } echo s(new Error('y'));"),
    ] {
        let module = lower_for(&format!("<?php {guard} {body}"), "linux-x86_64");
        assert_eq!(module.reads_throwable_traces(), reads, "{body}");
    }
}

/// A callable that names a trace method reads the trace, even without a direct call. An indirect
/// call also links the tokenizer prelude, whose own conversions would hide a missed callable, so
/// only the bodies the fixture declares are kept.
#[test]
fn callables_naming_trace_methods_are_trace_readers() {
    for (reads, body) in [
        (false, "function s(Exception $e): string { $f = $e->getMessage(...); return $f(); } echo s(new Exception('y'));"),
        (true, "function s(Exception $e): string { $f = $e->__toString(...); return $f(); } echo s(new Exception('y'));"),
        (true, "function s(Exception $e): string { $f = $e->GetTraceAsString(...); return $f(); } echo s(new Exception('y'));"),
        (true, "function s(callable $f): string { return $f(); } echo s([new Exception('y'), 'getTraceAsString']);"),
    ] {
        let mut module = lower_for(&format!("<?php {body}"), "linux-x86_64");
        module.functions.retain(|function| function.name == "s" || function.flags.is_main);
        module.class_methods.clear();
        assert_eq!(module.reads_throwable_traces(), reads, "{body}");
    }
}

/// The inliner keeps a raising callee's frame exactly when the program can print its trace.
#[test]
fn raising_callees_keep_their_frame_when_a_trace_can_be_read() {
    let source = |reader: &str| format!(
        "<?php final class Guard {{ public function check(int $n): int {{ if ($n > 5) {{ throw new OverflowException('x'); }} return $n; }} }}
function run(Guard $g, int $n): int {{ return $g->check($n); }}
try {{ echo run(new Guard(), $argc); }} catch (Exception $e) {{ echo $e->{reader}(); }}"
    );
    for name in TARGETS {
        for (reader, keeps) in [("getMessage", false), ("getTraceAsString", true)] {
            let mut module = lower_for(&source(reader), name);
            crate::ir_passes::optimize_module(&mut module);
            let run = module.functions.iter().find(|function| function.name == "run").unwrap();
            let calls = run.blocks.iter().flat_map(|block| &block.instructions)
                .filter_map(|&id| run.instruction(id))
                .any(|inst| inst.op == Op::MethodCall);
            assert_eq!(calls, keeps, "{name}: {reader}");
        }
    }
}
