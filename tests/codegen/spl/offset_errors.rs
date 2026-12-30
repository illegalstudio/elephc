//! Purpose:
//! Heap regressions for SPL offset rejection messages outside concat scratch capacity.
//!
//! Called from:
//! - The codegen integration harness through `codegen::spl`.
//!
//! Key details:
//! - Large class names force both intermediate message concatenations onto the heap.

use crate::support::compile_and_run_with_heap_debug;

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

/// `isset()`/`empty()`/`??` on an untyped SPL container call `offsetExists()` first:
/// out-of-range indexes are absent instead of throwing, while a non-integer offset
/// still throws and an ordinary read still throws. Issue #3317; host-verified on PHP 8.5.
#[test]
fn test_mixed_spl_container_isset_empty_coalesce_use_offset_exists() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function probe($c): void {
    var_dump(isset($c[5]));
    var_dump(empty($c[5]));
    var_dump($c[5] ?? "dflt");
    try { var_dump(isset($c["x"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
$f = new SplFixedArray(2);
$f[0] = 10;
probe($f);
var_dump(isset($f[0]), isset($f[1]));
try { var_dump($f[5]); } catch (Throwable $e) { echo "read: ", get_class($e), ": ", $e->getMessage(), "\n"; }
$d = new SplDoublyLinkedList();
$d->push(7);
probe($d);
var_dump(isset($d[0]), isset($d[5]));
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(false)\nbool(true)\nstring(4) \"dflt\"\nTypeError: Cannot access offset of type string on SplFixedArray\nbool(true)\nbool(false)\nread: OutOfBoundsException: Index invalid or out of range\nbool(false)\nbool(true)\nstring(4) \"dflt\"\nTypeError: SplDoublyLinkedList::offsetExists(): Argument #1 ($index) must be of type int, string given\nbool(true)\nbool(false)\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
