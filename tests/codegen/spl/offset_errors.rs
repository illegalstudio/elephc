//! Purpose:
//! Heap regressions for SPL offset rejection messages outside concat scratch capacity.
//!
//! Called from:
//! - The codegen integration harness through `codegen::spl`.
//!
//! Key details:
//! - Large class names force both intermediate message concatenations onto the heap.

use crate::support::{compile_and_run, compile_and_run_with_heap_debug};

/// Repeated caught offset errors retire large intermediate and final message allocations.
#[test]
fn test_spl_offset_large_class_error_message_is_heap_clean() {
    let class_name = format!("Offset{}", "X".repeat(65_536));
    let source = format!(r#"<?php
class {class_name} {{}}
$offset = new {class_name}();
    $fixed = new SplFixedArray(1);
    $list = new SplDoublyLinkedList();
    for ($i = 0; $i < 3; $i++) {{
        try {{ $fixed->offsetSet($offset, 1); }}
        catch (TypeError $error) {{ echo get_class($error), ":", strlen($error->getMessage()), "\n"; unset($error); }}
        try {{ $list->offsetSet($offset, 1); }}
        catch (TypeError $error) {{ echo get_class($error), ":", strlen($error->getMessage()), "\n"; unset($error); }}
    }}
    unset($fixed, $list);

unset($offset);
"#);
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "TypeError:65588\nTypeError:65625\n".repeat(3));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The `[]` append operator on a mixed SplFixedArray throws `Error`
/// ("[] operator not supported for SplFixedArray"), not a TypeError, while keyed
/// writes keep their usual errors. Verified against PHP 8.5 host.
#[test]
fn test_spl_fixed_array_append_operator_throws_error_and_stays_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function add(mixed $m, mixed $v): void {
    try { $m[] = $v; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
add(new SplFixedArray(1), 2);
$f = new SplFixedArray(2);
$f[0] = 7;
echo "get0=", $f[0], "\n";
try { $f["a"] = 1; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { $f[5] = 1; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
add($f, 9);
echo "count=", count($f), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "Error: [] operator not supported for SplFixedArray\n\
         get0=7\n\
         TypeError: Cannot access offset of type string on SplFixedArray\n\
         OutOfBoundsException: Index invalid or out of range\n\
         Error: [] operator not supported for SplFixedArray\n\
         count=2\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An explicit `offsetSet(null, $v)` call is not the append operator: PHP keeps the
/// `TypeError: Cannot access offset of type null on SplFixedArray` for it.
#[test]
fn test_spl_fixed_array_explicit_offset_set_null_keeps_type_error() {
    let out = compile_and_run(
        r#"<?php
$f = new SplFixedArray(1);
try { $f->offsetSet(null, 3); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { $f->offsetSet(0, 42); echo "ok ", $f[0], "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "TypeError: Cannot access offset of type null on SplFixedArray\nok 42\n"
    );
}
