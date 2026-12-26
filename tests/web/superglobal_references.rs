//! Purpose:
//! Checks references to request superglobals: aliases, by-reference arguments, nested writes.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - Under `--web` a superglobal is a hash behind a program-wide symbol, with no local slot.
//! - The expected bodies come from php 8.3, and every request is sent twice.

use super::*;

/// A nested write into a superglobal hands its hash to the parent fetch, which consumes it: the
/// storeback released it again, and Symfony's session died on `$_SESSION[$bag][$key] = $value`.
#[test]
fn web_a_nested_superglobal_write_keeps_the_hash_alive() {
    let dir = make_test_dir("web_nested_superglobal_write");
    let src = "<?php\n\
        $_SESSION = [];\n\
        $_SESSION['bag'] = [];\n\
        $_SESSION['bag']['a'] = 1;\n\
        $bound = &$_SESSION['bag'];\n\
        $bound['b'] = 2;\n\
        $_SESSION['bag']['c'] = 3;\n\
        echo json_encode($_SESSION);\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&resp), "{\"bag\":{\"a\":1,\"b\":2,\"c\":3}}", "response: {resp:?}");
}

/// Verifies writes reach a superglobal through an alias, in the main program and in a function, and
/// through typed and untyped by-reference parameters.
#[test]
fn web_superglobal_references_are_written() {
    let dir = make_test_dir("web_superglobal_references");
    let source = r#"<?php
function f(&$a) { $a = ["x" => 9]; }
function g(array &$a) { $a["y"] = 8; }
rsort($_GET); echo implode(",", array_keys($_GET)), "=", implode(",", $_GET), "|";
f($_GET); echo implode(",", array_keys($_GET)), "|";
g($_POST); echo implode(",", array_keys($_POST)), "\n";
$g = &$_GET; $g['a'] = 1; echo json_encode($_GET); $_GET['b'] = 2; echo count($g);
$_GET = ['z' => 9]; echo json_encode($g); g($g); echo json_encode($_GET), "\n";
function inner() { $p = &$_POST; $p['in'] = [1]; $p['in'][] = 2; unset($p['y']); g($_POST); g($p); return $p; }
echo json_encode(inner()), json_encode($_POST);
"#;
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..2).map(|_| http_get(&addr, "/?a=1&b=2&c=3")).collect();
    let _ = child.kill();
    let _ = child.wait();
    let expected = "0,1,2=3,2,1|x|y\n\
        {\"x\":9,\"a\":1}3{\"z\":9}{\"z\":9,\"y\":8}\n\
        {\"in\":[1,2],\"y\":8}{\"in\":[1,2],\"y\":8}";
    for response in responses {
        assert_eq!(raw_response_body(&response), expected, "{response:?}");
    }
}

/// Verifies element writes inside functions keep the session array alive while an array holds a
/// reference to it.
#[test]
fn web_superglobal_writes_in_functions_keep_the_hash_alive() {
    let dir = make_test_dir("web_superglobal_function_writes");
    let source = r#"<?php
function put(string $key, string $value): void { $_SESSION[$key] = $value; }
function holder(): array { return [&$_SESSION]; }
put('a', str_repeat('x', 20));
put('b', 'y');
$held = holder();
put('c', 'z');
for ($i = 0; $i < 20; $i++) { put('k' . $i, str_repeat('v', $i)); }
echo count($_SESSION), ' ', $_SESSION['a'], ' ', $_SESSION['c'], ' ', $_SESSION['k19'], ' ', count($held);
"#;
    let bin = compile_web_with_flags(&dir, source, "app", &["--heap-debug"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..2).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();
    for response in responses {
        assert_eq!(raw_response_body(&response), "23 xxxxxxxxxxxxxxxxxxxx z vvvvvvvvvvvvvvvvvvv 1", "{response:?}");
    }
}

/// Verifies a reference to a superglobal is reassigned with an array only known at run time, and
/// that deep writes through it create their missing levels in the superglobal.
#[test]
fn web_superglobal_reference_is_reassigned() {
    let dir = make_test_dir("web_superglobal_reassigned");
    let source = r#"<?php
function mixed_array(): mixed { return ['q' => strrev('cba')]; }
function plain_array(): array { return [1, 2]; }
$g = &$_GET; $g = mixed_array(); $g['k'] = 2; echo json_encode($_GET);
$g = json_decode('{"s":"abc"}', true); $g['n']['m'] = 3; $g['n']['m']++; echo json_encode($_GET);
$g = plain_array(); echo json_encode($_GET); $_GET = plain_array(); $_GET[] = 3; echo json_encode($g), "\n";
unset($g); $g = &$_POST; $g['w'][] = 1; $g['w'][] = ['x' => 1]; echo json_encode($_POST), count($_GET);
$_GET['new']['deep']['s'] = 'a'; $_GET['new']['deep']['s'] .= 'b'; echo json_encode($_GET);
"#;
    let bin = compile_web_with_flags(&dir, source, "app", &["--heap-debug"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..2).map(|_| http_get(&addr, "/?a=1")).collect();
    let _ = child.kill();
    let _ = child.wait();
    let expected = r#"{"q":"abc","k":2}{"s":"abc","n":{"m":4}}[1,2][1,2,3]
{"w":[1,{"x":1}]}3{"0":1,"1":2,"2":3,"new":{"deep":{"s":"ab"}}}"#;
    for response in responses {
        assert_eq!(raw_response_body(&response), expected, "{response:?}");
    }
}

/// Two by-reference parameters given the same superglobal are one variable to the callee, and
/// what either wrote is in the superglobal after the call.
#[test]
fn web_superglobal_passed_twice_by_reference_is_one_variable() {
    let dir = make_test_dir("web_superglobal_passed_twice");
    let source = r#"<?php
function f(array &$a, array &$b) { $a['x'] = 1; echo $b['x'] ?? '-'; $b['y'] = 2; }
f($_GET, $_GET);
echo json_encode($_GET);
"#;
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..2).map(|_| http_get(&addr, "/?a=0")).collect();
    let _ = child.kill();
    let _ = child.wait();
    for response in responses {
        assert_eq!(raw_response_body(&response), "1{\"a\":\"0\",\"x\":1,\"y\":2}", "{response:?}");
    }
}
