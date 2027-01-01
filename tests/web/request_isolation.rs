//! Purpose:
//! Checks that nothing a `--web` request leaves behind reaches the next request of its worker.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - Each server has one worker, so consecutive requests share a process.
//! - The expected bodies come from `php -S`.

use super::*;

/// Verifies each request starts from php's default timezone, as `php -S` does.
///
/// Two request-boundary leaks met here. The environment restore removed the `TZ=UTC` the runtime
/// had applied for the first request, so later requests parsed local wall-clock strings in the
/// machine's own zone while still reporting UTC (symfony/demo's post dates showed an hour early
/// after the first page). And a request's `date_default_timezone_set()` carried into the next one.
/// The timestamps below are zone-dependent, so both leaks change the response.
#[test]
fn web_default_timezone_is_request_scoped() {
    let dir = make_test_dir("web_timezone_request_scope");
    let src = r#"<?php
if (isset($_GET['set'])) {
    date_default_timezone_set($_GET['set']);
}
$d = new DateTimeImmutable('2023-02-12 17:48:59');
echo date_default_timezone_get(), '|', $d->getTimestamp(), '|', date('H:i T', 1676224139);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = ["/", "/", "/?set=Europe/Paris", "/"]
        .iter()
        .map(|path| http_get(&addr, path))
        .collect();
    let _ = child.kill();
    let _ = child.wait();

    let expected = [
        "UTC|1676224139|17:48 UTC",
        "UTC|1676224139|17:48 UTC",
        "Europe/Paris|1676220539|18:48 CET",
        "UTC|1676224139|17:48 UTC",
    ];
    for (index, (response, expected)) in responses.iter().zip(expected).enumerate() {
        assert!(
            response.ends_with(expected),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// Verifies each request starts with its `define()` constants undefined, as php does: a guarded
/// define inside a function and an unconditional top-level define run again on every request
/// without "Constant already defined", and `defined()` answers from this request alone.
#[test]
fn web_define_constants_do_not_survive_the_request() {
    let dir = make_test_dir("web_define_per_request");
    let bin = compile_web(
        &dir,
        r#"<?php
define('WEB_TOP_LEVEL', 'top');
function guard(): string {
    $before = defined('WEB_GUARDED') ? 'y' : 'n';
    if (!defined('WEB_GUARDED')) {
        define('WEB_GUARDED', 7);
    }
    return $before . (defined('WEB_GUARDED') ? 'y' : 'n');
}
echo guard(), guard(), ' ', WEB_TOP_LEVEL, ' ', WEB_GUARDED;
"#,
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let stderr_path = dir.join("server.stderr");
    let stderr = fs::File::create(&stderr_path).expect("create define stderr capture");
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn define server");
    wait_until_ready(&addr);

    let bodies = (0..3)
        .map(|_| raw_response_body(&http_get(&addr, "/")).to_string())
        .collect::<Vec<_>>();
    let pid = child.id();
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    let _ = child.wait();
    let diagnostics = fs::read_to_string(&stderr_path).expect("read define diagnostics");

    for body in &bodies {
        assert_eq!(body, "nyyy top 7", "every request must see fresh constants: {bodies:?}");
    }
    assert!(
        !diagnostics.contains("already defined"),
        "a later request re-ran define() against the previous request's flag: {diagnostics:?}"
    );
}

/// Verifies a top-level `define()` is request state in a `--web` worker: every request defines its
/// own value, the compiled program reads that value, and interpreted code sees it too. The
/// "already defined" guard of `define()` was a BSS flag nothing cleared, so request two kept
/// request one's value and never published it to the eval bridge (Laravel's `defined('LARAVEL_START')`
/// timing line vanished from every response after the first).
#[test]
fn web_define_is_per_request_and_visible_to_eval() {
    let dir = make_test_dir("web_define_per_request");
    let src = "<?php define('REQ_STAMP', $_GET['n']); $code = 'echo REQ_STAMP, defined(\"REQ_STAMP\") ? \"y\" : \"n\";'; eval($code); echo '|', REQ_STAMP;";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/?n=a", &[], "");
    let second = http_request(&addr, "GET", "/?n=b", &[], "");
    let third = http_request(&addr, "GET", "/?n=c", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("ay|a"), "first: {:?}", first);
    assert!(second.ends_with("by|b"), "second: {:?}", second);
    assert!(third.ends_with("cy|c"), "third: {:?}", third);
}

/// Verifies a `putenv()` lasts one request, as php restores the environment at request end.
///
/// The compiled `putenv` also copied its `NAME=value` string into the request heap and gave libc
/// that pointer, which libc keeps: once the next request reused the heap, the environment pointed
/// at someone else's bytes. Laravel's Dotenv `putenv()`s every `.env` entry on every request.
#[test]
fn web_putenv_does_not_outlive_its_request() {
    let dir = make_test_dir("web_putenv_request_scope");
    let src = r#"<?php
echo var_export(getenv('ELEPHC_WEB_PUTENV_PROBE'), true), '|';
putenv('ELEPHC_WEB_PUTENV_PROBE=request-' . str_repeat('x', 40));
$pad = [];
for ($i = 0; $i < 32; $i++) { $pad[] = str_repeat('p', 40 + $i); }
echo getenv('ELEPHC_WEB_PUTENV_PROBE'), '|', count($pad);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..3).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();

    let expected = format!("false|request-{}|32", "x".repeat(40));
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with(&expected),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// Verifies eval-declared state does not cross a worker's request boundary.
///
/// The interpreter keeps its per-request tables in a context, and one context is deliberately
/// leaked for the whole process so that a null-handle bridge call has somewhere to put hash
/// resources. Everything in it is a raw pointer into the PHP arena, and `__rt_web_reset` hands
/// that arena back to pure-bump allocation between requests, so a table that survives the
/// boundary answers request N+1 with storage that now belongs to something else. What that looks
/// like from outside is a static that reads back as a different type, a property that comes back
/// null, and -- when the stale handle is RELEASED -- a live block on the free chain that faults
/// the next allocator walk. The contract is simply that request 2 sees what request 1 saw.
#[test]
fn web_eval_declared_state_does_not_cross_requests() {
    let dir = make_test_dir("web_eval_state_reset");
    // Only a static property and a dynamic one: a COMPILED write to a DECLARED property of an
    // eval-declared class is dropped today (the eval bridge exports a property get and no set),
    // which is a separate defect and would mask what this test is about.
    let src = concat!(
        "<?php ",
        "eval('class Counter { public static $n = 0; }'); ",
        "Counter::$n++; ",
        "$c = new Counter(); ",
        "$c->extra = 'dynamic'; ",
        "echo Counter::$n, ':', $c->extra;",
    );
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..5)
        .map(|_| http_request(&addr, "GET", "/", &[], ""))
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with("1:dynamic"),
            "request {index} saw another request's eval state: {:?}",
            response
        );
    }
}

/// Verifies a defaultless static property survives being assigned again on a later request.
///
/// `__rt_web_reset` releases what the property holds and leaves the pointer in the slot, and the
/// next request's prologue marks the property uninitialized again. A store releases whatever the
/// value word holds before overwriting it, so that leftover pointer used to be freed a second
/// time -- by then the arena had handed the same address to this request's own strings, and the
/// store quietly freed one of them. Symfony's `Container::get` is this exact shape and its
/// worker died with a segmentation fault on the second request.
#[test]
fn web_reset_leaves_no_stale_pointer_behind_an_uninitialized_static_property() {
    let dir = make_test_dir("web_reset_uninit_prop");
    let src = concat!(
        "<?php class Box { private static $make;",
        " public static function make(string $id): string { return \"made:\" . $id; }",
        " public static function get(string $id): string {",
        "  return (self::$make ??= self::make(...))($id); } }",
        " $pad = [];",
        " for ($i = 0; $i < 8; $i++) { $pad[] = \"padding-\" . $i; }",
        " echo Box::get($pad[3]), \"|\", implode(\",\", $pad);",
    );
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let responses = [
        http_get(&addr, "/"),
        http_get(&addr, "/"),
        http_get(&addr, "/"),
    ];
    let _ = child.kill();
    let _ = child.wait();
    let expected =
        "made:padding-3|padding-0,padding-1,padding-2,padding-3,padding-4,padding-5,padding-6,padding-7";
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with(expected),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// Verifies the last diagnostic does not cross a worker's request boundary: PHP frees it at request
/// shutdown, so request 2 starts with `error_get_last() === null`.
#[test]
fn web_last_error_resets_between_requests() {
    let dir = make_test_dir("web_last_error_reset");
    let src = r#"<?php
echo error_get_last() === null ? 'clean' : 'stale', '|';
if (($_GET['first'] ?? '') === '1') {
    trigger_error('first request notice', E_USER_NOTICE);
}
echo error_get_last()['message'] ?? 'none';
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_request(&addr, "GET", "/?first=1", &[], "");
    let r2 = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("first request notice"), "{r1:?}");
    assert!(r2.ends_with("clean|none"), "r2 saw request 1 state: {:?} (r1 {:?})", r2, r1);
}

/// An uncaught Throwable goes to the handler `set_exception_handler()` registered, as `php -S`
/// does: the response stands (200) with what the handler printed. Without a handler it is
/// still the catch-all's 500, and the worker serves the next request either way. Bodies from
/// php 8.5 `php -S`.
#[test]
fn web_uncaught_exception_reaches_the_registered_exception_handler() {
    let dir = make_test_dir("web_exc_handler");
    let src = "<?php \
        if (($_GET['h'] ?? '') === '1') { set_exception_handler(function ($e) { echo 'handled:', $e->getMessage(); }); } \
        echo 'before;'; \
        if (($_GET['t'] ?? '') === '1') { throw new Exception('boom'); } \
        echo 'ok';";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let handled = http_request(&addr, "GET", "/?t=1&h=1", &[], "");
    let bare = http_request(&addr, "GET", "/?t=1", &[], "");
    let after = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(handled.starts_with("HTTP/1.1 200"), "a handled exception keeps the status: {handled:?}");
    assert_eq!(raw_response_body(&handled), "before;handled:boom");
    assert!(bare.starts_with("HTTP/1.1 500"), "no handler: {bare:?}");
    assert_eq!(raw_response_body(&after), "before;ok");
}

/// A namespaced program gets the same catch-all, wrapped run by run where the code stands: the
/// worker survives an uncaught Throwable (it used to `exit`, losing the response), the handler
/// receives it, and the statements after the throw, in a later namespace block too, do not
/// run. Bodies from php 8.5 `php -S`.
#[test]
fn web_namespaced_uncaught_exception_keeps_the_worker_and_ends_the_script() {
    let dir = make_test_dir("web_ns_exc");
    let src = "<?php \
        namespace App { \
            class Boom { public static function go(): void { throw new \\LogicException('boom'); } } \
            if (($_GET['h'] ?? '') === '1') { set_exception_handler(function ($e) { echo 'handled:', get_class($e), ':', $e->getMessage(); }); } \
            echo 'a;'; \
            if (($_GET['t'] ?? '') === '1') { Boom::go(); } \
        } \
        namespace Other { echo 'b'; }";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let plain = http_request(&addr, "GET", "/", &[], "");
    let bare = http_request(&addr, "GET", "/?t=1", &[], "");
    let handled = http_request(&addr, "GET", "/?t=1&h=1", &[], "");
    let after = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&plain), "a;b");
    assert!(bare.starts_with("HTTP/1.1 500"), "no handler: {bare:?}");
    assert_eq!(raw_response_body(&bare), "a;");
    assert!(handled.starts_with("HTTP/1.1 200"), "a handled exception keeps the status: {handled:?}");
    assert_eq!(raw_response_body(&handled), "a;handled:LogicException:boom");
    assert_eq!(raw_response_body(&after), "a;b", "the worker serves the next request");
}

/// Verifies a first-class method callable built by interpreted code is safe on the next request.
///
/// The closure's receiver edge is recorded in a process-wide registry keyed by the closure
/// object's address. The object and its receiver form a cycle, so nothing releases the entry
/// before the arena is wiped. The next request's closure lands at the same address, the stale
/// entry is "replaced", and its children are released -- by then they are that request's live
/// receiver. Laravel's `LoadConfiguration` does this with `$app->environment(...)`; its worker
/// died on the second or third request with heap corruption, "Target class [app] does not
/// exist" or "A facade root has not been set".
#[test]
fn web_interpreted_method_callable_survives_the_next_request() {
    let dir = make_test_dir("web_method_callable_edge");
    fs::write(
        dir.join("boot.php"),
        r#"<?php
final class WebEdgeRepo
{
    public ?Closure $detector = null;

    public function __construct(private array $items) {}

    public function get(string $key, string $default): string
    {
        return $this->items[$key] ?? $default;
    }
}

final class WebEdgeBoot
{
    public function bootstrap(array $items): string
    {
        $config = new WebEdgeRepo($items);
        $config->detector = $config->get(...);
        return ($config->detector)('env', 'production') . ':' . $config->get('name', 'none');
    }
}
"#,
    )
    .expect("write runtime-loaded bootstrap fixture");
    // The source is only known at run time, so the classes are interpreted.
    let src = r#"<?php
$path = __DIR__ . '/' . ($_GET['f'] ?? 'boot') . '.php';
eval(substr(file_get_contents($path), 5));
$out = [];
$class = 'WebEdgeBoot';
for ($i = 0; $i < 4; $i++) {
    $boot = new $class();
    $out[] = $boot->bootstrap(['env' => 'local' . $i, 'name' => 'demo']);
}
echo implode(',', $out);
"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--heap-debug"]);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..4).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();

    let expected = "local0:demo,local1:demo,local2:demo,local3:demo";
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with(expected),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// php compares `session.cookie_samesite` without case: Symfony's `lax` was refused, so every
/// session cookie went out without its `SameSite` attribute.
#[test]
fn web_session_cookie_samesite_takes_php_spellings() {
    let dir = make_test_dir("web_samesite_case");
    let src = "<?php\n\
        var_dump(ini_set('session.cookie_samesite', 'lax') !== false);\n\
        var_dump(ini_set('session.cookie_samesite', 'bogus'));\n\
        session_start();\n\
        echo ini_get('session.cookie_samesite');\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(raw_response_body(&resp).ends_with("lax"), "response: {resp:?}");
}

/// `setcookie()` takes php's options array, spells a removal `deleted`, and never sends a negative
/// `Max-Age`. A session cookie replaces the ones sent before it, as php's does.
#[test]
fn web_cookies_follow_php_rules() {
    let dir = make_test_dir("web_cookie_rules");
    let src = "<?php\n\
        setcookie('a', '', ['path' => '/', 'httponly' => true, 'samesite' => 'lax']);\n\
        setcookie('c', 'v', ['path' => '/x']);\n\
        setcookie('e', 'v', 1, '/q');\n\
        setcookie('PHPSESSID', '', 0, '/');\n\
        session_start();\n\
        $l = array_map(fn ($h) => str_starts_with($h, 'Set-Cookie: PHPSESSID=') ? substr($h, 0, 22) . 'ID' . substr($h, -8) : $h, headers_list());\n\
        echo implode(\"\\n\", array_filter($l, fn ($h) => str_starts_with($h, 'Set-Cookie')));\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        raw_response_body(&resp),
        "Set-Cookie: a=deleted; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0; path=/; HttpOnly; SameSite=lax\n\
         Set-Cookie: c=v; path=/x\n\
         Set-Cookie: e=v; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0; path=/q\n\
         Set-Cookie: PHPSESSID=ID; path=/",
        "response: {resp:?}"
    );
}

/// Verifies object ids restart with each request, as in php: a stale id shows in `var_dump()` and
/// in `spl_object_id()`.
#[test]
fn web_object_ids_restart_with_each_request() {
    let dir = make_test_dir("web_object_ids");
    let source = "<?php $a = new stdClass; $b = new ArrayObject([1]); unset($a); $c = new stdClass; \
        echo spl_object_id($b), spl_object_id($c); $GLOBALS['kept'] = $c;";
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..3).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();
    for response in responses {
        assert_eq!(raw_response_body(&response), "21", "{response:?}");
    }
}

/// The constants of a request and the stream state `ob_gzhandler()` keeps in its statics outlive
/// the globals: the session save reads the first, the last flush of a compressed buffer the second.
#[test]
fn web_request_end_keeps_constants_and_gzip_state_until_output_is_sent() {
    let dir = make_test_dir("web_late_roots");
    let source = r#"<?php
class Saved { public function __serialize(): array { return ["p" => PREFIX]; } public function __unserialize(array $d): void {} }
define('PREFIX', strtoupper('x'));
if (($_GET['gzip'] ?? '') === '1') {
    ob_start('ob_gzhandler');
    echo str_repeat('a', 100);
    ob_flush();
    echo str_repeat('b', 100);
} else {
    session_start();
    echo isset($_SESSION['saved']) ? 'again' : 'first';
    $_SESSION['saved'] = new Saved();
}
"#;
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let cookie = first.lines().find_map(|line| line.strip_prefix("set-cookie: "))
        .and_then(|value| value.split(';').next()).map(str::to_string);
    let again = cookie.as_ref().map(|cookie| {
        http_request(&addr, "GET", "/", &[("Cookie", cookie.as_str())], "")
    });
    let gzip: Vec<Vec<u8>> = (0..2)
        .map(|_| {
            // Raw bytes: the body is compressed, which the text helpers would damage.
            let mut stream = std::net::TcpStream::connect(&addr).expect("connect");
            let request = "GET /?gzip=1 HTTP/1.1\r\nHost: x\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n";
            std::io::Write::write_all(&mut stream, request.as_bytes()).expect("send");
            let mut response = Vec::new();
            std::io::Read::read_to_end(&mut stream, &mut response).expect("receive");
            response
        })
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&first), "first", "{first:?}");
    let again = again.expect("the first response sets the session cookie");
    assert_eq!(raw_response_body(&again), "again", "{again:?}");
    for response in gzip {
        let start = response.windows(4).position(|window| window == b"\r\n\r\n").expect("headers") + 4;
        let mut body = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&response[start..]), &mut body)
            .expect("a complete gzip stream");
        assert_eq!(body, "a".repeat(100) + &"b".repeat(100));
    }
}
