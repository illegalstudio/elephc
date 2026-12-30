//! Purpose:
//! Checks exception-safe final-owner cleanup across native heap containers and callable captures.
//!
//! Called from:
//! - The runtime GC codegen suite on each executable target.
//!
//! Key details:
//! - Destructors throw after allocating owned fields, so output alone cannot hide interrupted cleanup.
//! - The GC protection flag is checked separately from a later explicit collection.

use crate::support::*;

/// A normal finally release preserves the exception already being propagated by the source.
#[test]
fn test_core_normal_object_retirement_preserves_a_pending_finally_exception() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NormalFinallyCleanupOwner {
    public function __destruct() { throw new Exception('cleanup'); }
}
function releaseNormalFinallyCleanupOwner(): void {
    $owner = new NormalFinallyCleanupOwner();
    try { throw new Exception('original'); }
    finally { unset($owner); }
}
try { releaseNormalFinallyCleanupOwner(); }
catch (Exception $error) { echo $error->getMessage(), ':', $error->getPrevious()->getMessage(); }
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "cleanup:original", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A nonterminal decrement retains its alias, while final retirement still catches the destructor.
#[test]
fn test_core_nonterminal_object_cleanup_preserves_throwing_last_owner() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NonterminalCleanupOwner {
    public static int $destroyed = 0;
    public function __destruct() {
        self::$destroyed++;
        echo 'destroy|';
        throw new Exception('last');
    }
}
function releaseNonterminalCleanupOwner(): void {
    $first = new NonterminalCleanupOwner();
    $second = $first;
    unset($first);
    echo 'retained|';
    unset($second);
    echo 'unreached|';
}
try { releaseNonterminalCleanupOwner(); }
catch (Exception $error) { echo 'caught:', $error->getMessage(), '|'; }
echo NonterminalCleanupOwner::$destroyed;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "retained|destroy|caught:last|1", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing displaced destructor retires both the newly published local and its source lease.
#[test]
fn test_core_fresh_object_store_source_guard_survives_throwing_retirement() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class FreshStoreLease {
    public function __construct(public string $name) {}
    public function __destruct() {
        echo $this->name, '|';
        if ($this->name === 'old') throw new Exception('old');
    }
}
function replaceFreshStoreLease(): void {
    $value = new FreshStoreLease('old');
    $value = new FreshStoreLease('new');
    echo 'unreached|';
}
try { replaceFreshStoreLease(); }
catch (Exception $error) { echo 'caught:', $error->getMessage(), '|'; }
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "old|new|caught:old|", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Metadata scans survive class-name and method-name mismatches before finding the right flags.
#[test]
fn test_core_eval_reflection_cursor_preserves_member_identity() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class CursorMethodsA {
    public function target() {}
}
class CursorMethodsB {
    public function before() {}
    protected function target() {}
    public static function last() {}
}
class CursorMethodsLongLongLongLongLongLongLongLongLongLongLongLongLongLongLongLongB { public function target() {} }
$code = $argc > 0 ? '$method = new ReflectionMethod("cursormethodsb", "TaRgEt"); echo $method->isProtected() ? "protected:" : "wrong:"; echo $method->isStatic() ? "wrong:" : "instance:"; $last = new ReflectionMethod("CursorMethodsB", "last"); echo $last->isStatic() ? "static:" : "wrong:"; echo method_exists("CursorMethodsB", "missing") ? "wrong" : "missing"; $collision = new ReflectionMethod("CursorMethodsLongLongLongLongLongLongLongLongLongLongLongLongLongLongLongLongB", "TARGET"); echo $collision->isPublic() ? ":long" : ":wrong";' : '';
eval($code);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "protected:instance:static:missing:long", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Inc/dec source retirement preserves string, overflow and by-reference result ownership.
#[test]
fn test_core_scalar_incdec_source_retirement_preserves_owned_results() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function scalarOwnerIncrement(mixed $value): mixed { $value++; return $value; }
function scalarOwnerDecrement(mixed $value): mixed { $value--; return $value; }
function scalarOwnerReference(mixed &$value): void { $value++; }
$value = 5;
scalarOwnerReference($value);
echo scalarOwnerIncrement(4), ':', scalarOwnerIncrement('az'), ':';
echo scalarOwnerDecrement('10'), ':';
echo is_float(scalarOwnerIncrement(PHP_INT_MAX)) ? 'float' : 'wrong', ':', $value;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "5:ba:9:float:6", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Numeric destructor temporaries retire without a protected call while owned objects still clean up.
#[test]
fn test_core_destructor_scalar_cleanup_uses_typed_steps() {
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class ScalarCleanupCounter {
    public static int $released = 0;
    public function __destruct() { self::$released++; }
}
for ($i = 0; $i < 32; $i++) {
    $owner = new ScalarCleanupCounter();
    unset($owner);
}
echo ScalarCleanupCounter::$released;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "32", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    let entry = asm.lines().find(|line| line.ends_with("destruct:")
        && line.to_ascii_lowercase().contains("scalarcleanupcounter")).unwrap().trim_end_matches(':');
    let callback = format!("{entry}__cdylib_exception_cleanup");
    let normal = asm.split_once(&format!("{entry}:")).unwrap().1
        .split_once(&format!("{callback}:")).unwrap().0;
    assert!(!normal.lines().any(|line| {
        let line = line.trim_start();
        (line.starts_with("call ") || line.starts_with("bl ")) && line.contains(&callback)
    }), "proven numeric owners need no normal-return walker");
    assert!(asm.contains(&format!("{callback}:")), "exceptional cleanup must remain available");
}

/// Shared shutdown keeps PHP callbacks and rescans globals populated by a destructor.
#[test]
fn test_core_shared_main_cleanup_retires_destructor_published_roots() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class SharedShutdownLeaf {
    public function __destruct() { echo 'child|'; }
}
class SharedShutdownParent {
    public function __destruct() {
        global $published;
        echo 'parent|';
        $published[] = new SharedShutdownLeaf();
    }
}
$published = [];
$parent = new SharedShutdownParent();
echo 'body|';
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "body|parent|child|", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A provisional concrete receiver keeps its independent lease when an argument replaces it.
#[test]
fn test_core_provisional_owner_keeps_replaced_call_receivers_alive() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ProvisionalReceiver {
    public function __construct(public string $name) {}
    public function read(ProvisionalReceiver $next): string { return $this->name; }
}
function replaceProvisionalReceiver(): void {
    $value = new ProvisionalReceiver('old');
    echo $value->read($value = new ProvisionalReceiver('new')), ':', $value->name;
}
replaceProvisionalReceiver();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "old:new", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Closed native cleanup skips jump buffers while explicit throws and COW ownership stay correct.
#[test]
fn test_core_closed_program_cleanup_preserves_cow_objects_and_explicit_exceptions() {
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class CleanupLeaf { public function __construct(public string $value) {} }
$a = ['a' => 1, 'b' => 2, 'c' => 'xxx'];
function observeCleanupState(): int { global $a; return $a['a']; }
$sum = 0;
for ($i = 0; $i < 32; $i++) {
    $b = $a;
    $b['a'] = $i;
    $object = new CleanupLeaf(str_repeat('x', 10));
    $sum += count($b) + strlen($object->value);
}
function closedCleanupThrow(): void {
    $inside = [new CleanupLeaf(str_repeat('y', 16))];
    throw new Exception('explicit');
}
try { closedCleanupThrow(); }
catch (Exception $error) { echo $error->getMessage(), ':'; }
echo $sum, ':', observeCleanupState();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "explicit:416:1", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(asm.contains("_memoir_release_callbacks:\n    .quad 0\n"));
    assert!(!asm.contains("static_root_empty"), "closed cleanup needs no callback rescan");
    assert!(asm.lines().any(|line| {
        let line = line.trim_start();
        (line.starts_with("call ") || line.starts_with("bl "))
            && line.contains("main__cdylib_exception_cleanup")
    }), "normal and exceptional main exits share the same owner cleanup body");
}

/// Inherited PHP destructors keep the protected path and propagate their throw to the same frame.
#[test]
fn test_core_closed_program_cleanup_declines_inherited_throwing_destructors() {
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class CleanupThrowingBase {
    public function __destruct() {
        global $cleanupRoot;
        $cleanupRoot[] = 1;
        echo 'destroy|';
        throw new Exception('destructor');
    }
}
class CleanupThrowingChild extends CleanupThrowingBase {}
$cleanupRoot = [];
for ($i = 0; $i < 2; $i++) {
    try { $a = [new CleanupThrowingChild()]; unset($a); }
    catch (Exception $error) { echo $error->getMessage(), '|'; }
}
echo count($cleanupRoot);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "destroy|destructor|destroy|destructor|2", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(asm.contains("_memoir_release_callbacks:\n    .quad 1\n"));
    assert!(asm.contains("static_root_empty"), "callback cleanup must retain its root rescan");
}

/// Captured assignment values leave independent property owners and retire on function exit.
#[test]
fn test_core_dynamic_assignment_captures_retire_after_property_publication() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class CapturedPropertyValue {
    public static int $released = 0;
    public function __destruct() { self::$released++; }
}
function publishCapturedProperties(stdClass $holder, string $name): void {
    $holder->named = new CapturedPropertyValue();
    $holder->{$name} = new CapturedPropertyValue();
}
for ($i = 0; $i < 8; $i++) {
    $holder = new stdClass();
    publishCapturedProperties($holder, 'runtime');
    echo CapturedPropertyValue::$released, ':';
    unset($holder);
    echo CapturedPropertyValue::$released, '|';
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "0:2|2:4|4:6|6:8|8:10|10:12|12:14|14:16|", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing runtime-name typed store unwinds the generated RHS capture exactly once.
#[test]
fn test_core_dynamic_assignment_captures_retire_on_throw() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class RefusedCapturedValue {
    public static int $released = 0;
    public function __destruct() { self::$released++; }
}
class RefusedCaptureHolder { public int $number = 0; }
function refuseCapturedProperty(RefusedCaptureHolder $holder, string $name): void {
    $holder->{$name} = new RefusedCapturedValue();
}
$holder = new RefusedCaptureHolder();
for ($i = 0; $i < 8; $i++) {
    try { refuseCapturedProperty($holder, 'number'); }
    catch (TypeError $error) { echo 'c'; }
}
echo ':', RefusedCapturedValue::$released, ':', $holder->number;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "cccccccc:8:0", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Repeated dynamic dispatch preserves receiver ownership and independently owns copied selector names.
#[test]
fn test_core_dynamic_method_loop_preserves_receiver_owner() {
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class KeptDynamicReceiver {
    public static int $destroyed = 0;
    public function ping(): void { echo "a"; }
    public function pong(): void { echo "b"; }
    public function __destruct() { self::$destroyed++; }
}
$receiver = new KeptDynamicReceiver();
foreach (["ping", "pong", "ping"] as $method) { $receiver->$method(); }
echo ":", KeptDynamicReceiver::$destroyed;
unset($receiver);
echo ":", KeptDynamicReceiver::$destroyed;
"#);
    assert!(out.success, "stdout={:?}\nstderr={}\nGenerated user assembly:\n{}", out.stdout, out.stderr, asm);
    assert_eq!(out.stdout, "aba:0:1", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A typed static property retains local objects independently across scope exit and widening.
#[test]
fn test_core_static_property_keeps_concrete_and_widened_local_objects_alive() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class PublishedLocalValue {
    public int $number = 17;
    public static int $released = 0;
    public function __destruct() { self::$released++; }
}
class PublishedLocalHolder { public static PublishedLocalValue $value; }
function publishConcreteLocal(): void {
    $value = new PublishedLocalValue();
    PublishedLocalHolder::$value = $value;
}
function publishWidenedLocal(): void {
    $value = new PublishedLocalValue();
    PublishedLocalHolder::$value = $value;
    $value = 42;
    echo $value, ":";
}
publishConcreteLocal();
echo PublishedLocalHolder::$value->number, ":", PublishedLocalValue::$released, "|";
publishWidenedLocal();
echo PublishedLocalHolder::$value->number, ":", PublishedLocalValue::$released;
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "17:0|42:17:1", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A caught element destructor observes a completed removal, with surviving hash entries intact.
#[test]
fn test_core_hash_unset_commits_removal_before_a_throwing_destructor() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class RetiredHashElement {
    public static int $calls = 0;
    public function __destruct() { self::$calls++; throw new RuntimeException("removed"); }
}
$table = ["drop" => new RetiredHashElement(), "keep" => 41];
try { unset($table["drop"]); }
catch (RuntimeException $error) { echo $error->getMessage(), "|"; unset($error); }
echo count($table), ":", $table["keep"], ":", RetiredHashElement::$calls, "|";
echo array_key_exists("drop", $table) ? "present" : "absent";
unset($table["drop"]);
echo ":", RetiredHashElement::$calls;
unset($table);
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "removed|1:41:1|absent:1", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Reentrant destructors see the removed property as absent and can reinstall it before throwing.
#[test]
fn test_core_dynamic_property_unset_preserves_reentrant_replacement_after_throw() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ReentrantUnsetValue {
    public static stdClass $owner;
    public function __destruct() {
        $owner = self::$owner;
        echo isset($owner->value) ? "present|" : "absent|";
        $owner->value = 17;
        $owner->next = "fresh";
        throw new RuntimeException("replaced");
    }
}
$owner = new stdClass();
ReentrantUnsetValue::$owner = $owner;
$owner->value = new ReentrantUnsetValue();
try { unset($owner->value); }
catch (RuntimeException $error) { echo $error->getMessage(), "|"; unset($error); }
echo $owner->value, ":", $owner->next;
unset($owner->value, $owner->next);
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "absent|replaced|17:fresh", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Publishing the COW table before removal leaves the snapshot and its element owner unchanged.
#[test]
fn test_core_hash_unset_preserves_shared_snapshot_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class SharedUnsetValue {
    public static int $calls = 0;
    public function __destruct() { self::$calls++; }
}
$table = ["drop" => new SharedUnsetValue(), "keep" => 41];
$snapshot = $table;
unset($table["drop"]);
echo count($table), ":", count($snapshot), ":", SharedUnsetValue::$calls, "|";
unset($snapshot["drop"]);
echo SharedUnsetValue::$calls, ":", $snapshot["keep"], ":", $table["keep"];
unset($snapshot, $table);
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1:2:0|1:41:41", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A destructor escaping an explicit unset cannot make frame unwinding release its retired owner again.
#[test]
fn test_core_unset_throwing_local_retires_owner_before_unwinding() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class RetiredLocalDestructor {
    public static int $calls = 0;
    public function __destruct() { self::$calls++; throw new RuntimeException("retired"); }
}
function retireThrowingLocal(): void {
    $value = new RetiredLocalDestructor();
    unset($value);
}
try { retireThrowingLocal(); }
catch (RuntimeException $error) {
    echo $error->getMessage(), ":", RetiredLocalDestructor::$calls;
    unset($error);
}
echo "|after";
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "retired:1|after", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Catching in a PHP function retires child frames without releasing the surviving function's owners.
#[test]
fn test_core_native_unwind_preserves_the_catching_frame_owners() {
    let out = compile_and_run(r#"<?php
class SurvivingCatchOwner {
    public static int $destroyed = 0;
    public int $value;
    public function __construct(int $value) { $this->value = $value; }
    public function __destruct() { self::$destroyed++; }
}
function abortCatchChild(Exception $error): void {
    $child = new SurvivingCatchOwner(7);
    echo $child->value, ":";
    throw $error;
}
function preserveCatchOwner(Exception $error): void {
    $owner = new SurvivingCatchOwner(42);
    for ($i = 0; $i < 3; $i++) {
        try { abortCatchChild($error); }
        catch (Exception $caught) {
            echo $owner->value, ":", SurvivingCatchOwner::$destroyed, "|";
            unset($caught);
        }
    }
    echo $owner->value, "|";
}
$error = new Exception("shared");
preserveCatchOwner($error);
unset($error);
echo SurvivingCatchOwner::$destroyed;
"#);
    assert_eq!(out, "7:42:1|7:42:2|7:42:3|42|4");
}

/// A throw to the caller releases every owned local in an ordinary native executable frame.
#[test]
fn test_core_native_unwind_releases_owned_frame_locals() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NativeUnwindOwner {
    public static int $destroyed = 0;
    public int $value = 7;
    public function __destruct() { self::$destroyed++; }
}
function abortOwnedNativeFrame(Exception $exception): void {
    $first = new NativeUnwindOwner();
    $second = new NativeUnwindOwner();
    echo $first->value + $second->value, ":";
    throw $exception;
}
$exception = new Exception("original");
for ($i = 0; $i < 3; $i++) {
    try { abortOwnedNativeFrame($exception); }
    catch (Exception $caught) { echo $caught->getMessage(), "|"; unset($caught); }
}
unset($exception);
echo NativeUnwindOwner::$destroyed;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "14:original|14:original|14:original|6", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Destructor throws during unwinding preserve the original exception and finish sibling owners.
#[test]
fn test_core_native_unwind_finishes_throwing_sibling_locals() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NativeUnwindFirst {
    public function __destruct() { echo "first|"; throw new RuntimeException("first"); }
}
class NativeUnwindSecond {
    public function __destruct() { echo "second|"; throw new RuntimeException("second"); }
}
function abortThrowingNativeFrame(): void {
    $first = new NativeUnwindFirst();
    $second = new NativeUnwindSecond();
    echo get_class($first), ":", get_class($second), "|";
    throw new Exception("original");
}
try { abortThrowingNativeFrame(); }
catch (Throwable $caught) {
    echo $caught->getMessage(), ":", $caught->getPrevious()->getMessage(), ":";
    echo $caught->getPrevious()->getPrevious()->getMessage();
    unset($caught);
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "NativeUnwindFirst:NativeUnwindSecond|first|second|second:first:original", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing last-owner destructor must not leak the promoted local reference cell.
#[test]
fn test_core_throwing_reference_payload_retires_its_local_cell() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ReferenceCellThrowingValue {
    public int $value = 7;
    public static RuntimeException $error;
    public function __destruct() { throw self::$error; }
}
function retireThrowingReferenceCell(): void {
    $value = new ReferenceCellThrowingValue();
    $alias =& $value;
    echo $alias->value, ":";
}
ReferenceCellThrowingValue::$error = new RuntimeException("reference");
for ($i = 0; $i < 3; $i++) {
    try { retireThrowingReferenceCell(); }
    catch (RuntimeException $error) { echo $error->getMessage(), "|"; unset($error); }
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "7:reference|7:reference|7:reference|", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every container finishes sibling cleanup and preserves both exceptions before freeing its storage.
#[test]
fn test_core_throwing_destructors_release_objects_arrays_hashes_and_callable_captures() {
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class ThrowingCleanupChild {
    public string $message;
    public string $buffer;
    public function __construct(string $message) {
        $this->message = $message;
        $this->buffer = str_repeat("x", 48);
    }
    public function __destruct() { throw new Exception($this->message); }
}
class ThrowingCleanupParent {
    public ThrowingCleanupChild $first;
    public ThrowingCleanupChild $second;
    public function __construct() {
        $this->first = new ThrowingCleanupChild("first");
        $this->second = new ThrowingCleanupChild("second");
    }
}
function releaseCleanupObject(): void {
    $value = new ThrowingCleanupParent();
    unset($value);
}
function releaseCleanupArray(): void {
    $value = [new ThrowingCleanupChild("first"), new ThrowingCleanupChild("second")];
    unset($value);
}
function releaseCleanupHash(): void {
    $value = ["first" => new ThrowingCleanupChild("first"), "second" => new ThrowingCleanupChild("second")];
    unset($value);
}
function releaseCleanupCallable(): void {
    $first = new ThrowingCleanupChild("first");
    $second = new ThrowingCleanupChild("second");
    $value = static function () use ($first, $second): void {};
    unset($first, $second);
    unset($value);
}
function describeCleanupChain(Throwable $error): void {
    $previous = $error->getPrevious();
    echo $previous !== null && $previous->getPrevious() === null ? "chain|" : "bad|";
}
try { releaseCleanupObject(); } catch (Throwable $error) { describeCleanupChain($error); unset($error); }
try { releaseCleanupArray(); } catch (Throwable $error) { describeCleanupChain($error); unset($error); }
try { releaseCleanupHash(); } catch (Throwable $error) { describeCleanupChain($error); unset($error); }
try { releaseCleanupCallable(); } catch (Throwable $error) { describeCleanupChain($error); unset($error); }
$status = gc_status();
echo $status["protected"] ? "suppressed|" : "unprotected|";
unset($status);
class CleanupLaterCycle { public mixed $self = null; }
gc_disable();
$cycle = new CleanupLaterCycle();
$cycle->self = $cycle;
unset($cycle);
echo gc_collect_cycles() > 0 ? "collected" : "suppressed";
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "chain|chain|chain|chain|unprotected|collected", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}\nGenerated user assembly:\n{}", out.stderr, asm);
}

/// Shutdown collects native and eval-created cycles even when automatic collection is disabled.
#[test]
fn test_shutdown_collects_cycles_after_php_roots_are_released() {
    let out = compile_and_run_with_heap_debug(r###"<?php
class ShutdownCycleOwner {
    public mixed $next = null;
    public string $name;
    public function __construct(string $name) { $this->name = $name; $this->next = $this; }
    public function __destruct() { echo $this->name, '|'; }
}
gc_disable();
function createShutdownCycle(): void { $cycle = new ShutdownCycleOwner('aot'); }
createShutdownCycle();
$source = $argc > 0 ? '
class EvaluatedShutdownCycle {
    public mixed $next = null;
    public function __construct() { $this->next = $this; }
    public function __destruct() { echo "dynamic|"; }
}
$cycle = new ShutdownCycleOwner("eval");
$dynamic = new EvaluatedShutdownCycle();
' : '';
eval($source);
echo 'end|';
"###);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert!(out.stdout.starts_with("end|"), "{}", out.stdout);
    let mut destructors: Vec<_> = out.stdout[4..].split('|').filter(|name| !name.is_empty()).collect();
    destructors.sort_unstable();
    assert_eq!(destructors, ["aot", "dynamic", "eval"], "{}", out.stdout);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Empty object slots own nothing while populated siblings still finish their throwing cleanup.
#[test]
fn test_core_empty_object_properties_keep_throwing_siblings_and_reference_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class EmptyPropertyThrower {
    function __destruct() { echo "throw|"; throw new Exception("child"); }
}
class EmptyPropertySibling {
    function __destruct() { echo "sibling|"; }
}
class EmptyPropertyOwner {
    public ?EmptyPropertyThrower $first = null;
    public ?EmptyPropertySibling $last = null;
    public ?string $text = null;
    public ?array $items = null;
    public mixed $value = null;
    public int $zero = 0;
    public mixed $alias = null;
}
$zero = 0;
$owner = new EmptyPropertyOwner();
$owner->alias =& $zero;
$owner->first = new EmptyPropertyThrower();
$owner->last = new EmptyPropertySibling();
try { unset($owner); } catch (Exception $e) { echo "caught:", $e->getMessage(), "|"; }
echo $zero;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "throw|sibling|caught:child|0");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
