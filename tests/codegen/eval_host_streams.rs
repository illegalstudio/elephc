//! Purpose:
//! End-to-end tests for interpreted code using streams of the compiled program that only the
//! runtime can read or write: directory handles and filtered streams.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - The handles are opened by compiled code; `$argc` keeps the fragment out of the compiler.
//! - Expected texts are PHP's output for the same program.

use crate::support::*;

/// A directory opened by compiled code is read, rewound and closed by interpreted code.
#[test]
fn test_eval_reads_a_compiled_directory_handle() {
    let out = compile_and_run(r##"<?php
$dir = sys_get_temp_dir() . "/elephc_hs_" . getmypid();
@mkdir($dir); file_put_contents("$dir/a.txt", "alpha\nbeta\n");
$d = opendir($dir);
$f = fopen("$dir/a.txt", "r+");
stream_filter_append($f, "string.toupper", STREAM_FILTER_READ);
$code = $argc > 9 ? '' : <<<'CODE'
$names = [];
while (($n = readdir($d)) !== false) { $names[] = $n; }
sort($names);
echo implode(",", $names), "|";
rewinddir($d);
echo strlen(readdir($d)) > 0 ? "again" : "none", "|";
closedir($d);
echo "\n";

CODE;
eval($code);
unlink("$dir/a.txt"); rmdir($dir);
"##);
    assert_eq!(out, r##".,..,a.txt|again|
"##);
}

/// Every stream builtin serves a filtered stream of the compiled program through the filter.
#[test]
fn test_eval_uses_a_compiled_filtered_stream() {
    let out = compile_and_run(r##"<?php
$dir = sys_get_temp_dir() . "/elephc_hs_" . getmypid();
@mkdir($dir); file_put_contents("$dir/a.txt", "alpha\nbeta\n");
$d = opendir($dir);
$f = fopen("$dir/a.txt", "r+");
stream_filter_append($f, "string.toupper", STREAM_FILTER_READ);
$code = $argc > 9 ? '' : <<<'CODE'
var_dump(fstat($f)["size"]);
var_dump(stream_get_meta_data($f)["mode"]);
var_dump(fputcsv($f, ["a", "b"], ",", "\"", "\\"));
var_dump(fprintf($f, "%d", 42));
var_dump(fwrite($f, "xyz", 2));
var_dump(ftell($f));
var_dump(fseek($f, 0));
var_dump(fgets($f, 3));
var_dump(fgetc($f));
var_dump(stream_get_line($f, 10, "\n"));
var_dump(fgetcsv($f, null, ",", "\"", "\\"));
var_dump(ftruncate($f, 4));
var_dump(rewind($f));
var_dump(fpassthru($f));
var_dump(fflush($f));
var_dump(feof($f));
var_dump(stream_get_contents($f, -1, 0));
var_dump(stream_get_contents($f, null, 0));
var_dump(fclose($f));

CODE;
eval($code);
unlink("$dir/a.txt"); rmdir($dir);
"##);
    assert_eq!(out, r##"int(11)
string(2) "r+"
int(4)
int(2)
int(2)
int(8)
int(0)
string(2) "A,"
string(1) "B"
string(0) ""
array(1) {
  [0]=>
  string(6) "42XYTA"
}
bool(true)
bool(true)
A,B
int(4)
bool(true)
bool(true)
string(4) "A,B
"
string(4) "A,B
"
bool(true)
"##);
}
