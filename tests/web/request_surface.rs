//! Purpose:
//! Web tests for the request surface a script sees: superglobals and references to them, response
//! headers, output buffering at the end of a request, and what is reset between two requests.
//!
//! Called from:
//! - `cargo test --test integration web_tests::request_surface::`.
//!
//! Key details:
//! - Servers run with one worker, so a second request observes what the first one left behind.

use super::*;

/// Verifies a dynamically probed constant name does not create an undefined reset symbol.
#[test]
fn web_compile_skips_reset_for_constant_probe_without_global_storage() {
    let dir = make_test_dir("web_constant_probe");
    let source = "<?php eval('$x = 1;'); echo defined('NEVER_DEFINED') ? 'bad' : 'ok';";
    let bin = compile_web(&dir, source, "app");
    assert!(bin.exists(), "expected binary at {}", bin.display());
}

/// Verifies a request superglobal survives closure argument collection and runtime spreading.
#[test]
fn web_runtime_closure_spread_preserves_superglobal_string_values() {
    let dir = make_test_dir("web_runtime_closure_superglobal");
    let src = r#"<?php
class Loader {
    private array $values = [];
    private string $data = '';

    private function parse(): array {
        $path = __DIR__.'/runtime-context.env';
        file_put_contents($path, 'APP_ENV=dev');
        $this->data = str_replace(["\r\n", "\r"], "\n", file_get_contents($path));
        $this->values['APP_ENV'] = substr($this->data, 8);
        try {
            return $this->values;
        } finally {
            $this->values = [];
            $this->data = '';
        }
    }

    public function load(): void {
        foreach ($this->parse() as $name => $value) {
            $_ENV[$name] = $value;
            $_SERVER[$name] = $value;
        }
    }
}
(new Loader())->load();
$_SERVER += $_ENV;
class Application {
    public function __construct(string $environment) { echo $environment; }
}
$app = static function (array $context): void { new Application($context['APP_ENV']); };
$arguments = static function (): array { return [$_SERVER]; };
[$app, $args] = [$app, $arguments()];
$app(...$args);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(response.ends_with("dev"), "unexpected response: {response:?}");
}

/// Verifies a captured runtime resolver closure preserves multiple environment strings.
///
/// A resolver-style closure returns a context array built from request globals after
/// several writes and an array union. The downstream callable must receive every
/// string intact when its spread arguments are materialized.
#[test]
fn web_runtime_resolver_closure_preserves_multiple_environment_strings() {
    let dir = make_test_dir("web_runtime_resolver_environment_context");
    let src = r#"<?php
class EnvironmentLoader {
    private array $values = [];
    private string $data = '';

    public function load(): void {
        $path = __DIR__.'/environment-context.env';
        file_put_contents($path, "APP_ENV=dev\nAPP_DEBUG=1\nAPP_SECRET=fixture-secret\nAPP_RUNTIME=runtime-class");
        $this->data = str_replace(["\r\n", "\r"], "\n", file_get_contents($path));
        foreach (explode("\n", $this->data) as $line) {
            $parts = explode('=', $line, 2);
            $this->values[$parts[0]] = $parts[1];
        }
        try {
            foreach ($this->values as $name => $value) {
                $_ENV[$name] = $value;
                $_SERVER[$name] = $value;
            }
        } finally {
            $this->values = [];
            $this->data = '';
        }
        $_SERVER += $_ENV;
    }
}

class Resolver {
    public function __construct(private \Closure $application) {}

    public function resolve(): array {
        $parameters = [true];
        $arguments = function () use ($parameters): array {
            $resolved = [];
            foreach ($parameters as $_) {
                $resolved[] = $_SERVER;
            }
            return $resolved;
        };

        return [$this->application, $arguments()];
    }
}

(new EnvironmentLoader())->load();
$application = static function (array $context): void {
    echo $context['APP_ENV'], ':', $context['APP_DEBUG'], ':', $context['APP_SECRET'], ':', $context['APP_RUNTIME'];
};
[$application, $arguments] = (new Resolver($application(...)))->resolve();
$application(...$arguments);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        response.ends_with("dev:1:fixture-secret:runtime-class"),
        "unexpected response: {response:?}"
    );
}

/// Verifies entry-script server variables identify the compiled front controller.
#[test]
fn web_server_script_superglobals_match_compiled_entrypoint() {
    let dir = make_test_dir("web_server_script_sg");
    let src = "<?php echo $_SERVER['SCRIPT_FILENAME'] . '|' . $_SERVER['DOCUMENT_ROOT'] . '|' . $_SERVER['SCRIPT_NAME'] . '|' . $_SERVER['PHP_SELF'];";
    let bin = compile_web(&dir, src, "app");
    let entry = dir.join("app.php").canonicalize().unwrap();
    let expected = format!(
        "{}|{}|/app.php|/app.php",
        entry.display(),
        entry.parent().unwrap().display(),
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with(&expected), "body: {:?}", resp);
}

/// Verifies dynamic eval fragments inherit request superglobals through the bridge.
#[test]
fn web_dynamic_eval_sees_request_superglobals() {
    let dir = make_test_dir("web_dynamic_eval_superglobal");
    let src = "<?php eval($_GET['code']);";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let code = "echo%20empty%28%24_SERVER%5B%27SCRIPT_FILENAME%27%5D%29%20%3F%20%27empty%27%20%3A%20basename%28%24_SERVER%5B%27SCRIPT_FILENAME%27%5D%29%3B";
    let resp = http_request(&addr, "GET", &format!("/?code={code}"), &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("app.php"), "body: {:?}", resp);
}

/// An eval'd call into a compiled function runs the eval-to-native global sync, which stores the
/// eval scope's `$argc`/`$argv` boxes in program global storage no PHP code names. The web reset
/// never cleared that storage, so the second request's sync released the first request's box
/// after the arena reset had reclaimed it, and the heap-debug worker died on every other request.
#[test]
fn web_eval_native_call_global_sync_is_request_scoped() {
    let dir = make_test_dir("web_eval_native_global_sync");
    let src = r#"<?php
final class Holder {
    public function __construct(private string $n) {}
    public function name(): string { return $this->n; }
}
final class State {
    public static $held = null;
}
function keep($h): bool
{
    State::$held = $h;
    return true;
}
eval('return keep(new Holder("fresh"));');
echo State::$held->name();
"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--heap-debug"]);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..4).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with("fresh"),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// Verifies `headers_sent()` is false again for the SECOND request a worker serves.
///
/// `_headers_sent` is process storage that PHP scopes to a request: `__rt_stdout_write` raises it
/// the first time bytes escape the output-buffering stack, and nothing used to put it back. A CLI
/// build cannot see that (one process, one request), but a prefork worker can, and Symfony is the
/// program that reads it -- `Response::sendHeaders()` returns early when `headers_sent()` is true,
/// so from request 2 onward every response kept its body and silently lost its `Content-Type` and
/// `Cache-Control`. The guard below is that check, written out.
#[test]
fn web_headers_sent_resets_between_requests() {
    let dir = make_test_dir("web_headers_sent_reset");
    let src = "<?php if (headers_sent()) { echo 'stale'; } else { header('X-Elephc-Probe: fresh'); echo 'fresh'; }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_request(&addr, "GET", "/", &[], "");
    let r2 = http_request(&addr, "GET", "/", &[], "");
    let r3 = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("fresh"), "r1: {:?}", r1);
    assert!(r2.ends_with("fresh"), "r2 saw request 1's headers_sent(): {:?}", r2);
    assert!(r3.ends_with("fresh"), "r3 saw an earlier request's headers_sent(): {:?}", r3);
    for (n, resp) in [(2, &r2), (3, &r3)] {
        assert!(
            resp.to_ascii_lowercase().contains("x-elephc-probe: fresh"),
            "r{n} lost the header it set: {:?}",
            resp
        );
    }
}

/// Verifies PHP's default `Content-Type: text/html; charset=UTF-8` goes out when the script set
/// none, and that any explicit Content-Type retires it for the request, as measured against
/// `php -S` 8.5.10: an empty value is sent empty, a set-then-removed one sends no Content-Type at
/// all, and removing one nobody set keeps the default.
///
/// Symfony renders its error pages outside `Response::prepare()`, so a 404 relied on this default
/// and went out with no Content-Type.
#[test]
fn web_response_gets_php_default_content_type() {
    let dir = make_test_dir("web_default_content_type");
    let src = "<?php $m = $_GET['m'] ?? ''; \
        if ($m === 'none') { header('Content-Type:'); } \
        elseif ($m === 'json') { header('Content-Type: application/json'); } \
        elseif ($m === 'removed') { header('Content-Type: text/plain'); header_remove('Content-Type'); } \
        elseif ($m === 'rmonly') { header_remove('Content-Type'); } \
        elseif ($m === 'rmall') { header('X-A: 1'); header_remove(); } \
        echo 'ok';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let content_types = |query: &str| -> Vec<String> {
        http_request(&addr, "GET", &format!("/?m={}", query), &[], "")
            .lines()
            .filter(|line| line.to_ascii_lowercase().starts_with("content-type:"))
            .map(|line| line["content-type:".len()..].trim().to_string())
            .collect()
    };
    let default = content_types("");
    let json = content_types("json");
    let none = content_types("none");
    let removed = content_types("removed");
    let rmonly = content_types("rmonly");
    let rmall = content_types("rmall");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(default, vec!["text/html; charset=UTF-8".to_string()]);
    assert_eq!(json, vec!["application/json".to_string()]);
    assert_eq!(none, vec![String::new()]);
    assert!(removed.is_empty(), "removed: {:?}", removed);
    assert_eq!(rmonly, vec!["text/html; charset=UTF-8".to_string()]);
    assert_eq!(rmall, vec!["text/html; charset=UTF-8".to_string()]);
}

/// Verifies `$_SESSION[$key] = ...` inside a function keeps the session array alive when the
/// program also puts `&$_SESSION` in an array, which moves the superglobal into a shared reference
/// cell.
///
/// The write-back after an in-place `__rt_hash_set` released the container the cell still held,
/// so the next element write reused a freed hash and the worker died. Symfony's session storage
/// takes `&$_SESSION`, and every request after a login crashed decoding the session.
/// Expected body measured against `php -S` 8.5.10.
#[test]
fn web_superglobal_reference_cell_survives_element_writes_in_functions() {
    let dir = make_test_dir("web_superglobal_ref_cell_writeback");
    let src = "<?php\n\
        function put(string $key, string $value): void { $_SESSION[$key] = $value; }\n\
        function holder(): array { return [&$_SESSION]; }\n\
        put('a', str_repeat('x', 20));\n\
        put('b', 'y');\n\
        $held = holder();\n\
        put('c', 'z');\n\
        for ($i = 0; $i < 20; $i++) { put('k' . $i, str_repeat('v', $i)); }\n\
        echo count($_SESSION), ' ', $_SESSION['a'], ' ', $_SESSION['c'], ' ', $_SESSION['k19'], ' ', count($held);\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let expected = "23 xxxxxxxxxxxxxxxxxxxx z vvvvvvvvvvvvvvvvvvv 1";
    assert_eq!(raw_response_body(&first), expected, "first: {first:?}");
    assert_eq!(raw_response_body(&second), expected, "second: {second:?}");
}

/// Verifies `headers_list()` reports the pending `Name: value` lines in send order, from compiled
/// code and from `eval()`, and that `header_remove()` in `eval()` edits the same list.
///
/// The expected body is `php -S` 8.5.10's: `expose_php` opens the list with `X-Powered-By`, which
/// `header_remove()` drops like any other. Symfony's `SessionUtils::popSessionCookie()`
/// walks this list to find the session cookie, so every route that starts a session died on the
/// undefined function.
#[test]
fn web_headers_list_reports_pending_lines_in_compiled_and_eval_code() {
    let dir = make_test_dir("web_headers_list");
    let src = "<?php\n\
        $empty = headers_list();\n\
        header('X-A: 1');\n\
        header('Set-Cookie: s=1; path=/', false);\n\
        header('Set-Cookie: t=2', false);\n\
        header('x-b: two');\n\
        $aot = headers_list();\n\
        $fromEval = eval('return headers_list();');\n\
        eval('header_remove(\"x-A\");');\n\
        $afterEvalRemove = headers_list();\n\
        eval('header_remove(null);');\n\
        $afterEvalClear = headers_list();\n\
        header('X-C: 3');\n\
        header('X-D: 4');\n\
        header_remove('x-c');\n\
        $aotRemove = headers_list();\n\
        echo json_encode([$empty, $aot, $fromEval, $afterEvalRemove, $afterEvalClear, $aotRemove]);\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        raw_response_body(&resp),
        "[[\"X-Powered-By: PHP\\/8.5.0\"],\
         [\"X-Powered-By: PHP\\/8.5.0\",\"X-A: 1\",\"Set-Cookie: s=1; path=\\/\",\"Set-Cookie: t=2\",\"x-b: two\"],\
         [\"X-Powered-By: PHP\\/8.5.0\",\"X-A: 1\",\"Set-Cookie: s=1; path=\\/\",\"Set-Cookie: t=2\",\"x-b: two\"],\
         [\"X-Powered-By: PHP\\/8.5.0\",\"Set-Cookie: s=1; path=\\/\",\"Set-Cookie: t=2\",\"x-b: two\"],[],[\"X-D: 4\"]]",
        "response: {resp:?}"
    );
    let head = resp.split_once("\r\n\r\n").map_or("", |(head, _)| head).to_lowercase();
    assert!(head.contains("x-d: 4"), "headers: {resp:?}");
    assert!(!head.contains("x-b: two"), "headers: {resp:?}");
}

/// php (`php -n -S`, output_buffering 0) sends the response head with the first output byte, so
/// `header()`, `header_remove()`, `http_response_code()` and `setcookie()` after an echo warn and
/// change nothing. The refusal lives in the runtime routines every route reaches, so a direct
/// call, `call_user_func('header')`, `array_map('header')`, a first-class callable and an
/// interpreted call all behave alike. Reference: the same script under `php -n -S`, whose eight
/// warnings come in exactly this order, and a refused `http_response_code(404)` answers `false`.
/// Known residual: an eval call names its caller's file and line where php names the
/// `eval()'d code` frame. That frame comes from the m2-eval commit a5f832248c (the interpreter
/// publishes its own `php_site`), which `__rt_diag_warning` already reads; it is not on this branch.
#[test]
fn web_head_changes_after_output_are_refused_like_php_in_every_call_form() {
    let head = "Cannot modify header information - headers already sent by";
    let code = "http_response_code(): Cannot set response code - headers already sent";
    let source = "<?php\necho 'a';\nheader('X-A: 1');\nheader_remove('X-B');\nvar_dump(http_response_code(404));\nvar_dump(http_response_code());\nvar_dump(setcookie('c', 'v'));\ncall_user_func('header', 'X-C: 3');\narray_map('header', ['X-D: 4']);\n$f = header(...);\n$f('X-E: 5');\ncall_user_func('http_response_code', 201);\necho '|', json_encode(array_values(array_filter(headers_list(), fn($h) => str_starts_with($h, 'X-') && !str_starts_with($h, 'X-Powered'))));";
    let response = serve_once_with_flags("web_head_refusal_forms", source, &[]);
    assert_eq!(
        head_warnings(&response),
        [head, head, code, head, head, head, head, code].map(String::from),
        "{response:?}"
    );
    let body = raw_response_body(&response);
    assert!(body.contains("bool(false)\nint(200)"), "a refused set answers false, a read the status: {body:?}");
    assert!(body.ends_with("|[]"), "no head change may survive: {body:?}");
    assert!(!response.to_ascii_lowercase().contains("x-a:"), "{response:?}");

    let eval_source = "<?php\necho 'a';\neval('header(\"X-A: 1\"); var_dump(http_response_code(404)); header_remove(\"X-B\");');\neval('call_user_func(\"header\", \"X-C: 3\");');\necho '|', json_encode(array_values(array_filter(headers_list(), fn($h) => str_starts_with($h, 'X-') && !str_starts_with($h, 'X-Powered'))));";
    let response = serve_once_with_flags("web_head_refusal_eval", eval_source, &[]);
    assert_eq!(
        head_warnings(&response),
        [head, code, head, head].map(String::from),
        "{response:?}"
    );
    assert!(!response.to_ascii_lowercase().contains("x-a:"), "{response:?}");
}

/// `headers_list()` lists php's default `Content-type` (spelled with a lower-case t, after the
/// script's own headers) only once the head went out, and never when the script set its own
/// Content-Type. Reference: `php -n -S` 8.5.10 prints
/// `["X-Powered-By: PHP/8.5.10","X-A: 1"]` before the first byte and the same list plus
/// `"Content-type: text/html; charset=UTF-8"` after it.
#[test]
fn web_headers_list_shows_the_default_content_type_once_the_head_went_out() {
    let source = "<?php\nheader('X-A: 1');\n$before = json_encode(headers_list());\necho 'x';\necho $before, '|', json_encode(headers_list());";
    let response = serve_once_with_flags("web_headers_list_default_ct", source, &[]);
    let body = raw_response_body(&response);
    let (before, after) = body.trim_start_matches('x').split_once('|').expect("two lists");
    assert!(before.ends_with(r#""X-A: 1"]"#) && !before.contains("Content-type"), "{body:?}");
    assert!(after.ends_with(r#""X-A: 1","Content-type: text\/html; charset=UTF-8"]"#), "{body:?}");

    let own = "<?php\nheader('Content-Type: text/plain');\necho 'x';\necho json_encode(headers_list());";
    let response = serve_once_with_flags("web_headers_list_own_ct", own, &[]);
    let body = raw_response_body(&response);
    // php rewrites the script's own header (`Content-type: text/plain;charset=UTF-8`) and adds no second one.
    assert!(body.contains(r"text\/plain") && !body.contains(r"text\/html"), "{body:?}");
}

/// `output_buffering` is a real directive: 0 (php's default) freezes the head at the first byte,
/// `--ini output_buffering=4096` keeps it editable until 4096 bytes were produced, exactly as
/// `php -d output_buffering=4096 -S` does, and `ini_get()` reports the configured value.
#[test]
fn web_output_buffering_directive_controls_when_the_head_freezes() {
    let source = "<?php\necho 'a';\nheader('X-A: 1');\necho str_repeat('x', 5000);\nheader('X-B: 2');\necho '|', ini_get('output_buffering'), '|', ob_get_level();";
    let off = serve_once_with_flags("web_output_buffering_off", source, &[]);
    assert!(!off.to_ascii_lowercase().contains("x-a:"), "head frozen at the first byte: {off:?}");
    assert_eq!(head_warnings(&off).len(), 2, "{off:?}");
    assert!(raw_response_body(&off).ends_with("|0|0"), "{off:?}");

    let on = serve_once_with_flags("web_output_buffering_4096", source, &["--ini", "output_buffering=4096"]);
    assert!(on.to_ascii_lowercase().contains("x-a: 1"), "head editable below the chunk size: {on:?}");
    assert!(!on.to_ascii_lowercase().contains("x-b:"), "{on:?}");
    assert_eq!(head_warnings(&on).len(), 1, "only the header after the flush is refused: {on:?}");
    assert!(
        raw_response_body(&on).contains(".php:4)"),
        "output started where the buffer overflowed (line 4): {on:?}"
    );
    assert!(raw_response_body(&on).ends_with("|4096|1"), "{on:?}");
}

/// `exit()` ends the request, not the worker or handler process, in every isolation mode: the
/// output before it is sent with a 200 and the next request is served, as `php -S` answers
/// `echo "a;"; exit(1); echo "b";` with 200 `a;`.
#[test]
fn web_exit_ends_the_request_in_every_isolation_mode() {
    let src = "<?php echo \"a;\"; if (($_SERVER['REQUEST_URI'] ?? '') === '/exit') { exit(1); } echo \"b\";";
    for mode in ["worker", "pool", "request"] {
        let dir = make_test_dir(&format!("web_exit_request_{mode}"));
        let bin = match mode {
            "worker" => compile_web(&dir, src, "app"),
            _ => compile_isolated_web(&dir, src, "app", mode),
        };
        let addr = format!("127.0.0.1:{}", free_port());
        let mut child = spawn_server(&bin, &addr, "1");
        let exited = http_request(&addr, "GET", "/exit", &[], "");
        let next = http_request(&addr, "GET", "/", &[], "");
        let _ = child.kill();
        let _ = child.wait();
        assert!(exited.starts_with("HTTP/1.1 200"), "{mode}: {exited:?}");
        assert_eq!(raw_response_body(&exited), "a;", "{mode}");
        assert_eq!(raw_response_body(&next), "a;b", "{mode}");
    }
}

/// php fills `$_POST` only for a POST request, and `request_parse_body()` (php 8.4) parses the
/// body of PUT / PATCH / DELETE instead: urlencoded and multipart bodies parse, any other (or
/// no) content type throws `RequestParseBodyException`. symfony/http-foundation's
/// `Request::createFromGlobals()` calls it for every non-POST body method.
/// Expected output verified against php 8.5 (`php -S`).
#[test]
fn web_request_parse_body_for_put_patch_delete() {
    let dir = make_test_dir("web_request_parse_body");
    let src = "<?php try { [$p, $f] = request_parse_body(); \
        $files = []; \
        foreach ($f as $k => $x) { $files[$k] = [$x['name'], $x['full_path'], $x['type'], $x['size']]; } \
        echo json_encode([$p, $files, $_POST]); } \
        catch (RequestParseBodyException $e) { echo get_class($e), ': ', $e->getMessage(); }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let urlenc = [("Content-Type", "application/x-www-form-urlencoded")];
    let put = http_request(&addr, "PUT", "/", &urlenc, "a=1&b%5B%5D=2");
    let patch = http_request(&addr, "PATCH", "/", &[("Content-Type", "APPLICATION/X-WWW-FORM-URLENCODED; charset=utf-8")], "a=1");
    let delete = http_request(&addr, "DELETE", "/", &[], "");
    let json = http_request(&addr, "PUT", "/", &[("Content-Type", "application/json")], "{}");
    let multipart_body = "--B\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nv\r\n\
        --B\r\nContent-Disposition: form-data; name=\"f\"; filename=\"n.txt\"\r\n\
        Content-Type: text/plain\r\n\r\nfile body\r\n--B--\r\n";
    let multipart = http_request(&addr, "PUT", "/", &[("Content-Type", "multipart/form-data; boundary=B")], multipart_body);
    let _ = child.kill();
    let _ = child.wait();
    assert!(put.ends_with(r#"[{"a":"1","b":["2"]},[],[]]"#), "put: {:?}", put);
    assert!(patch.ends_with(r#"[{"a":"1"},[],[]]"#), "patch: {:?}", patch);
    assert!(delete.ends_with("RequestParseBodyException: Request does not provide a content type"), "delete: {:?}", delete);
    assert!(json.ends_with(r#"RequestParseBodyException: Content-Type "application/json" is not supported"#), "json: {:?}", json);
    assert!(multipart.ends_with(r#"[{"a":"v"},{"f":["n.txt","n.txt","text\/plain",9]},[]]"#), "multipart: {:?}", multipart);
}

/// A top-level `return` in a namespaced program still ends the request the way php does: the
/// `register_shutdown_function()` callbacks run and print into the response. The namespaced
/// wrap appended the request end after the runs, so a `return` left the handler before it; the
/// same script without its `namespace` line always printed `hibye`. Body from php 8.5 `php -S`.
#[test]
fn web_namespaced_top_level_return_still_runs_the_request_end() {
    let dir = make_test_dir("web_ns_return");
    let src = "<?php namespace App; \
        \\register_shutdown_function(function () { echo 'bye'; }); \
        echo 'hi'; \
        if (($_GET['r'] ?? '') === '1') { return; } \
        echo ';tail';";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let returned = http_request(&addr, "GET", "/?r=1", &[], "");
    let plain = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&returned), "hibye", "a top-level return skipped the request end");
    assert_eq!(raw_response_body(&plain), "hi;tailbye");
}

/// Pins that a `--web` build still destructs an object whose method was reached through the
/// eval bridge, in PHP's order.
///
/// THE BUG THIS PINS. A `--web` build declares an eval context in any function that calls a
/// method on a receiver needing the Mixed fallback (`promote_eval_bridge_method_argument_locals`),
/// and `has_eval_context()` then routes that function's `$this->prop` reads through
/// `__elephc_eval_property_get`. That bridge boxes the statically typed receiver into
/// `EVAL_TEMP_CELL_OFFSET` and owes the box a `__rt_decref_mixed` after the call — but
/// `pop_eval_context_class_scope()` parked the bridge status in that same slot, overwriting the
/// box's only pointer. The pending release then decref'd the status integer (always 0 on the
/// path that reaches it, so never a crash), and the receiver kept a reference forever:
///
/// ```text
/// php -n / plain build : d(a)|d(b)|d(c)|a,b,c
/// --web build (before) : |d(b)||b
/// ```
///
/// Only `b` survives: `a` and `c` are the two whose `set()` routed through `class()`, the method
/// that reads `$this->definition` through the bridge. This is the shape that left Symfony's
/// `secrets.local_vault` unregistered — `ServiceConfigurator::__destruct()` is what calls
/// `setDefinition()`, and it never ran.
///
/// WHY A `--web` TEST. The identical program is correct in a plain CLI build, because nothing
/// there declares the eval context that turns a direct property read into a bridged one. Every
/// CLI-only destructor test stayed green through this bug.
///
/// Reference value captured from `php -n` (PHP 8.5).
#[test]
fn web_bridged_property_read_still_destructs_its_receiver() {
    let src = r#"<?php
class Registry {
    public array $ids = [];
    public function add(?string $id): void { $this->ids[] = $id; echo 'd(' . $id . ')'; }
}
class Definition {
    public ?string $class = null;
    public function setClass(?string $c): static { $this->class = $c; return $this; }
}
class Node {
    private Registry $registry;
    private ?Definition $definition = null;
    private ?string $id = null;
    public function __construct(Registry $registry, Definition $definition, ?string $id) {
        $this->registry = $registry;
        $this->definition = $definition;
        $this->id = $id;
    }
    public function __destruct() { $this->registry->add($this->id); }
    public function class(?string $c): static { $this->definition->setClass($c); return $this; }
}
class Builder {
    private Registry $registry;
    public function __construct(Registry $registry) { $this->registry = $registry; }
    public function set(?string $id, ?string $class = null): Node {
        $node = new Node($this->registry, new Definition(), $id);
        return null !== $class ? $node->class($class) : $node;
    }
}
$registry = new Registry();
$builder = new Builder($registry);
$builder->set('a', 'A');
echo '|';
$builder->set('b');
echo '|';
$builder->set('c', 'C');
echo '|';
echo implode(',', $registry->ids);
"#;
    let dir = make_test_dir("web_bridged_prop_destruct");
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    let expected = "d(a)|d(b)|d(c)|a,b,c";
    assert!(
        first.ends_with(expected),
        "a bridged property read stranded its receiver's reference, so the destructor never ran; \
         expected a body ending {expected:?}, got {first:?}"
    );
    // A leak that only shows on a later request would still starve a long-running worker.
    assert!(
        second.ends_with(expected),
        "second request diverged from the first; expected a body ending {expected:?}, got {second:?}"
    );
}

/// Verifies `$_GET` and `$_POST` follow php's request-variable grammar, the one `parse_str()`
/// shares: `a[]=1&a[]=2` nests into an array, `+` is a space, and a key's dot or space becomes an
/// underscore. The hand-rolled split kept `c[]` as a literal key, so every array-shaped parameter
/// reached the application as a different request than `php -S` served.
#[test]
fn web_superglobals_nest_bracketed_keys_like_php() {
    let dir = make_test_dir("web_sg_nested");
    let src = "<?php echo json_encode(['get' => $_GET, 'post' => $_POST]);";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(
        &addr,
        "POST",
        "/?q[]=1&q[]=2&x+y=a+b&n[k][]=v",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        "a=1&c[]=x&c[]=y&d.e=f",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with(
            r#"{"get":{"q":["1","2"],"x_y":"a b","n":{"k":["v"]}},"post":{"a":"1","c":["x","y"],"d_e":"f"}}"#
        ),
        "body: {:?}",
        resp
    );
}

/// Verifies a long C-string conversion in one request cannot free a live block of the next.
///
/// `__rt_cstr` keeps the buffer of its last conversion longer than 4 KiB in a static slot so the
/// next long conversion can free it. A `--web` request ends by wiping the heap arena, which left
/// that slot pointing at an address the next request reuses: the next request's own long
/// conversion freed whatever block began there. Here request 1 converts a 5000-byte path (the
/// path argument of `file_exists()`) as the first heap allocation of the request; request 2
/// allocates a 5000-byte string at the same arena address, then converts a second long path,
/// whose stale free released that string for the conversion buffer to overwrite. Laravel's
/// `mb_ucfirst()` title-case regex pattern (6 KiB) hit the same stale free as an intermittent
/// "heap debug detected double free" worker crash.
#[test]
fn web_long_cstr_buffer_does_not_outlive_the_request_arena() {
    let dir = make_test_dir("web_cstr_stale_slot");
    let src = r#"<?php
if (($_GET['r'] ?? '1') === '1') {
    $m = file_exists(str_repeat('a', 5000));
    echo 'first:', var_export($m, true);
} else {
    $s = str_repeat('Z', 5000);
    $m = file_exists(str_repeat('b', 5000));
    echo $s[0], $s[4999], var_export($m, true);
}
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/?r=1", &[], "");
    let second = http_request(&addr, "GET", "/?r=2", &[], "");
    let third = http_request(&addr, "GET", "/?r=1", &[], "");
    let fourth = http_request(&addr, "GET", "/?r=2", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("first:false"), "first: {:?}", first);
    assert!(second.ends_with("ZZfalse"), "second: {:?}", second);
    assert!(third.ends_with("first:false"), "third: {:?}", third);
    assert!(fourth.ends_with("ZZfalse"), "fourth: {:?}", fourth);
}

/// A request superglobal passed by reference is written: to a user function (`mixed &$a`,
/// `array &$a`) and to `rsort()`, which a gradual array reaches through the
/// `__elephc_rsort_mixed(mixed &$array)` prelude. The argument used to be a copy of the
/// superglobal's storage, so every write was lost and `rsort($_GET)` left `a,b,c` in place.
/// Body from php 8.5 `php -S`.
#[test]
fn web_superglobal_passed_by_reference_is_written() {
    let dir = make_test_dir("web_superglobal_by_ref");
    let src = r#"<?php
function f(&$a) { $a = ["x" => 9]; }
function g(array &$a) { $a["y"] = 8; }
rsort($_GET); echo implode(",", array_keys($_GET)), "=", implode(",", $_GET), "|";
f($_GET); echo implode(",", array_keys($_GET)), "|";
g($_POST); echo implode(",", array_keys($_POST));
"#;
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/?a=1&b=2&c=3");
    let second = http_get(&addr, "/?a=1&b=2&c=3");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("0,1,2=3,2,1|x|y"), "first response: {first:?}");
    assert!(second.ends_with("0,1,2=3,2,1|x|y"), "second response: {second:?}");
}

/// `print_r()` of an array reaches the response: its structure was written straight to the
/// server's stdout, and the client only ever got the word `Array`.
#[test]
fn web_print_r_of_an_array_reaches_the_response() {
    let dir = make_test_dir("web_print_r_response");
    let bin = compile_web(&dir, "<?php print_r(['a' => 1]);", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&resp), "Array\n(\n    [a] => 1\n)\n", "response: {resp:?}");
}

/// `ob_start()` left open at the end of a request is flushed into the response, as php does.
#[test]
fn web_an_open_output_buffer_reaches_the_response() {
    let dir = make_test_dir("web_open_output_buffer");
    let bin = compile_web(&dir, "<?php ob_start(); echo 'kept';", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&resp), "kept", "response: {resp:?}");
}

/// A generator no root releases -- here one caught in a reference cycle -- is dropped with the
/// heap arena at the request boundary. Its 2 MB fiber stack used to go with it: mapped, never
/// unmapped, one more per request, until the worker hit the kernel's mapping limit. Symfony's
/// Twig pages left eight per request. The boundary now hands every such stack back.
#[test]
fn web_request_boundary_returns_unreleased_generator_stacks() {
    let dir = make_test_dir("web_generator_stacks");
    let src = r#"<?php
class Holder { public $gen; }
function cycle(Holder $h) { yield $h; yield 2; }
$h = new Holder();
$gen = cycle($h);
$gen->current();
$h->gen = $gen;
unset($h, $gen);
echo "ok";
"#;
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let server = spawn_server(&bin, &addr, "1");
    let worker = wait_for_direct_child_count(server.id(), 1)[0];
    for _ in 0..5 {
        assert!(raw_response_body(&http_get(&addr, "/")).contains("ok"));
    }
    let before = process_virtual_kib(worker);
    for _ in 0..100 {
        assert!(raw_response_body(&http_get(&addr, "/")).contains("ok"));
    }
    let grown = process_virtual_kib(worker).saturating_sub(before);
    // One leaked stack per request is 100 * 2 MiB here; allow a tenth of that for noise.
    assert!(grown < 20 * 1024, "the worker's virtual size grew by {grown} KiB over 100 requests");
}

/// Serves one request of a worker-isolation web program and returns the whole response.
fn serve_once_with_flags(name: &str, source: &str, flags: &[&str]) -> String {
    let dir = make_test_dir(name);
    let bin = compile_web_with_flags(&dir, source, "app", flags);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    response
}

/// The head-change diagnostics of a response body, in order, with their locations dropped.
fn head_warnings(response: &str) -> Vec<String> {
    raw_response_body(response)
        .lines()
        .filter_map(|line| line.strip_prefix("Warning: "))
        .map(|line| line.split(" (output started at ").next().unwrap_or(line).to_string())
        .collect()
}

/// Returns a process's virtual size in KiB, as `ps` reports it on macOS and Linux alike.
fn process_virtual_kib(pid: u32) -> u64 {
    let output = Command::new("ps")
        .args(["-o", "vsz=", "-p", &pid.to_string()])
        .output()
        .expect("failed to read the worker's virtual size");
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("unreadable ps vsz output: {output:?}"))
}
