//! Purpose:
//! End-to-end tests for the CSV builtins `str_getcsv()`, `fgetcsv()`, and `fputcsv()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5 running the same fixture (`display_errors`
//!   on stderr), so stdout is compared byte for byte.
//! - The parser is shared: `str_getcsv()` runs it in string mode, `fgetcsv()` in stream mode,
//!   where a quoted field left open at a line end pulls the next line without a length cap.
//! - Each fixture passes `$escape` explicitly except the deprecation test, which checks the
//!   PHP 8.4+ `E_DEPRECATED` notice on stderr.

use crate::support::*;

/// PHP 8.5 fixture A.
const SRC_A: &str = r##"<?php
function vis(string $s): string { return str_replace("\n", "\\n", str_replace("\r", "\\r", $s)); }
function show(array $r): void { echo count($r), ":"; foreach ($r as $f) { echo "[", vis((string) $f), "]"; } echo "\n"; }
show(str_getcsv('a,b', ',', '"', '\\'));
show(str_getcsv('"x""y",z', ',', '"', '\\'));
show(str_getcsv('  "s" ,t', ',', '"', '\\'));
show(str_getcsv('ab"cd",e', ',', '"', '\\'));
show(str_getcsv('"ab"cd,e', ',', '"', '\\'));
show(str_getcsv('"a\"b",c', ',', '"', '\\'));
show(str_getcsv('"a\"b",c', ',', '"', ''));
show(str_getcsv('a,b,', ',', '"', ''));
show(str_getcsv(' a , "b" ,c ', ',', '"', ''));
show(str_getcsv("x\ny,\"m\nn\"", ',', '"', ''));
show(str_getcsv("a;b|c", ';', "'", ''));
show(str_getcsv("'a;x';b", ';', "'", ''));
show(str_getcsv('"unterminated,e', ',', '"', ''));
show(str_getcsv("a,b\r\n", ',', '"', ''));
show(str_getcsv("a,b\r", ',', '"', ''));
show(str_getcsv("a,\"b\r\n", ',', '"', ''));
show(str_getcsv("a|b", escape: '', separator: '|'));
show(str_getcsv("a\tb", "\t", '"', ''));
show(str_getcsv('"#a##b#",c', ',', '#', ''));
"##;

/// PHP 8.5 stdout for fixture A.
const EXPECT_A: &str = "2:[a][b]\n\
2:[x\"y][z]\n\
2:[s ][t]\n\
2:[ab\"cd\"][e]\n\
2:[abcd][e]\n\
2:[a\\\"b][c]\n\
2:[a\\b\"][c]\n\
3:[a][b][]\n\
3:[ a ][b ][c ]\n\
2:[x\\ny][m\\nn]\n\
2:[a][b|c]\n\
2:[a;x][b]\n\
1:[unterminated,e]\n\
2:[a][b]\n\
2:[a][b]\n\
2:[a][b\\r\\n]\n\
2:[a][b]\n\
2:[a][b]\n\
2:[\"#a##b#\"][c]\n\
";

/// PHP 8.5 fixture B.
const SRC_B: &str = r##"<?php
function vis(string $s): string { return str_replace("\n", "\\n", str_replace("\r", "\\r", $s)); }
function show($r): void { if ($r === false) { echo "false\n"; return; } echo count($r), ":"; foreach ($r as $f) { echo "[", vis((string) $f), "]"; } echo "\n"; }
$p = "rows.csv";
file_put_contents($p, "a,\"multi\nline\",c\n\"x\"\"y\",z\r\n  \"sp\" ,t\nlong,row,here\n\nlast");
$h = fopen($p, "r");
while (($row = fgetcsv($h, null, ",", '"', "\\")) !== false) { show($row); }
fclose($h);
$h = fopen($p, "r");
show(fgetcsv($h, 4, ",", '"', ""));
show(fgetcsv($h, 0, ",", '"', ""));
show(fgetcsv($h, 3, ",", '"', ""));
show(fgetcsv($h, 3, ",", '"', ""));
fclose($h);
file_put_contents($p, "1;'a;b';'it''s'\n2;'open\n");
$h = fopen($p, "r");
show(fgetcsv($h, null, ";", "'", ""));
show(fgetcsv($h, null, ";", "'", ""));
show(fgetcsv($h, null, ";", "'", ""));
fclose($h);
unlink($p);
"##;

/// PHP 8.5 stdout for fixture B.
const EXPECT_B: &str = "3:[a][multi\\nline][c]\n\
2:[x\"y][z]\n\
2:[sp ][t]\n\
3:[long][row][here]\n\
1:[]\n\
1:[last]\n\
3:[a][multi\\nline][c]\n\
2:[x\"y][z]\n\
2:[sp ][t]\n\
1:[lon]\n\
3:[1][a;b][it's]\n\
2:[2][open\\n]\n\
false\n\
";

/// PHP 8.5 fixture C.
const SRC_C: &str = r##"<?php
function vis(string $s): string { return str_replace("\n", "\\n", str_replace("\r", "\\r", $s)); }
$p = "out.csv";
$w = fopen($p, "w");
echo fputcsv($w, ["a b", "t\tx", "q\"r", 'g\"h', "plain", "", "s,c", "n\nl", "c\rr"], ",", '"', "\\"), "\n";
echo fputcsv($w, ["a", "b;c", "d'e"], ";", "'", "", "\r\n"), "\n";
echo fputcsv($w, ["x"], ",", '"', "", ""), "\n";
echo fputcsv($w, ["e\\f", "z"], ",", '"', ""), "\n";
echo fputcsv($w, ["e\\f", "z"], ",", '"', "\\"), "\n";
echo fputcsv($w, [], ",", '"', ""), "\n";
echo fputcsv($w, ["k"], "|", "#", "", "<EOL>"), "\n";
fclose($w);
echo vis((string) file_get_contents($p)), "\n";
unlink($p);
class Rec {
    public $context;
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_write(string $data): int { echo "{", vis($data), "}"; return strlen($data); }
    public function stream_close(): void {}
}
stream_wrapper_register("rec", "Rec");
$f = fopen("rec://x", "w");
echo fputcsv($f, ["a b", "c"], ",", '"', ""), "\n";
echo fputcsv($f, ["d"], ";", "'", "", "\r\n"), "\n";
fclose($f);
"##;

/// PHP 8.5 stdout for fixture C.
const EXPECT_C: &str = "51\n\
16\n\
1\n\
6\n\
8\n\
1\n\
6\n\
\"a b\",\"t\tx\",\"q\"\"r\",\"g\\\"h\",plain,,\"s,c\",\"n\\nl\",\"c\\rr\"\\na;'b;c';'d''e'\\r\\nxe\\f,z\\n\"e\\f\",z\\n\\nk<EOL>\n\
{\"a b\",c\\n}8\n\
{d\\r\\n}3\n\
";

/// PHP 8.5 fixture D.
const SRC_D: &str = r##"<?php
$h = fopen("ctl.csv", "w+");
fwrite($h, "a,b\n");
foreach ([[";;", '"', ""], ["", '"', ""], [",", "''", ""], [",", "", ""], [",", '"', "ab"]] as [$s, $e, $x]) {
    try { str_getcsv("a", $s, $e, $x); echo "ok\n"; } catch (ValueError $err) { echo $err->getMessage(), "\n"; }
    try { rewind($h); fgetcsv($h, null, $s, $e, $x); echo "ok\n"; } catch (ValueError $err) { echo $err->getMessage(), "\n"; }
    try { fputcsv($h, ["a"], $s, $e, $x); echo "ok\n"; } catch (ValueError $err) { echo $err->getMessage(), "\n"; }
}
try { fgetcsv($h, -1, ",", '"', ""); echo "ok\n"; } catch (ValueError $err) { echo $err->getMessage(), "\n"; }
try { fgetcsv($h, PHP_INT_MAX, ",", '"', ""); echo "ok\n"; } catch (ValueError $err) { echo $err->getMessage(), "\n"; }
rewind($h);
echo implode("|", str_getcsv("p,q")), "\n";
echo implode("|", fgetcsv($h)), "\n";
echo fputcsv($h, ["z"]), "\n";
echo implode("|", str_getcsv("p;q", escape: "\\", separator: ";")), "\n";
fclose($h);
unlink("ctl.csv");
"##;

/// PHP 8.5 stdout for fixture D.
const EXPECT_D: &str = "str_getcsv(): Argument #2 ($separator) must be a single character\n\
fgetcsv(): Argument #3 ($separator) must be a single character\n\
fputcsv(): Argument #3 ($separator) must be a single character\n\
str_getcsv(): Argument #2 ($separator) must be a single character\n\
fgetcsv(): Argument #3 ($separator) must be a single character\n\
fputcsv(): Argument #3 ($separator) must be a single character\n\
str_getcsv(): Argument #3 ($enclosure) must be a single character\n\
fgetcsv(): Argument #4 ($enclosure) must be a single character\n\
fputcsv(): Argument #4 ($enclosure) must be a single character\n\
str_getcsv(): Argument #3 ($enclosure) must be a single character\n\
fgetcsv(): Argument #4 ($enclosure) must be a single character\n\
fputcsv(): Argument #4 ($enclosure) must be a single character\n\
str_getcsv(): Argument #4 ($escape) must be empty or a single character\n\
fgetcsv(): Argument #5 ($escape) must be empty or a single character\n\
fputcsv(): Argument #5 ($escape) must be empty or a single character\n\
fgetcsv(): Argument #2 ($length) must be between 0 and 9223372036854775806\n\
fgetcsv(): Argument #2 ($length) must be between 0 and 9223372036854775806\n\
p|q\n\
a|b\n\
2\n\
p|q\n\
";

/// PHP 8.5 fixture E.
const SRC_E: &str = r##"<?php
$p = "spl.csv";
file_put_contents($p, "");
$o = new SplFileObject($p, "w+");
echo $o->fputcsv(["s p", "x;y"], ";", "'", "", "\r\n"), "\n";
$o->rewind();
echo implode("|", $o->fgetcsv(";", "'", "")), "\n";
echo str_replace("\r\n", "<CRLF>", (string) file_get_contents($p)), "\n";
unlink($p);
"##;

/// PHP 8.5 stdout for fixture E.
const EXPECT_E: &str = "13\n\
s p|x;y\n\
's p';'x;y'<CRLF>\n\
";

/// Verifies `str_getcsv()` follows php-src's parser: doubled and escaped enclosures, bytes
/// after a closing enclosure, whitespace before an enclosure, embedded and trailing line ends,
/// unterminated enclosures, custom controls, and named arguments.
#[test]
fn test_str_getcsv_matches_php_parser() {
    assert_eq!(compile_and_run(SRC_A), EXPECT_A);
}

/// Verifies `fgetcsv()` reads quoted fields across lines, strips one `\n`/`\r\n` line end,
/// caps only the first read with `$length`, returns a one-field row for a blank line and for
/// the last line without a newline, keeps an enclosure left open at EOF, and uses custom
/// controls.
#[test]
fn test_fgetcsv_multiline_length_and_controls() {
    assert_eq!(compile_and_run(SRC_B), EXPECT_B);
}

/// Verifies `fputcsv()` quoting (separator, enclosure, escape, space, tab, CR, LF), escape-aware
/// enclosure doubling, custom controls and `$eol`, returned byte counts, an empty field list,
/// and that a user wrapper receives each record in a single `stream_write()` call.
#[test]
fn test_fputcsv_quoting_controls_eol_and_single_write() {
    assert_eq!(compile_and_run(SRC_C), EXPECT_C);
}

/// Verifies the CSV `ValueError` messages for every control and `$length`, and the PHP 8.4+
/// `$escape` deprecation for each builtin when `$escape` is omitted (but not when named).
#[test]
fn test_csv_value_errors_and_escape_deprecation() {
    let output = compile_and_run_capture(SRC_D);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, EXPECT_D);
    let deprecations: Vec<&str> = output
        .stderr
        .lines()
        .filter(|line| line.starts_with("Deprecated: "))
        .collect();
    assert_eq!(deprecations.len(), 3, "{}", output.stderr);
    for (line, (name, source_line)) in deprecations
        .iter()
        .zip([("str_getcsv", 12), ("fgetcsv", 13), ("fputcsv", 14)])
    {
        let prefix = format!(
            "Deprecated: {name}(): the $escape parameter must be provided as its default value will change in "
        );
        assert!(line.starts_with(&prefix), "{line}");
        assert!(line.ends_with(&format!(" on line {source_line}")), "{line}");
    }
}

/// Verifies `SplFileObject::fputcsv()`/`fgetcsv()` forward separator, enclosure, escape, and
/// `$eol`: the methods used to pass the separator as `fgetcsv()`'s `$length` and drop the rest.
#[test]
fn test_spl_file_object_csv_forwards_controls() {
    assert_eq!(compile_and_run(SRC_E), EXPECT_E);
}

/// Verifies the CSV parser and formatter release every scratch block and field: `fgetcsv()`
/// used to leak one 48-byte string per field because the parser persisted each field before
/// `__rt_array_push_str` persisted it again.
#[test]
fn test_csv_builtins_heap_debug_clean() {
    for (source, expected) in [(SRC_A, EXPECT_A), (SRC_B, EXPECT_B), (SRC_C, EXPECT_C)] {
        let output = compile_and_run_with_heap_debug(source);
        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, expected);
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    }
}
