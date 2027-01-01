//! Purpose:
//! Verifies temporary callback owners created by native error and exception handler registration.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Registrations retain callbacks independently; preparation temporaries must not retain them forever.
//! - Handler getters hand out one extra owner per call and never touch the descriptor owner.

use crate::support::*;

/// A throwing PHP warning handler retires its boxed argument array before a same-frame catch.
#[test]
fn test_core_error_handler_throw_releases_argument_array() {
    let out = compile_and_run_with_heap_debug(r#"<?php
set_error_handler(function(int $level, string $message, string $file, int $line): bool {
    throw new RuntimeException($message);
});
for ($i = 0; $i < 3; $i++) {
    try { trigger_error("warning " . $i, E_USER_WARNING); }
    catch (RuntimeException $error) { echo $error->getMessage(), "|"; }
}
restore_error_handler();
unset($error);
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "warning 0|warning 1|warning 2|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Throwing captured destructors do not skip previous-handler restoration or leave detached owners.
#[test]
fn test_core_handler_restore_finishes_cleanup_before_propagating_destructor_throw() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowingHandlerOwner {
    public function __destruct() { echo "drop|"; throw new Exception("release"); }
}
set_error_handler(function(int $level, string $message): bool { echo "previous|"; return true; });
$owner = new ThrowingHandlerOwner();
set_error_handler(function(int $level, string $message) use ($owner): bool { return true; });
unset($owner);
try { restore_error_handler(); } catch (Exception $error) { echo $error->getMessage(), "|"; }
trigger_error("after", E_USER_WARNING);
restore_error_handler();
set_exception_handler(function(Throwable $error): void { echo "exception|"; });
$owner = new ThrowingHandlerOwner();
set_exception_handler(function(Throwable $error) use ($owner): void {});
unset($owner);
try { restore_exception_handler(); } catch (Exception $error) { echo $error->getMessage(), "|"; }
$previous = set_exception_handler(null);
$previous(new Exception("after"));
restore_exception_handler();
restore_exception_handler();
unset($previous, $error);
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "drop|release|previous|drop|release|exception|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Restoring a temporary error handler destroys its captured owner after the registration releases it.
#[test]
fn test_core_error_handler_registration_releases_internal_temporaries() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class HandlerCaptureOwner {
    public function __destruct() { echo "drop|"; }
}
for ($i = 0; $i < 3; $i++) {
    $owner = new HandlerCaptureOwner();
    set_error_handler(function(int $level, string $message) use ($owner): bool { echo "handled|"; return true; });
    unset($owner);
    trigger_error("message", E_USER_WARNING);
    restore_error_handler();
}
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "handled|drop|handled|drop|handled|drop|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Exception handler preparation does not consume boxed callbacks or leak its normalized descriptor.
#[test]
fn test_core_exception_handler_registration_preserves_boxed_callback_owner() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ExceptionHandlerOwner {
    public function __destruct() { echo "drop|"; }
}
function installExceptionCallback(mixed $callback): void {
    set_exception_handler($callback);
    restore_exception_handler();
}
$owner = new ExceptionHandlerOwner();
$callback = function(Throwable $error) use ($owner): void { echo "called|"; };
unset($owner);
installExceptionCallback($callback);
$callback(new Exception("after"));
unset($callback);
set_exception_handler(function(Throwable $error): void {});
restore_exception_handler();
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "called|drop|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Getter results are independent owners: they keep a captured object alive past restoration
/// and release it exactly once, while the registration's own descriptor stays untouched.
#[test]
fn test_core_handler_getters_return_independent_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class GetterCaptureOwner {
    public function __destruct() { echo "drop|"; }
}
echo is_null(get_error_handler()) && is_null(get_exception_handler()) ? "null|" : "bad|";
$owner = new GetterCaptureOwner();
set_error_handler(function(int $level, string $message) use ($owner): bool { echo "handled|"; return true; });
unset($owner);
$first = get_error_handler();
$second = get_error_handler();
echo $first === $second ? "same|" : "bad|";
unset($second);
restore_error_handler();
echo is_null(get_error_handler()) ? "cleared|" : "bad|";
$first(E_USER_WARNING, "manual");
unset($first);
echo "released|";
$owner = new GetterCaptureOwner();
set_exception_handler(function(Throwable $error) use ($owner): void { echo "exception|"; });
unset($owner);
for ($i = 0; $i < 3; $i++) {
    $copy = get_exception_handler();
    unset($copy);
}
$kept = get_exception_handler();
set_exception_handler(null);
echo is_null(get_exception_handler()) ? "none|" : "bad|";
restore_exception_handler();
restore_exception_handler();
$kept(new Exception("manual"));
unset($kept);
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "null|same|cleared|handled|drop|released|none|exception|drop|done",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Handlers still registered when the program ends are released at shutdown, as php-src frees
/// them (#2808): a string callback, a stacked closure and an exception handler leave no live
/// block, and an object only a handler's closure captures is destructed after the script's
/// output (`php` prints `x`, then `kept`).
#[test]
fn test_core_handlers_left_registered_at_exit_are_released() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class KeptByHandler {
    public function __destruct() { echo "kept\n"; }
}
set_error_handler("strlen");
$owner = new KeptByHandler();
set_error_handler(function (int $level, string $message) use ($owner): bool { return true; });
set_exception_handler(function (Throwable $error): void { echo "exception\n"; });
unset($owner);
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "x\nkept\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A handler that runs while the script's globals are destructed at exit is still registered
/// then, as in php-src, which frees the handlers only after the destructors.
#[test]
fn test_core_error_handler_still_runs_for_a_global_destructor_at_exit() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class WarnsAtExit {
    public function __destruct() { trigger_error("late", E_USER_NOTICE); }
}
$w = new WarnsAtExit();
set_error_handler(function (int $level, string $message): bool { echo "handler: $message\n"; return true; });
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "x\nhandler: late\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// What only a handler keeps alive is destructed at exit while both handlers are still
/// installed, as php-src's `zend_objects_store_call_destructors` runs before the handlers are
/// freed: each destructor's throw reaches the user exception handler and the walk goes on
/// (`php` prints exactly this and exits 0).
#[test]
fn test_core_handler_captures_are_destructed_while_the_handlers_are_installed() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowsAtExit {
    public function __construct(public int $n) {}
    public function __destruct() { echo "kdestruct{$this->n}\n"; throw new Exception("boom{$this->n}"); }
}
class QuietAtExit {
    public function __destruct() { echo "pdestruct\n"; }
}
$a = new ThrowsAtExit(1);
$b = new ThrowsAtExit(2);
$p = new QuietAtExit();
set_error_handler(function (int $level, string $message) use ($a, $b, $p): bool { return true; });
set_exception_handler(function (Throwable $e): void {
    echo "exh: ", $e->getMessage(), " prev=", $e->getPrevious()?->getMessage() ?? "-", "\n";
});
register_shutdown_function(function (): void { echo "shutdown fn\n"; });
unset($a, $b, $p);
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "x\nshutdown fn\nkdestruct1\nexh: boom1 prev=-\nkdestruct2\nexh: boom2 prev=-\npdestruct\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A notice raised by the destructor of an object only the error handler keeps alive reaches
/// that handler at exit, which is still installed then (`php` prints `eh: late`).
#[test]
fn test_core_error_handler_catches_a_notice_from_its_own_capture_at_exit() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NoticesAtExit {
    public function __destruct() { echo "kdestruct\n"; trigger_error("late"); }
}
$k = new NoticesAtExit();
set_error_handler(function (int $level, string $message) use ($k): bool { echo "eh: $message\n"; return true; });
unset($k);
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "x\nkdestruct\neh: late\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A destructor that keeps registering a handler capturing a new instance of its class ends,
/// as in php, with the memory limit fatal instead of looping forever: every destructor runs once
/// and the handler release at exit runs no PHP code.
#[test]
fn test_core_handler_reregistering_destructor_at_exit_terminates() {
    let out = compile_and_run_capture(r#"<?php
class Reregisters {
    public function __destruct() {
        $k = new Reregisters();
        set_error_handler(function () use ($k) { return true; });
    }
}
$k = new Reregisters();
set_error_handler(function () use ($k) { return true; });
unset($k);
"#);
    assert_eq!(out.status.code(), Some(255), "{}", out.stderr);
    assert!(out.stderr.contains("Allowed memory size"), "{}", out.stderr);
}

/// An exception handler that throws while it handles a destructor's throw at exit is detached
/// for the call, as php-src's `zend_user_exception_handler` does: it runs once, and its own
/// throw is reported as uncaught with exit status 255 (`php` prints `h boom1`, then the fatal).
#[test]
fn test_core_exception_handler_throwing_at_exit_runs_once_and_is_fatal() {
    let out = compile_and_run_capture(r#"<?php
class ThrowsAtExit {
    public function __construct(public int $n) {}
    public function __destruct() { echo "kdestruct{$this->n}\n"; throw new Exception("boom{$this->n}"); }
}
$a = new ThrowsAtExit(1);
$b = new ThrowsAtExit(2);
set_error_handler(function (int $level, string $message) use ($a, $b): bool { return true; });
set_exception_handler(function (Throwable $e): void { echo "h ", $e->getMessage(), "\n"; throw new RuntimeException("again"); });
unset($a, $b);
echo "x\n";
"#);
    assert_eq!(out.status.code(), Some(255), "{}", out.stderr);
    assert_eq!(out.stdout, "x\nkdestruct1\nh boom1\n", "{}", out.stderr);
    assert!(out.stderr.contains("Uncaught RuntimeException: again"), "{}", out.stderr);
}

/// A handler that installs a new exception handler while it runs at exit keeps the new one for
/// the next destructor's throw, while the old one stays stacked (`php` prints `first boom1`,
/// `second boom2`, `second boom3`).
#[test]
fn test_core_exception_handler_replaced_during_an_exit_throw_keeps_the_new_one() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowsAtExit {
    public function __construct(public int $n) {}
    public function __destruct() { echo "kdestruct{$this->n}\n"; throw new Exception("boom{$this->n}"); }
}
$a = new ThrowsAtExit(1);
$b = new ThrowsAtExit(2);
$c = new ThrowsAtExit(3);
set_error_handler(function (int $level, string $message) use ($a, $b, $c): bool { return true; });
set_exception_handler(function (Throwable $e): void {
    echo "first ", $e->getMessage(), "\n";
    set_exception_handler(function (Throwable $e): void { echo "second ", $e->getMessage(), "\n"; });
});
unset($a, $b, $c);
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "x\nkdestruct1\nfirst boom1\nkdestruct2\nsecond boom2\nkdestruct3\nsecond boom3\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The destructor that releasing the previous walk step's pin reaches (Q, which only the
/// already destructed P held) and the next object's own destructor (R) throw separately at
/// exit: the exception handler gets each throw on its own, unchained, in php's order
/// (`php` prints `exh: r prev=-`, then `exh: q prev=-`).
#[test]
fn test_core_exit_destructor_throws_reach_the_handler_one_by_one() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class P { public $q; public function __destruct() { echo "pd\n"; restore_error_handler(); } }
class Q { public function __destruct() { echo "qd\n"; throw new Exception("q"); } }
class R { public function __destruct() { echo "rd\n"; throw new Exception("r"); } }
$p = new P;
$r = new R;
$p->q = new Q;
set_error_handler(function (int $level, string $message) use ($p): bool { return true; });
set_exception_handler(function (Throwable $e) use ($r): void {
    echo "exh: ", $e->getMessage(), " prev=", $e->getPrevious()?->getMessage() ?? "-", "\n";
});
unset($p, $r);
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "x\npd\nrd\nexh: r prev=-\nqd\nexh: q prev=-\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A handler replaced during an exit throw is kept on the handler stack, as php-src keeps it,
/// not released when the call returns: the capture that only it holds is destructed later in
/// the walk, and that destructor's throw reaches the new handler (`php` prints `td` after
/// `second boom2`, then `second from-capture`).
#[test]
fn test_core_exception_handler_replaced_at_exit_stays_stacked_and_routes_its_capture_throw() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowsAtExit {
    public function __construct(public int $n) {}
    public function __destruct() { echo "kd{$this->n}\n"; throw new Exception("boom{$this->n}"); }
}
class CapturedByTheOldHandler {
    public function __destruct() { echo "td\n"; throw new Exception("from-capture"); }
}
$a = new ThrowsAtExit(1);
$b = new ThrowsAtExit(2);
set_error_handler(function (int $level, string $message) use ($a, $b): bool { return true; });
$o = new CapturedByTheOldHandler();
set_exception_handler(function (Throwable $e) use ($o): void {
    echo "first ", $e->getMessage(), "\n";
    set_exception_handler(function (Throwable $e): void { echo "second ", $e->getMessage(), "\n"; });
});
unset($a, $b, $o);
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "x\nkd1\nfirst boom1\nkd2\nsecond boom2\ntd\nsecond from-capture\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The exit handler call pushes the running registration on the handler stack, so restores
/// inside a replacement handler walk back through it as in php-src (`php` prints `first boom3`
/// after the second handler restores twice, and `second boom4` once the first installs it again).
#[test]
fn test_core_exception_handler_restores_at_exit_walk_the_stacked_registration() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowsAtExit {
    public function __construct(public int $n) {}
    public function __destruct() { echo "kd{$this->n}\n"; throw new Exception("boom{$this->n}"); }
}
$a = new ThrowsAtExit(1);
$b = new ThrowsAtExit(2);
$c = new ThrowsAtExit(3);
$d = new ThrowsAtExit(4);
set_error_handler(function (int $level, string $message) use ($a, $b, $c, $d): bool { return true; });
set_exception_handler(function (Throwable $e): void {
    echo "first ", $e->getMessage(), "\n";
    set_exception_handler(function (Throwable $e): void {
        echo "second ", $e->getMessage(), "\n";
        restore_exception_handler();
        restore_exception_handler();
    });
});
unset($a, $b, $c, $d);
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "x\nkd1\nfirst boom1\nkd2\nsecond boom2\nkd3\nfirst boom3\nkd4\nsecond boom4\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `set_exception_handler(null)` from eval inside an exit handler call clears the handler like
/// the AOT form: the call pops the empty entry set pushed, so the next destructor throw is
/// uncaught (`php` prints `h boom1`, `kd2`, then the fatal, exit 255).
#[test]
fn test_core_exception_handler_cleared_from_eval_at_exit_stays_cleared() {
    let out = compile_and_run_capture(r#"<?php
class ThrowsAtExit {
    public function __construct(public int $n) {}
    public function __destruct() { echo "kd{$this->n}\n"; throw new Exception("boom{$this->n}"); }
}
$a = new ThrowsAtExit(1);
$b = new ThrowsAtExit(2);
set_error_handler(function (int $level, string $message) use ($a, $b): bool { return true; });
set_exception_handler(function (Throwable $e): void {
    echo "h ", $e->getMessage(), "\n";
    eval('set_exception_handler(null);');
});
unset($a, $b);
echo "x\n";
"#);
    assert_eq!(out.status.code(), Some(255), "{}", out.stderr);
    assert!(out.stdout.starts_with("x\nkd1\nh boom1\nkd2\n"), "{}", out.stdout);
    assert!(!out.stdout.contains("h boom2"), "{}", out.stdout);
    let all = format!("{}{}", out.stdout, out.stderr);
    assert!(all.contains("Uncaught Exception: boom2"), "{all}");
}

/// `set_exception_handler(null)` inside an exit handler call leaves no callable, so the call
/// pops the entry set pushed, as php-src's UNDEF does: a later `restore_exception_handler()`
/// brings the handler back for the next throw (`php` prints `H boom2` after the restore).
#[test]
fn test_core_exception_handler_nulled_at_exit_is_restorable() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowsAtExit {
    public function __construct(public int $n, public bool $restore = false) {}
    public function __destruct() {
        echo "kd{$this->n}\n";
        if ($this->restore) { var_dump(restore_exception_handler()); }
        throw new Exception("boom{$this->n}");
    }
}
$a = new ThrowsAtExit(1);
$b = new ThrowsAtExit(2, true);
set_error_handler(function (int $level, string $message) use ($a, $b): bool { return true; });
set_exception_handler(function (Throwable $e): void { echo "H ", $e->getMessage(), "\n"; set_exception_handler(null); });
unset($a, $b);
echo "x\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "x\nkd1\nH boom1\nkd2\nbool(true)\nH boom2\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An eval-registered exception handler that restores itself away at exit still runs in a live
/// eval context: the call holds its own context owner (`php` prints `eval-scope boom1`, then
/// boom2 is uncaught with exit 255; the use-after-free crashed with SIGSEGV instead).
#[test]
fn test_core_eval_exception_handler_restoring_itself_at_exit_keeps_its_context() {
    let out = compile_and_run_capture(r#"<?php
class ThrowsAtExit {
    public function __construct(public int $n) {}
    public function __destruct() { echo "kd{$this->n}\n"; throw new Exception("boom{$this->n}"); }
}
$a = new ThrowsAtExit(1);
$b = new ThrowsAtExit(2);
set_error_handler(function (int $level, string $message) use ($a, $b): bool { return true; });
function install_from_eval(): void {
    eval('$tag = "eval-scope"; set_exception_handler(function ($e) use ($tag) { restore_exception_handler(); restore_exception_handler(); $pad = str_repeat("z", 64); echo $tag, " ", $e->getMessage(), "\n"; });');
}
install_from_eval();
unset($a, $b);
echo "x\n";
"#);
    assert_eq!(out.status.code(), Some(255), "{}", out.stderr);
    assert!(out.stdout.starts_with("x\nkd1\neval-scope boom1\nkd2\n"), "{}", out.stdout);
    let all = format!("{}{}", out.stdout, out.stderr);
    assert!(all.contains("Uncaught Exception: boom2"), "{all}");
}

/// The ordinary uncaught-exception dispatcher also takes the eval context owner out of the
/// registration before the call, so an eval handler that restores itself away keeps running
/// in a live context (`php` prints `eval-scope plain`, then `sf`; this crashed with SIGSEGV).
#[test]
fn test_core_eval_exception_handler_restoring_itself_when_uncaught_keeps_its_context() {
    let out = compile_and_run_capture(r#"<?php
function install_from_eval(): void {
    eval('$tag = "eval-scope"; set_exception_handler(function ($e) use ($tag) { restore_exception_handler(); restore_exception_handler(); $pad = str_repeat("z", 64); echo $tag, " ", $e->getMessage(), "\n"; });');
}
install_from_eval();
register_shutdown_function(function (): void { echo "sf\n"; });
throw new Exception("plain");
"#);
    assert_eq!(out.status.code(), Some(0), "{}", out.stderr);
    assert_eq!(out.stdout, "eval-scope plain\nsf\n", "{}", out.stderr);
}
