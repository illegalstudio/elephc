//! Purpose:
//! End-to-end tests for `exec()`, `system()` and `passthru()`: their outputs, their
//! by-reference arguments and their errors, compiled and inside `eval()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_exec_`.
//!
//! Key details:
//! - The expectations are the output of PHP 8.5.10 (`php -n`) on the same fixtures.
//! - The commands are POSIX shell, because CI's Linux images run `dash`.

use crate::support::*;

/// Runs `source` under the heap checker and returns what it printed. Nothing may be left
/// allocated when the program ends.
fn run_clean(source: &str) -> String {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    out.stdout
}

/// The `$output` and `$result_code` cases, which hold compiled and inside `eval()`.
const OUTPUTS: &str = r###"
$last = exec("printf 'first  \\n second\\t\\n\\nlast \\n'", $lines, $code);
echo json_encode([$last, $lines, $code]), "\n";
$kept = ["old"];
echo json_encode([exec("printf 'a\\nb'; exit 3", $kept, $status), $kept, $status]), "\n";
$keyed = ["k" => 1, 7 => 2];
exec("echo x; echo y", $keyed);
echo json_encode($keyed), "\n";
$full = [PHP_INT_MAX => "end"];
echo json_encode([exec("echo lost", $full), $full]), "\n";
$shared = ["s"];
$copy = $shared;
exec("echo t", $copy);
echo json_encode([$shared, $copy]), "\n";
$scalar = "text";
exec("echo r", $scalar);
echo json_encode($scalar), "\n";
echo json_encode([exec("true", $none, $ok), $none, $ok]), "\n";
echo json_encode([exec("printf 'x\\n\\n'", $blank), $blank]), "\n";
exec("/nonexistent/cmd 2>/dev/null", $missing, $notFound);
echo json_encode([$missing, $notFound]), "\n";
exec("kill -9 $$", $killed, $signal);
echo json_encode($signal), "\n";
exec("exit 5", result_code: $named);
echo json_encode($named), "\n";
exec("echo both", $both, $both);
echo json_encode($both), "\n";
"###;

/// What [`OUTPUTS`] prints.
const OUTPUTS_EXPECTED: &str = r###"["last",["first"," second","","last"],0]
["b",["old","a","b"],3]
{"k":1,"7":2,"8":"x","9":"y"}
["lost",{"9223372036854775807":"end"}]
[["s"],["s","t"]]
["r"]
["",[],0]
["",["x",""]]
[[],127]
9
5
0
"###;

/// Verifies `exec()`'s `$output` and `$result_code`: lines lose their trailing white space, are
/// appended to the array the variable held, and the status follows php's rules.
#[test]
fn test_core_exec_outputs() {
    assert_eq!(run_clean(&format!("<?php{OUTPUTS}")), OUTPUTS_EXPECTED);
}

/// Verifies the same rules inside `eval()`.
#[test]
fn test_core_exec_outputs_inside_eval() {
    let source = format!("<?php\neval(<<<'CODE'{OUTPUTS}CODE);\n");
    assert_eq!(run_clean(&source), OUTPUTS_EXPECTED);
}

/// The cases where `system()` and `passthru()` print, compiled and inside `eval()`.
const PRINTED: &str = r###"
ob_start();
$last = system("printf 'one\\ntwo \\n'; exit 4", $code);
$text = ob_get_clean();
echo json_encode([$last, $text, $code]), "\n";
ob_start();
$nothing = passthru("printf 'raw\\000\\nend '; exit 2", $code);
$text = ob_get_clean();
echo json_encode([$nothing, bin2hex($text), $code]), "\n";
ob_start();
echo json_encode(system("true")), json_encode(passthru("true"));
echo ob_get_clean(), "\n";
$empty = [
    function () { exec(""); },
    function () { system(""); },
    function () { passthru(""); },
    function () { shell_exec(""); },
];
foreach ($empty as $run) {
    try {
        $run();
    } catch (ValueError $e) {
        echo $e->getMessage(), "\n";
    }
}
"###;

/// What [`PRINTED`] prints.
const PRINTED_EXPECTED: &str = r###"["two","one\ntwo \n",4]
[null,"726177000a656e6420",2]
""null
exec(): Argument #1 ($command) must not be empty
system(): Argument #1 ($command) must not be empty
passthru(): Argument #1 ($command) must not be empty
shell_exec(): Argument #1 ($command) must not be empty
"###;

/// Verifies `system()` and `passthru()` print through the output layer, where `ob_start()`
/// captures them, answer php's values, and refuse an empty command.
#[test]
fn test_core_exec_printed_output() {
    assert_eq!(run_clean(&format!("<?php{PRINTED}")), PRINTED_EXPECTED);
}

/// Verifies the same rules inside `eval()`.
#[test]
fn test_core_exec_printed_output_inside_eval() {
    let source = format!("<?php\neval(<<<'CODE'{PRINTED}CODE);\n");
    assert_eq!(run_clean(&source), PRINTED_EXPECTED);
}

/// Verifies the sizes that do not fit one read or the 4096-byte path buffer: a long command, a
/// long line, many lines and a large raw output.
#[test]
fn test_core_exec_large_commands_and_output() {
    let out = run_clean(
        r###"<?php
$long = str_repeat("z", 20000);
echo strlen(exec("printf %s $long")), "\n";
exec("i=0; while [ \$i -lt 5000 ]; do echo \$i; i=\$((i+1)); done", $many, $code);
echo count($many), " ", $many[0], " ", $many[4999], " ", $code, "\n";
echo strlen(exec("head -c 300000 /dev/zero | tr '\\0' q")), "\n";
ob_start();
passthru("head -c 300000 /dev/zero | tr '\\0' q");
echo strlen((string) ob_get_clean()), "\n";
"###,
    );
    assert_eq!(out, "20000\n5000 0 4999 0\n300000\n300000\n");
}

/// Verifies the outputs reach every kind of variable a call can name, and the callable forms,
/// which take the command alone.
#[test]
fn test_core_exec_variables_and_callables() {
    let out = compile_and_run(
        r###"<?php
function inner(): void {
    exec("echo in; exit 6", $lines, $code);
    echo json_encode([$lines, $code]), "\n";
}
inner();
function append(array &$lines): void {
    exec("echo ref", $lines);
}
$lines = ["r0"];
append($lines);
echo json_encode($lines), "\n";
echo json_encode(array_map('exec', ["echo m1", "echo m2"])), "\n";
$run = exec(...);
echo json_encode($run("echo fcc")), "\n";
ob_start(fn(string $text): string => strtoupper($text));
\System("echo shout");
ob_end_flush();
"###,
    );
    assert_eq!(out, "[[\"in\"],6]\n[\"r0\",\"ref\"]\n[\"m1\",\"m2\"]\n\"fcc\"\nSHOUT\n");
}

/// Verifies an output handler that runs a command of its own does not disturb the outer call's
/// status, and that an exception it throws releases the pipe and the buffers.
#[test]
fn test_core_exec_output_handlers() {
    let out = run_clean(
        r###"<?php
$seen = "";
ob_start(function (string $text) use (&$seen): string {
    $seen .= trim($text) . exec("echo nested; exit 9", $lines, $code) . $code;
    return "";
}, 1);
system("echo outer; exit 1", $status);
ob_end_clean();
echo substr($seen, 0, 12), " ", $status, "\n";
$armed = true;
ob_start(function (string $text) use (&$armed): string {
    if ($armed) {
        $armed = false;
        throw new RuntimeException("refused " . trim($text));
    }
    return "";
}, 1);
try {
    system("echo line");
} catch (RuntimeException $e) {
    $caught = $e->getMessage();
}
while (ob_get_level() > 0) {
    ob_end_clean();
}
echo $caught, "\n";
"###,
    );
    assert_eq!(out, "outernested9 1\nline\nrefused line\n");
}

/// The destructors of the values the outputs replace, compiled and inside `eval()`: the one of
/// `$output` runs before the command and the one of `$result_code` after it, and a command that
/// either runs does not change what the outer call reports.
const REPLACED: &str = r###"
class Runs {
    public function __construct(private string $command) {}
    public function __destruct() { exec($this->command, $inner); echo "ran ", json_encode($inner), "\n"; }
}
$lines = new Runs("echo made > made.txt; exit 9");
$code = new Runs("echo inner; exit 8");
echo exec("cat made.txt; exit 4", $lines, $code), "\n";
echo json_encode([$lines, $code]), "\n";
$lines = [new Runs("echo element; exit 7")];
exec("echo next; exit 5", $lines, $code);
echo count($lines), $lines[1], $code, "\n";
unset($lines);
"###;

/// What [`REPLACED`] prints.
const REPLACED_EXPECTED: &str = "ran []\nran [\"inner\"]\nmade\n[[\"made\"],4]\n2next5\nran [\"element\"]\n";

/// Verifies when the replaced values are destroyed, and that both outputs survive it.
#[test]
fn test_core_exec_replaced_values() {
    assert_eq!(run_clean(&format!("<?php{REPLACED}")), REPLACED_EXPECTED);
}

/// Verifies the same order inside `eval()`.
#[test]
fn test_core_exec_replaced_values_inside_eval() {
    let source = format!("<?php\neval(<<<'CODE'{REPLACED}CODE);\n");
    assert_eq!(run_clean(&source), REPLACED_EXPECTED);
}

/// Verifies the warning, the `false` and the status -1 when `popen()` cannot open a pipe, and
/// that `$output` is still an array: the program runs itself again with few descriptors and opens
/// files until none is left.
#[test]
fn test_core_exec_without_a_pipe() {
    let out = compile_and_run(
        r###"<?php
if ($argc === 1) {
    passthru("ulimit -n 64; " . escapeshellarg($argv[0]) . " fill");
    exit;
}
set_error_handler(function (int $no, string $msg): bool {
    if (strpos($msg, "fork") !== false) echo "[$no] $msg\n";
    return true;
});
$open = [];
while (($handle = fopen("/dev/null", "r")) !== false) { $open[] = $handle; }
$lines = ["kept"];
$last = exec("echo a", $lines, $first);
$printed = system("echo b", $second);
$raw = passthru("echo c", $third);
exec("echo d", $fresh);
$open = [];
echo json_encode([$last, $lines, $first, $printed, $second, $raw, $third, $fresh]), "\n";
"###,
    );
    assert_eq!(
        out,
        "[2] exec(): Unable to fork [echo a]\n\
         [2] system(): Unable to fork [echo b]\n\
         [2] passthru(): Unable to fork [echo c]\n\
         [2] exec(): Unable to fork [echo d]\n\
         [false,[\"kept\"],-1,false,-1,false,-1,[]]\n"
    );
}
