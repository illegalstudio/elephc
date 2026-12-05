//! Purpose:
//! Regressions for PHP 8.6 `php://filter` chains and `filter.max_filter_count`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Filter URLs are compile-time literals because elephc parses `php://filter`
//!   during lowering; the tests build the long literal chains in Rust.
//! - Runtime warnings go to stderr, so the failing cases use the capture helper
//!   and compare stdout while matching the diagnostic text.

use elephc::php_version::PhpVersion;

use crate::support::*;

/// Compiles and runs one fixture with the PHP 8.6 profile.
fn run86(source: &str) -> String {
    compile_and_run_with_php_version(source, PhpVersion::Php86)
}

/// Builds a `|`-separated list of `count` `string.toupper` filters.
fn toupper_chain(count: usize) -> String {
    std::iter::repeat("string.toupper")
        .take(count)
        .collect::<Vec<_>>()
        .join("|")
}

/// A pipe-separated read chain applies both filters in order.
#[test]
fn test_php_filter_url_pipe_chain_php86() {
    let out = run86(
        r#"<?php
$fp = fopen('php://filter/read=string.toupper|string.rot13/resource=data://text/plain,hello', 'r');
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
"#,
    );
    assert_eq!(out, "URYYB\n");
}

/// Multiple `read=` segments and bare slash-separated segments compose in order.
#[test]
fn test_php_filter_url_segment_and_slash_chain_php86() {
    let out = run86(
        r#"<?php
$a = fopen('php://filter/read=string.toupper/read=string.rot13/resource=data://text/plain,hello', 'r');
echo $a === false ? "false" : stream_get_contents($a), "\n";
$b = fopen('php://filter/string.toupper/string.rot13/resource=data://text/plain,hello', 'r');
echo $b === false ? "false" : stream_get_contents($b), "\n";
"#,
    );
    assert_eq!(out, "URYYB\nURYYB\n");
}

/// A nested `php://filter` resource flattens the inner chain before the outer one.
#[test]
fn test_php_filter_url_nested_resource_chain_php86() {
    let out = run86(
        r#"<?php
$fp = fopen('php://filter/string.toupper/resource=php://filter/string.rot13/resource=data://text/plain,hello', 'r');
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
"#,
    );
    assert_eq!(out, "URYYB\n");
}

/// The default limit permits exactly sixteen filters.
#[test]
fn test_php_filter_url_chain_reads_sixteen_php86() {
    let path = format!(
        "php://filter/read={}/resource=data://text/plain,sixteen",
        toupper_chain(16)
    );
    let out = run86(&format!(
        r#"<?php
$fp = fopen('{path}', 'r');
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
"#,
    ));
    assert_eq!(out, "SIXTEEN\n");
}

/// The default limit rejects a seventeenth filter with php-src's diagnostic.
#[test]
fn test_php_filter_url_chain_rejects_seventeen_php86() {
    let path = format!(
        "php://filter/read={}/resource=data://text/plain,seventeen",
        toupper_chain(17)
    );
    let out = compile_and_run_capture_with_php_version(
        &format!(
            r#"<?php
$fp = fopen('{path}', 'r');
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
"#,
        ),
        PhpVersion::Php86,
    );
    assert_eq!(out.stdout, "false\n");
    assert!(
        out.stderr.contains("too many filters"),
        "missing too-many-filters warning: {}",
        out.stderr
    );
}

/// A context's `filter.max_filter_count` overrides the default; `-1` disables it.
#[test]
fn test_php_filter_url_max_filter_count_context_php86() {
    let three = format!(
        "php://filter/read={}/resource=data://text/plain,three",
        toupper_chain(3)
    );
    let nineteen = format!(
        "php://filter/read={}/resource=data://text/plain,nineteen",
        toupper_chain(19)
    );
    let twenty = format!(
        "php://filter/read={}/resource=data://text/plain,twenty",
        toupper_chain(20)
    );
    let out = compile_and_run_capture_with_php_version(
        &format!(
            r#"<?php
$ctx2 = stream_context_create(['filter' => ['max_filter_count' => 2]]);
$fp = fopen('{three}', 'r', false, $ctx2);
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
$ctx20 = stream_context_create(['filter' => ['max_filter_count' => 20]]);
$fp = fopen('{nineteen}', 'r', false, $ctx20);
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
$ctxm1 = stream_context_create(['filter' => ['max_filter_count' => -1]]);
$fp = fopen('{twenty}', 'r', false, $ctxm1);
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
"#,
        ),
        PhpVersion::Php86,
    );
    assert_eq!(out.stdout, "false\nNINETEEN\nTWENTY\n");
    assert!(
        out.stderr.contains("too many filters"),
        "missing too-many-filters warning: {}",
        out.stderr
    );
}

/// The limit also counts write-chain filters even when the read side is short.
#[test]
fn test_php_filter_url_write_chain_limit_php86() {
    let path = format!(
        "php://filter/write={}/string.toupper/resource=php://temp",
        toupper_chain(16)
    );
    let out = compile_and_run_capture_with_php_version(
        &format!(
            r#"<?php
$fp = fopen('{path}', 'w+');
echo $fp === false ? "false\n" : "true\n";
"#,
        ),
        PhpVersion::Php86,
    );
    assert_eq!(out.stdout, "false\n");
    assert!(
        out.stderr.contains("too many filters"),
        "missing too-many-filters warning: {}",
        out.stderr
    );
}

/// An unknown filter warns and leaves the stream usable without that filter.
#[test]
fn test_php_filter_url_unknown_filter_warns_php86() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
$fp = fopen('php://filter/read=nope.filter/resource=data://text/plain,hello', 'r');
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
"#,
        PhpVersion::Php86,
    );
    assert_eq!(out.stdout, "hello\n");
    assert!(
        out.stderr.contains("Unable to create filter (nope.filter)"),
        "missing unknown-filter warning: {}",
        out.stderr
    );
}

/// Percent-decoding happens after the `|` split, so `%7C` stays one unknown name.
#[test]
fn test_php_filter_url_percent_encoded_pipe_stays_one_name_php86() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
$fp = fopen('php://filter/read=string.toupper%7Cstring.rot13/resource=data://text/plain,hello', 'r');
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
"#,
        PhpVersion::Php86,
    );
    assert_eq!(out.stdout, "hello\n");
    assert!(
        out.stderr
            .contains("Unable to create filter (string.toupper|string.rot13)"),
        "missing decoded-name warning: {}",
        out.stderr
    );
}

/// `stream_filter_append()` chains are unlimited and apply in append order.
#[test]
fn test_stream_filter_append_chain_eighty_php86() {
    let out = run86(
        r#"<?php
$fp = fopen('data://text/plain,stream_filter_append', 'r');
for ($i = 0; $i < 80; $i++) {
    stream_filter_append($fp, 'string.toupper');
}
echo fread($fp, 30), "\n";
fclose($fp);
"#,
    );
    assert_eq!(out, "STREAM_FILTER_APPEND\n");
}

/// `stream_filter_prepend()` puts the newest filter first in the chain.
#[test]
fn test_stream_filter_prepend_chain_php86() {
    let out = run86(
        r#"<?php
$fp = fopen('php://temp', 'r+');
fwrite($fp, 'abc');
rewind($fp);
stream_filter_prepend($fp, 'string.rot13');
stream_filter_prepend($fp, 'string.toupper');
echo stream_get_contents($fp), "\n";
"#,
    );
    assert_eq!(out, "NOP\n");
}

/// `file_get_contents()` composes literal `php://filter` chains and closes the resource.
#[test]
fn test_php_filter_file_get_contents_pipe_chain_php86() {
    let out = run86(
        r#"<?php
$out = file_get_contents('php://filter/read=string.toupper|string.rot13/resource=data://text/plain,hello');
echo $out === false ? "false" : $out, "\n";
file_put_contents('filter-target.txt', 'hello');
$out = file_get_contents('php://filter/read=string.toupper/resource=filter-target.txt');
echo $out === false ? "false" : $out, "\n";
"#,
    );
    assert_eq!(out, "URYYB\nHELLO\n");
}

/// The default `file_get_contents()` filter limit rejects seventeen filters.
#[test]
fn test_php_filter_file_get_contents_limit_php86() {
    let path = format!(
        "php://filter/read={}/resource=data://text/plain,seventeen",
        toupper_chain(17)
    );
    let out = compile_and_run_capture_with_php_version(
        &format!(
            r#"<?php
$out = file_get_contents('{path}');
echo $out === false ? "false" : $out, "\n";
"#,
        ),
        PhpVersion::Php86,
    );
    assert_eq!(out.stdout, "false\n");
    assert!(
        out.stderr.contains("too many filters"),
        "missing too-many-filters warning: {}",
        out.stderr
    );
}

/// A context limit applies to `file_get_contents()`, and `$offset`/`$length` trim the result.
#[test]
fn test_php_filter_file_get_contents_context_and_range_php86() {
    let nineteen = format!(
        "php://filter/read={}/resource=data://text/plain,nineteen",
        toupper_chain(19)
    );
    let out = run86(&format!(
        r#"<?php
$ctx = stream_context_create(['filter' => ['max_filter_count' => 20]]);
$out = file_get_contents('{nineteen}', false, $ctx);
echo $out === false ? "false" : $out, "\n";
$out = file_get_contents('php://filter/read=string.toupper|string.rot13/resource=data://text/plain,hello', false, null, 1, 3);
echo $out === false ? "false" : $out, "\n";
"#,
    ));
    assert_eq!(out, "NINETEEN\nRYY\n");
}

/// An unknown filter warns and leaves the `file_get_contents()` stream usable.
#[test]
fn test_php_filter_file_get_contents_unknown_filter_warns_php86() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
$out = file_get_contents('php://filter/read=nope.filter/resource=data://text/plain,hello');
echo $out === false ? "false" : $out, "\n";
"#,
        PhpVersion::Php86,
    );
    assert_eq!(out.stdout, "hello\n");
    assert!(
        out.stderr.contains("Unable to create filter (nope.filter)"),
        "missing unknown-filter warning: {}",
        out.stderr
    );
}

/// The `filter.max_filter_count` limit is PHP 8.6-only; 8.5 keeps accepting long chains.
#[test]
fn test_php_filter_url_chain_limit_is_php86_only() {
    let path = format!(
        "php://filter/read={}/resource=data://text/plain,seventeen",
        toupper_chain(17)
    );
    let out = compile_and_run_with_php_version(
        &format!(
            r#"<?php
$out = file_get_contents('{path}');
echo $out === false ? "false" : $out, "\n";
$fp = fopen('{path}', 'r');
echo $fp === false ? "false" : stream_get_contents($fp), "\n";
"#,
        ),
        PhpVersion::Php85,
    );
    assert_eq!(out, "SEVENTEEN\nSEVENTEEN\n");
}
