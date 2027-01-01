//! Purpose:
//! End-to-end tests for the end of a `--web` request: what request N leaves behind (destructors
//! still to run, streams still open, a default timezone, an aborted parser) is finished inside
//! request N or reset before request N+1, never seen or printed by request N+1.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - One router program serves every scenario by path, so the file costs one compile, and the
//!   single worker makes each scenario's next request run in the same process.
//! - Every expected body was captured from `php -S` (php 8.5) running the same router. Where
//!   elephc still differs from php (a static property's destructor, the text of a fatal error
//!   at shutdown), the test asserts only the part both agree on and says so.

use super::*;

/// The router: each path is one scenario, checked by the request that follows it.
const REQUEST_END_ROUTER: &str = r#"<?php
class Late { public function __destruct() { echo "[late]"; } }
function cache($put = null) { static $slot = null; if ($put !== null) { $slot = $put; } return $slot; }
class Republish { public function __destruct() { echo "[republish]"; cache(new Late()); } }
class Loud { public function __destruct() { echo "[loud]"; } }
class Holder { public static $v = null; }
class CycleA { public $peer; public function __destruct() { echo "[cycle-a]"; } }
class CycleB { public $peer; public function __destruct() { echo "[cycle-b]"; } }
class CycleThrow { public $peer; public function __destruct() { echo "[cycle-throw]"; throw new Exception("boom"); } }
class Boom { public function __wakeup() { throw new Exception("wakeup"); } }
class SameSlot { public function __destruct() { echo "[same]"; $GLOBALS['s'] = new Late(); } }
function holder($put = null) { static $h = null; if ($put !== null) { $h = $put; } return $h; }
class SameStatic { public function __destruct() { echo "[same-static]"; holder(new Late()); } }
class Capture {
    public function __destruct() {
        ob_start(); echo "x"; $captured = ob_get_clean();
        file_put_contents(__DIR__ . "/captured", $captured . "|" . print_r([1], true));
    }
}
class CycleExit { public $peer; public function __destruct() { echo "[cycle-exit]"; exit(); } }
class ExitDtor { public $peer; public function __destruct() { echo "[exit-a]"; exit(); } }
class CountDtor { public static $n = 0; public $pad; public function __destruct() { self::$n++; } }
class MarkB { public $peer; public function __destruct() { file_put_contents(__DIR__ . "/b-ran", "1"); echo "[mark-b]"; } }
class MarkStatic { public function __destruct() { file_put_contents(__DIR__ . "/static-ran", "1"); } }
class ThrowCloseWrapper {
    public $context;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool { return true; }
    public function stream_write(string $data): int { return strlen($data); }
    public function stream_close(): void { throw new Exception("close"); }
}
class EvalCycleA { public $peer; public function __destruct() { echo "[eval-a]"; } }
class EvalCycleB { public $peer; public function __destruct() { echo "[eval-b]"; } }
class MarkFilter extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($bucket = stream_bucket_make_writeable($in)) { $consumed += $bucket->datalen; stream_bucket_append($out, $bucket); }
        return PSFS_PASS_ON;
    }
    public function onClose(): void { file_put_contents(__DIR__ . "/filter-closed", "1"); }
}
class MarkWrapper {
    public $context;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool { return true; }
    public function stream_write(string $data): int { return strlen($data); }
    public function stream_close(): void { file_put_contents(__DIR__ . "/wrapper-closed", "1"); }
}
switch (parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH)) {
    case '/tz-set': date_default_timezone_set('Asia/Tokyo'); echo date_default_timezone_get(), '|', date('H', 0); break;
    case '/tz-get': echo date_default_timezone_get(), '|', date('H', 0); break;
    case '/republish': $GLOBALS['r'] = new Republish(); echo "republish"; break;
    case '/cache': var_dump(cache()); break;
    case '/prop': Holder::$v = new Loud(); echo "prop"; break;
    case '/plain': echo "plain"; break;
    case '/cycle':
        gc_disable();
        $a = new CycleA(); $b = new CycleB(); $a->peer = $b; $b->peer = $a; unset($a, $b);
        echo "cycle"; break;
    case '/cycle-throw':
        gc_disable();
        $a = new CycleThrow(); $b = new CycleB(); $a->peer = $b; $b->peer = $a; unset($a, $b);
        echo "cycle-throw"; break;
    case '/same-global': $GLOBALS['s'] = new SameSlot(); echo "same"; break;
    case '/same-static': holder(new SameStatic()); echo "same-static"; break;
    case '/capture': Holder::$v = new Capture(); echo "capture"; break;
    case '/capture-check': echo json_encode(@file_get_contents(__DIR__ . "/captured")); break;
    case '/cycle-exit':
        gc_disable();
        $a = new CycleExit(); $b = new CycleB(); $a->peer = $b; $b->peer = $a; unset($a, $b);
        echo "cycle-exit"; break;
    case '/eval-cycle':
        gc_disable();
        eval('class EvalHolder { public static $v; } $ea = new EvalCycleA(); $eb = new EvalCycleB(); $ea->peer = $eb; $eb->peer = $ea; EvalHolder::$v = $ea;');
        echo "eval-cycle"; break;
    case '/local-exit':
        gc_disable();
        $c = new MarkB(); $d = new MarkB(); $c->peer = $d; $d->peer = $c; unset($c, $d);
        $x = new ExitDtor();
        echo "local-exit"; break;
    case '/cycle-exit-side':
        @unlink(__DIR__ . "/b-ran");
        gc_disable();
        $a = new CycleExit(); $x = new CycleExit(); $a->peer = $x; $x->peer = $a; unset($a, $x);
        $c = new MarkB(); $d = new MarkB(); $c->peer = $d; $d->peer = $c; unset($c, $d);
        Holder::$v = new MarkStatic();
        echo "cycle-exit-side"; break;
    case '/zlib-global-exit':
        $GLOBALS['z'] = fopen(__DIR__ . "/global.z", "w");
        stream_filter_append($GLOBALS['z'], "zlib.deflate", STREAM_FILTER_WRITE);
        fwrite($GLOBALS['z'], str_repeat("hello ", 100));
        $x = new ExitDtor();
        echo "zlib-global-exit"; break;
    case '/zlib-global-check': echo gzinflate(file_get_contents(__DIR__ . "/global.z")) === str_repeat("hello ", 100) ? "inflated" : "truncated"; break;
    case '/eval-exit':
        @unlink(__DIR__ . "/b-ran");
        gc_disable();
        ob_start(); echo 'x';
        eval('class EvalExit { public function __destruct() { echo "[eval-exit]"; exit(); } } class EvalExitHolder { public static $v; } EvalExitHolder::$v = new EvalExit();');
        $c = new MarkB(); $d = new MarkB(); $c->peer = $d; $d->peer = $c; unset($c, $d);
        break;
    case '/eval-in-request':
        eval('class EvalInRequest { public function __destruct() { echo "[in-request]"; exit(); } }');
        $e = new EvalInRequest(); unset($e);
        echo "not reached"; break;
    case '/eval-unset-exit':
        eval('class EvalUnsetExit { function __destruct() { echo "[unset-exit]"; exit(); } } $o = new EvalUnsetExit; unset($o); echo "after";');
        echo "not reached"; break;
    case '/eval-nested-exit':
        eval('class EvalNestedExit { function __destruct() { echo "[nested-exit]"; exit(); } } function eval_nest() { $o = new EvalNestedExit; unset($o); echo "after-unset"; } eval_nest(); echo "after-call";');
        echo "not reached"; break;
    case '/eval-finally-exit':
        eval('try { $o = new class { function __destruct() { echo "[finally-exit]"; exit(); } }; unset($o); echo "after"; } catch (Throwable $e) { echo "caught"; } finally { echo "[finally]"; }');
        echo "not reached"; break;
    case '/eval-use': eval('echo "use", 1 + 1;'); break;
    case '/eval-held-exit':
        @unlink(__DIR__ . "/held-ran");
        ob_start(); echo 'x';
        eval('class EvalHeldMark { function __destruct() { echo "[held]"; file_put_contents(__DIR__ . "/held-ran", "1"); } } class EvalHeldExit { public static $v; public $held; function __destruct() { echo "[held-exit]"; exit(); } } EvalHeldExit::$v = new EvalHeldExit; EvalHeldExit::$v->held = new EvalHeldMark;');
        break;
    case '/held-check': echo file_exists(__DIR__ . "/held-ran") ? "held-ran" : "held-skipped"; break;
    case '/eval-anon-exit':
        ob_start(); echo 'x';
        eval('$o = new class { public static $v; public $held; function __destruct() { echo "[anon-exit]"; exit(); } }; $h = new class { public $pad; function __destruct() { echo "[anon-held]"; } }; $h->pad = str_repeat("p", 100000); $o->held = $h; $o::$v = $o; unset($h, $o);');
        break;
    case '/compiled-objects':
        for ($i = 0; $i < 300; $i++) { $o = new CountDtor(); $o->pad = str_repeat("c", $i % 7); }
        unset($o);
        echo CountDtor::$n; break;
    case '/pid': echo getmypid(); break;
    case '/b-check':
        echo file_exists(__DIR__ . "/b-ran") ? "b-ran" : "b-skipped";
        echo file_exists(__DIR__ . "/static-ran") ? ",static-ran" : ",static-skipped"; break;
    case '/gc-exit-keep':
        $keep = new CycleA(); $kb = new CycleB(); $keep->peer = $kb; $kb->peer = $keep; unset($kb);
        $a = new ExitDtor(); $b = new CycleB(); $a->peer = $b; $b->peer = $a; unset($a, $b);
        gc_collect_cycles();
        echo "not reached"; break;
    case '/throw-close':
        stream_wrapper_register("throwclose", "ThrowCloseWrapper");
        Holder::$v = fopen("throwclose://x", "w");
        echo "throw-close"; break;
    case '/unser-abort': unserialize('a:2:{i:0;a:1:{i:0;s:3:"abc";}i:1;O:4:"Boom":0:{}}'); break;
    case '/unser': echo json_encode(unserialize('a:1:{i:0;O:8:"stdClass":1:{s:1:"a";a:1:{i:0;i:1;}}}')); break;
    case '/zlib':
        $f = fopen(__DIR__ . "/data.z", "w");
        stream_filter_append($f, "zlib.deflate", STREAM_FILTER_WRITE);
        fwrite($f, str_repeat("hello ", 100));
        echo "zlib"; break;
    case '/zlib-check': echo gzinflate(file_get_contents(__DIR__ . "/data.z")) === str_repeat("hello ", 100) ? "inflated" : "truncated"; break;
    case '/user-streams':
        stream_filter_register("markfilter", "MarkFilter");
        $f = fopen(__DIR__ . "/data.txt", "w");
        stream_filter_append($f, "markfilter", STREAM_FILTER_WRITE);
        fwrite($f, "x");
        stream_wrapper_register("mark", "MarkWrapper");
        $w = fopen("mark://x", "w");
        fwrite($w, "y");
        echo "user-streams"; break;
    case '/user-check':
        echo file_exists(__DIR__ . "/filter-closed") ? "filter-closed" : "filter-open", ";";
        echo file_exists(__DIR__ . "/wrapper-closed") ? "wrapper-closed" : "wrapper-open"; break;
}
"#;

/// Serves the router on one worker and returns the body of each request, in order.
fn serve_router(prefix: &str, paths: &[&str]) -> Vec<String> {
    let dir = make_test_dir(prefix);
    let bin = compile_web(&dir, REQUEST_END_ROUTER, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let bodies = paths
        .iter()
        .map(|path| raw_response_body(&http_get(&addr, path)).to_string())
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    bodies
}

/// Request-end state, checked in one worker: the default timezone a request set reverts (php
/// frees it at RSHUTDOWN); a destructor that republishes an object into a static local the
/// release pass had emptied has that object destructed in the same response (`[late]`), and
/// the next request sees the static unset; a static property's destructor output never reaches
/// the next response (php prints `prop[loud]`: the property is still released at the next
/// reset, where the output is dropped); objects only a cycle keeps alive are destructed into
/// their own response even with `gc_disable()`, and a throwing one leaves the worker serving;
/// an `unserialize()` aborted by a throwing `__wakeup` does not disturb the next one.
#[test]
fn web_request_end_state_is_finished_or_reset_before_the_next_request() {
    let paths = [
        "/tz-set", "/tz-get", "/republish", "/cache", "/prop", "/plain", "/cycle", "/plain",
        "/cycle-throw", "/plain", "/unser-abort", "/unser",
    ];
    let bodies = serve_router("web_request_end_state", &paths);
    let body = |path: &str| -> &str {
        let index = paths.iter().position(|p| *p == path).unwrap();
        bodies[index].as_str()
    };
    assert_eq!(bodies[0], "Asia/Tokyo|09", "{bodies:?}");
    assert_eq!(bodies[1], "UTC|00", "the default timezone is request state: {bodies:?}");
    assert_eq!(body("/republish"), "republish[republish][late]", "{bodies:?}");
    assert_eq!(body("/cache"), "NULL\n", "{bodies:?}");
    assert!(body("/prop").starts_with("prop"), "{bodies:?}");
    assert_eq!(bodies[5], "plain", "a reset-time destructor printed into the next response: {bodies:?}");
    assert_eq!(bodies[6], "cycle[cycle-a][cycle-b]", "{bodies:?}");
    assert_eq!(bodies[7], "plain", "{bodies:?}");
    // php then prints `Fatal error: Uncaught Exception: boom` and runs no other destructor;
    // elephc drops a request-end destructor throw, as it does for a local's or a global's.
    assert!(bodies[8].starts_with("cycle-throw[cycle-throw]"), "{bodies:?}");
    assert_eq!(bodies[9], "plain", "the worker must keep serving after a throwing cycle destructor: {bodies:?}");
    assert_eq!(body("/unser"), r#"[{"a":[1]}]"#, "{bodies:?}");
}

/// Request-end destruction details, each checked against `php -S` on one worker: a destructor
/// that assigns a new object to the same global or static it is released from has that object
/// destructed in the same response (the slot is emptied before its old owner dies, so the next
/// release pass sees the new owner instead of wiping it); a destructor the reset runs still
/// captures output with `ob_get_clean()` and `print_r(..., true)` (only the terminal write is
/// dropped); a cycle destructor that calls `exit()` ends the collection and the worker keeps
/// collecting later requests' cycles; and a cycle that only the eval context's cleanup frees is
/// destructed into its own response (the collection runs after that cleanup).
#[test]
fn web_request_end_destruction_finishes_republished_captured_and_eval_owners() {
    let paths = [
        "/same-global", "/plain", "/same-static", "/plain", "/capture", "/capture-check",
        "/cycle-exit", "/plain", "/cycle", "/eval-cycle", "/plain",
    ];
    let bodies = serve_router("web_request_end_destruction", &paths);
    let expected = [
        "same[same][late]", "plain", "same-static[same-static][late]", "plain", "capture",
        r#""x|Array\n(\n    [0] => 1\n)\n""#, "cycle-exit[cycle-exit]", "plain",
        "cycle[cycle-a][cycle-b]", "eval-cycle[eval-a][eval-b]", "plain",
    ];
    assert_eq!(bodies, expected, "{bodies:?}");
}

/// What an `exit()` leaves at the request end, checked on one worker. A local's destructor that
/// exits, or a cycle destructor that exits during the request-end collection, ends destruction
/// for the rest of the request, as php marks every object destructed: another cycle's
/// destructor and a static property's never run, neither at the request end nor in the next
/// reset (php gives `b-skipped,static-skipped` after both). The cycle case proves the exit is
/// answered where it lands, inside the protected collection. An `exit()` from a destructor inside `gc_collect_cycles()` in the
/// body leaves the collector usable, so the request end still destructs a cycle a local held
/// (php prints `[cycle-b][exit-a][cycle-a][cycle-b]`: it also runs the exiting cycle's other
/// destructor first, which elephc's collector order does not, so only the tail is compared).
/// A static property holding a user-wrapper stream whose `stream_close()` throws is released by
/// the next reset with a bare close, so the worker keeps serving.
#[test]
fn web_request_end_after_exit_stops_destruction_and_keeps_the_worker() {
    let paths = [
        "/local-exit", "/b-check", "/cycle-exit-side", "/b-check", "/gc-exit-keep", "/plain",
        "/throw-close", "/plain", "/plain",
    ];
    let bodies = serve_router("web_request_end_exit", &paths);
    assert_eq!(bodies[0], "local-exit[exit-a]", "{bodies:?}");
    assert_eq!(bodies[1], "b-skipped,static-skipped", "a destructor ran after an exit() ended destruction: {bodies:?}");
    assert_eq!(bodies[2], "cycle-exit-side[cycle-exit]", "{bodies:?}");
    assert_eq!(bodies[3], "b-skipped,static-skipped", "a destructor ran after a cycle destructor's exit(): {bodies:?}");
    assert!(bodies[4].ends_with("[exit-a][cycle-a][cycle-b]"), "{bodies:?}");
    assert_eq!(bodies[5], "plain", "{bodies:?}");
    assert_eq!(bodies[6], "throw-close", "{bodies:?}");
    assert_eq!(&bodies[7..], ["plain", "plain"], "the worker must survive a throwing stream_close(): {bodies:?}");
}

/// A request-end destructor's exit() still lets the request end release the globals: a zlib
/// write stream `$GLOBALS` holds gets its final block, as php writes it at shutdown (the next
/// request inflates the file). An eval-declared destructor's exit(), run while the eval contexts
/// are freed, keeps the buffered output and stops destruction before the request-end collection
/// (the `gc_disable()`d cycle's destructor never writes its file); one raised in the body ends
/// the request instead of the worker. Bodies are those of `php -S`.
#[test]
fn web_request_end_exit_releases_globals_and_stops_eval_destruction() {
    let paths = [
        "/zlib-global-exit", "/zlib-global-check", "/eval-exit", "/b-check", "/eval-in-request",
        "/plain",
    ];
    let bodies = serve_router("web_request_end_exit_eval", &paths);
    assert_eq!(bodies[0], "zlib-global-exit[exit-a]", "{bodies:?}");
    assert_eq!(bodies[1], "inflated", "a global's stream lost its final block after an exit(): {bodies:?}");
    assert_eq!(bodies[2], "x[eval-exit]", "{bodies:?}");
    assert_eq!(bodies[3], "b-skipped,static-skipped", "a destructor ran after an eval destructor's exit(): {bodies:?}");
    assert_eq!(bodies[4], "[in-request]", "{bodies:?}");
    assert_eq!(bodies[5], "plain", "{bodies:?}");
}

/// Returns the resident set size of `pid` in KiB, as `ps` reports it.
fn resident_kib(pid: u32) -> u64 {
    let output = std::process::Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().parse().unwrap_or(0)
}

/// An eval destructor's exit() raised below interpreter frames (eval code's own `unset()`, an
/// eval function's local) unwinds the interpreter like its own `exit` instead of jumping over
/// its Rust frames (no eval `catch` or `finally` sees it, as in php), and the next requests that
/// use eval are served. One raised while the eval
/// context is freed at the request end skips the destructor of what the exiting object held,
/// as php does, and a request repeating it keeps the worker's memory flat (every eval context
/// is still freed): no stale eval registration routes the next request's objects, allocated at
/// the same arena addresses, to a dead context's destructor. Bodies are those of `php -S`; anonymous classes keep the repeated request
/// free of class redeclarations.
#[test]
fn web_eval_destructor_exit_unwinds_the_interpreter_and_frees_every_context() {
    let dir = make_test_dir("web_request_end_eval_exit");
    let bin = compile_web(&dir, REQUEST_END_ROUTER, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let body = |path: &str| raw_response_body(&http_get(&addr, path)).to_string();
    let expected = [
        ("/eval-unset-exit", "[unset-exit]"), ("/eval-use", "use2"),
        ("/eval-nested-exit", "[nested-exit]"), ("/eval-use", "use2"),
        ("/eval-finally-exit", "[finally-exit]"), ("/eval-use", "use2"),
        ("/eval-held-exit", "x[held-exit]"), ("/held-check", "held-skipped"),
        ("/compiled-objects", "300"), ("/eval-anon-exit", "x[anon-exit]"),
        ("/compiled-objects", "300"), ("/eval-use", "use2"),
    ];
    for (path, want) in expected {
        assert_eq!(body(path), want, "{path}");
    }
    let pid: u32 = body("/pid").trim().parse().expect("the worker pid");
    for _ in 0..30 {
        assert_eq!(body("/eval-anon-exit"), "x[anon-exit]");
    }
    let warm = resident_kib(pid);
    for _ in 0..200 {
        assert_eq!(body("/eval-anon-exit"), "x[anon-exit]");
    }
    let end = resident_kib(pid);
    assert_eq!(body("/pid").trim(), pid.to_string(), "the worker changed");
    assert_eq!(body("/eval-use"), "use2");
    let _ = child.kill();
    let _ = child.wait();
    assert!(end < warm + 4096, "memory grew from {warm} KiB to {end} KiB over 200 eval exits");
}

/// A stream that only a reference cycle keeps alive, in a program that declares no class, is
/// still closed at the request end the way `fclose()` closes it: the zlib final block reaches
/// the file before the next request reads it (php gives `inflated`).
#[test]
fn web_request_end_closes_a_stream_only_a_cycle_holds_without_classes() {
    let source = r#"<?php
switch (parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH)) {
    case '/zlib-cycle':
        gc_disable();
        $o = new stdClass();
        $o->self = $o;
        $o->f = fopen(__DIR__ . "/cycle.z", "w");
        stream_filter_append($o->f, "zlib.deflate", STREAM_FILTER_WRITE);
        fwrite($o->f, str_repeat("hello ", 100));
        unset($o);
        echo "zlib-cycle"; break;
    case '/zlib-check':
        echo gzinflate(file_get_contents(__DIR__ . "/cycle.z")) === str_repeat("hello ", 100) ? "inflated" : "truncated";
        break;
}
"#;
    let dir = make_test_dir("web_request_end_cycle_stream");
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let bodies: Vec<String> = ["/zlib-cycle", "/zlib-check"]
        .iter()
        .map(|path| raw_response_body(&http_get(&addr, path)).to_string())
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(bodies, ["zlib-cycle", "inflated"], "{bodies:?}");
}

/// An application worker keeps its heap across requests, so an `unserialize()` that a request
/// abandons without unwinding (an `exit()` in a nested `__wakeup`) must not leak the parser
/// snapshots and allow-list it left linked: the next top-level `unserialize()` releases them,
/// and the memory reported after each abort stays flat.
#[test]
fn web_application_unserialize_abandoned_by_exit_does_not_leak() {
    let source = r#"<?php
use Elephc\Web\Request;
use Elephc\Web\WorkerApplication;
class Inner { public function __wakeup() { exit(); } }
class Outer { public $p; public function __wakeup() { unserialize('a:1:{i:0;O:5:"Inner":0:{}}', ['allowed_classes' => ['Inner']]); } }
final class App implements WorkerApplication {
    public function handle(Request $request): void {
        if ($request->path === '/abort') {
            unserialize('a:2:{i:0;a:1:{i:0;s:3:"abc";}i:1;O:5:"Outer":1:{s:1:"p";a:1:{i:0;i:7;}}}');
            echo "not reached";
            return;
        }
        echo memory_get_usage(), "|", json_encode(unserialize('a:1:{i:0;O:8:"stdClass":1:{s:1:"a";a:1:{i:0;i:1;}}}'));
    }
    public function shutdown(): void {}
}
Elephc\Web\Worker::register(new App());
"#;
    let dir = make_test_dir("web_application_unserialize_abort");
    let bin = compile_web_with_flags(
        &dir, source, "app", &["--web-isolation=worker", "--web-lifecycle=application"],
    );
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let paths = ["/m", "/abort", "/m", "/abort", "/m", "/abort", "/m"];
    let bodies: Vec<String> = paths
        .iter()
        .map(|path| raw_response_body(&http_get(&addr, path)).to_string())
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    for abort in [1, 3, 5] {
        assert_eq!(bodies[abort], "", "{bodies:?}");
    }
    let after: Vec<&str> = [2, 4, 6].iter().map(|index| bodies[*index].as_str()).collect();
    for body in &after {
        assert!(body.ends_with(r#"|[{"a":[1]}]"#), "{bodies:?}");
    }
    assert!(after.windows(2).all(|pair| pair[0] == pair[1]), "memory grew after each abandoned parse: {bodies:?}");
}

/// A stream the request leaves open is closed at the request end the way `fclose()` closes it
/// (php closes every resource at shutdown): a zlib write filter's final block reaches the file,
/// and a user filter's `onClose()` and a user wrapper's `stream_close()` both run.
#[test]
fn web_request_end_closes_open_streams_like_fclose() {
    let bodies = serve_router(
        "web_request_end_streams",
        &["/zlib", "/zlib-check", "/user-streams", "/user-check"],
    );
    assert_eq!(bodies, ["zlib", "inflated", "user-streams", "filter-closed;wrapper-closed"], "{bodies:?}");
}
