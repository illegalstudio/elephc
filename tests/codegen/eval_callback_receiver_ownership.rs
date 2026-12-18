//! Purpose:
//! Heap and destructor regressions for eval callback and stream wrapper owners.
//!
//! Called from:
//! - The codegen suite through `codegen::eval_callback_receiver_ownership`.
//!
//! Key details:
//! - Source comes from argv to force runtime eval rather than literal AOT lowering.
//! - Each fragment checks full stdout, successful exit and a clean final heap.

use crate::support::{
    compile_and_run_with_heap_debug, compile_and_run_with_heap_debug_and_asm,
    compile_and_run_with_heap_debug_per_argv,
};

/// Compiles one opaque eval harness and runs each ownership scenario independently.
fn assert_receiver_cases(cases: &[(&str, &str)]) {
    let arguments = cases.iter().map(|(source, _)| vec![*source]).collect::<Vec<_>>();
    let argvs = arguments.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let outputs = compile_and_run_with_heap_debug_per_argv("<?php eval($argv[1]);", &argvs);
    for (output, (source, expected)) in outputs.into_iter().zip(cases) {
        assert!(output.success, "{source}\n{}", output.stderr);
        assert_eq!(output.stdout, *expected, "{source}");
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{source}\n{}", output.stderr);
    }
}

/// Positional, named, argument-array and variable callbacks release every receiver read.
#[test]
fn test_eval_array_callback_receiver_routes() {
    assert_receiver_cases(&[
        (r#"class C { public function f($b="b", $a="a") { return $a.$b; } public function __destruct() { echo "drop\n"; } } $c = new C(); for($i=0;$i<10;$i++){call_user_func([$c,"f"], "B", "A");} unset($c); echo "DONE\n";"#, "drop\nDONE\n"),
        (r#"class C { public function f($b="b", $a="a") { return $a.$b; } public function __destruct() { echo "drop\n"; } } $c = new C(); for($i=0;$i<10;$i++){call_user_func(a:"A", callback:[$c,"f"], b:"B");} unset($c); echo "DONE\n";"#, "drop\nDONE\n"),
        (r#"class C { public function f($b="b", $a="a") { return $a.$b; } public function __destruct() { echo "drop\n"; } } $c = new C(); for($i=0;$i<10;$i++){call_user_func_array([$c,"f"], ["a"=>"A", "b"=>"B"]);} unset($c); echo "DONE\n";"#, "drop\nDONE\n"),
        (r#"class C { public function f($b="b", $a="a") { return $a.$b; } public function __destruct() { echo "drop\n"; } } $c = new C(); $cb=[$c,"f"]; for($i=0;$i<10;$i++){$cb("B", "A");} unset($cb); unset($c); echo "DONE\n";"#, "drop\nDONE\n"),
    ]);
}

/// Validation, argument binding and throwing bodies balance their receiver leases.
#[test]
fn test_eval_array_callback_receiver_errors() {
    assert_receiver_cases(&[
        (r#"class C { private function hidden() {} public function __destruct(){echo "drop\n";} } $c=new C(); for($i=0;$i<3;$i++){try{call_user_func([$c,"hidden"]);}catch(TypeError $e){echo "caught\n";}unset($e);} unset($c); echo "DONE\n";"#, "caught\ncaught\ncaught\ndrop\nDONE\n"),
        (r#"class C { public function f($x) {} public function __destruct(){echo "drop\n";} } $c=new C(); for($i=0;$i<3;$i++){try{call_user_func([$c,"missing"]);}catch(TypeError $e){echo "caught\n";}unset($e);} unset($c); echo "DONE\n";"#, "caught\ncaught\ncaught\ndrop\nDONE\n"),
        (r#"class C { public function f($x) { echo "unexpected\n"; } public function __destruct(){echo "drop\n";} } $c=new C(); for($i=0;$i<3;$i++){try{call_user_func([$c,"f"]);}catch(ArgumentCountError $e){echo "caught\n";}unset($e);} unset($c); echo "DONE\n";"#, "caught\ncaught\ncaught\ndrop\nDONE\n"),
        (r#"class C { public function f() { throw new Exception("stop"); } public function __destruct(){echo "drop\n";} } $c=new C(); for($i=0;$i<3;$i++){try{call_user_func([$c,"f"]);}catch(Exception $e){echo "caught\n";}unset($e);} unset($c); echo "DONE\n";"#, "caught\ncaught\ncaught\ndrop\nDONE\n"),
    ]);
}

/// References, return aliases and deleting arguments keep the receiver alive until the correct point.
#[test]
fn test_eval_array_callback_receiver_lifetimes() {
    assert_receiver_cases(&[
        (r#"class C { public function bump(&$n){$n++;} public function __destruct(){echo "drop\n";} } $c=new C(); $n=1; for($i=0;$i<10;$i++){call_user_func_array([$c,"bump"],["n"=>&$n]);} echo $n,"\n";unset($c);echo "DONE\n";"#, "11\ndrop\nDONE\n"),
        (r#"class C { public function f(){global $cb;$cb=null;echo "body\n";return $this;} public function __destruct(){echo "drop\n";} } $c=new C();$cb=[$c,"f"];unset($c);$result=$cb();echo "returned\n";unset($result);echo "DONE\n";"#, "body\nreturned\ndrop\nDONE\n"),
        (r#"class C {public function f($v){echo "body:",$v,"\n";}public function __destruct(){echo "drop\n";}} function argument(){global $cb;$cb=null;echo "arg\n";return 7;} $c=new C();$cb=[$c,"f"];unset($c);$cb(argument());echo "DONE\n";"#, "arg\nbody:7\ndrop\nDONE\n"),
        (r#"class C {public function f($v){echo "unexpected\n";}public function __destruct(){echo "drop\n";}} function argument(){global $cb;$cb=null;echo "arg\n";throw new Exception("stop");} $c=new C();$cb=[$c,"f"];unset($c);try{$cb(argument());}catch(Exception $e){echo "caught\n";}echo "DONE\n";"#, "arg\ndrop\ncaught\nDONE\n"),
        (r#"class C {public function f(){return 7;}public function __destruct(){echo "drop\n";}} $c=new C();$f=Closure::fromCallable([$c,"f"]);unset($c);echo $f(),"\n";unset($f);echo "DONE\n";"#, "7\ndrop\nDONE\n"),
    ]);
}

/// Retires both native adapter boxes after an eval callback returns or throws.
#[test]
fn test_aot_eval_callable_array_adapter_retires_borrowed_inputs() {
    let source = r#"<?php
class MemoirNativeCallback {
    public function ping(int $value): int { return $value; }
}
$native = new MemoirNativeCallback();
$method = $argv[1] ?? "ping";
$code = $argc > 0 ? '
    class MemoirEvalCallback {
        public function ping($value) { return $value + 1; }
        public function stop($value) { throw new Exception("stop"); }
    }
    return new MemoirEvalCallback();
' : '';
$receiver = eval($code);
$callback = [$receiver, $method];
$arguments = [$argc];
for ($i = 0; $i < 9; $i++) {
    try {
        echo call_user_func_array($callback, $arguments), "\n";
    } catch (Exception $error) {
        echo $error->getMessage(), "\n";
        unset($error);
    }
}
unset($arguments, $callback, $receiver, $native);
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&["ping"], &["stop"]]);
    for (output, expected) in outputs.iter().zip(["3\n", "stop\n"]) {
        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, expected.repeat(9));
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    }
}

/// Retires temporary wrapper handles and results on normal and exceptional exits.
#[test]
fn test_eval_stream_wrapper_retires_one_shot_owners() {
    let wrapper = r#"
class EvalOwnerWrapper {
    public $context;
    private $path;
    private $eof = false;
    public function stream_open($path, $mode, $flags, &$opened) {
        $this->path = $path;
        return true;
    }
    public function stream_read($requested) {
        if ($this->path === "memoirprobe://read" || $this->path === "memoirprobe://chain") {
            throw new Exception("read");
        }
        if ($this->eof) { return ""; }
        $this->eof = true;
        return "data";
    }
    public function stream_eof() { return $this->eof; }
    public function stream_stat() { return []; }
    public function stream_write($data) { return strlen($data); }
    public function stream_close() {
        echo "close:";
        if ($this->path === "memoirprobe://explicit") {
            global $handle;
            echo is_resource($handle) ? "live:" : "closed:";
        }
        if ($this->path !== "memoirprobe://normal") { throw new Exception("close"); }
    }
    public function __destruct() {
        echo "drop:";
        if ($this->path === "memoirprobe://chain") { throw new Exception("destructor"); }
    }
}
stream_wrapper_register("memoirprobe", EvalOwnerWrapper::class);
"#;
    let cases = [
        (r#"echo file_get_contents("memoirprobe://normal"), "\n";"#, "close:drop:data\n"),
        (r#"echo readfile("memoirprobe://normal"), "\n";"#, "dataclose:drop:4\n"),
        (r#"echo file_put_contents("memoirprobe://normal", "text"), "\n";"#, "close:drop:4\n"),
        (r#"file_get_contents("memoirprobe://read");"#, "drop:read\n"),
        (r#"file_get_contents("memoirprobe://close");"#, "close:drop:close\n"),
        (r#"file_get_contents("memoirprobe://chain");"#, "drop:destructor:read\n"),
        (r#"$handle = fopen("memoirprobe://explicit", "r"); fclose($handle);"#, "close:closed:drop:close\n"),
    ];
    let scripts: Vec<_> = cases.iter().map(|(body, _)| format!(
        r#"{wrapper}
for ($i = 0; $i < 3; $i++) {{
    try {{ {body} }}
    catch (Exception $error) {{
        echo $error->getMessage();
        $previous = $error->getPrevious();
        if ($previous !== null) {{ echo ":", $previous->getMessage(); }}
        echo "\n";
        unset($previous, $error);
    }}
    unset($handle);
}}
"#
    )).collect();
    let inputs: Vec<_> = scripts.iter().zip(&cases)
        .map(|(source, (_, expected))| (source.as_str(), expected.repeat(3)))
        .collect();
    let refs: Vec<_> = inputs.iter().map(|(source, expected)| (*source, expected.as_str())).collect();
    assert_receiver_cases(&refs);
}

/// Closes a directory before invoking PHP and retires its detached owner even on throw.
#[test]
fn test_eval_wrapper_directory_retires_receivers_on_throw() {
    let source = r#"
class EvalDirectoryOwner {
    public $context;
    private $path;
    public function dir_opendir($path, $options) {
        $this->path = $path;
        if ($path === "memoirprobe://open") { throw new Exception("open"); }
        return true;
    }
    public function dir_closedir() {
        global $handle;
        echo is_resource($handle) ? "live:" : "closed:";
        throw new Exception("close");
    }
    public function __destruct() { echo "drop:", $this->path, "\n"; }
}
stream_wrapper_register("memoirprobe", EvalDirectoryOwner::class);
for ($i = 0; $i < 3; $i++) {
    try { opendir("memoirprobe://open"); }
    catch (Exception $error) { echo $error->getMessage(), "\n"; unset($error); }
    $handle = opendir("memoirprobe://close");
    try { closedir($handle); }
    catch (Exception $error) {
        echo $error->getMessage(), ":", is_resource($handle) ? "live\n" : "closed\n";
        unset($error);
    }
    unset($handle);
}
"#;
    let expected = "drop:memoirprobe://open\nopen\nclosed:drop:memoirprobe://close\nclose:closed\n".repeat(3);
    assert_receiver_cases(&[(source, expected.as_str())]);
}

/// Matches native receiver lifetime and close restrictions during reentrant wrapper operations.
#[test]
fn test_eval_wrapper_keeps_receivers_during_reentrant_operations() {
    let directory = include_str!("../fixtures/wrapper_directory_read_receiver.php");
    let stream = include_str!("../fixtures/wrapper_stream_active_close.php");
    let directory_expected = "before|close|after|drop|ENTRY|".repeat(3);
    let stream_expected = "blocked-read|read|blocked-write|2|blocked-seek|0|close|drop|ok|".repeat(3);
    assert_receiver_cases(&[
        (directory.strip_prefix("<?php").unwrap(), &directory_expected),
        (stream.strip_prefix("<?php").unwrap(), &stream_expected),
    ]);
}

/// Releases the final wrapper owner on unset and catches an exception from implicit close.
#[test]
fn test_eval_wrapper_stream_closes_on_its_last_cell_release() {
    let aliases = include_str!("../fixtures/wrapper_stream_last_alias.php")
        .strip_prefix("<?php").unwrap();
    let expected = "still-open|close|drop|after|".repeat(3);
    let thrown = r#"
class LastCellThrow {
    public $context;
    public function stream_open($path, $mode, $flags) { return true; }
    public function stream_close() { echo "close|"; throw new Exception("retire"); }
    public function __destruct() { echo "drop|"; }
}
stream_wrapper_register("lastcellthrow", LastCellThrow::class);
for ($i = 0; $i < 3; $i++) {
    $stream = fopen("lastcellthrow://data", "r");
    try { unset($stream); } catch (Exception $e) { echo $e->getMessage(), "|"; unset($e); }
}
"#;
    let thrown_expected = "close|drop|retire|".repeat(3);
    assert_receiver_cases(&[(aliases, &expected), (thrown, &thrown_expected)]);
}

/// A native container can keep the last canonical cell of an eval wrapper stream alive.
#[test]
fn test_eval_wrapper_stream_closes_when_a_native_alias_releases_it() {
    let wrapper = r#"
class NativeLastCell {
    public $context;
    public function stream_open($path, $mode, $flags) { return true; }
    public function stream_close() { echo "close|"; }
    public function __destruct() { echo "drop|"; }
}
stream_wrapper_register("nativelastcell", NativeLastCell::class);
return fopen("nativelastcell://data", "r");
"#;
    let source = r#"<?php
$stream = eval($argv[1]);
$aliases = ["stream" => $stream];
unset($stream);
echo "held|";
unset($aliases);
echo "after|";
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&[wrapper]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "held|close|drop|after|");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// The eval default directory keeps its last alias through replacement, explicit close and shutdown.
#[test]
fn test_eval_default_directory_owns_the_last_open() {
    let script = include_str!("../fixtures/wrapper_default_directory.php")
        .strip_prefix("<?php").unwrap();
    assert_receiver_cases(&[(
        script,
        "A1|B1|rewind|B1|close:A|drop:A|close:B|drop:B|close:C|drop:C|No resource supplied|end|drop:D|close:D|",
    )]);
}

/// Releases local files and stream-context PHP owners at the last canonical cell.
#[test]
fn test_eval_ordinary_stream_resources_retire_at_the_last_alias() {
    assert_receiver_cases(&[
        (r#"
$first = fopen("last-owner.lock", "c+");
echo flock($first, LOCK_EX | LOCK_NB) ? "locked|" : "failed|";
$alias = $first;
unset($first);
$second = fopen("last-owner.lock", "c+");
$wouldBlock = false;
echo flock($second, LOCK_EX | LOCK_NB, $wouldBlock) ? "early|" : "held|";
echo $wouldBlock ? "blocked|" : "unexpected|";
unset($alias);
echo flock($second, LOCK_EX | LOCK_NB) ? "unlocked|" : "retained|";
fclose($second);
unset($second);
unlink("last-owner.lock");
"#, "locked|held|blocked|unlocked|"),
        (r#"
class StreamContextOptionOwner {
    public function __destruct() { echo "drop|"; }
}
$object = new StreamContextOptionOwner();
$context = stream_context_create(["memoir" => ["option" => $object]]);
unset($object);
echo "held|";
unset($context);
echo "after|";
"#, "held|drop|after|"),
    ]);
}

/// Two active eval contexts must never canonicalize different streams as one resource cell.
#[test]
fn test_eval_nested_contexts_get_distinct_resource_payloads() {
    let source = r#"<?php
function nested_resource_id(string $code): int { return eval($code); }
$outer = eval($argv[1]);
echo get_resource_id($outer), "|", nested_resource_id($argv[2]), "|", get_resource_id($outer), "|";
"#;
    let outer = r#"return fopen("php://memory", "w+");"#;
    let inner = r#"$h = fopen("php://memory", "w+"); return get_resource_id($h);"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&[outer, inner]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "5|6|5|");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Keeps an escaped file lock across context teardown and closes it at the last alias.
#[test]
fn test_escaped_eval_stream_closes_at_the_last_alias() {
    let source = r#"<?php
function open_via_eval(string $code): mixed { return eval($code); }
file_put_contents("escaped-owner.lock", "");
$escaped = open_via_eval($argv[1]);
$alias = $escaped;
$probe = fopen("escaped-owner.lock", "r+");
unset($escaped);
echo flock($probe, LOCK_EX | LOCK_NB) ? "early|" : "held|";
unset($alias);
echo flock($probe, LOCK_EX | LOCK_NB) ? "released|" : "retained|";
fclose($probe);
"#;
    let inner = r#"
$file = fopen("escaped-owner.lock", "r+");
if (!flock($file, LOCK_EX | LOCK_NB)) { echo "lock failed|"; }
return $file;
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&[inner]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "held|released|");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Releases native snapshots while keeping an eval-only reference alive until it is unset.
#[test]
fn test_dynamic_eval_snapshot_retires_after_native_writeback() {
    let source = r#"<?php
function make_locked_stream(string $code): mixed { return eval($code); }
file_put_contents("snapshot.lock", "");
$escaped = make_locked_stream($argv[1]);
eval($argv[2]);
$probe = fopen("snapshot.lock", "r+");
unset($escaped);
echo flock($probe, LOCK_EX | LOCK_NB) ? "released|" : "held|";
eval($argv[3]);
echo flock($probe, LOCK_EX | LOCK_NB) ? "released|" : "held|";
fclose($probe);
"#;
    let producer = r#"
$file = fopen("snapshot.lock", "r+");
flock($file, LOCK_EX | LOCK_NB);
return $file;
"#;
    let cases: &[(&str, &str, &str)] = &[
        (r#"echo get_resource_type($escaped), "|";"#, "", "stream|released|released|"),
        (r#"$escaped = $escaped; echo "rebound|";"#, "", "rebound|released|released|"),
        (r#"$alias =& $escaped;"#, "unset($alias);", "held|released|"),
    ];
    let args = cases.iter().map(|(read, release, _)| [producer, *read, *release]).collect::<Vec<_>>();
    let args = args.iter().map(|args| args.as_slice()).collect::<Vec<_>>();
    for (output, (_, _, expected)) in compile_and_run_with_heap_debug_per_argv(source, &args).into_iter().zip(cases) {
        assert!(output.success, "{}", output.stderr);
        assert_eq!(&output.stdout, expected);
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    }
}

/// The separate global scope of a compiled function retires synchronized cells after eval returns.
#[test]
fn test_dynamic_eval_global_snapshot_retires_after_native_writeback() {
    let source = r#"<?php
file_put_contents("global-snapshot.lock", "data");
$shared = fopen("global-snapshot.lock", "r+");
flock($shared, LOCK_EX);
function retireGlobalSnapshot(string $fragment): void {
    eval($fragment);
    $GLOBALS["shared"] = null;
    $probe = fopen("global-snapshot.lock", "r+");
    echo flock($probe, LOCK_EX | LOCK_NB) ? "released" : "held";
    fclose($probe);
}
retireGlobalSnapshot('global $shared; echo get_resource_type($shared), "|";');
"#;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "stream|released");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A scope-aware compiled literal gives its native snapshot back after writeback in either runtime.
#[test]
fn test_literal_eval_snapshot_retires_after_native_writeback() {
    let body = r#"
file_put_contents("literal-snapshot.lock", "data");
$file = fopen("literal-snapshot.lock", "r+");
flock($file, LOCK_EX);
eval('$file = $file;');
unset($file);
$probe = fopen("literal-snapshot.lock", "r+");
echo flock($probe, LOCK_EX | LOCK_NB) ? "released" : "held";
fclose($probe);
"#;
    let interpreted = r#"$code = 'echo "bridge|";' . ' // ' . $argc; eval($code);"#;
    for (prefix, expected) in [("", "released"), (interpreted, "bridge|released")] {
        let (output, asm) = compile_and_run_with_heap_debug_and_asm(&format!("<?php\n{prefix}\n{body}"));
        assert!(asm.contains("eval literal AOT compiled EIR function with eval scope"));
        assert_eq!(asm.contains("__elephc_eval_execute_with_deferred_catalog"), !prefix.is_empty());
        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, expected);
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    }
}

/// Resolves escaped stream, wrapper, and hash owners from another eval activation.
#[test]
fn test_escaped_eval_resource_operations_and_wrapper_close() {
    let source = r#"<?php
function escaped_resource(string $code): mixed { return eval($code); }
file_put_contents("escaped-resource.txt", "hello");
$escaped = escaped_resource($argv[1]);
echo "returned|";
eval($argv[2]);
unset($escaped);
echo "after|";
"#;
    let wrapper = r#"
class EscapedEvalStreamWrapper {
    public $context;
    function stream_open($path, $mode, $flags, &$opened) { return true; }
    function stream_close() { echo "close|"; }
    function __destruct() { echo "drop|"; }
}
stream_wrapper_register("memoirtest", EscapedEvalStreamWrapper::class);
return fopen("memoirtest://escaped", "r");
"#;
    let directory_wrapper = r#"
class EscapedEvalDirectoryWrapper {
    public $context;
    function dir_opendir($path, $flags) { return true; }
    function dir_readdir() { return "entry"; }
    function dir_rewinddir() { echo "rewound|"; return true; }
    function dir_closedir() { echo "dir close|"; return true; }
    function __destruct() { echo "dir drop|"; }
}
stream_wrapper_register("memoirdir", EscapedEvalDirectoryWrapper::class);
return opendir("memoirdir://escaped");
"#;
    let throwing_wrapper = wrapper.replace(
        "echo \"close|\";",
        "echo \"close|\"; throw new RuntimeException(\"wrapper\");",
    );
    let inputs: &[(&[&str], &str)] = &[
        (&[
            r#"return fopen("escaped-resource.txt", "r+");"#,
            r#"echo get_resource_type($escaped), "|", fread($escaped, 5), "|"; echo fclose($escaped) ? "closed|" : "failed|";"#,
        ], "returned|stream|hello|closed|after|"),
        (&[
            r#"return fopen("escaped-resource.txt", "r+");"#,
            r#"echo fseek($escaped, 2), "|", ftell($escaped), "|", fread($escaped, 3), "|";"#,
        ], "returned|0|2|llo|after|"),
        (&[
            r#"return fopen("escaped-resource.txt", "r+");"#,
            r#"$dest = fopen("php://memory", "w+"); echo stream_copy_to_stream($escaped, $dest), "|"; rewind($dest); echo fread($dest, 5), "|";"#,
        ], "returned|5|hello|after|"),
        (&[
            r#"return stream_context_create(["http" => ["method" => "POST"]]);"#,
            r#"echo stream_context_get_options($escaped)["http"]["method"], "|"; stream_context_set_option($escaped, "http", "method", "PATCH"); echo stream_context_get_options($escaped)["http"]["method"], "|";"#,
        ], "returned|POST|PATCH|after|"),
        (&[
            r#"return opendir(".");"#,
            r#"echo get_resource_type($escaped), "|"; echo is_string(readdir($escaped)) ? "read|" : "failed|"; closedir($escaped);"#,
        ], "returned|stream|read|after|"),
        (&[
            directory_wrapper,
            r#"echo readdir($escaped), "|"; rewinddir($escaped); closedir($escaped);"#,
        ], "returned|entry|rewound|dir close|dir drop|after|"),
        (&[wrapper, ""], "returned|close|drop|after|"),
        (&[wrapper, r#"echo fclose($escaped) ? "closed|" : "failed|";"#], "returned|close|drop|closed|after|"),
        (&[
            throwing_wrapper.as_str(),
            r#"try { fclose($escaped); } catch (RuntimeException $error) { echo $error->getMessage(), "|"; }"#,
        ], "returned|close|drop|wrapper|after|"),
        (&[
            r#"return hash_init("sha256");"#,
            r#"hash_update($escaped, "a"); $copy = hash_copy($escaped); hash_update($copy, "bc"); echo hash_final($copy), "|";"#,
        ], "returned|ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad|after|"),
    ];
    let arguments = inputs.iter().map(|(arguments, _)| *arguments).collect::<Vec<_>>();
    for (output, (_, expected)) in compile_and_run_with_heap_debug_per_argv(source, &arguments).into_iter().zip(inputs) {
        assert!(output.success, "{}", output.stderr);
        assert_eq!(&output.stdout, expected);
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    }
}

/// Keeps aliases and cloned hash states live while retiring nested temporary operands.
#[test]
fn test_eval_hash_context_aliases_and_temporary_operands() {
    let script = r#"
$original = hash_init(strtolower("SHA256"));
$alias = $original;
unset($original);
hash_update($alias, strtoupper("a"));
$copy = hash_copy($alias);
unset($alias);
echo hash_final($copy), "|";
unset($copy);
echo hash_final(hash_copy(hash_init(strtolower("SHA256")))), "|";
echo hash_update(hash_init("sha256"), strtoupper("b")) ? "updated|" : "failed|";
$file = fopen("php://memory", "w+");
echo get_resource_id($file), "|";
unset($file);
"#;
    assert_receiver_cases(&[(
        script,
        concat!(
            "559aead08264d5795d3909718cdd05abd49572e84fe55590eef31a88a08fdffd|",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855|",
            "updated|5|",
        ),
    )]);
}
