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
//! - Each fixture passes `$escape` explicitly except the deprecation and error-location tests,
//!   which check the PHP 8.4+ `E_DEPRECATED` notice (or its absence) on stderr.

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

/// PHP 8.5 fixture F.
const SRC_F: &str = r##"<?php
$h = fopen("loc.csv", "w+");
try { str_getcsv("a", ",,", "\"", ""); } catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
try { fgetcsv($h, null, ",", "", ""); } catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
try {
    fputcsv($h, ["a"], ",", "\"", "ab");
} catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
try { fgetcsv($h, -1, ",", "\"", ""); } catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
try { str_getcsv("a", ""); } catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
try { fputcsv($h, ["a"], "", enclosure: "''"); } catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
$o = new SplFileObject("loc.csv", "w+");
foreach ([[";;", '"', ""], [",", "''", ""], [",", '"', "ab"]] as [$s, $q, $x]) {
    try { $o->fputcsv(["a"], $s, $q, $x); } catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
    try { $o->fgetcsv($s, $q, $x); } catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
    try { $o->setCsvControl($s, $q, $x); } catch (ValueError $e) { echo $e->getLine(), " ", $e->getMessage(), "\n"; }
}
$o = null;
fclose($h);
unlink("loc.csv");
"##;

/// PHP 8.5 stdout for fixture F.
const EXPECT_F: &str = "3 str_getcsv(): Argument #2 ($separator) must be a single character\n\
4 fgetcsv(): Argument #4 ($enclosure) must be a single character\n\
6 fputcsv(): Argument #5 ($escape) must be empty or a single character\n\
8 fgetcsv(): Argument #2 ($length) must be between 0 and 9223372036854775806\n\
9 str_getcsv(): Argument #2 ($separator) must be a single character\n\
10 fputcsv(): Argument #3 ($separator) must be a single character\n\
13 SplFileObject::fputcsv(): Argument #2 ($separator) must be a single character\n\
14 SplFileObject::fgetcsv(): Argument #1 ($separator) must be a single character\n\
15 SplFileObject::setCsvControl(): Argument #1 ($separator) must be a single character\n\
13 SplFileObject::fputcsv(): Argument #3 ($enclosure) must be a single character\n\
14 SplFileObject::fgetcsv(): Argument #2 ($enclosure) must be a single character\n\
15 SplFileObject::setCsvControl(): Argument #2 ($enclosure) must be a single character\n\
13 SplFileObject::fputcsv(): Argument #4 ($escape) must be empty or a single character\n\
14 SplFileObject::fgetcsv(): Argument #3 ($escape) must be empty or a single character\n\
15 SplFileObject::setCsvControl(): Argument #3 ($escape) must be empty or a single character\n\
";

/// PHP 8.5 fixture G.
const SRC_G: &str = r##"<?php
namespace App\Csv;

echo implode("|", STR_GETCSV("p,q", escape: "")), "\n";
echo implode("|", str_getcsv("x;y", ";", "\"", "")), "\n";
echo implode("|", \Str_GetCsv("'m,1',n", ",", "'", "")), "\n";
$h = fopen("ns.csv", "w+");
echo FPutCsv($h, ["a b", "c"], ",", "\"", ""), "\n";
rewind($h);
echo implode("|", FGETCSV($h, null, ",", "\"", "")), "\n";
fclose($h);
unlink("ns.csv");
"##;

/// PHP 8.5 stdout for fixture G.
const EXPECT_G: &str = "p|q\n\
x|y\n\
m,1|n\n\
8\n\
a b|c\n\
";

/// PHP 8.5 fixture H.
const SRC_H: &str = r##"<?php
$big = str_repeat("z", 70000);
file_put_contents("big.csv", "\"" . $big . "\n" . $big . "\",tail\n" . $big . ",x\n\"a\n" . $big . "\nb\",c\n");
$h = fopen("big.csv", "r");
while (($r = fgetcsv($h, null, ",", "\"", "")) !== false) {
    echo count($r), ":", strlen($r[0]), ":", $r[1], "\n";
}
fclose($h);
unlink("big.csv");
"##;

/// PHP 8.5 stdout for fixture H.
const EXPECT_H: &str = "2:140001:tail\n\
2:70000:x\n\
2:70004:c\n\
";

/// PHP 8.5 fixture I.
const SRC_I: &str = r##"<?php
$f = fopen("named.csv", "w+");
fwrite($f, "a,b\n");
rewind($f);
echo implode("|", str_getcsv(string: "x,y")), "\n";
echo implode("|", str_getcsv("'a,b',c", enclosure: "'")), "\n";
echo implode("|", fgetcsv($f, length: 0)), "\n";
echo implode("|", str_getcsv(...["a;b", ";"])), "\n";
echo fputcsv($f, fields: ["p q"]), "\n";
echo implode("|", str_getcsv(escape: "", string: "m,n")), "\n";
echo implode("|", str_getcsv(...["k;l", ";", "\"", ""])), "\n";
fclose($f);
unlink("named.csv");
"##;

/// PHP 8.5 stdout for fixture I.
const EXPECT_I: &str = "x|y\n\
a,b|c\n\
a|b\n\
a|b\n\
6\n\
m|n\n\
k|l\n\
";

/// PHP 8.5 fixture J.
const SRC_J: &str = r##"<?php
$p = "splctl.csv";
file_put_contents($p, "a;'b;c';d\n'x''y';z\n");
$o = new SplFileObject($p, "r+");
$o->setCsvControl(";", "'", "");
echo json_encode($o->getCsvControl()), "\n";
echo json_encode($o->fgetcsv()), "\n";
echo json_encode($o->fgetcsv(enclosure: "\"")), "\n";
$o->setFlags(SplFileObject::READ_CSV);
foreach ($o as $i => $row) { echo $i, ":", json_encode($row), "\n"; if ($i >= 1) { break; } }
$w = new SplFileObject("splw.csv", "w+");
$w->setCsvControl("|", "'", "");
echo $w->fputcsv(["a b", "c|d"]), "\n";
echo $w->fputcsv(["e", "f g"], ","), "\n";
$w = null;
echo file_get_contents("splw.csv");
$o = null;
unlink($p);
unlink("splw.csv");
"##;

/// PHP 8.5 stdout for fixture J.
const EXPECT_J: &str = "[\";\",\"'\",\"\"]\n\
[\"a\",\"b;c\",\"d\"]\n\
[\"'x''y';z\"]\n\
0:[\"a\",\"b;c\",\"d\"]\n\
1:[\"x'y\",\"z\"]\n\
12\n\
8\n\
'a b'|'c|d'\n\
e,'f g'\n\
";

/// PHP 8.5 fixture K.
const SRC_K: &str = r##"<?php
$z = ["x"]; if ($argc < 5) { array_pop($z); }
try { echo json_encode(str_getcsv(...$z)), "\n"; } catch (ArgumentCountError $e) { echo get_class($e), "\n"; }
$y = ["a;b", ";", "\"", ""]; if ($argc < 5) { $y[] = "extra"; }
try { echo json_encode(str_getcsv(...$y)), "\n"; } catch (ArgumentCountError $e) { echo get_class($e), "\n"; }
$h = fopen("php://memory", "w+");
$c = [",", "\"", "", "\n"]; if ($argc < 5) { $c[] = "x"; }
try { echo fputcsv($h, ["a"], ...$c), "\n"; } catch (ArgumentCountError $e) { echo get_class($e), "\n"; }
$d = [0, ",", "\"", ""]; if ($argc < 5) { $d[] = "x"; }
try { echo json_encode(fgetcsv($h, ...$d)), "\n"; } catch (ArgumentCountError $e) { echo get_class($e), "\n"; }
$ok = ["p|q", "|", "'", ""]; if ($argc > 5) { array_pop($ok); }
echo json_encode(str_getcsv(...$ok)), "\n";
$w = [";", "\"", ""]; if ($argc > 5) { array_pop($w); }
echo fputcsv($h, ["m n", "o"], ...$w), "\n";
rewind($h);
echo json_encode(fgetcsv($h, "5", escape: "")), "\n";
rewind($h);
echo json_encode(fgetcsv($h, null, escape: "")), "\n";
rewind($h);
echo json_encode(fgetcsv($h, " 20 ", escape: "")), "\n";
echo "end\n";
"##;

/// PHP 8.5 stdout for fixture K.
const EXPECT_K: &str = "ArgumentCountError\n\
ArgumentCountError\n\
ArgumentCountError\n\
ArgumentCountError\n\
[\"p\",\"q\"]\n\
8\n\
[\"m n\"]\n\
[\"m n;o\"]\n\
[\"m n;o\"]\n\
end\n\
";

/// PHP 8.5 fixture L.
const SRC_L: &str = r##"<?php
$f = tempnam(sys_get_temp_dir(), "csv");
file_put_contents($f, "a,b\n");
$o = new SplFileObject($f, "r+");
try { var_dump($o->fgetcsv(separator: null)); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { var_dump($o->fgetcsv(enclosure: null)); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
echo json_encode($o->fgetcsv(escape: null)), "\n";
$o->rewind();
try { var_dump($o->fgetcsv(null)); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { var_dump($o->fputcsv(["x"], null)); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { var_dump($o->fputcsv(["x"], ",", null)); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
var_dump($o->fputcsv(["x y"], ",", "\"", null));
var_dump($o->fputcsv(["x"], eol: null));
var_dump($o->fputcsv(["z"], ";", eol: "\r\n"));
echo json_encode(file_get_contents($f)), "\n";
unlink($f);
"##;

/// PHP 8.5 stdout for fixture L.
const EXPECT_L: &str = "SplFileObject::fgetcsv(): Argument #1 ($separator) must be a single character\n\
SplFileObject::fgetcsv(): Argument #2 ($enclosure) must be a single character\n\
[\"a\",\"b\"]\n\
SplFileObject::fgetcsv(): Argument #1 ($separator) must be a single character\n\
SplFileObject::fputcsv(): Argument #2 ($separator) must be a single character\n\
SplFileObject::fputcsv(): Argument #3 ($enclosure) must be a single character\n\
int(6)\n\
int(1)\n\
int(3)\n\
\"\\\"x y\\\"\\nxz\\r\\n\"\n\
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

/// Verifies every CSV `ValueError` carries its call site's line, including `fgetcsv()`'s
/// `$length` error, and that `SplFileObject::fputcsv()`/`fgetcsv()`/`setCsvControl()` name the
/// method and its own argument numbers. An invalid control throws before the `$escape`
/// deprecation, so the omitted-`$escape` calls here raise no notice. The errors used to be
/// thrown by the runtime helper with line `0`, and the methods reported the plain builtin.
#[test]
fn test_csv_value_errors_report_call_site_and_spl_method() {
    let output = compile_and_run_capture(SRC_F);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, EXPECT_F);
    assert!(!output.stderr.contains("Deprecated"), "{}", output.stderr);
}

/// Verifies an uncaught CSV `ValueError` reports PHP's fatal with the call site's line, for a
/// control error and for `fgetcsv()`'s `$length`.
#[test]
fn test_csv_uncaught_value_error_names_call_site() {
    for (source, message, line) in [
        (
            "<?php\n$x = 1;\nstr_getcsv(\"a\", \"\", \"\\\"\", \"\");\n",
            "str_getcsv(): Argument #2 ($separator) must be a single character",
            3,
        ),
        (
            "<?php\n$h = fopen(\"php://stdin\", \"r\");\n\nfgetcsv($h, -1, \",\", \"\\\"\", \"\");\n",
            "fgetcsv(): Argument #2 ($length) must be between 0 and 9223372036854775806",
            4,
        ),
    ] {
        let err = compile_and_run_expect_failure(source);
        let fatal = err
            .lines()
            .find(|text| text.starts_with("Fatal error: Uncaught ValueError: "))
            .unwrap_or_else(|| panic!("{err}"));
        assert!(fatal.starts_with(&format!("Fatal error: Uncaught ValueError: {message} in ")), "{fatal}");
        assert!(fatal.ends_with(&format!(":{line}")), "{fatal}");
    }
}

/// Verifies the builtins resolve case-insensitively and through the global fallback from a
/// namespace, both unqualified and fully qualified.
#[test]
fn test_csv_builtins_case_insensitive_and_namespaced() {
    assert_eq!(compile_and_run(SRC_G), EXPECT_G);
}

/// Verifies `fgetcsv()` releases lines longer than the 64 KiB concat scratch: the record line
/// and every continuation line are owned heap storage there. They used to leak (three blocks,
/// 393264 bytes, for a quoted field split across two such lines plus one such plain line).
#[test]
fn test_fgetcsv_long_lines_heap_debug_clean() {
    let output = compile_and_run_with_heap_debug(SRC_H);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, EXPECT_H);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies named and spread calls that omit `$escape` raise the PHP 8.4+ deprecation, and
/// that a named or spread `$escape` suppresses it. Argument normalization used to materialize
/// the omitted trailing defaults, so the codegen lowering always saw `$escape` as passed.
#[test]
fn test_csv_named_and_spread_calls_raise_escape_deprecation() {
    let output = compile_and_run_capture(SRC_I);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, EXPECT_I);
    let deprecations: Vec<&str> = output
        .stderr
        .lines()
        .filter(|line| line.starts_with("Deprecated: "))
        .collect();
    let expected = [("str_getcsv", 5), ("str_getcsv", 6), ("fgetcsv", 7), ("str_getcsv", 8), ("fputcsv", 9)];
    assert_eq!(deprecations.len(), expected.len(), "{}", output.stderr);
    for (line, (name, source_line)) in deprecations.iter().zip(expected) {
        let prefix = format!(
            "Deprecated: {name}(): the $escape parameter must be provided as its default value will change in "
        );
        assert!(line.starts_with(&prefix), "{line}");
        assert!(line.ends_with(&format!(" on line {source_line}")), "{line}");
    }
}

/// Verifies `SplFileObject` CSV controls: `getCsvControl()` returns them (it used to crash, the
/// method was never emitted), `fgetcsv()`/`fputcsv()` fall back to `setCsvControl()` for the
/// controls after the last one passed (php-src's fall-through), and READ_CSV iteration parses
/// each line with the object's controls instead of splitting on the separator.
#[test]
fn test_spl_file_object_csv_controls_and_read_csv() {
    assert_eq!(compile_and_run(SRC_J), EXPECT_J);
}

/// Verifies a run-time spread into the CSV builtins checks its length: too few or too many
/// elements throw a catchable `ArgumentCountError`. The omitted-default lowering used to skip
/// that check, so too short a spread was an uncatchable fatal error and too long a spread was
/// accepted. Also checks the `$length` forms php binds to `?int` (numeric strings, `null`).
#[test]
fn test_csv_runtime_spread_arity_and_length_forms() {
    assert_eq!(compile_and_run(SRC_K), EXPECT_K);
}

/// Verifies an explicit `null` control passed to `SplFileObject::fgetcsv()`/`fputcsv()` is not
/// taken as omitted: php deprecates it, coerces it to `""`, then validates (a `ValueError` for
/// a separator or enclosure; an empty escape or eol is accepted). The methods used to read
/// `null` as "use the object's control".
#[test]
fn test_spl_file_object_csv_explicit_null_controls() {
    let output = compile_and_run_capture(SRC_L);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, EXPECT_L);
    let deprecations: Vec<&str> = output
        .stderr
        .lines()
        .filter(|line| line.starts_with("Deprecated: "))
        .collect();
    let expected = [
        ("fgetcsv", 1, "separator", 5),
        ("fgetcsv", 2, "enclosure", 6),
        ("fgetcsv", 3, "escape", 7),
        ("fgetcsv", 1, "separator", 9),
        ("fputcsv", 2, "separator", 10),
        ("fputcsv", 3, "enclosure", 11),
        ("fputcsv", 4, "escape", 12),
        ("fputcsv", 5, "eol", 13),
    ];
    assert_eq!(deprecations.len(), expected.len(), "{}", output.stderr);
    for (line, (method, position, param, source_line)) in deprecations.iter().zip(expected) {
        let prefix = format!(
            "Deprecated: SplFileObject::{method}(): Passing null to parameter #{position} (${param}) of type string is deprecated in "
        );
        assert!(line.starts_with(&prefix), "{line}");
        assert!(line.ends_with(&format!(" on line {source_line}")), "{line}");
    }
}
