//! Purpose:
//! End-to-end tests for `mail()` and its INI directives.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_mail_`.
//!
//! Key details:
//! - `sendmail_path` is a shell command that keeps the message in a file of the test's directory,
//!   so no message leaves the machine and the tests compare its exact bytes.
//! - The expectations are the output of PHP 8.5.10 (`php -n -d ...`) on the same fixtures, and of
//!   PHP 8.6.0 where a test selects that profile.
//! - php chains several refusals of one header list as `getPrevious()`; elephc throws the last
//!   one alone, so the fixtures read only the message of the exception they catch.

use crate::support::*;
use elephc::php_version::PhpVersion;

/// Turns `(name, value)` pairs into the override list the compiler takes.
fn overrides(ini: &[(&str, &str)]) -> Vec<(String, String)> {
    ini.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

/// Compiles `source` with the directives of `ini`, runs it and returns what it printed.
fn run(source: &str, ini: &[(&str, &str)]) -> String {
    let out = compile_and_run_capture_with_ini(source, &overrides(ini));
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    out.stdout
}

/// Like [`run`], under the heap checker: nothing may be left allocated when the program ends.
fn run_with_heap_debug(source: &str, ini: &[(&str, &str)]) -> String {
    let out = with_ini_overrides(&overrides(ini), || compile_and_run_with_heap_debug(source));
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    out.stdout
}

/// Verifies `$additional_headers`: the checks php runs on an array's names, values and lists, the
/// name of a refused value's type, references read through, and the newline check of a string.
#[test]
fn test_core_mail_checks_header_arrays_and_strings() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
class Foo {}
class Name { public function __toString(): string { return "from object"; } }
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return (string) json_encode($t, JSON_INVALID_UTF8_SUBSTITUTE); }
function t(mixed $h, string $label): void {
    try { $r = mail("a@b", "s", "m", $h); echo $label, ": ", var_export($r, true), " ", sent(), "\n"; }
    catch (\Throwable $e) { echo $label, ": ", get_class($e), ": ", json_encode($e->getMessage(), JSON_INVALID_UTF8_SUBSTITUTE), "\n"; }
}
$ref = "refd"; $refarr = ["X-R" => &$ref];
t($refarr, "ref"); t([], "empty"); t(["X-A" => []], "emptylist"); t(["X-A" => ["1", "2"], "From" => "me"], "list");
t(["" => "v"], "emptykey"); t(["x"], "num"); t([-3 => "x"], "neg"); t(["12" => "x"], "numstr");
t(["TO" => "x"], "to"); t(["sUbject" => "x"], "subject"); t(["FROM" => ["x"]], "fromarr");
foreach ([1, 1.5, true, false, null, new Foo, function () {}, STDIN] as $i => $v) t(["X-A" => $v], "type$i");
foreach ([1, 1.5, true, false, null, new Foo, function () {}, STDIN, ["n"]] as $i => $v) t(["X-A" => [$v]], "ntype$i");
t(["X-A" => ["k" => "v"]], "strkey"); t(["X-A" => ["a\nb", "c\rd"]], "two bad"); t(["X-A" => ["a\nb", 5, "x\rz"]], "bad then type");
t(["X-A" => ["a\nb", "ok"]], "bad then ok");
t(["X A" => "v"], "badname"); t(["X\0A" => "v"], "nulname"); t(["X\0A" => 5], "nulname type"); t(["X\xe9" => "v"], "hiname"); t(["X:" => "v"], "colon"); t(["X\x7f" => "v"], "del");
foreach (["a\nb", "a\n b", "a\n\tb", "a\rb", "a\r\nb", "a\r\n b", "a\r\n\tb", "a\0b", "a\n", "a\r", "a\r\n", "a\r\n ", "a\n ", ""] as $i => $text) t(["X-A" => $text], "val$i");
foreach (["X: 1\r\n", "\r\nX: 1", " X: 1", "X: 1\n\nY: 2", "X: 1\r\n\r\nY: 2", "X: 1\rY", "X: 1\r\nY: 2", "  ", "X: 1\0", "\xe9X: 1", ":x", 5, 1.5, true, null, new Name, new Foo, STDIN] as $i => $v) t($v, "str$i");
"###,
        &[("sendmail_path", "cat > out.txt")],
    );
    assert_eq!(out, r###"ref: true "To: a@b\r\nSubject: s\r\nX-R: refd\r\n\r\nm\r\n"
empty: true "To: a@b\r\nSubject: s\r\n\r\nm\r\n"
emptylist: true "To: a@b\r\nSubject: s\r\n\r\nm\r\n"
list: true "To: a@b\r\nSubject: s\r\nX-A: 1\r\nX-A: 2\r\nFrom: me\r\n\r\nm\r\n"
[2] mail(): Multiple or malformed newlines found in additional_header
emptykey: false nothing
num: TypeError: "Header name cannot be numeric, 0 given"
neg: TypeError: "Header name cannot be numeric, -3 given"
numstr: TypeError: "Header name cannot be numeric, 12 given"
to: ValueError: "The additional headers cannot contain the \"To\" header"
subject: ValueError: "The additional headers cannot contain the \"Subject\" header"
fromarr: TypeError: "Header \"from\" must be of type string, array given"
type0: TypeError: "Header \"X-A\" must be of type array|string, int given"
type1: TypeError: "Header \"X-A\" must be of type array|string, float given"
type2: TypeError: "Header \"X-A\" must be of type array|string, true given"
type3: TypeError: "Header \"X-A\" must be of type array|string, false given"
type4: TypeError: "Header \"X-A\" must be of type array|string, null given"
type5: TypeError: "Header \"X-A\" must be of type array|string, Foo given"
type6: TypeError: "Header \"X-A\" must be of type array|string, Closure given"
type7: TypeError: "Header \"X-A\" must be of type array|string, resource given"
ntype0: TypeError: "Header \"X-A\" must only contain values of type string, int found"
ntype1: TypeError: "Header \"X-A\" must only contain values of type string, float found"
ntype2: TypeError: "Header \"X-A\" must only contain values of type string, true found"
ntype3: TypeError: "Header \"X-A\" must only contain values of type string, false found"
ntype4: TypeError: "Header \"X-A\" must only contain values of type string, null found"
ntype5: TypeError: "Header \"X-A\" must only contain values of type string, Foo found"
ntype6: TypeError: "Header \"X-A\" must only contain values of type string, Closure found"
ntype7: TypeError: "Header \"X-A\" must only contain values of type string, resource found"
ntype8: TypeError: "Header \"X-A\" must only contain values of type string, array found"
strkey: TypeError: "Header \"X-A\" must only contain numeric keys, \"k\" found"
two bad: ValueError: "Header \"X-A\" contains CR character that is not allowed in the header"
bad then type: TypeError: "Header \"X-A\" must only contain values of type string, int found"
bad then ok: ValueError: "Header \"X-A\" contains LF character that is not allowed in the header"
badname: ValueError: "Header name \"X A\" contains invalid characters"
nulname: ValueError: "Header name \"X\" contains invalid characters"
nulname type: TypeError: "Header \"X\" must be of type array|string, int given"
hiname: ValueError: "Header name \"X\ufffd\" contains invalid characters"
colon: ValueError: "Header name \"X:\" contains invalid characters"
del: ValueError: "Header name \"X\" contains invalid characters"
val0: ValueError: "Header \"X-A\" contains LF character that is not allowed in the header"
val1: true "To: a@b\r\nSubject: s\r\nX-A: a\n b\r\n\r\nm\r\n"
val2: true "To: a@b\r\nSubject: s\r\nX-A: a\n\tb\r\n\r\nm\r\n"
val3: ValueError: "Header \"X-A\" contains CR character that is not allowed in the header"
val4: ValueError: "Header \"X-A\" contains CRLF characters that are used as a line separator and are not allowed in the header"
val5: true "To: a@b\r\nSubject: s\r\nX-A: a\r\n b\r\n\r\nm\r\n"
val6: true "To: a@b\r\nSubject: s\r\nX-A: a\r\n\tb\r\n\r\nm\r\n"
val7: ValueError: "Header \"X-A\" contains NULL character that is not allowed in the header"
val8: ValueError: "Header \"X-A\" contains LF character that is not allowed in the header"
val9: ValueError: "Header \"X-A\" contains CR character that is not allowed in the header"
val10: ValueError: "Header \"X-A\" contains CRLF characters that are used as a line separator and are not allowed in the header"
val11: true "To: a@b\r\nSubject: s\r\nX-A: a\r\n \r\n\r\nm\r\n"
val12: true "To: a@b\r\nSubject: s\r\nX-A: a\n \r\n\r\nm\r\n"
val13: true "To: a@b\r\nSubject: s\r\nX-A: \r\n\r\nm\r\n"
str0: true "To: a@b\r\nSubject: s\r\nX: 1\r\n\r\nm\r\n"
[2] mail(): Multiple or malformed newlines found in additional_header
str1: false nothing
[2] mail(): Multiple or malformed newlines found in additional_header
str2: false nothing
[2] mail(): Multiple or malformed newlines found in additional_header
str3: false nothing
[2] mail(): Multiple or malformed newlines found in additional_header
str4: false nothing
str5: true "To: a@b\r\nSubject: s\r\nX: 1\rY\r\n\r\nm\r\n"
str6: true "To: a@b\r\nSubject: s\r\nX: 1\r\nY: 2\r\n\r\nm\r\n"
str7: true "To: a@b\r\nSubject: s\r\n\r\nm\r\n"
str8: ValueError: "mail(): Argument #4 ($additional_headers) must not contain any null bytes"
[2] mail(): Multiple or malformed newlines found in additional_header
str9: false nothing
[2] mail(): Multiple or malformed newlines found in additional_header
str10: false nothing
str11: true "To: a@b\r\nSubject: s\r\n5\r\n\r\nm\r\n"
str12: true "To: a@b\r\nSubject: s\r\n1.5\r\n\r\nm\r\n"
str13: true "To: a@b\r\nSubject: s\r\n1\r\n\r\nm\r\n"
[8192] mail(): Passing null to parameter #4 ($additional_headers) of type array|string is deprecated
str14: true "To: a@b\r\nSubject: s\r\n\r\nm\r\n"
str15: true "To: a@b\r\nSubject: s\r\nfrom object\r\n\r\nm\r\n"
str16: TypeError: "mail(): Argument #4 ($additional_headers) must be of type array|string, Foo given"
str17: TypeError: "mail(): Argument #4 ($additional_headers) must be of type array|string, resource given"
"###);
}

/// Verifies the header-injection cleanup of the recipient and subject, folds kept, the NUL-byte
/// refusals in php's order, coercive binding, and the callable, named and case-insensitive forms.
#[test]
fn test_core_mail_binds_and_cleans_arguments() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
class Name { public function __construct(private string $n) {} public function __toString(): string { return $this->n; } }
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return (string) json_encode($t, JSON_INVALID_UTF8_SUBSTITUTE); }
function t(string $label, array $a): void {
    try { $r = call_user_func_array("mail", $a); echo $label, ": ", var_export($r, true), " ", sent(), "\n"; }
    catch (\Throwable $e) { echo $label, ": ", get_class($e), ": ", $e->getMessage(), "\n"; }
}
t("ctl", ["a\tb\r\n c\x01d \n", "s\nub\r\n\t \tx\x7f y\r\n", "m\r\nn\n"]);
t("fold end", ["a\r\n", "s\r\n ", ""]); t("fold2", ["a\r\n \r\n b", "q\r\n\r\n x", "z"]);
t("empty", ["", "", ""]); t("spaces", ["   ", " \t", "x"]);
t("nul1", ["a\0", "s", "m"]); t("nul2", ["a", "s\0", "m"]); t("nul3", ["a", "s", "m\0"]); t("nul45", ["a", "s", "m", "h\0", "p\0"]); t("nul4", ["a", "s", "m", "h\0", ""]);
t("order", [[], "s\0", "m"]); t("order2", ["a\0", [], "m"]); t("order3", ["a", "s", "m", new stdClass, "p\0"]);
t("type", ["a", "s", "m", 5]); t("null", [null, null, null, null, null]);
t("objects", [new Name("to@x"), new Name("subj"), new Name("body"), new Name("X: y"), new Name("")]);
t("late refusal", [new Name("to@x"), new Name("subj"), new Name("body"), new Name("X: y"), []]);
t("named", ["message" => "m", "to" => "a", "subject" => "s", "additional_headers" => ["X" => "1"]]);
var_dump(mail(message: "m", to: "direct named", subject: "s")); echo sent(), "\n";
$f = "mail"; var_dump($f("v", "s", "m")); echo sent(), "\n";
$g = mail(...); var_dump($g("fcc", "s", "m", ["A" => "b"])); echo sent(), "\n";
var_dump(call_user_func("mail", "cuf", "s", "m")); echo sent(), "\n";
var_dump(call_user_func_array("mail", ["to" => "cufa", "subject" => "s", "message" => "m", "additional_headers" => "H: 1"])); echo sent(), "\n";
var_dump(MAIL("up", "s", "m"), \mail("ns", "s", "m"));
echo sent(), "\n";
var_dump(mail("direct", "s", "m", ["X" => ["1", "2"]], "")); echo sent(), "\n";
var_dump(mail("direct", "s", "m", "X: 1")); echo sent(), "\n";

$all = ["spread", "s", "m", ["X" => "1"]]; var_dump(mail(...$all)); echo sent(), "\n";
$some = ["s", "m"]; var_dump(mail("spread tail", ...$some)); echo sent(), "\n";
$named = ["subject" => "s", "to" => "spread names", "message" => "m"]; var_dump(mail(...$named)); echo sent(), "\n";
"###,
        &[("sendmail_path", "cat > out.txt")],
    );
    assert_eq!(out, r###"ctl: true "To: a b\r\n c d\r\nSubject: s ub\r\n\t \tx  y\r\n\r\nm\r\nn\n\r\n"
fold end: true "To: a\r\nSubject: s\r\n\r\n\r\n"
fold2: true "To: a\r\n \r\n b\r\nSubject: q  \r\n x\r\n\r\nz\r\n"
empty: true "To: \r\nSubject: \r\n\r\n\r\n"
spaces: true "To: \r\nSubject: \r\n\r\nx\r\n"
nul1: ValueError: mail(): Argument #1 ($to) must not contain any null bytes
nul2: ValueError: mail(): Argument #2 ($subject) must not contain any null bytes
nul3: ValueError: mail(): Argument #3 ($message) must not contain any null bytes
nul45: ValueError: mail(): Argument #5 ($additional_params) must not contain any null bytes
nul4: ValueError: mail(): Argument #4 ($additional_headers) must not contain any null bytes
order: TypeError: mail(): Argument #1 ($to) must be of type string, array given
order2: ValueError: mail(): Argument #1 ($to) must not contain any null bytes
order3: TypeError: mail(): Argument #4 ($additional_headers) must be of type array|string, stdClass given
type: true "To: a\r\nSubject: s\r\n5\r\n\r\nm\r\n"
[8192] mail(): Passing null to parameter #1 ($to) of type string is deprecated
[8192] mail(): Passing null to parameter #2 ($subject) of type string is deprecated
[8192] mail(): Passing null to parameter #3 ($message) of type string is deprecated
[8192] mail(): Passing null to parameter #4 ($additional_headers) of type array|string is deprecated
[8192] mail(): Passing null to parameter #5 ($additional_params) of type string is deprecated
null: true "To: \r\nSubject: \r\n\r\n\r\n"
objects: true "To: to@x\r\nSubject: subj\r\nX: y\r\n\r\nbody\r\n"
late refusal: TypeError: mail(): Argument #5 ($additional_params) must be of type string, array given
named: true "To: a\r\nSubject: s\r\nX: 1\r\n\r\nm\r\n"
bool(true)
"To: direct named\r\nSubject: s\r\n\r\nm\r\n"
bool(true)
"To: v\r\nSubject: s\r\n\r\nm\r\n"
bool(true)
"To: fcc\r\nSubject: s\r\nA: b\r\n\r\nm\r\n"
bool(true)
"To: cuf\r\nSubject: s\r\n\r\nm\r\n"
bool(true)
"To: cufa\r\nSubject: s\r\nH: 1\r\n\r\nm\r\n"
bool(true)
bool(true)
"To: ns\r\nSubject: s\r\n\r\nm\r\n"
bool(true)
"To: direct\r\nSubject: s\r\nX: 1\r\nX: 2\r\n\r\nm\r\n"
bool(true)
"To: direct\r\nSubject: s\r\nX: 1\r\n\r\nm\r\n"
bool(true)
"To: spread\r\nSubject: s\r\nX: 1\r\n\r\nm\r\n"
bool(true)
"To: spread tail\r\nSubject: s\r\n\r\nm\r\n"
bool(true)
"To: spread names\r\nSubject: s\r\n\r\nm\r\n"
"###);
}

/// Verifies `strict_types=1` refuses every conversion, `null` and `Stringable` included, and that
/// a callable wrapper binds by its caller's mode.
#[test]
fn test_core_mail_binds_strictly() {
    let out = run(
        r###"<?php
declare(strict_types=1);
class Name { public function __toString(): string { return "o"; } }
function pick(mixed $v): mixed { return $v; }
foreach ([[1, "s", "m"], ["a", 1.5, "m"], ["a", "s", true], ["a", "s", "m", 5], ["a", "s", "m", null], ["a", "s", "m", new Name], ["a", "s", "m", [], null], ["a", "s", "m", false]] as $a) {
    try { call_user_func_array("mail", $a); echo "sent\n"; } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
}
try { mail("a", "s", "m", pick(7)); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$f = "mail";
try { $f("a", "s", "m", 7); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(mail("a", "s", "m", ["X" => "1"]));
"###,
        &[("sendmail_path", "cat > out.txt")],
    );
    assert_eq!(out, r###"mail(): Argument #1 ($to) must be of type string, int given
mail(): Argument #2 ($subject) must be of type string, float given
mail(): Argument #3 ($message) must be of type string, true given
mail(): Argument #4 ($additional_headers) must be of type array|string, int given
mail(): Argument #4 ($additional_headers) must be of type array|string, null given
mail(): Argument #4 ($additional_headers) must be of type array|string, Name given
mail(): Argument #5 ($additional_params) must be of type string, null given
mail(): Argument #4 ($additional_headers) must be of type array|string, false given
mail(): Argument #4 ($additional_headers) must be of type array|string, int given
mail(): Argument #4 ($additional_headers) must be of type array|string, int given
bool(true)
"###);
}

/// Verifies the exit statuses that count as a delivery (0 and 75), the warnings for the others and
/// for a signal, and that the extra parameters reach the command escaped. `exec` replaces the
/// shell that runs the command: one that forks it reports the signal as status 137.
#[test]
fn test_core_mail_reports_how_the_command_ended() {
    let out = run(
        r###"<?php
// macOS names signal 9 "Killed: 9".
set_error_handler(function (int $no, string $msg): bool { echo "[$no] ", str_replace("Killed: 9", "Killed", $msg), "\n"; return true; });
function t(string $script, string $params = ""): void {
    file_put_contents("cmd.sh", $script);
    var_dump(mail("a", "s", "m", [], $params));
}
t("cat > /dev/null; exit 0"); t("cat > /dev/null; exit 75"); t("cat > /dev/null; exit 3"); t("exit 255");
t("kill -9 $$");
// The command ends without reading a message larger than the pipe holds.
file_put_contents("cmd.sh", "exit 4");
var_dump(mail("a", "s", str_repeat("m", 1 << 20)));
t("cat > /dev/null; printf '%s\n' \"$@\"", "-f a;b `x` \"q $(id)");
"###,
        &[("sendmail_path", "exec sh cmd.sh")],
    );
    assert_eq!(out, r###"bool(true)
bool(true)
[2] mail(): Sendmail exited with non-zero exit code 3
bool(false)
[2] mail(): Sendmail exited with non-zero exit code 255
bool(false)
[2] mail(): Sendmail killed by signal 9 (Killed)
bool(false)
[2] mail(): Sendmail exited with non-zero exit code 4
bool(false)
-f
a;b
`x`
"q
$(id)
bool(true)
"###);
}

/// Verifies `mail.force_extra_parameters` replaces `$additional_params` in every call, escaped.
#[test]
fn test_core_mail_forces_extra_parameters() {
    let out = run(
        r###"<?php
file_put_contents("cmd.sh", "cat > /dev/null; echo \"\$@\"");
function t(string $params): void { var_dump(mail("a", "s", "m", [], $params)); }
t("-ignored"); t("");
"###,
        &[("sendmail_path", "sh cmd.sh"), ("mail.force_extra_parameters", "-q a*b")],
    );
    assert_eq!(out, r###"-q a*b
bool(true)
-q a*b
bool(true)
"###);
}

/// Verifies the default separator is `\r\n` and the message keeps its line breaks.
#[test]
fn test_core_mail_line_mode_crlf() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return str_replace(getmyuid() . ":test.php", "OWNER:FILE", (string) json_encode($t)); }
var_dump(mail("a\nb", "sub", "l1\r\nl2\rl3\nl4\r\n\r\n", ["X-A" => "1", "X-B" => ["2", "3"]]));
echo sent(), "\n";
var_dump(mail("a", "sub", "l1\nl2"));
echo sent(), "\n";
if (is_file("log.txt")) {
    // Each entry is "[date zone] mail() on [path:line]: ...": keep what does not vary.
    foreach (explode("\n", (string) file_get_contents("log.txt")) as $entry) {
        $at = strpos($entry, "] mail() on [");
        if ($at !== false) {
            $stamp = substr($entry, 1, $at - 1);
            $rest = substr($entry, $at + 13);
            echo strlen($stamp), " ", substr($stamp, -4), " ", basename(substr($rest, 0, (int) strpos($rest, ":"))), substr($rest, (int) strpos($rest, ":")), "\n";
        }
    }
}
"###,
        &[("sendmail_path", "cat > out.txt")],
    );
    assert_eq!(out, r###"bool(true)
"To: a b\r\nSubject: sub\r\nX-A: 1\r\nX-B: 2\r\nX-B: 3\r\n\r\nl1\r\nl2\rl3\nl4\r\n\r\n\r\n"
bool(true)
"To: a\r\nSubject: sub\r\n\r\nl1\nl2\r\n"
"###);
}

/// Verifies `lf` separates with `\n` and converts the message.
#[test]
fn test_core_mail_line_mode_lf() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return str_replace(getmyuid() . ":test.php", "OWNER:FILE", (string) json_encode($t)); }
var_dump(mail("a\nb", "sub", "l1\r\nl2\rl3\nl4\r\n\r\n", ["X-A" => "1", "X-B" => ["2", "3"]]));
echo sent(), "\n";
var_dump(mail("a", "sub", "l1\nl2"));
echo sent(), "\n";
if (is_file("log.txt")) {
    // Each entry is "[date zone] mail() on [path:line]: ...": keep what does not vary.
    foreach (explode("\n", (string) file_get_contents("log.txt")) as $entry) {
        $at = strpos($entry, "] mail() on [");
        if ($at !== false) {
            $stamp = substr($entry, 1, $at - 1);
            $rest = substr($entry, $at + 13);
            echo strlen($stamp), " ", substr($stamp, -4), " ", basename(substr($rest, 0, (int) strpos($rest, ":"))), substr($rest, (int) strpos($rest, ":")), "\n";
        }
    }
}
"###,
        &[("sendmail_path", "cat > out.txt"), ("mail.cr_lf_mode", "lf")],
    );
    assert_eq!(out, r###"bool(true)
"To: a b\nSubject: sub\nX-A: 1\r\nX-B: 2\r\nX-B: 3\n\nl1\nl2\rl3\nl4\n\n\n"
bool(true)
"To: a\nSubject: sub\n\nl1\nl2\n"
"###);
}

/// Verifies `mixed` separates with `\n` and keeps the message.
#[test]
fn test_core_mail_line_mode_mixed() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return str_replace(getmyuid() . ":test.php", "OWNER:FILE", (string) json_encode($t)); }
var_dump(mail("a\nb", "sub", "l1\r\nl2\rl3\nl4\r\n\r\n", ["X-A" => "1", "X-B" => ["2", "3"]]));
echo sent(), "\n";
var_dump(mail("a", "sub", "l1\nl2"));
echo sent(), "\n";
if (is_file("log.txt")) {
    // Each entry is "[date zone] mail() on [path:line]: ...": keep what does not vary.
    foreach (explode("\n", (string) file_get_contents("log.txt")) as $entry) {
        $at = strpos($entry, "] mail() on [");
        if ($at !== false) {
            $stamp = substr($entry, 1, $at - 1);
            $rest = substr($entry, $at + 13);
            echo strlen($stamp), " ", substr($stamp, -4), " ", basename(substr($rest, 0, (int) strpos($rest, ":"))), substr($rest, (int) strpos($rest, ":")), "\n";
        }
    }
}
"###,
        &[("sendmail_path", "cat > out.txt"), ("mail.cr_lf_mode", "mixed")],
    );
    assert_eq!(out, r###"bool(true)
"To: a b\nSubject: sub\nX-A: 1\r\nX-B: 2\r\nX-B: 3\n\nl1\r\nl2\rl3\nl4\r\n\r\n\n"
bool(true)
"To: a\nSubject: sub\n\nl1\nl2\n"
"###);
}

/// Verifies an empty mode, which php accepts, separates with `\n` and keeps the message.
#[test]
fn test_core_mail_line_mode_empty() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return str_replace(getmyuid() . ":test.php", "OWNER:FILE", (string) json_encode($t)); }
var_dump(mail("a\nb", "sub", "l1\r\nl2\rl3\nl4\r\n\r\n", ["X-A" => "1", "X-B" => ["2", "3"]]));
echo sent(), "\n";
var_dump(mail("a", "sub", "l1\nl2"));
echo sent(), "\n";
if (is_file("log.txt")) {
    // Each entry is "[date zone] mail() on [path:line]: ...": keep what does not vary.
    foreach (explode("\n", (string) file_get_contents("log.txt")) as $entry) {
        $at = strpos($entry, "] mail() on [");
        if ($at !== false) {
            $stamp = substr($entry, 1, $at - 1);
            $rest = substr($entry, $at + 13);
            echo strlen($stamp), " ", substr($stamp, -4), " ", basename(substr($rest, 0, (int) strpos($rest, ":"))), substr($rest, (int) strpos($rest, ":")), "\n";
        }
    }
}
"###,
        &[("sendmail_path", "cat > out.txt"), ("mail.cr_lf_mode", "")],
    );
    assert_eq!(out, r###"bool(true)
"To: a b\nSubject: sub\nX-A: 1\r\nX-B: 2\r\nX-B: 3\n\nl1\r\nl2\rl3\nl4\r\n\r\n\n"
bool(true)
"To: a\nSubject: sub\n\nl1\nl2\n"
"###);
}

/// Verifies `mail.mixed_lf_and_crlf` separates with `\n` in `crlf` mode.
#[test]
fn test_core_mail_line_mode_flag() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return str_replace(getmyuid() . ":test.php", "OWNER:FILE", (string) json_encode($t)); }
var_dump(mail("a\nb", "sub", "l1\r\nl2\rl3\nl4\r\n\r\n", ["X-A" => "1", "X-B" => ["2", "3"]]));
echo sent(), "\n";
var_dump(mail("a", "sub", "l1\nl2"));
echo sent(), "\n";
if (is_file("log.txt")) {
    // Each entry is "[date zone] mail() on [path:line]: ...": keep what does not vary.
    foreach (explode("\n", (string) file_get_contents("log.txt")) as $entry) {
        $at = strpos($entry, "] mail() on [");
        if ($at !== false) {
            $stamp = substr($entry, 1, $at - 1);
            $rest = substr($entry, $at + 13);
            echo strlen($stamp), " ", substr($stamp, -4), " ", basename(substr($rest, 0, (int) strpos($rest, ":"))), substr($rest, (int) strpos($rest, ":")), "\n";
        }
    }
}
"###,
        &[("sendmail_path", "cat > out.txt"), ("mail.mixed_lf_and_crlf", "1")],
    );
    assert_eq!(out, r###"bool(true)
"To: a b\nSubject: sub\nX-A: 1\r\nX-B: 2\r\nX-B: 3\n\nl1\r\nl2\rl3\nl4\r\n\r\n\n"
bool(true)
"To: a\nSubject: sub\n\nl1\nl2\n"
"###);
}

/// Verifies `mail.log` appends one dated line per call, with the headers as the call gave them, and
/// `mail.add_x_header` puts the owner and file name before them.
#[test]
fn test_core_mail_logs_calls_and_adds_the_script_header() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return str_replace(getmyuid() . ":test.php", "OWNER:FILE", (string) json_encode($t)); }
var_dump(mail("a\nb", "sub", "l1\r\nl2\rl3\nl4\r\n\r\n", ["X-A" => "1", "X-B" => ["2", "3"]]));
echo sent(), "\n";
var_dump(mail("a", "sub", "l1\nl2"));
echo sent(), "\n";
if (is_file("log.txt")) {
    // Each entry is "[date zone] mail() on [path:line]: ...": keep what does not vary.
    foreach (explode("\n", (string) file_get_contents("log.txt")) as $entry) {
        $at = strpos($entry, "] mail() on [");
        if ($at !== false) {
            $stamp = substr($entry, 1, $at - 1);
            $rest = substr($entry, $at + 13);
            echo strlen($stamp), " ", substr($stamp, -4), " ", basename(substr($rest, 0, (int) strpos($rest, ":"))), substr($rest, (int) strpos($rest, ":")), "\n";
        }
    }
}
"###,
        &[("sendmail_path", "cat > out.txt"), ("mail.log", "log.txt"), ("mail.add_x_header", "1")],
    );
    assert_eq!(out, r###"bool(true)
"To: a b\r\nSubject: sub\r\nX-PHP-Originating-Script: OWNER:FILE\r\nX-A: 1\r\nX-B: 2\r\nX-B: 3\r\n\r\nl1\r\nl2\rl3\nl4\r\n\r\n\r\n"
bool(true)
"To: a\r\nSubject: sub\r\nX-PHP-Originating-Script: OWNER:FILE\r\n\r\nl1\nl2\r\n"
24  UTC test.php:4]: To: a b -- Headers: X-A: 1  X-B: 2  X-B: 3 -- Subject: sub
24  UTC test.php:6]: To: a -- Headers:  -- Subject: sub
"###);
}

/// Verifies an unopenable `mail.log` warns and the message still goes out, and that an error handler
/// that throws from the warning ends the call before it is sent.
#[test]
fn test_core_mail_log_that_cannot_open() {
    let out = run(
        r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
var_dump(mail("a", "s", "m"));
set_error_handler(function (int $no, string $msg): bool { throw new RuntimeException("thrown: $msg"); });
class Text { public function __toString(): string { return str_repeat("t", 3); } }
try { mail(new Text(), new Text(), new Text(), ["X" => "1"], new Text()); echo "sent\n"; } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
"###,
        &[("sendmail_path", "cat > /dev/null"), ("mail.log", "/nonexistent/mail.log")],
    );
    assert_eq!(out, r###"[2] mail(/nonexistent/mail.log): Failed to open stream: No such file or directory
bool(true)
thrown: mail(/nonexistent/mail.log): Failed to open stream: No such file or directory
"###);
}

/// Verifies the warning when `popen()` cannot open a pipe: the program runs itself again with few
/// descriptors and opens files until none is left.
#[test]
fn test_core_mail_without_a_pipe() {
    let out = run(
        r###"<?php
if ($argc === 1) {
    passthru("ulimit -n 64; " . escapeshellarg($argv[0]) . " fill");
    exit;
}
set_error_handler(function (int $no, string $msg): bool { if (strpos($msg, "mail()") === 0) echo "[$no] $msg\n"; return true; });
$open = [];
while (($handle = fopen("/dev/null", "r")) !== false) { $open[] = $handle; }
var_dump(mail("a", "s", "m", ["X" => "1"]));
$open = [];
var_dump(mail("a", "s", "m", ["X" => "1"]));
"###,
        &[("sendmail_path", "cat > /dev/null")],
    );
    assert_eq!(out, r###"[2] mail(): Could not execute mail delivery program 'cat > /dev/null'
bool(false)
bool(true)
"###);
}

/// Verifies the defaults of the nine directives, that `ini_set()` moves only `INI_ALL` ones, and
/// that `ini_get_all()` lists them without regard to case.
#[test]
fn test_core_mail_ini_directives() {
    let out = run(
        r###"<?php
foreach (["sendmail_path", "sendmail_from", "SMTP", "smtp_port", "mail.add_x_header", "mail.mixed_lf_and_crlf", "mail.cr_lf_mode", "mail.log", "mail.force_extra_parameters"] as $name) {
    echo $name, " ", json_encode(ini_get($name)), " ", json_encode(ini_set($name, "2")), " ", json_encode(ini_get($name)), "\n";
}
$names = array_values(array_filter(array_keys(ini_get_all("core", false)), fn ($name) => stripos((string) $name, "mail") !== false || stripos((string) $name, "smtp") !== false));
echo implode(" ", $names), "\n";
echo json_encode(ini_get_all()["mail.log"]), json_encode(ini_get_all()["SMTP"]), "\n";
"###,
        &[],
    );
    assert_eq!(out, r###"sendmail_path "\/usr\/sbin\/sendmail -t -i" false "\/usr\/sbin\/sendmail -t -i"
sendmail_from "" "" "2"
SMTP "localhost" "localhost" "2"
smtp_port "25" "25" "2"
mail.add_x_header "0" false "0"
mail.mixed_lf_and_crlf "0" false "0"
mail.cr_lf_mode "crlf" false "crlf"
mail.log "" false ""
mail.force_extra_parameters "" false ""
mail.add_x_header mail.cr_lf_mode mail.force_extra_parameters mail.log mail.mixed_lf_and_crlf sendmail_from sendmail_path SMTP smtp_port
{"global_value":null,"local_value":null,"access":6}{"global_value":"localhost","local_value":"2","access":7}
"###);
}

/// Verifies code `eval()` compiles at run time sends through the same helpers, and that a refused
/// value of a class it declares is named.
#[test]
fn test_core_mail_from_eval() {
    let out = run(
        r###"<?php
function sent(): string { if (!is_file("out.txt")) return "nothing"; $t = (string) file_get_contents("out.txt"); unlink("out.txt"); return (string) json_encode($t); }
$code = $argc > 0 ? '
var_dump(mail("e\nv", "s", "m", ["X" => ["1", "2"]])); echo sent(), "\n";
var_dump(mail("ev", "s", "m", "X: 1")); echo sent(), "\n";
var_dump(mail(subject: "s", to: "named", message: "m")); echo sent(), "\n";
class Late {}
try { mail("ev", "s", "m", ["X" => new Late]); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { mail("ev", "s", "m", ["To" => "x"]); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
try { mail("ev", "s\0", "m"); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
' : '';
eval($code);
"###,
        &[("sendmail_path", "cat > out.txt")],
    );
    assert_eq!(out, r###"bool(true)
"To: e v\r\nSubject: s\r\nX: 1\r\nX: 2\r\n\r\nm\r\n"
bool(true)
"To: ev\r\nSubject: s\r\nX: 1\r\n\r\nm\r\n"
bool(true)
"To: named\r\nSubject: s\r\n\r\nm\r\n"
Header "X" must be of type array|string, Late given
The additional headers cannot contain the "To" header
mail(): Argument #2 ($subject) must not contain any null bytes
"###);
}

/// Verifies the strings a call owns are freed when it returns and when a refusal, a conversion or
/// an error handler throws.
#[test]
fn test_core_mail_releases_every_string() {
    let out = run_with_heap_debug(
        r###"<?php
class Text { public function __construct(private string $n) {} public function __toString(): string { return str_repeat($this->n, 1); } }
function headers(int $n): array { return ["X-" . $n => "v" . $n, "X-L" => ["a" . $n, "b" . $n]]; }
set_error_handler(function (int $no, string $msg): bool { throw new RuntimeException($msg); });
function attempt(array $args): string {
    try { return call_user_func_array("mail", $args) ? "sent" : "not sent"; } catch (\Throwable $e) { return $e->getMessage(); }
}
for ($i = 0; $i < 3; $i++) {
    echo attempt([new Text("to$i"), new Text("s$i"), new Text("m$i"), headers($i), new Text("")]), "\n";
    echo attempt([new Text("to$i"), new Text("s$i"), new Text("m$i"), new Text("X: $i"), []]), "\n";
    echo attempt([new Text("to$i"), new Text("s$i"), new Text("m$i"), ["X-$i" => ["a\n$i", 5]]]), "\n";
    echo attempt([new Text("to$i"), new Text("s$i"), new Text("m$i"), ["X $i" => "v$i"]]), "\n";
    echo attempt([new Text("to$i"), new Text("s$i"), new Text("m$i"), " X: $i"]), "\n";
    echo attempt([new Text("to$i"), new Text("s\0$i"), new Text("m$i")]), "\n";
}
// A handler still registered when the program ends counts as live.
restore_error_handler();
"###,
        &[("sendmail_path", "cat > /dev/null")],
    );
    assert_eq!(out, r###"sent
mail(): Argument #5 ($additional_params) must be of type string, array given
Header "X-0" must only contain values of type string, int found
Header name "X 0" contains invalid characters
mail(): Multiple or malformed newlines found in additional_header
mail(): Argument #2 ($subject) must not contain any null bytes
sent
mail(): Argument #5 ($additional_params) must be of type string, array given
Header "X-1" must only contain values of type string, int found
Header name "X 1" contains invalid characters
mail(): Multiple or malformed newlines found in additional_header
mail(): Argument #2 ($subject) must not contain any null bytes
sent
mail(): Argument #5 ($additional_params) must be of type string, array given
Header "X-2" must only contain values of type string, int found
Header name "X 2" contains invalid characters
mail(): Multiple or malformed newlines found in additional_header
mail(): Argument #2 ($subject) must not contain any null bytes
"###);
}

/// Verifies the texts mail() builds are freed when they are too long for the shared buffer: headers,
/// with a refused element before or after the long one, recipient, message, log line and extra
/// parameters.
#[test]
fn test_core_mail_releases_texts_on_the_heap() {
    let out = run_with_heap_debug(
        r###"<?php
function attempt(string $to, string $message, array|string $headers, string $params): string {
    try { $answer = mail($to, "s", $message, $headers, $params) ? "sent" : "not sent"; } catch (\Throwable $e) { $answer = $e->getMessage(); }
    // Whether a command line this long runs depends on the system: only the memory matters then.
    return $params !== "" ? "attempted" : $answer;
}
class Report {
    public function __construct(private array $call) {}
    public function __toString(): string { echo attempt(...$this->call), "\n"; return ""; }
}
set_error_handler(function (int $no, string $msg): bool { if (strpos($msg, "newlines") !== false) echo "[$no] $msg\n"; return true; });
$big = str_repeat("a", 400000 + $argc);
// One call at a time keeps the texts alive together inside the 8 MiB heap.
for ($i = 0; $i < 9; $i++) {
    $call = match ($i) {
        0 => ["to", "m", ["X" => ["bad\nvalue", $big]], ""],
        1 => ["to", "m", ["X" => [$big, "bad\nvalue"]], ""],
        2 => ["to", "m", ["X" => [$big, 5]], ""],
        3 => ["to", "m", ["X" => [$big]], ""],
        4 => ["to", "m", "X: $big", ""],
        5 => ["to", "m", "X: $big\n\nY", ""],
        6 => [$big, "m", [], ""],
        7 => ["to", "$big\r\n", [], ""],
        default => ["to", "m", [], $big],
    };
    // sprintf() holds all but 288 KB of the shared 8 MiB buffer open while `__toString()` calls
    // mail(), so the texts mail() builds move to the heap.
    echo strlen(sprintf("%'f8100000d%s", $argc, new Report($call))), "\n";
}
restore_error_handler();
"###,
        &[("sendmail_path", "cat > /dev/null"), ("mail.log", "/dev/null"), ("mail.cr_lf_mode", "lf")],
    );
    assert_eq!(out, r###"Header "X" contains LF character that is not allowed in the header
8100000
Header "X" contains LF character that is not allowed in the header
8100000
Header "X" must only contain values of type string, int found
8100000
sent
8100000
sent
8100000
[2] mail(): Multiple or malformed newlines found in additional_header
not sent
8100000
sent
8100000
sent
8100000
attempted
8100000
"###);
}

/// Verifies `mail.log=syslog` sends the line to the system logger, here copied to stderr by
/// `LOG_PERROR`, and creates no file of that name.
#[test]
fn test_core_mail_logs_to_the_system_logger() {
    let out = compile_and_run_capture_with_ini(
        r###"<?php
openlog("mail-test", LOG_PERROR, LOG_USER);
var_dump(mail("a\nb", "s", "m", ["X" => "1", "Y" => ["2", "3"]]));
var_dump(file_exists("out.txt"), file_exists("syslog"));
"###,
        &overrides(&[("sendmail_path", "cat > out.txt"), ("mail.log", "syslog")]),
    );
    assert_eq!(out.stdout, "bool(true)\nbool(true)\nbool(false)\n", "{}", out.stderr);
    // glibc writes `<prefix>: <entry>`, macOS a date, `<prefix>[<pid>] <Notice>: <entry>`.
    let prefix = if cfg!(target_os = "linux") { "mail-test: mail() on [" } else { "mail-test[" };
    assert!(out.stderr.contains(prefix), "{}", out.stderr);
    assert!(out.stderr.contains(": mail() on ["), "{}", out.stderr);
    assert!(out.stderr.contains("test.php:3]: To: a b -- Headers: X: 1  Y: 2  Y: 3 -- Subject: s"), "{}", out.stderr);
}

/// Compiles `source` for the php `version` profile and returns its stdout and stderr together.
fn run_merged(source: &str, ini: &[(&str, &str)], version: PhpVersion) -> String {
    let out = with_ini_overrides(&overrides(ini), || compile_and_run_capture_merged_with_php_version(source, version));
    assert!(out.success, "{}", out.stdout);
    out.stdout
}

/// Verifies `mail.log=syslog` opens a closed log itself in every version: also in php 8.1 to 8.3,
/// whose `syslog()` leaves that to the C library, the entry does not reach stderr through the
/// `LOG_PERROR` of the `openlog()` that `closelog()` ended.
#[test]
fn test_core_mail_log_opens_a_closed_system_log_by_version() {
    let source = r###"<?php
openlog("mail-test", LOG_PERROR, LOG_USER);
var_dump(mail("a", "first", "m"), closelog(), mail("a", "second", "m"));
"###;
    for version in [PhpVersion::Php83, PhpVersion::Php85] {
        let out = run_merged(source, &[("sendmail_path", "cat > /dev/null"), ("mail.log", "syslog")], version);
        assert!(out.contains("Subject: first"), "{version:?}: {out}");
        assert!(!out.contains("Subject: second"), "{version:?}: {out}");
        assert!(out.ends_with("bool(true)\nbool(true)\nbool(true)\n"), "{version:?}: {out}");
    }
}

/// Verifies what an empty `sendmail_path` means: up to php 8.5 the shell runs the empty command,
/// and 8.6 answers `false` without a warning, after the check of the headers. The command reads
/// nothing, so a message larger than the pipe breaks it in every run: glibc's `pclose()` reports
/// that, as in `php -n` 8.5.10, and another C library may report the command's status 0 instead.
/// A short message would depend on which process is faster.
#[test]
fn test_core_mail_empty_command_by_version() {
    let source = r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
$sent = mail("a", "s", str_repeat("m", 1 << 20));
var_dump(ini_get("sendmail_path"), $sent, mail("a", "s", "m", "X: 1\n\nY"));
"###;
    let headers = "[2] mail(): Multiple or malformed newlines found in additional_header\n";
    let broken = format!("[2] mail(): Sendmail pclose failed 32 (Broken pipe)\n{headers}string(0) \"\"\nbool(false)\nbool(false)\n");
    let ran = format!("{headers}string(0) \"\"\nbool(true)\nbool(false)\n");
    for value in ["", "Off"] {
        let ini = [("sendmail_path", value)];
        let out = run_merged(source, &ini, PhpVersion::Php85);
        assert!(out == broken || (!cfg!(target_os = "linux") && out == ran), "{value:?}: {out}");
        assert_eq!(
            run_merged(source, &ini, PhpVersion::Php86),
            format!("{headers}string(0) \"\"\nbool(false)\nbool(false)\n"),
            "{value:?}"
        );
    }
}

/// Verifies how the command's end reads by version: before php 8.5 only status 0 is a delivery,
/// and every other end answers `false` without a warning.
#[test]
fn test_core_mail_command_status_by_version() {
    let source = r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
foreach (["exit 0", "exit 75", "exit 3"] as $end) {
    file_put_contents("cmd.sh", "cat > /dev/null; $end");
    var_dump(mail("a", "s", "m"));
}
"###;
    let old = "bool(true)\nbool(false)\nbool(false)\n";
    let new = "bool(true)\nbool(true)\n[2] mail(): Sendmail exited with non-zero exit code 3\nbool(false)\n";
    for (version, expected) in [(PhpVersion::Php82, old), (PhpVersion::Php84, old), (PhpVersion::Php85, new)] {
        assert_eq!(run_merged(source, &[("sendmail_path", "sh cmd.sh")], version), expected, "{version:?}");
    }
}

/// Verifies the values of a headers array by version: before php 8.2 a lone `\n` passes, and
/// every refused value has the same message. A `\n` that ends the headers then meets the check of
/// `php_mail()`. The 8.2 lines are those of `php -n` 8.5.10, the 8.1 ones follow php-src.
#[test]
fn test_core_mail_header_values_by_version() {
    let source = r###"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
foreach (["a\nb", "a\n b", "a\r\n b", "a\r\nb", "a\rb", "a\0b", "a\n"] as $v) {
    try { echo mail("a", "s", "m", ["X" => $v]) ? "sent\n" : "not sent\n"; } catch (\Throwable $e) { echo $e->getMessage(), "\n"; }
}
"###;
    let bad = "Header \"X\" has invalid format, or contains invalid characters\n";
    let old = format!(
        "sent\nsent\nsent\n{bad}{bad}{bad}[2] mail(): Multiple or malformed newlines found in additional_header\nnot sent\n"
    );
    let new = "Header \"X\" contains LF character that is not allowed in the header\nsent\nsent\n\
        Header \"X\" contains CRLF characters that are used as a line separator and are not allowed in the header\n\
        Header \"X\" contains CR character that is not allowed in the header\n\
        Header \"X\" contains NULL character that is not allowed in the header\n\
        Header \"X\" contains LF character that is not allowed in the header\n";
    for (version, expected) in [(PhpVersion::Php81, old.as_str()), (PhpVersion::Php82, new), (PhpVersion::Php85, new)] {
        assert_eq!(run_merged(source, &[("sendmail_path", "cat > /dev/null")], version), expected, "{version:?}");
    }
}

/// Verifies the warning about a `mail.log` that does not open: php 8.6 leaves its path out.
#[test]
fn test_core_mail_log_warning_by_version() {
    let ini = [("sendmail_path", "cat > /dev/null"), ("mail.log", "/nonexistent/mail.log")];
    for (version, name) in [(PhpVersion::Php85, "mail(/nonexistent/mail.log)"), (PhpVersion::Php86, "mail()")] {
        let out = run_merged(r#"<?php var_dump(mail("a", "s", "m"));"#, &ini, version);
        let warning = format!("Warning: {name}: Failed to open stream: No such file or directory in ");
        assert!(out.contains(&warning) && out.ends_with("bool(true)\n"), "{version:?}: {out}");
    }
}

/// Verifies what an empty `mail.force_extra_parameters` means: up to php 8.5 it drops the call's
/// parameters, and 8.6 keeps them.
#[test]
fn test_core_mail_empty_forced_parameters_by_version() {
    let source = r###"<?php
file_put_contents("cmd.sh", "cat > /dev/null; echo \"[\$*]\"\n");
var_dump(mail("a", "s", "m", [], "-x a;b"));
"###;
    for value in ["", "Off"] {
        for (version, seen) in [(PhpVersion::Php85, "[]"), (PhpVersion::Php86, "[-x a;b]")] {
            assert_eq!(
                run_merged(source, &[("sendmail_path", "sh cmd.sh"), ("mail.force_extra_parameters", value)], version),
                format!("{seen}\nbool(true)\n"),
                "{value:?} {version:?}"
            );
        }
    }
}

/// Verifies how a message prints a header name that holds a NUL byte: up to it before php 8.6,
/// and whole from 8.6 on.
#[test]
fn test_core_mail_names_with_a_nul_byte_by_version() {
    let source = r###"<?php
foreach ([["A\0B" => "v"], ["X" => ["a\0b" => "v"]], ["A\0B" => 5], ["A\0B" => ["k" => "v"]], ["A\0B" => [5]]] as $headers) {
    try { mail("a", "s", "m", $headers); } catch (\Throwable $e) { echo str_replace("\0", "<0>", $e->getMessage()), "\n"; }
}
"###;
    for (version, name, key) in [(PhpVersion::Php85, "A", "a"), (PhpVersion::Php86, "A<0>B", "a<0>b")] {
        assert_eq!(
            run_merged(source, &[("sendmail_path", "cat > /dev/null")], version),
            format!(
                "Header name \"{name}\" contains invalid characters\n\
                 Header \"X\" must only contain numeric keys, \"{key}\" found\n\
                 Header \"{name}\" must be of type array|string, int given\n\
                 Header \"{name}\" must only contain numeric keys, \"k\" found\n\
                 Header \"{name}\" must only contain values of type string, int found\n"
            ),
            "{version:?}"
        );
    }
}
