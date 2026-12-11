//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of FFI memory, including FFI malloc and free, FFI memset fills raw buffer, and FFI memcpy copies raw buffer.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies that `malloc` returns a valid non-null pointer for a 16-byte allocation
/// and that `free()` can be called on it without error.
///
/// Fixture: extern "System" functions malloc(16) and free(ptr), ptr_is_null check.
#[test]
fn test_ffi_malloc_and_free() {
    let out = compile_and_run(
        r#"<?php
extern "System" {
    function malloc(int $size): ptr;
    function free(ptr $p): void;
}

$buf = malloc(16);
echo ptr_is_null($buf) ? "null" : "ok";
free($buf);
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies that `memset` fills a raw buffer with a byte value repeated count times.
///
/// Fixture: malloc(4) buffer, memset($buf, 65, 4) writes byte 65 ('A') to all 4 bytes.
/// Assertions: first and last byte both equal 65 (ASCII 'A').
#[test]
fn test_ffi_memset_fills_raw_buffer() {
    let out = compile_and_run(
        r#"<?php
extern "System" {
    function malloc(int $size): ptr;
    function free(ptr $p): void;
    function memset(ptr $dest, int $byte, int $count): ptr;
}

$buf = malloc(4);
memset($buf, 65, 4);
echo ptr_read8($buf);
echo ",";
echo ptr_read8(ptr_offset($buf, 3));
free($buf);
"#,
    );
    assert_eq!(out, "65,65");
}

/// Verifies that `memset` accepts an arithmetic expression as the count argument.
///
/// Fixture: zeroed calloc(4, 1) buffer, active=1, memset($buf, 65, $active + 1) writes
/// byte 65 to 2 bytes. Assertions: first byte=65, second=65, third=0 (unwritten). The
/// buffer comes from calloc because malloc may hand back a reused chunk whose bytes are
/// not zero.
#[test]
fn test_ffi_memset_accepts_arithmetic_count_argument() {
    let out = compile_and_run(
        r#"<?php
extern "System" {
    function calloc(int $count, int $size): ptr;
    function free(ptr $p): void;
    function memset(ptr $dest, int $byte, int $count): ptr;
}

$buf = calloc(4, 1);
$active = 1;
memset($buf, 65, $active + 1);
echo ptr_read8($buf) . "," . ptr_read8(ptr_offset($buf, 1)) . "," . ptr_read8(ptr_offset($buf, 2));
free($buf);
"#,
    );
    assert_eq!(out, "65,65,0");
}

/// Verifies that `memcpy` copies raw bytes from source to destination buffer.
///
/// Fixture: malloc(4) src and dst, ptr_write32 writes u32 value 305419896 to src,
/// memcpy copies 4 bytes to dst, ptr_read32 reads back the same value.
#[test]
fn test_ffi_memcpy_copies_raw_buffer() {
    let out = compile_and_run(
        r#"<?php
extern "System" {
    function malloc(int $size): ptr;
    function free(ptr $p): void;
    function memcpy(ptr $dest, ptr $src, int $count): ptr;
}

$src = malloc(4);
$dst = malloc(4);
ptr_write32($src, 305419896);
memcpy($dst, $src, 4);
echo ptr_read32($dst);
free($dst);
free($src);
"#,
    );
    assert_eq!(out, "305419896");
}

/// Verifies that a plain `extern function` returning a C `int` (`i32`) is resolved and called correctly.
///
/// Fixture: extern function getpid() returning i32, asserts the returned pid is positive.
#[test]
fn test_ffi_extern_getpid() {
    let out = compile_and_run(
        r#"<?php
extern function getpid(): i32;
$pid = getpid();
echo $pid > 0 ? "yes" : "no";
"#,
    );
    assert_eq!(out, "yes");
}

/// Verifies that an extern function with a `string` parameter and `string` return type
/// is resolved and called correctly.
///
/// Fixture: extern function getenv("HOME") returning string, asserts strlen > 0.
#[test]
fn test_ffi_extern_string_return() {
    let out = compile_and_run(
        r#"<?php
extern function getenv(string $name): string;
$home = getenv("HOME");
echo strlen($home) > 0 ? "ok" : "empty";
"#,
    );
    assert_eq!(out, "ok");
}

/// C-string returns are copied before argument cleanup, including pointers into an argument.
#[test]
fn test_ffi_extern_copied_string_return_releases_arguments() {
    let out = compile_and_run_with_heap_debug(r#"<?php
extern function strchr(string $value, i32 $byte): string;
function directSearch(string $value): string { return strchr($value, 97); }
function callableSearch(string $value): string { return call_user_func('strchr', $value, 97); }
$value = str_repeat('a', $argc + 3);
echo strlen(directSearch($value)), strlen(callableSearch($value));
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "44", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `FFI::addr($variable)` retains the block and the pointer release drops that retention.
///
/// The variable takes the lvalue route, so the block is freed by its own destructor after
/// `unset($pointer, $block)`; the heap-debug run pins balanced retention.
#[test]
fn test_ffi_addr_variable_retention_releases_cleanly() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$ffi = FFI::cdef("typedef struct { char bytes[16]; } Block;");
for ($i = 0; $i < 64; $i++) {
    $block = $ffi->new("Block");
    $pointer = FFI::addr($block);
    unset($pointer, $block);
}
echo "ok";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "ok", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `FFI::addr(<fresh allocation>)` transfers the pointee and the pointer releases it.
///
/// The inline `$ffi->new(...)` takes the ownership-transfer route; without the
/// `owns_pointee` release path the loop leaves one block per iteration behind.
#[test]
fn test_ffi_addr_fresh_allocation_releases_the_pointee() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$ffi = FFI::cdef("typedef struct { char bytes[16]; } Block;");
for ($i = 0; $i < 64; $i++) {
    $pointer = FFI::addr($ffi->new("Block"));
    unset($pointer);
}
echo "ok";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "ok", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A cast-to-pointer temporary is a temporary pointer and cannot be addressed.
///
/// php-src stores an array/scalar cast result in its own holder, so `FFI::addr()` rejects it.
#[test]
fn test_ffi_addr_rejects_a_cast_pointer_temporary() {
    let out = compile_and_run(r#"<?php
$ffi = FFI::cdef("typedef struct { int a; } S;");
try {
    FFI::addr(FFI::cast("char*", $ffi->new("char[4]")));
    echo "no-throw";
} catch (FFI\Exception $e) {
    echo $e->getMessage(), "\n";
}
"#);
    assert_eq!(
        out.trim_end(),
        "FFI::addr() cannot create a reference to a temporary pointer"
    );
}

/// Indirect `FFI::addr()` calls cannot see the argument form and reject temporary pointers.
///
/// A dynamic callable reaches the public method, which keeps php-src's temporary-pointer
/// rejection. A PHP wrapper function that forwards its parameter is a direct lvalue call
/// inside the callee, so php-src's reference-count rule makes it addressable.
#[test]
fn test_ffi_addr_indirect_call_rejects_a_temporary_pointer() {
    let out = compile_and_run(r#"<?php
$ffi = FFI::cdef("typedef struct { int8_t bar; } Foo;");
$struct = $ffi->new("Foo");
$fn = $argc > 0 ? "FFI::addr" : "FFI::addr";
try {
    $fn(FFI::addr($struct));
    echo "no-throw";
} catch (FFI\Exception $e) {
    echo $e->getMessage(), "\n";
}
function passThrough($cdata) { return FFI::addr($cdata); }
$pointer = passThrough(FFI::addr($struct));
echo "ok\n";
"#);
    assert_eq!(
        out,
        "FFI::addr() cannot create a reference to a temporary pointer\nok\n"
    );
}

/// A C function returning a pointer produces a temporary pointer CData and cannot be addressed.
///
/// The call result is an rvalue, so php-src's unshared-receiver rule rejects it even though a
/// variable holding the same pointer would be addressable.
#[test]
fn test_ffi_addr_rejects_a_pointer_returning_call() {
    let out = compile_and_run(r#"<?php
$ffi = FFI::cdef("void *malloc(size_t);");
try {
    FFI::addr($ffi->malloc(8));
    echo "no-throw";
} catch (FFI\Exception $e) {
    echo $e->getMessage(), "\n";
}
"#);
    assert_eq!(
        out.trim_end(),
        "FFI::addr() cannot create a reference to a temporary pointer"
    );
}

/// A call returning CData that is still stored in a property is not ownership-transferred.
///
/// Every non-lvalue `FFI::addr()` argument used to route through the ownership-transfer path,
/// so dropping the returned pointer freed the property's pointee and the next field read
/// returned freed memory. php-src keeps the owner because the argument refcount is above one.
#[test]
fn test_ffi_addr_call_result_keeps_a_shared_pointee_alive() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$ffi = FFI::cdef("typedef struct { int a; } S;");
class SharedHolder {
    public $data;
    public function __construct($ffi) {
        $this->data = $ffi->new("int");
        $this->data->cdata = 42;
    }
    public function get() { return $this->data; }
}
$holder = new SharedHolder($ffi);
$pointer = FFI::addr($holder->get());
unset($pointer);
var_dump($holder->data->cdata);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout.trim_end(), "int(42)", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A nested field/view keeps its owner allocation alive after the parent CData is released,
/// and the last view release frees the owner's allocation.
#[test]
fn test_ffi_nested_view_retains_the_owner_allocation() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$ffi = FFI::cdef("
typedef struct { int a; int b; } Row;
typedef struct { Row rows[2]; } Table;
");
$table = $ffi->new("Table");
$row = $table->rows[1];
$row->a = 7;
unset($table);
echo $row->a;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "7", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `FFI::cast()` releases its temporary argument cells and result wrapper on every call.
///
/// The untyped `$data` merge used to box the extern result into a Mixed cell that the
/// function epilogue never released; the typed `__elephc_cast_result(int)` helper keeps the
/// value an int. Static and instance spellings share the helper.
#[test]
fn test_ffi_cast_releases_temporary_arguments() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$ffi = FFI::cdef("typedef struct { int a; } S;");
$type = $ffi->type("int");
$source = $ffi->new("int");
for ($i = 0; $i < 64; $i++) {
    $from_scalar = $ffi->cast("int", 5);
    $from_cdata = $ffi->cast($type, $source);
    $from_float = $ffi->cast("float", 1.5);
    $static_scalar = @FFI::cast("int", 5);
    $static_cdata = @FFI::cast($type, $source);
    try { $ffi->cast("char[8]", $ffi->new("char[4]")); } catch (FFI\Exception $e) {}
    unset($from_scalar, $from_cdata, $from_float, $static_scalar, $static_cdata);
}
echo "ok";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout.trim_end(), "ok", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A cast to a non-pointer value is ordinary addressable CData, unlike a temporary pointer cast.
#[test]
fn test_ffi_addr_accepts_a_value_cast_result() {
    let out = compile_and_run(r#"<?php
$ffi = FFI::cdef("typedef struct { int a; } S;");
$value = $ffi->new("int");
$address = FFI::addr(FFI::cast("int", $value));
var_dump($address instanceof FFI\CData);
$pointer = $ffi->new("int*");
$pointer_address = FFI::addr(FFI::cast("int*", $pointer));
var_dump($pointer_address instanceof FFI\CData);
"#);
    assert_eq!(out.trim_end(), "bool(true)\nbool(true)");
}
