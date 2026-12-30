//! Purpose:
//! Tests for resource scope-cleanup: auto-free of Mixed-boxed resources when
//! their owning variable leaves scope without explicit close/finalize.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Each test compiles inline PHP and asserts stdout.
//! - Tests verify that unfinalized HashContext handles and unclosed native
//!   stream fds are cleaned up without crashing or double-freeing.

use crate::support::*;

/// A fresh stream result retires its filename argument independently of its resource box.
#[test]
fn test_fopen_filename_heap_ownership() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$path = tempnam(sys_get_temp_dir(), "finfo");
file_put_contents($path, "hello");
$stream = fopen($path, "rb");
$value = stream_get_contents($stream, 7340032);
echo $value, "\n";
fclose($stream);
unlink($path);
unset($value, $stream, $path);
"#);
    assert_eq!(out.stdout, "hello\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies that a HashContext never finalized is auto-freed at scope exit
/// through `__rt_mixed_free_deep` tag-9 kind-2 → `__rt_hash_ctx_free`.
#[test]
fn test_hash_context_auto_freed_on_scope_exit() {
    let out = compile_and_run(
        r#"<?php
$ctx = hash_init("sha256");
hash_update($ctx, "hello");
// No hash_final() — the context should be auto-freed at scope exit.
echo "done\n";
"#,
    );
    assert_eq!(out, "done\n");
}

/// Verifies that an explicitly finalized context still works and does not
/// crash when the Mixed box is later released (double-free guard).
#[test]
fn test_hash_context_explicit_final_then_scope_exit() {
    let out = compile_and_run(
        r#"<?php
$ctx = hash_init("sha256");
hash_update($ctx, "hello");
echo hash_final($ctx);
echo "\n";
"#,
    );
    // sha256("hello") = 2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
    assert_eq!(
        out,
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824\n"
    );
}

/// Verifies that a HashContext local in a function is auto-freed at return
/// via epilogue cleanup (Mixed box decref → __rt_mixed_free_deep → kind-2).
#[test]
fn test_hash_context_in_function_auto_freed() {
    let out = compile_and_run(
        r#"<?php
function leak_ctx(): void {
    $ctx = hash_init("md5");
    hash_update($ctx, "data");
    // No hash_final — auto-freed when $ctx goes out of scope at return.
}
leak_ctx();
echo "ok\n";
"#,
    );
    assert_eq!(out, "ok\n");
}

/// Verifies that aliasing a HashContext ($b = $a) does not double-free: the
/// Mixed box refcount keeps both aliases alive, only the last release frees.
#[test]
fn test_hash_context_alias_no_double_free() {
    let out = compile_and_run(
        r#"<?php
$a = hash_init("sha256");
$b = $a;  // alias — incref the Mixed box
hash_update($a, "x");
echo "survived\n";
// Both leave scope; the box is decref'd twice but freed once.
"#,
    );
    assert_eq!(out, "survived\n");
}

/// Verifies that an fopen'd native fd that is never fclose'd is auto-closed
/// by the kind-1 destructor in `__rt_mixed_free_deep` at scope exit.
#[test]
fn test_native_stream_auto_closed_on_scope_exit() {
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://temp", "w+");
fwrite($f, "auto-close test");
// No fclose — the fd should be auto-closed at scope exit.
echo "done\n";
"#,
    );
    assert_eq!(out, "done\n");
}

/// Verifies that an explicitly closed stream does not crash and is skipped by
/// scope cleanup: `fclose()` stamps the -1 release sentinel into the Mixed box,
/// so the kind-1 destructor does not close the descriptor a second time.
#[test]
fn test_stream_explicit_close_then_scope_exit() {
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://temp", "w+");
fwrite($f, "test");
fclose($f);
echo "ok\n";
// $f leaves scope with a sentinel-marked box — scope cleanup skips it.
"#,
    );
    assert_eq!(out, "ok\n");
}

/// Verifies that finalizing an already-finalized HashContext raises PHP's
/// `TypeError` instead of silently digesting again, and that the rejection is
/// memory-safe: the guard reads the finalized flag BEFORE touching the context,
/// the original handle is still owned by scope cleanup, and the caught throw
/// leaves the program running so that cleanup actually happens.
///
/// This used to pin the opposite behaviour — both finals returning the same
/// digest — as a documented divergence. PHP throws, so the divergence is gone
/// and the expectation moved with it.
#[test]
fn test_hash_context_double_final_rejected_and_memory_safe() {
    let out = compile_and_run(
        r#"<?php
$ctx = hash_init("sha256");
hash_update($ctx, "hello");
$a = hash_final($ctx);
try {
    hash_final($ctx);
    echo "no-throw\n";
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
echo strlen($a), "\n";
"#,
    );
    assert_eq!(
        out,
        "hash_final(): Argument #1 ($context) must be a valid, non-finalized HashContext\n64\n"
    );
}

/// Verifies that updating a HashContext after `hash_final()` raises PHP's
/// `TypeError` rather than quietly accumulating more data into the still-live
/// context — the silently-wrong-digest shape this guard exists to kill.
///
/// The `hash("sha256", "ab")` comparison this test used to make is kept as the
/// positive control, computed the legitimate way, so the suite still proves the
/// digest path itself was not broken by the guard.
#[test]
fn test_hash_context_update_after_final_rejected_and_memory_safe() {
    let out = compile_and_run(
        r#"<?php
$ctx = hash_init("sha256");
hash_update($ctx, "a");
hash_final($ctx);
try {
    hash_update($ctx, "b");
    echo "no-throw\n";
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
$fresh = hash_init("sha256");
hash_update($fresh, "ab");
echo (hash_final($fresh) === hash("sha256", "ab")) ? "ok\n" : "bad\n";
"#,
    );
    assert_eq!(
        out,
        "hash_update(): Argument #1 ($context) must be a valid, non-finalized HashContext\nok\n"
    );
}

/// Verifies that a `popen()` pipe never `pclose`d is auto-released at scope exit
/// through `__rt_mixed_free_deep` tag-9 kind-3 → `__rt_pclose` (which closes the
/// FILE* and reaps the child) without crashing.
#[test]
fn test_popen_auto_closed_on_scope_exit() {
    let out = compile_and_run(
        r#"<?php
$p = popen("printf abc", "r");
echo fread($p, 16);
// No pclose() — the pipe is auto-closed and the child reaped at scope exit.
echo "|done\n";
"#,
    );
    assert_eq!(out, "abc|done\n");
}

/// Verifies that an explicitly `pclose`d pipe is skipped by scope cleanup (the
/// release sentinel marks the box) so the child is not reaped / fd closed twice.
#[test]
fn test_popen_explicit_pclose_then_scope_exit() {
    let out = compile_and_run(
        r#"<?php
$p = popen("printf xyz", "r");
echo fread($p, 16);
echo "|";
echo pclose($p);
echo "\n";
// $p leaves scope sentinel-marked — scope cleanup does not pclose again.
"#,
    );
    assert_eq!(out, "xyz|0\n");
}

/// Verifies that an `opendir()` stream never `closedir`d is auto-released at
/// scope exit through tag-9 kind-4 → `__rt_closedir` without crashing.
#[test]
fn test_opendir_auto_closed_on_scope_exit() {
    let out = compile_and_run(
        r#"<?php
mkdir("d");
file_put_contents("d/a.txt", "x");
$h = opendir("d");
readdir($h);
// No closedir() — the directory stream is auto-closed at scope exit.
echo "done\n";
"#,
    );
    assert_eq!(out, "done\n");
}

/// Verifies that an explicitly `closedir`d stream is skipped by scope cleanup
/// (release sentinel) so `closedir` does not run twice.
#[test]
fn test_opendir_explicit_closedir_then_scope_exit() {
    let out = compile_and_run(
        r#"<?php
mkdir("d");
$h = opendir("d");
closedir($h);
echo "ok\n";
// $h leaves scope sentinel-marked — scope cleanup does not closedir again.
"#,
    );
    assert_eq!(out, "ok\n");
}

/// Verifies that closing a stream and opening another (which may reuse the same
/// fd number) before scope exit is safe: the closed stream's box is sentinel-
/// marked, so its scope cleanup cannot close the reused descriptor.
#[test]
fn test_stream_fd_reuse_after_close_is_safe() {
    let out = compile_and_run(
        r#"<?php
$a = fopen("php://temp", "w+");
fclose($a);            // $a's box is sentinel-marked
$b = fopen("php://temp", "w+"); // may reuse $a's old fd number
fwrite($b, "reused");
rewind($b);
echo fread($b, 16);
echo "\n";
// Both leave scope: $a is skipped (sentinel), $b is closed exactly once.
"#,
    );
    assert_eq!(out, "reused\n");
}

/// Verifies that a `Directory` object closes its handle when its last reference dies, and that
/// failed `dir()` calls allocate nothing they do not free: 2000 opens exceed the default soft
/// descriptor limit on macOS (256) and Linux (1024), so a leaked handle fails the loop.
#[test]
fn test_dir_object_handle_released_with_the_object() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
mkdir("dg");
touch("dg/a");
for ($i = 0; $i < 2000; $i++) {
    $d = dir("dg");
    $d->read();
}
for ($i = 0; $i < 50; $i++) {
    $failed = @dir("dg/missing");
}
$keep = dir("dg");
$alias = $keep;
unset($keep);
var_dump($alias->read() !== false);
unset($d, $failed, $alias);
echo "ok\n";
"#,
    );
    assert_eq!(out.stdout, "bool(true)\nok\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies that the text a `Stringable` `$directory` converts to is freed after the call, also
/// when the call fails to open or a later `$context` check throws.
#[test]
fn test_dir_object_stringable_path_is_released() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class S { public function __toString(): string { return "dg"; } }
class T { public function __toString(): string { return "dg/missing"; } }
function pick(mixed $v): mixed { return $v; }
mkdir("dg");
for ($i = 0; $i < 100; $i++) {
    $d = dir(new S());
    $f = @dir(new T());
    try { dir(new S(), pick(1)); } catch (TypeError $e) {}
    try { dir(pick(new S()), pick([])); } catch (TypeError $e) {}
}
unset($d, $f, $e);
echo "ok\n";
"#,
    );
    assert_eq!(out.stdout, "ok\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Fixture body shared by the indirect `dir()` cleanup tests: `$OPEN` stands for the statement
/// that assigns `$d`. It counts the process's descriptors in `/dev/fd` (Linux and macOS) around
/// 50 opens, so a handle the object fails to close shows whatever the descriptor limit is.
const INDIRECT_DIR_FIXTURE: &str = r#"<?php
mkdir("dg");
touch("dg/a");
$before = count(scandir("/dev/fd"));
for ($i = 0; $i < 50; $i++) {
    $OPEN
    $d->read();
}
echo $d->path, "\n";
unset($d);
$leaked = count(scandir("/dev/fd")) - $before;
echo $leaked < 5 ? "closed\n" : "leaked $leaked\n";
"#;

/// Verifies that a `Directory` reached only through generated wrappers closes its handle with the
/// object: `dir(...)` and `eval()` call `dir()` through the callable wrapper codegen emits after
/// the module scan, which must still enable the directory arm of `__rt_mixed_free_deep`.
#[test]
fn test_dir_object_handle_released_through_a_callable_or_eval() {
    for open in ["$open = dir(...); $d = $open(\"dg\");", "eval('$d = dir(\"dg\");');"] {
        let out = compile_and_run_with_heap_debug(&INDIRECT_DIR_FIXTURE.replace("$OPEN", open));
        assert_eq!(out.stdout, "dg\nclosed\n", "{open}");
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{open}: {}", out.stderr);
    }
}

/// Verifies that `dir()` called through a name only known at run time (the open runtime callable
/// table) builds a working `Directory`, receives a stream context as a resource, and closes its
/// handle: the program spells neither `dir` nor the class, so the class must still be
/// registered, and the cleanup arm and the inventory release at exit enabled.
#[test]
fn test_dir_object_handle_released_through_a_runtime_name() {
    let source = INDIRECT_DIR_FIXTURE.replace("$OPEN", "$open = $argv[1]; $d = $open(\"dg\");")
        + "echo $open(\"dg\", stream_context_create())->path, \"\\n\";\n";
    let out = compile_and_run_with_heap_debug_per_argv(&source, &[&["dir"]]);
    assert_eq!(out[0].stdout, "dg\nclosed\ndg\n");
    assert!(out[0].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out[0].stderr);
}

/// Resource type labels outlive queried property temporaries without keeping their cells alive.
#[test]
fn test_resource_type_name_releases_owned_property_arguments() {
    let run = || {
        let out = compile_and_run_with_heap_debug(r#"<?php
$d = dir(".");
for ($i = 0; $i < 40; $i++) {
    $name = get_resource_type($d->handle);
}
echo $name, ":";
$d->close();
echo get_resource_type($d->handle), ":";
unset($d);
$name = get_resource_type(dir(".")->handle);
echo $name;
"#);
        assert!(out.success, "{}", out.stderr);
        assert_eq!(out.stdout, "stream:Unknown:stream");
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    };
    run();
    without_ir_opt(run);
}
