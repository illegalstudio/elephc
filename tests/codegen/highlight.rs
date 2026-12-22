//! Purpose:
//! Codegen tests for `highlight_string()`, `highlight_file()`, `show_source()` and
//! `php_strip_whitespace()`, and for the `highlight.*` directives they read.
//!
//! Called from:
//! - `tests/codegen_tests_ext.rs`.
//!
//! Key details:
//! - Every expected output was produced by the PHP 8.5.10 CLI (`php -n`) running the same
//!   `test.php`, whose first line prints its directory; `run()` drops that line and names the
//!   directory `D` in the rest. Diagnostics are merged onto the output in write order, as php's
//!   CLI displays them.
//! - elephc compares colours by content where php compares the directive strings' pointers, so
//!   a colour built at run time with a neighbour's text merges their spans
//!   (`test_highlight_merges_equal_colours_by_content`).

use crate::support::*;

/// Compiles `<?php`, a line printing `__DIR__`, then `body`, runs it with its diagnostics merged
/// onto stdout, and answers the output after that line with the directory named `D`.
fn run(body: &str) -> String {
    let source = format!("<?php\necho __DIR__, \"\\n\";\n{body}");
    let output = compile_and_run_capture_merged(&source);
    assert!(output.success, "the fixture failed: {}{}", output.stdout, output.stderr);
    let (dir, rest) = output.stdout.split_once('\n').expect("the fixture prints its directory first");
    rest.replace(dir, "D")
}

/// `highlight_string()` colours every token class as `zend_highlight()` does (comments, defaults,
/// inline HTML, keywords, strings, heredocs, casts, magic constants), escapes `<`, `>`, `&` and
/// tabs, never skips a `#!` line, and answers `true` or the text by `$return`, a literal, a
/// run-time flag, a variable name or `call_user_func()`.
#[test]
fn test_highlight_string_colours_tokens_as_zend_highlight() {
    let out = run(r###"$sources = [
    "<?php\n// line\n# hash\n/** doc */\nfunction f(int \$a = 0x1F, ...\$r): ?string { return \"a{\$a}b\" . 'q' . __LINE__ . (int) 1.5e3; }\n",
    "<?= \$x ?>\nhtml <b> & \"q\"\t\tend",
    "<?php \$s = <<<EOT\n  one \$v {\$w[0]} \\\$\n  EOT;\n\$n = <<<'NOW'\nraw\nNOW;\necho \"x\$y[1]z\", `ls`, \$o?->p, A::B;\n",
    "#!x\n<?php if (true && !false) { yield from \$g; } else { die; } new class {}; ?>\n<?php echo 1 ?>tail",
    "plain text",
    "",
];
foreach ($sources as $i => $source) {
    echo "-- $i\n";
    $echoed = highlight_string($source);
    echo "\n";
    var_dump($echoed, highlight_string($source, true));
}
$flag = $argc > 0;
var_dump(highlight_string("<?php 1;", $flag), highlight_string("<?php 2;", !$flag));
echo "\n";
$name = 'highlight_string';
var_dump($name("<?php 3;", true), call_user_func('highlight_string', "<?php 4;", true));
"###);
    assert_eq!(out, r###"-- 0
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php
</span><span style="color: #FF8000">// line
# hash
/** doc */
</span><span style="color: #007700">function </span><span style="color: #0000BB">f</span><span style="color: #007700">(</span><span style="color: #0000BB">int $a </span><span style="color: #007700">= </span><span style="color: #0000BB">0x1F</span><span style="color: #007700">, ...</span><span style="color: #0000BB">$r</span><span style="color: #007700">): ?</span><span style="color: #0000BB">string </span><span style="color: #007700">{ return </span><span style="color: #DD0000">"a</span><span style="color: #007700">{</span><span style="color: #0000BB">$a</span><span style="color: #007700">}</span><span style="color: #DD0000">b" </span><span style="color: #007700">. </span><span style="color: #DD0000">'q' </span><span style="color: #007700">. </span><span style="color: #0000BB">__LINE__ </span><span style="color: #007700">. (int) </span><span style="color: #0000BB">1.5e3</span><span style="color: #007700">; }
</span></code></pre>
bool(true)
string(1076) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php
</span><span style="color: #FF8000">// line
# hash
/** doc */
</span><span style="color: #007700">function </span><span style="color: #0000BB">f</span><span style="color: #007700">(</span><span style="color: #0000BB">int $a </span><span style="color: #007700">= </span><span style="color: #0000BB">0x1F</span><span style="color: #007700">, ...</span><span style="color: #0000BB">$r</span><span style="color: #007700">): ?</span><span style="color: #0000BB">string </span><span style="color: #007700">{ return </span><span style="color: #DD0000">"a</span><span style="color: #007700">{</span><span style="color: #0000BB">$a</span><span style="color: #007700">}</span><span style="color: #DD0000">b" </span><span style="color: #007700">. </span><span style="color: #DD0000">'q' </span><span style="color: #007700">. </span><span style="color: #0000BB">__LINE__ </span><span style="color: #007700">. (int) </span><span style="color: #0000BB">1.5e3</span><span style="color: #007700">; }
</span></code></pre>"
-- 1
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?= $x ?&gt;
</span>html &lt;b&gt; &amp; "q"        end</code></pre>
bool(true)
string(134) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?= $x ?&gt;
</span>html &lt;b&gt; &amp; "q"        end</code></pre>"
-- 2
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php $s </span><span style="color: #007700">= &lt;&lt;&lt;EOT
</span><span style="color: #DD0000">  one </span><span style="color: #0000BB">$v</span><span style="color: #DD0000"> </span><span style="color: #007700">{</span><span style="color: #0000BB">$w</span><span style="color: #007700">[</span><span style="color: #0000BB">0</span><span style="color: #007700">]}</span><span style="color: #DD0000"> \$
</span><span style="color: #007700">  EOT;
</span><span style="color: #0000BB">$n </span><span style="color: #007700">= &lt;&lt;&lt;'NOW'
</span><span style="color: #DD0000">raw
</span><span style="color: #007700">NOW;
echo </span><span style="color: #DD0000">"x</span><span style="color: #0000BB">$y</span><span style="color: #007700">[</span><span style="color: #0000BB">1</span><span style="color: #007700">]</span><span style="color: #DD0000">z"</span><span style="color: #007700">, `</span><span style="color: #DD0000">ls</span><span style="color: #007700">`, </span><span style="color: #0000BB">$o</span><span style="color: #007700">?-&gt;</span><span style="color: #0000BB">p</span><span style="color: #007700">, </span><span style="color: #0000BB">A</span><span style="color: #007700">::</span><span style="color: #0000BB">B</span><span style="color: #007700">;
</span></code></pre>
bool(true)
string(1363) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php $s </span><span style="color: #007700">= &lt;&lt;&lt;EOT
</span><span style="color: #DD0000">  one </span><span style="color: #0000BB">$v</span><span style="color: #DD0000"> </span><span style="color: #007700">{</span><span style="color: #0000BB">$w</span><span style="color: #007700">[</span><span style="color: #0000BB">0</span><span style="color: #007700">]}</span><span style="color: #DD0000"> \$
</span><span style="color: #007700">  EOT;
</span><span style="color: #0000BB">$n </span><span style="color: #007700">= &lt;&lt;&lt;'NOW'
</span><span style="color: #DD0000">raw
</span><span style="color: #007700">NOW;
echo </span><span style="color: #DD0000">"x</span><span style="color: #0000BB">$y</span><span style="color: #007700">[</span><span style="color: #0000BB">1</span><span style="color: #007700">]</span><span style="color: #DD0000">z"</span><span style="color: #007700">, `</span><span style="color: #DD0000">ls</span><span style="color: #007700">`, </span><span style="color: #0000BB">$o</span><span style="color: #007700">?-&gt;</span><span style="color: #0000BB">p</span><span style="color: #007700">, </span><span style="color: #0000BB">A</span><span style="color: #007700">::</span><span style="color: #0000BB">B</span><span style="color: #007700">;
</span></code></pre>"
-- 3
<pre><code style="color: #000000">#!x
<span style="color: #0000BB">&lt;?php </span><span style="color: #007700">if (</span><span style="color: #0000BB">true </span><span style="color: #007700">&amp;&amp; !</span><span style="color: #0000BB">false</span><span style="color: #007700">) { yield from </span><span style="color: #0000BB">$g</span><span style="color: #007700">; } else { die; } new class {}; </span><span style="color: #0000BB">?&gt;
&lt;?php </span><span style="color: #007700">echo </span><span style="color: #0000BB">1 ?&gt;</span>tail</code></pre>
bool(true)
string(562) "<pre><code style="color: #000000">#!x
<span style="color: #0000BB">&lt;?php </span><span style="color: #007700">if (</span><span style="color: #0000BB">true </span><span style="color: #007700">&amp;&amp; !</span><span style="color: #0000BB">false</span><span style="color: #007700">) { yield from </span><span style="color: #0000BB">$g</span><span style="color: #007700">; } else { die; } new class {}; </span><span style="color: #0000BB">?&gt;
&lt;?php </span><span style="color: #007700">echo </span><span style="color: #0000BB">1 ?&gt;</span>tail</code></pre>"
-- 4
<pre><code style="color: #000000">plain text</code></pre>
bool(true)
string(57) "<pre><code style="color: #000000">plain text</code></pre>"
-- 5
<pre><code style="color: #000000"></code></pre>
bool(true)
string(47) "<pre><code style="color: #000000"></code></pre>"
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 2</span><span style="color: #007700">;</span></code></pre>string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1</span><span style="color: #007700">;</span></code></pre>"
bool(true)

string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 3</span><span style="color: #007700">;</span></code></pre>"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 4</span><span style="color: #007700">;</span></code></pre>"
"###);
}

/// `php_strip_whitespace()` drops comments, folds each run of whitespace into one space, ends a
/// heredoc's closing label with a newline unless whitespace follows, keeps inline HTML, and skips a
/// leading `#!` line.
#[test]
fn test_php_strip_whitespace_folds_as_zend_strip() {
    let out = run(r###"$D = __DIR__;
file_put_contents("$D/a.php", "<?php\n/* block */\nfunction  f ( \$a )   {\n\t// line\n  return \$a  +  1 ; # hash\n}\n/** doc */\n\$h = <<<EOT\n  x  y\n  EOT;\n\$i = <<<EOT\nz\nEOT . 'k';\n\$j = <<<EOT\nw\nEOT\n;\necho   f(1)  ?>\n  html   kept  .\n<?php   echo 2;");
var_dump(php_strip_whitespace("$D/a.php"));
file_put_contents("$D/b.php", "#!/usr/bin/env php\n<?php   // c\n  echo  1;\n");
var_dump(php_strip_whitespace("$D/b.php"));
$name = 'php_strip_whitespace';
var_dump($name("$D/b.php"));
"###);
    assert_eq!(out, r###"string(160) "<?php
 function f ( $a ) { return $a + 1 ; } $h = <<<EOT
  x  y
  EOT;
$i = <<<EOT
z
EOT
. 'k'; $j = <<<EOT
w
EOT
; echo f(1) ?>
  html   kept  .
<?php  echo 2;"
string(15) "<?php  echo 1; "
string(15) "<?php  echo 1; "
"###);
}

/// `highlight_file()` and `show_source()` skip a leading `#!` line through its newline, or the
/// whole source without one, leave a `#!` that does not open the file alone, echo or return by
/// `$return`, and resolve a relative name through `include_path`.
#[test]
fn test_highlight_file_reads_as_an_include_and_skips_a_shebang() {
    let out = run(r###"$D = __DIR__;
file_put_contents("$D/s1.php", "#!/usr/bin/env php\n<?php echo 1;\n");
file_put_contents("$D/s2.php", "#!no newline <?php 1;");
file_put_contents("$D/s3.php", "#!a\rb\rc<?php 1;");
file_put_contents("$D/s4.php", "\n#!x\n<?php 2;");
file_put_contents("$D/s5.php", "#x\n<?php 3;");
file_put_contents("$D/s6.php", "#!\n");
foreach ([1, 2, 3, 4, 5, 6] as $i) {
    echo "-- s$i\n";
    var_dump(highlight_file("$D/s$i.php", true), php_strip_whitespace("$D/s$i.php"));
}
echo "-- echo\n";
var_dump(highlight_file("$D/s1.php"));
echo "\n";
var_dump(show_source("$D/s5.php", false));
echo "\n";
$flag = $argc > 0;
var_dump(show_source("$D/s1.php", $flag));
var_dump(highlight_file("$D/s5.php", !$flag));
echo "\n-- include_path\n";
mkdir("$D/inc");
file_put_contents("$D/inc/ip.php", "<?php 4;");
set_include_path("$D/inc");
var_dump(highlight_file("ip.php", true), php_strip_whitespace("ip.php"));
"###);
    assert_eq!(out, r###"-- s1
string(208) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #007700">echo </span><span style="color: #0000BB">1</span><span style="color: #007700">;
</span></code></pre>"
string(14) "<?php echo 1; "
-- s2
string(47) "<pre><code style="color: #000000"></code></pre>"
string(0) ""
-- s3
string(47) "<pre><code style="color: #000000"></code></pre>"
string(0) ""
-- s4
string(135) "<pre><code style="color: #000000">
#!x
<span style="color: #0000BB">&lt;?php 2</span><span style="color: #007700">;</span></code></pre>"
string(13) "
#!x
<?php 2;"
-- s5
string(133) "<pre><code style="color: #000000">#x
<span style="color: #0000BB">&lt;?php 3</span><span style="color: #007700">;</span></code></pre>"
string(11) "#x
<?php 3;"
-- s6
string(47) "<pre><code style="color: #000000"></code></pre>"
string(0) ""
-- echo
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #007700">echo </span><span style="color: #0000BB">1</span><span style="color: #007700">;
</span></code></pre>bool(true)

<pre><code style="color: #000000">#x
<span style="color: #0000BB">&lt;?php 3</span><span style="color: #007700">;</span></code></pre>bool(true)

string(208) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #007700">echo </span><span style="color: #0000BB">1</span><span style="color: #007700">;
</span></code></pre>"
<pre><code style="color: #000000">#x
<span style="color: #0000BB">&lt;?php 3</span><span style="color: #007700">;</span></code></pre>bool(true)

-- include_path
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 4</span><span style="color: #007700">;</span></code></pre>"
string(8) "<?php 4;"
"###);
}

/// A file php cannot open raises the stream warning and the builtin's "Failed opening" warning, in
/// that order and outside the internal buffer of return mode; an empty name or a negative
/// `php://temp/maxmemory:` throws php's `ValueError` after that warning, which no user handler then
/// sees, a NUL byte throws before any open, and a throwing handler leaves no output buffer behind.
#[test]
fn test_highlight_open_failures_warn_and_throw_as_php() {
    let out = run(r###"$D = __DIR__;
var_dump(highlight_file("$D/missing.php"));
var_dump(highlight_file("$D/missing.php", true));
var_dump(show_source("$D/missing.php", true));
var_dump(php_strip_whitespace("$D/missing.php"));
$nul = "a\0b";
foreach (['', 'php://temp/maxmemory:-1', $nul] as $name) {
    try { var_dump(highlight_file($name, true)); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump(show_source($name)); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump(php_strip_whitespace($name)); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
echo "-- inside a buffer\n";
ob_start();
var_dump(highlight_file("$D/missing.php", true));
$captured = ob_get_clean();
var_dump(str_replace($D, "D", $captured));
echo "-- with a handler\n";
set_error_handler(function ($level, $message) use ($D) { echo "[$level] ", str_replace($D, "D", $message), "\n"; return true; });
var_dump(highlight_file("$D/missing.php", true));
foreach (['', 'php://temp/maxmemory:-1'] as $name) {
    try { var_dump(highlight_file($name, true)); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump(php_strip_whitespace($name)); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
echo "-- a throwing handler\n";
set_error_handler(function ($level, $message) use ($D) { echo "[$level] ", str_replace($D, "D", $message), "\n"; throw new Exception("boom"); });
try { var_dump(highlight_file("$D/missing.php", true)); } catch (Exception $e) { echo "caught ", $e->getMessage(), " at level ", ob_get_level(), "\n"; }
try { var_dump(php_strip_whitespace("$D/missing.php")); } catch (Exception $e) { echo "caught ", $e->getMessage(), " at level ", ob_get_level(), "\n"; }
try { highlight_file("$D/missing.php"); } catch (Exception $e) { echo "caught ", $e->getMessage(), " at level ", ob_get_level(), "\n"; }
"###);
    assert_eq!(out, r###"
Warning: highlight_file(D/missing.php): Failed to open stream: No such file or directory in D/test.php on line 4

Warning: highlight_file(): Failed opening 'D/missing.php' for highlighting in D/test.php on line 4
bool(false)

Warning: highlight_file(D/missing.php): Failed to open stream: No such file or directory in D/test.php on line 5

Warning: highlight_file(): Failed opening 'D/missing.php' for highlighting in D/test.php on line 5
bool(false)

Warning: show_source(D/missing.php): Failed to open stream: No such file or directory in D/test.php on line 6

Warning: show_source(): Failed opening 'D/missing.php' for highlighting in D/test.php on line 6
bool(false)

Warning: php_strip_whitespace(D/missing.php): Failed to open stream: No such file or directory in D/test.php on line 7
string(0) ""

Warning: highlight_file(): Failed opening '' for highlighting in D/test.php on line 10
ValueError: Path must not be empty

Warning: show_source(): Failed opening '' for highlighting in D/test.php on line 11
ValueError: Path must not be empty
ValueError: Path must not be empty

Warning: highlight_file(): Failed opening 'php://temp/maxmemory:-1' for highlighting in D/test.php on line 10
ValueError: highlight_file(): Argument #2 ($return) must be greater than or equal to 0

Warning: show_source(): Failed opening 'php://temp/maxmemory:-1' for highlighting in D/test.php on line 11
ValueError: show_source(): Argument #2 ($return) must be greater than or equal to 0
ValueError: php_strip_whitespace(): Argument #2 must be greater than or equal to 0
ValueError: highlight_file(): Argument #1 ($filename) must not contain any null bytes
ValueError: show_source(): Argument #1 ($filename) must not contain any null bytes
ValueError: php_strip_whitespace(): Argument #1 ($filename) must not contain any null bytes
-- inside a buffer
string(228) "
Warning: highlight_file(D/missing.php): Failed to open stream: No such file or directory in D/test.php on line 16

Warning: highlight_file(): Failed opening 'D/missing.php' for highlighting in D/test.php on line 16
bool(false)
"
-- with a handler
[2] highlight_file(D/missing.php): Failed to open stream: No such file or directory
[2] highlight_file(): Failed opening 'D/missing.php' for highlighting
bool(false)
ValueError: Path must not be empty
ValueError: Path must not be empty
ValueError: highlight_file(): Argument #2 ($return) must be greater than or equal to 0
ValueError: php_strip_whitespace(): Argument #2 must be greater than or equal to 0
-- a throwing handler
[2] highlight_file(D/missing.php): Failed to open stream: No such file or directory
caught boom at level 0
[2] php_strip_whitespace(D/missing.php): Failed to open stream: No such file or directory
caught boom at level 0
[2] highlight_file(D/missing.php): Failed to open stream: No such file or directory
caught boom at level 0
"###);
}

/// The octal overflow the scanner reports is an `E_COMPILE_WARNING`: shown between the tokens
/// around it, at the calling line, never handed to a user handler, recorded by `error_get_last()`
/// even while `highlight_string()` runs at `E_ERROR`, and silenced by the mask.
#[test]
fn test_highlight_octal_overflow_is_a_compile_warning() {
    let out = run(r###"$D = __DIR__;
file_put_contents("$D/o.php", "<?php \$a=\"\\400\"; \$b = '\\400' . \"\\1000\";");
set_error_handler(function ($level, $message) { echo "[handler $level] $message\n"; return true; });
var_dump(highlight_string("<?php \"\\400\" . 1;", true));
$last = error_get_last();
var_dump($last["type"], $last["message"], basename($last["file"]), $last["line"]);
highlight_string("<?php \"\\777\";");
echo "\n";
var_dump(str_replace($D, "D", php_strip_whitespace("$D/o.php")));
var_dump(str_replace($D, "D", highlight_file("$D/o.php", true)));
highlight_file("$D/o.php");
echo "\n";
error_reporting(E_ALL & ~E_COMPILE_WARNING);
error_clear_last();
var_dump(php_strip_whitespace("$D/o.php"));
var_dump(error_get_last()['type'] ?? null);
"###);
    assert_eq!(out, r###"string(247) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #DD0000">"\400" </span><span style="color: #007700">. </span><span style="color: #0000BB">1</span><span style="color: #007700">;</span></code></pre>"
int(128)
string(56) "Octal escape sequence overflow \400 is greater than \377"
string(8) "test.php"
int(6)
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #DD0000">"\777"</span><span style="color: #007700">;</span></code></pre>
string(131) "<?php $a=
Warning: Octal escape sequence overflow \400 is greater than \377 in D/test.php on line 11
"\400"; $b = '\400' . "\1000";"
string(541) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php $a</span><span style="color: #007700">=
Warning: Octal escape sequence overflow \400 is greater than \377 in D/test.php on line 12
</span><span style="color: #DD0000">"\400"</span><span style="color: #007700">; </span><span style="color: #0000BB">$b </span><span style="color: #007700">= </span><span style="color: #DD0000">'\400' </span><span style="color: #007700">. </span><span style="color: #DD0000">"\1000"</span><span style="color: #007700">;</span></code></pre>"
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php $a</span><span style="color: #007700">=
Warning: Octal escape sequence overflow \400 is greater than \377 in D/test.php on line 13
</span><span style="color: #DD0000">"\400"</span><span style="color: #007700">; </span><span style="color: #0000BB">$b </span><span style="color: #007700">= </span><span style="color: #DD0000">'\400' </span><span style="color: #007700">. </span><span style="color: #DD0000">"\1000"</span><span style="color: #007700">;</span></code></pre>
string(39) "<?php $a="\400"; $b = '\400' . "\1000";"
int(128)
"###);
}

/// The highlighters write through the output layer: a chunked callback sees each write, at
/// `error_reporting() == E_ERROR` inside `highlight_string()`, return mode stacks its own buffer
/// above the caller's and leaves it as it found it.
#[test]
fn test_highlight_writes_through_output_buffers() {
    let out = run(r###"$log = [];
ob_start(function ($buffer) use (&$log) { $log[] = error_reporting() . ':' . strlen($buffer); return $buffer; }, 1);
highlight_string("<?php 1;");
ob_end_flush();
echo "\n", implode(',', $log), "\n", error_reporting(), "\n";
$log = [];
ob_start(function ($buffer) use (&$log) { $log[] = strlen($buffer); return strtoupper($buffer); });
var_dump(highlight_string("<?php a;", true));
ob_end_flush();
echo implode(',', $log), "\n";
echo "-- nested\n";
ob_start();
echo "before";
$returned = highlight_string("<?php 2;", true);
echo "after";
var_dump(ob_get_level(), ob_get_clean(), $returned);
"###);
    assert_eq!(out, r###"<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1</span><span style="color: #007700">;</span></code></pre>
1:34,1:29,1:4,1:1,1:1,1:1,1:1,1:1,1:1,1:7,1:29,1:1,1:7,1:13,30719:0
30719
STRING(130) "<PRE><CODE STYLE="COLOR: #000000"><SPAN STYLE="COLOR: #0000BB">&LT;?PHP A</SPAN><SPAN STYLE="COLOR: #007700">;</SPAN></CODE></PRE>"
145
-- nested
int(1)
string(11) "beforeafter"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 2</span><span style="color: #007700">;</span></code></pre>"
"###);
}

/// `ini_get()`, `ini_set()`, `ini_restore()` and `ini_get_all()` read and move the `highlight.*`
/// colours: any text is stored as given, `ini_set()` answers the previous one, `ini_restore()`
/// changes nothing at run time, and the rows join Core.
#[test]
fn test_highlight_directives_through_ini_functions() {
    let out = run(r###"$names = ["highlight.comment", "highlight.default", "highlight.html", "highlight.keyword", "highlight.string"];
foreach ($names as $name) {
    var_dump(ini_get($name));
}
var_dump(ini_set("highlight.string", ""));
var_dump(ini_get("highlight.string"), highlight_string("<?php 'a';", true));
var_dump(ini_set("highlight.string", 'x"y<'));
var_dump(highlight_string("<?php 'a';", true));
ini_restore("highlight.string");
var_dump(ini_get("highlight.string"));
var_dump(ini_set("highlight.comment", 12), ini_get("highlight.comment"));
var_dump(ini_get("HIGHLIGHT.STRING"));
foreach (ini_get_all() as $name => $row) {
    if (str_starts_with($name, "highlight.")) {
        echo $name, " ", json_encode($row), "\n";
    }
}
foreach (ini_get_all("core", false) as $name => $value) {
    if (str_starts_with($name, "highlight.")) {
        echo $name, " ", json_encode($value), "\n";
    }
}
"###);
    assert_eq!(out, r###"string(7) "#FF8000"
string(7) "#0000BB"
string(7) "#000000"
string(7) "#007700"
string(7) "#DD0000"
string(7) "#DD0000"
string(0) ""
string(161) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: ">'a'</span><span style="color: #007700">;</span></code></pre>"
string(0) ""
string(165) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: x"y<">'a'</span><span style="color: #007700">;</span></code></pre>"
string(4) "x"y<"
string(7) "#FF8000"
string(2) "12"
bool(false)
highlight.comment {"global_value":"#FF8000","local_value":"12","access":7}
highlight.default {"global_value":"#0000BB","local_value":"#0000BB","access":7}
highlight.html {"global_value":"#000000","local_value":"#000000","access":7}
highlight.keyword {"global_value":"#007700","local_value":"#007700","access":7}
highlight.string {"global_value":"#DD0000","local_value":"x\"y<","access":7}
highlight.comment "12"
highlight.default "#0000BB"
highlight.html "#000000"
highlight.keyword "#007700"
highlight.string "x\"y<"
"###);
}
/// Startup texts from `--ini` / `elephc.toml` (here as the CLI hands them over, its quotes already
/// stripped) become the colours and `ini_get_all()`'s global values, an empty one included,
/// matching `php -n -d highlight.keyword=#123456 -d 'highlight.string="q q"' -d highlight.html=`.
#[test]
fn test_highlight_startup_directives_come_from_the_ini_overrides() {
    let ini = [
        ("highlight.keyword".to_string(), "#123456".to_string()),
        ("highlight.string".to_string(), "q q".to_string()),
        ("highlight.html".to_string(), String::new()),
    ];
    let out = compile_and_run_capture_with_ini(
        r###"<?php
foreach (["highlight.keyword", "highlight.string", "highlight.html"] as $name) {
    var_dump(ini_get($name));
}
var_dump(highlight_string("x<?php 'a';", true));
ini_set("highlight.keyword", "blue");
echo json_encode(ini_get_all()["highlight.keyword"]), "\n";
"###,
        &ini,
    );
    assert!(out.success, "the fixture failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r###"string(7) "#123456"
string(3) "q q"
string(0) ""
string(158) "<pre><code style="color: ">x<span style="color: #0000BB">&lt;?php </span><span style="color: q q">'a'</span><span style="color: #123456">;</span></code></pre>"
{"global_value":"#123456","local_value":"blue","access":7}
"###
    );
}

/// Two classes whose colours hold the same text share one span: elephc compares the colours by
/// content, where php-src compares the directive strings' pointers. php merges them too for a
/// literal, which it interns as it does the default, but opens a span per token for a text built
/// at run time (a documented difference); elephc merges both.
#[test]
fn test_highlight_merges_equal_colours_by_content() {
    let out = run(r###"ini_set("highlight.keyword", "#0000BB");
var_dump(highlight_string("<?php \$a=1;", true));
ini_set("highlight.keyword", "#0000B" . ($argc > 0 ? "B" : ""));
var_dump(highlight_string("<?php \$a=1;", true));
"###);
    assert_eq!(
        out,
        r###"string(97) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php $a=1;</span></code></pre>"
string(97) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php $a=1;</span></code></pre>"
"###
    );
}

/// Every warning that names a stream URL shows it as php's `php_strip_url_passwd()` does: the
/// include-style open's `Failed to open stream`, the shared reader's, the stream layer's for
/// `compress.*://` and `php://filter/`, and the "Failed opening" warning, for one to three
/// dots, an empty user part, an `@` in the path and a name without `://`.
#[test]
fn test_highlight_open_warnings_strip_url_passwords() {
    let out = run(r###"$names = [
    'http://user:secret@example.invalid/x.php',
    'ftp://a@h/x',
    'data://ab@x',
    'https://@h/x',
    'compress.zlib://http://a:b@h/x',
    'php://filter/resource=http://a:b@h/x',
    'foo://u:p@h/x',
    'http://h/p@q',
    'user@host:pass',
];
foreach ($names as $n) {
    echo "== $n\n";
    var_dump(highlight_file($n));
    var_dump(show_source($n, true));
    var_dump(php_strip_whitespace($n));
    var_dump(parse_ini_file($n));
}
echo "== readers\n";
var_dump(file_get_contents('compress.zlib://' . __DIR__ . '/u:p@missing'));
var_dump(fopen('php://filter/resource=' . __DIR__ . '/u:p@missing', 'r'));
"###);
    assert_eq!(out, r###"== http://user:secret@example.invalid/x.php

Warning: highlight_file(): http:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 16

Warning: highlight_file(http://...@example.invalid/x.php): Failed to open stream: no suitable wrapper could be found in D/test.php on line 16

Warning: highlight_file(): Failed opening 'http://...@example.invalid/x.php' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(): http:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 17

Warning: show_source(http://...@example.invalid/x.php): Failed to open stream: no suitable wrapper could be found in D/test.php on line 17

Warning: show_source(): Failed opening 'http://...@example.invalid/x.php' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(): http:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 18

Warning: php_strip_whitespace(http://...@example.invalid/x.php): Failed to open stream: no suitable wrapper could be found in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(): http:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 19

Warning: parse_ini_file(http://...@example.invalid/x.php): Failed to open stream: no suitable wrapper could be found in D/test.php on line 19
bool(false)
== ftp://a@h/x

Warning: highlight_file(): ftp:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 16

Warning: highlight_file(ftp://.@h/x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 16

Warning: highlight_file(): Failed opening 'ftp://.@h/x' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(): ftp:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 17

Warning: show_source(ftp://.@h/x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 17

Warning: show_source(): Failed opening 'ftp://.@h/x' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(): ftp:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 18

Warning: php_strip_whitespace(ftp://.@h/x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(): ftp:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 19

Warning: parse_ini_file(ftp://.@h/x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 19
bool(false)
== data://ab@x

Warning: highlight_file(): data:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 16

Warning: highlight_file(data://..@x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 16

Warning: highlight_file(): Failed opening 'data://..@x' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(): data:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 17

Warning: show_source(data://..@x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 17

Warning: show_source(): Failed opening 'data://..@x' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(): data:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 18

Warning: php_strip_whitespace(data://..@x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(): data:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 19

Warning: parse_ini_file(data://..@x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 19
bool(false)
== https://@h/x

Warning: highlight_file(): https:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 16

Warning: highlight_file(https://@h/x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 16

Warning: highlight_file(): Failed opening 'https://@h/x' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(): https:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 17

Warning: show_source(https://@h/x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 17

Warning: show_source(): Failed opening 'https://@h/x' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(): https:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 18

Warning: php_strip_whitespace(https://@h/x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(): https:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 19

Warning: parse_ini_file(https://@h/x): Failed to open stream: no suitable wrapper could be found in D/test.php on line 19
bool(false)
== compress.zlib://http://a:b@h/x

Warning: highlight_file(compress.zlib://...@h/x): Failed to open stream: operation failed in D/test.php on line 16

Warning: highlight_file(): Failed opening 'compress.zlib://...@h/x' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(compress.zlib://...@h/x): Failed to open stream: operation failed in D/test.php on line 17

Warning: show_source(): Failed opening 'compress.zlib://...@h/x' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(compress.zlib://...@h/x): Failed to open stream: operation failed in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(compress.zlib://...@h/x): Failed to open stream: operation failed in D/test.php on line 19
bool(false)
== php://filter/resource=http://a:b@h/x

Warning: highlight_file(php://...@h/x): Failed to open stream: operation failed in D/test.php on line 16

Warning: highlight_file(): Failed opening 'php://...@h/x' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(php://...@h/x): Failed to open stream: operation failed in D/test.php on line 17

Warning: show_source(): Failed opening 'php://...@h/x' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(php://...@h/x): Failed to open stream: operation failed in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(php://...@h/x): Failed to open stream: operation failed in D/test.php on line 19
bool(false)
== foo://u:p@h/x

Warning: highlight_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP? in D/test.php on line 16

Warning: highlight_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP? in D/test.php on line 16

Warning: highlight_file(foo://...@h/x): Failed to open stream: No such file or directory in D/test.php on line 16

Warning: highlight_file(): Failed opening 'foo://...@h/x' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP? in D/test.php on line 17

Warning: show_source(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP? in D/test.php on line 17

Warning: show_source(foo://...@h/x): Failed to open stream: No such file or directory in D/test.php on line 17

Warning: show_source(): Failed opening 'foo://...@h/x' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP? in D/test.php on line 18

Warning: php_strip_whitespace(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP? in D/test.php on line 18

Warning: php_strip_whitespace(foo://...@h/x): Failed to open stream: No such file or directory in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP? in D/test.php on line 19

Warning: parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP? in D/test.php on line 19

Warning: parse_ini_file(foo://...@h/x): Failed to open stream: No such file or directory in D/test.php on line 19
bool(false)
== http://h/p@q

Warning: highlight_file(): http:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 16

Warning: highlight_file(http://...@q): Failed to open stream: no suitable wrapper could be found in D/test.php on line 16

Warning: highlight_file(): Failed opening 'http://...@q' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(): http:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 17

Warning: show_source(http://...@q): Failed to open stream: no suitable wrapper could be found in D/test.php on line 17

Warning: show_source(): Failed opening 'http://...@q' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(): http:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 18

Warning: php_strip_whitespace(http://...@q): Failed to open stream: no suitable wrapper could be found in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(): http:// wrapper is disabled in the server configuration by allow_url_include=0 in D/test.php on line 19

Warning: parse_ini_file(http://...@q): Failed to open stream: no suitable wrapper could be found in D/test.php on line 19
bool(false)
== user@host:pass

Warning: highlight_file(user@host:pass): Failed to open stream: No such file or directory in D/test.php on line 16

Warning: highlight_file(): Failed opening 'user@host:pass' for highlighting in D/test.php on line 16
bool(false)

Warning: show_source(user@host:pass): Failed to open stream: No such file or directory in D/test.php on line 17

Warning: show_source(): Failed opening 'user@host:pass' for highlighting in D/test.php on line 17
bool(false)

Warning: php_strip_whitespace(user@host:pass): Failed to open stream: No such file or directory in D/test.php on line 18
string(0) ""

Warning: parse_ini_file(user@host:pass): Failed to open stream: No such file or directory in D/test.php on line 19
bool(false)
== readers

Warning: file_get_contents(compress.zlib://...@missing): Failed to open stream: operation failed in D/test.php on line 22
bool(false)

Warning: fopen(php://...@missing): Failed to open stream: operation failed in D/test.php on line 23
bool(false)
"###);
}

/// The internal buffer of return mode cannot start past elephc's 64 output buffers (php has no
/// such limit): the call throws php's `Unable to start output handler` before it opens or
/// writes anything, leaks nothing and leaves the caller's buffers as they were; echo mode needs
/// no buffer and still works.
#[test]
fn test_highlight_return_mode_past_the_buffer_limit_throws() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
file_put_contents(__DIR__ . "/a.php", "<?php // a\n");
for ($i = 0; $i < 63; $i++) { ob_start(); }
$h = highlight_string('<?php 1;', true);
ob_start();
$messages = [];
for ($i = 0; $i < 3; $i++) {
    try { highlight_string('<?php 2;', true); } catch (Error $e) { $messages[] = get_class($e) . ": " . $e->getMessage(); }
    try { highlight_file(__DIR__ . "/a.php", true); } catch (Error $e) { $messages[] = get_class($e) . ": " . $e->getMessage(); }
    try { show_source(__DIR__ . "/missing.php", true); } catch (Error $e) { $messages[] = get_class($e) . ": " . $e->getMessage(); }
    try { php_strip_whitespace(__DIR__ . "/a.php"); } catch (Error $e) { $messages[] = get_class($e) . ": " . $e->getMessage(); }
}
$echoed = highlight_string('<?php 3;');
$levels = ob_get_level();
$inner = ob_get_clean();
for ($i = 0; $i < 63; $i++) { ob_end_clean(); }
echo strlen($h), " ", $levels, " ", ob_get_level(), " ", var_export($echoed, true), "\n";
echo implode("\n", array_unique($messages)), "\n", count($messages), "\n", $inner, "\n";
"##,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "130 64 0 true\nError: Unable to start output handler\n12\n<pre><code style=\"color: #000000\"><span style=\"color: #0000BB\">&lt;?php 3</span><span style=\"color: #007700\">;</span></code></pre>\n"
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// An output callback that throws while a highlight body writes does not abort it: as
/// `zend_highlight()` ends with `zend_clear_exception()`, the call finishes the HTML and answers
/// `true`. The throwing handler is disabled, a user handler below it is never called (php calls
/// none while an exception is pending), the exception is released, and a callback that throws
/// after the call throws again. The strip writes into its own buffer, so its callback first runs,
/// and throws, at the `ob_end_clean()`.
#[test]
fn test_highlight_body_discards_an_output_callback_exception() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
echo __DIR__, "\n";
file_put_contents(__DIR__ . "/shown.php", "<?php echo 'a' . \"b\";\n");
$calls = 0;
$throwing = function ($b) use (&$calls) { $calls++; throw new Exception("cb $calls"); };
$cases = [
    'highlight_string' => fn () => highlight_string("<?php 1 + 2;"),
    'highlight_file' => fn () => highlight_file(__DIR__ . "/shown.php"),
    'show_source' => fn () => show_source(__DIR__ . "/shown.php"),
];
foreach ($cases as $name => $call) {
    $calls = 0;
    ob_start($throwing, 1);
    try {
        $after = "returned " . var_export($call(), true);
    } catch (Exception $e) {
        $after = "caught " . $e->getMessage();
    }
    echo "|tail";
    $level = ob_get_level();
    ob_end_clean();
    echo "\n$name: $after, calls $calls, level $level\n";
}
$outer = [];
ob_start(function ($b, $phase) use (&$outer) { $outer[] = "$phase:" . strlen($b); return $b; }, 1);
$calls = 0;
ob_start($throwing, 1);
$r = highlight_string("<?php 1;");
$level = ob_get_level();
echo "|after";
while (ob_get_level()) ob_end_flush();
echo "\nnested: ", var_export($r, true), ", level $level, inner $calls, outer ", count($outer), "\n";
$calls = 0;
ob_start($throwing, 1);
$write = function ($s) { echo $s; };
try {
    $write("x");
    $after = "no exception";
} catch (Exception $e) {
    $after = "caught " . $e->getMessage();
}
ob_end_clean();
echo "\nlater: $after, calls $calls\n";
$calls = 0;
ob_start($throwing, 1);
$stripped = php_strip_whitespace(__DIR__ . "/shown.php");
try {
    ob_end_clean();
    $after = "no exception";
} catch (Exception $e) {
    $after = "caught " . $e->getMessage();
}
echo "strip: ", strlen($stripped), ", $after, calls $calls\n";
"##,
    );
    assert!(output.success, "{}", output.stderr);
    let (_, rest) = output.stdout.split_once('\n').expect("the fixture prints its directory first");
    assert_eq!(rest, r##"<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1 </span><span style="color: #007700">+ </span><span style="color: #0000BB">2</span><span style="color: #007700">;</span></code></pre>|tail
highlight_string: returned true, calls 1, level 1
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #007700">echo </span><span style="color: #DD0000">'a' </span><span style="color: #007700">. </span><span style="color: #DD0000">"b"</span><span style="color: #007700">;
</span></code></pre>|tail
highlight_file: returned true, calls 1, level 1
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #007700">echo </span><span style="color: #DD0000">'a' </span><span style="color: #007700">. </span><span style="color: #DD0000">"b"</span><span style="color: #007700">;
</span></code></pre>|tail
show_source: returned true, calls 1, level 1
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1</span><span style="color: #007700">;</span></code></pre>|after
nested: true, level 2, inner 1, outer 0
x
later: caught cb 1, calls 1
strip: 22, caught cb 1, calls 1
"##);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Compiles the handler fixture around `call`: a shutdown function, then `call` inside an
/// output handler that `ob_end_flush()` runs. Answers the merged output after the directory
/// line, with the directory named `D`, and the exit code.
fn run_in_handler(call: &str) -> (String, Option<i32>) {
    let source = format!(
        "<?php\necho __DIR__, \"\\n\";\nregister_shutdown_function(function () {{ echo \"[shutdown \", ob_get_level(), \"]\\n\"; }});\necho \"before\\n\";\nob_start(function ($b) {{ {call}; return $b; }});\necho \"abc\";\nob_end_flush();\necho \"end\\n\";\n"
    );
    let output = compile_and_run_capture_merged(&source);
    let (dir, rest) = output.stdout.split_once('\n').expect("the fixture prints its directory first");
    (rest.replace(dir, "D"), output.status.code())
}

/// Return mode, or the strip, inside a running output handler is php's fatal naming the
/// builtin: the open buffers are dropped unflushed, the report carries the call's location, the
/// shutdown functions run with no buffer open, and the exit status is 255. php's trace also
/// lists the builtin's own frame and the handler's `[internal function]` frame, which elephc's
/// traces never list; a program that neither throws nor reads a backtrace lists no frame.
#[test]
fn test_highlight_return_mode_inside_an_output_handler_is_fatal() {
    for (call, name) in [
        ("highlight_string('<?php 1;', true)", "highlight_string"),
        ("highlight_file(__FILE__, true)", "highlight_file"),
        ("show_source(__FILE__, true)", "show_source"),
        ("php_strip_whitespace(__FILE__)", "php_strip_whitespace"),
    ] {
        let (out, code) = run_in_handler(call);
        assert_eq!(code, Some(255), "{call}: {out}");
        assert_eq!(
            out,
            format!(
                "before\n\nFatal error: {name}(): Cannot use output buffering in output buffering display handlers in D/test.php on line 5\nStack trace:\n#0 {{main}}\n[shutdown 0]\n"
            ),
            "{call}"
        );
    }
}

/// Every path releases what it allocates: the file bytes, the internal buffer's copy, the boxed
/// answer, the colour texts `ini_set()` stores and the "Failed opening" warning's flush; the
/// output lengths are PHP 8.5's.
#[test]
fn test_highlight_releases_every_block() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
file_put_contents(__DIR__ . "/a.php", "#!x\n<?php /* c */ echo 1;");
ini_set("highlight.comment", "red");
ini_set("highlight.comment", "blue");
$flag = $argc > 0;
for ($i = 0; $i < 3; $i++) {
    $a = highlight_string("<?php 'a' . \"b\";", true);
    $b = highlight_file(__DIR__ . "/a.php", $flag);
    $c = php_strip_whitespace(__DIR__ . "/a.php");
    $d = @highlight_file(__DIR__ . "/missing.php", true);
    $e = @php_strip_whitespace(__DIR__ . "/missing.php");
    ob_start();
    highlight_string("<?php 1;");
    show_source(__DIR__ . "/a.php");
    $f = ob_get_clean();
    try { @highlight_file(""); } catch (ValueError $error) { $g = $error->getMessage(); }
}
echo strlen($a), " ", strlen($b), " ", strlen($c), " ", var_export($d, true), " ", strlen($e), " ", strlen($f), " ", $g, "\n";
"##,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "246 248 14 false 0 378 Path must not be empty\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
