//! Purpose:
//! Verifies reference-cell ownership across alias creation, rebinding and retirement.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Heap-backed cells survive their original variable while aliases remain.
//! - Borrowed indexed-element addresses never become independently owned heap allocations.

use crate::support::*;

/// Temporary receivers and callee-local objects transfer cells before their cleanup destroys them.
#[test]
fn test_core_returned_property_reference_survives_temporary_owners() {
    let source = r#"<?php
class TemporaryReferenceHolder {
    public array $items = [7];
    public function &reference(): array { return $this->items; }
    public function __destruct() { echo 'holder|'; }
}
function &temporaryArgumentReference(TemporaryReferenceHolder $holder): array { return $holder->items; }
function &localObjectReference(): array {
    $holder = new TemporaryReferenceHolder();
    return $holder->items;
}
function temporaryReferenceOwners(): void {
    $method = &(new TemporaryReferenceHolder())->reference();
    $argument = &temporaryArgumentReference(new TemporaryReferenceHolder());
    $local = &localObjectReference();
    echo implode(',', $method), ':', implode(',', $argument), ':', implode(',', $local), '|';
    unset($method, $argument, $local);
    echo 'done';
}
temporaryReferenceOwners();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "holder|holder|holder|7:7:7|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "holder|holder|holder|7:7:7|done");
}

/// Scalar and string cell pointers stay in the integer ABI across callee-local cleanup.
#[test]
fn test_core_reference_returns_dereference_typed_values() {
    let source = r#"<?php
class TypedReferenceHolder {
    public string $text = 'alpha';
    public float $number = 1.5;
}
function &typedStringReference(): string {
    $holder = new TypedReferenceHolder();
    return $holder->text;
}
function &typedFloatReference(): float {
    $holder = new TypedReferenceHolder();
    return $holder->number;
}
function typedReferenceValues(): void {
    $text = &typedStringReference();
    $number = &typedFloatReference();
    echo $text, ':', $number, '|';
    $text = 'beta';
    $number = 2.5;
    echo $text, ':', $number, '|', typedStringReference(), ':', typedFloatReference();
    unset($text, $number);
}
typedReferenceValues();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "alpha:1.5|beta:2.5|alpha:1.5", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "alpha:1.5|beta:2.5|alpha:1.5");
}

/// Ordinary direct and descriptor calls copy referenced arrays instead of returning the cell address.
#[test]
fn test_core_reference_return_value_copies_and_descriptor_calls() {
    let source = r#"<?php
class ValueReferenceHolder { public array $items = [1]; }
function &valueReference(ValueReferenceHolder $holder): array { return $holder->items; }
function &otherValueReference(ValueReferenceHolder $holder): array { return $holder->items; }
function referenceValueCopies(int $choice): void {
    $holder = new ValueReferenceHolder();
    $direct = valueReference($holder);
    $callback = $choice > 0 ? 'valueReference' : 'otherValueReference';
    $dynamic = $callback($holder);
    $firstClass = valueReference(...);
    $first = $firstClass($holder);
    array_push($holder->items, 2);
    echo implode(',', $direct), ':', implode(',', $dynamic), ':', implode(',', $first), '|';
    unset($holder);
    echo implode(',', $direct), ':', implode(',', $dynamic), ':', implode(',', $first);
    unset($direct, $dynamic, $first, $callback, $firstClass);
}
referenceValueCopies($argc);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1:1:1|1:1:1", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "1:1:1|1:1:1");
}

/// An exception during callee epilogue cleanup retires the unpublished returned cell lease.
#[test]
fn test_core_reference_return_lease_released_when_callee_cleanup_throws() {
    let source = r#"<?php
class ReturnedLeasePayload { public function __destruct() { echo 'payload|'; } }
class ThrowingReturnedLeaseHolder {
    public array $items = [];
    public function __destruct() { echo 'holder|'; throw new Exception('cleanup'); }
}
function &throwingReturnedLease(): array {
    $holder = new ThrowingReturnedLeaseHolder();
    $holder->items = [new ReturnedLeasePayload()];
    return $holder->items;
}
try { $value = &throwingReturnedLease(); } catch (Exception $error) { echo 'caught'; }
unset($error);
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\nGenerated user assembly:\n{}", out.stdout, out.stderr, asm);
    assert_eq!(out.stdout, "holder|payload|caught", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{}", out.stderr, asm);
    assert_eq!(compile_and_run_tagged(source), "holder|payload|caught");
}

/// Rebinding the object's own local retains its property cell before destroying the old receiver.
#[test]
fn test_core_owned_property_reference_replaces_its_object_binding() {
    let source = r#"<?php
class ReboundPropertyHolder {
    public array $items = [6];
    public function __destruct() { echo 'holder|'; }
}
function rebindPropertyOwner(): void {
    $holder = new ReboundPropertyHolder();
    $holder = &$holder->items;
    echo implode(',', $holder), '|';
    unset($holder);
    echo 'done';
}
rebindPropertyOwner();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "holder|6|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "holder|6|done");
}

/// Rebinding remains exception-safe when retirement of the replaced object interrupts alias publication.
#[test]
fn test_core_owned_property_rebinding_retires_staging_when_destructor_throws() {
    let source = r#"<?php
class ThrowingReboundPropertyHolder {
    public array $items = [6];
    public function __destruct() { echo 'holder|'; throw new RuntimeException('stop'); }
}
function rebindThrowingPropertyOwner(): void {
    $holder = new ThrowingReboundPropertyHolder();
    $holder = &$holder->items;
    echo 'unreachable';
}
try { rebindThrowingPropertyOwner(); }
catch (RuntimeException $error) { echo 'caught'; unset($error); }
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "holder|caught", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "holder|caught");
}

/// References returned by methods or free functions must survive retirement of their object owner.
#[test]
fn test_core_returned_property_reference_outlives_object() {
    let source = r#"<?php
class ReturnedPropertyHolder {
    public array $items = [4];
    public function &reference(): array { return $this->items; }
    public function __destruct() { echo 'holder|'; }
}
function &returnedProperty(ReturnedPropertyHolder $holder): array { return $holder->items; }
function survivingReturnedProperty(): void {
    $holder = new ReturnedPropertyHolder();
    $method = &$holder->reference();
    $function = &returnedProperty($holder);
    unset($holder);
    array_push($method, 5);
    echo implode(',', $function), '|';
    unset($method, $function);
    echo 'done';
}
survivingReturnedProperty();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "holder|4,5|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "holder|4,5|done");
}

/// A finally return releases the cell lease from the abandoned return before transferring its own.
#[test]
fn test_core_finally_reference_return_retires_the_superseded_cell() {
    let source = r#"<?php
class FinallyReferenceHolder { public string $text = ''; }
function &finallyReference(): string {
    $first = new FinallyReferenceHolder();
    $first->text = 'first';
    try { return $first->text; }
    finally {
        unset($first);
        $second = new FinallyReferenceHolder();
        $second->text = 'second';
        return $second->text;
    }
}
$alias = &finallyReference();
echo $alias, '|';
unset($alias);
$value = finallyReference();
echo $value;
unset($value);
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{}", out.stdout, out.stderr, asm);
    assert_eq!(out.stdout, "second|second", "{}\n{}", out.stderr, asm);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{}", out.stderr, asm);
    assert_eq!(compile_and_run_tagged(source), "second|second");
}

/// A retained property cell survives its object and releases its payload at the last alias.
#[test]
fn test_core_owned_property_reference_outlives_object() {
    let source = r#"<?php
class OwnedPropertyPayload {
    public int $id = 9;
    public function __destruct() { echo 'payload|'; }
}
class OwnedPropertyHolder {
    public array $items = [];
    public function __destruct() { echo 'holder|'; }
}
function survivingPropertyReference(): void {
    $holder = new OwnedPropertyHolder();
    $holder->items = [new OwnedPropertyPayload()];
    $first = &$holder->items;
    $last = &$first;
    unset($holder, $first);
    echo $last[0]->id, '|';
    unset($last);
    echo 'done';
}
survivingPropertyReference();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "holder|9|payload|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "holder|9|payload|done");
}

/// Cloning separates singleton reference cells but preserves cells with a live external alias.
#[test]
fn test_core_singleton_mixed_reference_cell_clone_detaches_value_storage() {
    let source = r#"<?php
class MixedCloneReferenceHolder { public mixed $value = ['n' => 0]; }
function cloneMixedReferenceValue(): void {
    $original = new MixedCloneReferenceHolder();
    $reference = &$original->value;
    unset($reference);
    $copy = clone $original;
    $copyReference = &$copy->value;
    $copyReference['n'] = 1;
    echo $original->value['n'], ':', $copy->value['n'], ';';
    $reference = &$original->value;
    $shared = clone $original;
    $sharedReference = &$shared->value;
    $sharedReference['n'] = 2;
    echo $original->value['n'], ':', $reference['n'];
    unset($sharedReference, $copyReference, $reference, $shared, $copy, $original);
}
cloneMixedReferenceValue();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "0:1;2:2", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Cloning separates singleton reference cells but preserves cells with a live external alias.
#[test]
fn test_core_owned_property_reference_clone_preserves_php_aliases() {
    let source = r#"<?php
class ClonePropertyHolder { public array $items = [1]; }
function clonePropertyReferences(): void {
    $original = new ClonePropertyHolder();
    $reference = &$original->items;
    unset($reference);
    $copy = clone $original;
    array_push($copy->items, 2);
    echo implode(',', $original->items), ':', implode(',', $copy->items), '|';
    unset($copy);
    $reference = &$original->items;
    $shared = clone $original;
    array_push($shared->items, 3);
    echo implode(',', $original->items), ':', implode(',', $reference), '|';
    unset($original, $shared);
    echo implode(',', $reference);
    unset($reference);
}
clonePropertyReferences();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1:1,2|1,3:1,3|1,3", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "1:1,2|1,3:1,3|1,3");
}

/// An external cell alias roots its object's cycle until the alias is explicitly retired.
#[test]
fn test_core_owned_property_reference_participates_in_cycle_collection() {
    let source = r#"<?php
class CyclicPropertyHolder {
    public array $items = [];
    public function __destruct() { echo 'collected|'; }
}
function cyclicPropertyReference(): void {
    $holder = new CyclicPropertyHolder();
    $holder->items = [$holder];
    $reference = &$holder->items;
    unset($holder);
    gc_collect_cycles();
    echo count($reference), '|';
    unset($reference);
    gc_collect_cycles();
    echo 'done';
}
cyclicPropertyReference();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1|collected|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "1|collected|done");
}

/// Transitive aliases keep a heap cell alive until its last binding releases the payload.
#[test]
fn test_core_reference_cell_aliases_outlive_original_binding() {
    let source = r#"<?php
class ReferenceCellPayload {
    public int $id = 9;
    public function __destruct() { echo 'd', $this->id, '|'; }
}
function retainedCellAliases(): void {
    $original = [new ReferenceCellPayload()];
    $first = &$original;
    $last = &$first;
    unset($original, $first);
    echo $last[0]->id, '|';
    unset($last);
    echo 'done';
}
retainedCellAliases();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "9|d9|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "9|d9|done");
}

/// Rebinding retires exactly the previous owner without making inline element aliases own their parent.
#[test]
fn test_core_reference_cell_rebinding_and_borrowed_element_owners() {
    let source = r#"<?php
function reboundCellAliases(): void {
    $a = ['old'];
    $b = ['new'];
    $alias = &$a;
    $alias = &$a;
    $alias = &$b;
    unset($a, $b);
    echo $alias[0], '|';
    unset($alias);
    $numbers = [3, 4];
    $first = &$numbers[0];
    $second = &$first;
    unset($first);
    $second = 8;
    echo $numbers[0], ':', $numbers[1];
    unset($second, $numbers);
}
reboundCellAliases();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "new|8:4", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "new|8:4");
}

/// A fallthrough `finally` that rebinds the returned variable cannot change what was returned.
///
/// PHP snapshots the returned reference before the finally body runs, so the caller aliases the
/// cell the `return` named, and the retained owner is that same cell rather than the one the
/// finally left in the variable.
#[test]
fn test_core_fallthrough_finally_rebinding_returns_the_snapshotted_reference() {
    let source = r#"<?php
class FallthroughRebindHolder { public string $text = ''; }
function &fallthroughRebind(): string {
    $first = new FallthroughRebindHolder();
    $first->text = 'first';
    $slot = &$first->text;
    try {
        return $slot;
    } finally {
        $second = new FallthroughRebindHolder();
        $second->text = 'second';
        $slot = &$second->text;
    }
}
$alias = &fallthroughRebind();
echo $alias, '|';
$alias = 'rewritten';
echo $alias, '|';
unset($alias);
echo 'done';
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "first|rewritten|done", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "first|rewritten|done");
}

/// A throwing caller-side argument cleanup cannot lose the reference lease the callee transferred.
#[test]
fn test_core_reference_return_lease_survives_throwing_caller_argument_cleanup() {
    let source = r#"<?php
class ThrowingCleanupArgument {
    public function __destruct() { echo 'arg|'; throw new RuntimeException('cleanup'); }
}
class CallerCleanupReferenceHolder { public array $items = [5]; }
function &callerCleanupReference(array $values, CallerCleanupReferenceHolder $holder): array {
    return $holder->items;
}
function bindWithThrowingArgumentCleanup(): void {
    $holder = new CallerCleanupReferenceHolder();
    try {
        $alias = &callerCleanupReference([new ThrowingCleanupArgument()], $holder);
        echo 'bound|';
    } catch (RuntimeException $error) {
        echo 'caught';
    }
}
bindWithThrowingArgumentCleanup();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "arg|caught", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "arg|caught");
}

/// Owned by-value arguments of a by-reference-returning callee are released when it throws.
///
/// The arguments are rooted before the call, so a same-frame catch still retires both owned
/// containers instead of stranding them in the caller's evaluation temporaries. php records every frame's arguments in the exception's trace (`zend.exception_ignore_args=Off`, also what `php -n` runs with), so an argument stays alive until the caught exception is released.
/// Both containers therefore die with `$error` when `bindThrowingReferenceCallee()` returns, after
/// `caught` was printed (verified against php 8.5).
#[test]
fn test_core_reference_return_call_releases_value_arguments_when_the_callee_throws() {
    let source = r#"<?php
class ThrowingCalleeArgumentPayload { public function __destruct() { echo 'p|'; } }
class ThrowingCalleeReferenceHolder { public array $items = [1]; }
function &throwingReferenceCallee(
    array $first,
    array $second,
    ThrowingCalleeReferenceHolder $holder
): array {
    throw new RuntimeException('callee');
    return $holder->items;
}
function bindThrowingReferenceCallee(): void {
    $holder = new ThrowingCalleeReferenceHolder();
    try {
        $alias = &throwingReferenceCallee(
            [new ThrowingCalleeArgumentPayload()],
            [new ThrowingCalleeArgumentPayload()],
            $holder
        );
        echo 'bound|';
    } catch (RuntimeException $error) {
        echo 'caught';
    }
}
bindThrowingReferenceCallee();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "caughtp|p|", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "caughtp|p|");
}

/// A throwing temporary receiver destructor cannot discard the transferred property cell.
#[test]
fn test_core_reference_return_lease_survives_throwing_receiver_destructor() {
    let source = r#"<?php
class ThrowingReceiverReferenceHolder {
    public array $items = [2];
    public function &reference(): array { return $this->items; }
    public function __destruct() { echo 'recv|'; throw new RuntimeException('receiver'); }
}
function bindThrowingReceiver(): void {
    try {
        $alias = &(new ThrowingReceiverReferenceHolder())->reference();
        echo 'bound|';
    } catch (RuntimeException $error) {
        echo 'caught';
    }
}
bindThrowingReceiver();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "recv|caught", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "recv|caught");
}

/// A by-reference return of an ordinary local hands the caller a cell that outlives the frame.
///
/// The local is promoted to a managed cell in place, so writes through the caller's alias and
/// the callee's own later reads agree, and the payload is released exactly once.
#[test]
fn test_core_promoted_local_reference_return_outlives_its_frame() {
    let source = r#"<?php
class PromotedLocalPayload {
    public int $id = 3;
    public function __destruct() { echo 'payload|'; }
}
function &promotedLocalReference(): array {
    $values = [new PromotedLocalPayload()];
    return $values;
}
function consumePromotedLocalReference(): void {
    $alias = &promotedLocalReference();
    echo $alias[0]->id, '|';
    $alias = [];
    echo count($alias), '|';
    unset($alias);
    echo 'done';
}
consumePromotedLocalReference();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "3|payload|0|done", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "3|payload|0|done");
}

/// The transferred cell's payload is destroyed BEFORE a same-frame catch body runs.
///
/// The callee keeps no other owner of the returned payload, so only the caller's staged lease
/// can release it. A throwing argument destructor unwinds into a catch in the SAME PHP frame,
/// which runs no whole-frame cleanup, so the ordering of the destructor output is the proof that
/// a real cleanup record covered the lease rather than the epilogue picking it up later.
#[test]
fn test_core_reference_return_lease_is_released_before_a_same_frame_catch() {
    let source = r#"<?php
class LeasedPayload { public function __destruct() { echo 'payload|'; } }
class ThrowingLeaseArgument {
    public function __destruct() { echo 'arg|'; throw new RuntimeException('cleanup'); }
}
function &leaseFromCalleeLocal(array $marker): array {
    $values = [new LeasedPayload()];
    return $values;
}
function bindLeaseWithThrowingArgument(): void {
    try {
        $alias = &leaseFromCalleeLocal([new ThrowingLeaseArgument()]);
        echo 'bound|';
    } catch (RuntimeException $error) {
        echo 'caught';
    }
}
bindLeaseWithThrowingArgument();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "arg|payload|caught", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "arg|payload|caught");
}

/// Repeated same-frame catches retire each iteration's lease instead of accumulating them.
#[test]
fn test_core_repeated_same_frame_catches_retire_every_reference_return_lease() {
    let source = r#"<?php
class RepeatedLeasePayload { public function __destruct() { echo 'p|'; } }
class RepeatedThrowingArgument {
    public function __destruct() { echo 'a|'; throw new RuntimeException('cleanup'); }
}
function &repeatedLease(array $marker): array {
    $values = [new RepeatedLeasePayload()];
    return $values;
}
function bindRepeatedLeases(): void {
    for ($index = 0; $index < 3; $index++) {
        try {
            $alias = &repeatedLease([new RepeatedThrowingArgument()]);
            echo 'bound|';
        } catch (RuntimeException $error) {
            echo 'c|';
        }
    }
}
bindRepeatedLeases();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "a|p|c|a|p|c|a|p|c|", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "a|p|c|a|p|c|a|p|c|");
}

/// A throwing old target destructor during alias rebinding cannot strand the staged lease.
///
/// The replacement is published before the old payload's last release. A catch therefore
/// sees the new alias, and the returned payload survives until that alias leaves scope.
#[test]
fn test_core_reference_return_lease_survives_a_throwing_rebound_target() {
    let source = r#"<?php
class RebindLeasePayload { public function __destruct() { echo 'payload|'; } }
class ThrowingRebindTarget {
    public function __destruct() { echo 'old|'; throw new RuntimeException('old target'); }
}
function &rebindLease(): array {
    $values = [new RebindLeasePayload()];
    return $values;
}
function bindOverThrowingTarget(): void {
    try {
        $alias = new ThrowingRebindTarget();
        $alias = &rebindLease();
        echo 'bound|';
    } catch (RuntimeException $error) {
        echo 'caught:', count($alias);
    }
}
bindOverThrowingTarget();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "old|caught:1payload|", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "old|caught:1payload|");
}

/// The first binding in a loop can replace the previous iteration's owned reference cell.
#[test]
fn test_core_reference_return_loop_rebinding_publishes_before_throwing_destructor() {
    let source = r#"<?php
class LoopReferencePayload {
    public function __construct(public int $value) {}
    public function __destruct() {
        echo 'D', $this->value, '|';
        if ($this->value === 0) { throw new Exception('previous'); }
    }
}
function &nextLoopReference(int $index): LoopReferencePayload {
    $value = new LoopReferencePayload($index);
    return $value;
}
function loopReferenceProbe(): void {
    for ($index = 0; $index < 3; ++$index) {
        try {
            $alias = &nextLoopReference($index);
            echo 'B', $alias->value, '|';
        } catch (Exception $error) {
            echo 'C', $alias->value, '|';
        }
    }
    unset($alias);
}
loopReferenceProbe();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "B0|D0|C1|D1|B2|D2|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "B0|D0|C1|D1|B2|D2|");
}

/// Loop-carried binding publication is independent of EIR optimization.
#[test]
fn test_core_reference_return_loop_rebinding_publishes_before_throwing_destructor_no_ir_opt() {
    without_ir_opt(test_core_reference_return_loop_rebinding_publishes_before_throwing_destructor);
}

/// An omitted by-reference default container is retired when a reference-returning callee throws.
///
/// The fresh container is rooted for a by-reference return exactly as for any other callee, so
/// the caller's own EIR lease on it retires on the throwing path too. Which cell the callee and
/// caller alias is unchanged: the root replaces only the caller's ownership bookkeeping.
#[test]
fn test_core_omitted_reference_default_retires_when_a_reference_callee_throws() {
    let source = r#"<?php
class OmittedDefaultPayload { public function __destruct() { echo 'seen|'; } }
function &collectIntoOmittedDefault(array &$bucket = []): array {
    $bucket[] = new OmittedDefaultPayload();
    throw new RuntimeException('callee');
    return $bucket;
}
function bindOmittedDefault(): void {
    try {
        $alias = &collectIntoOmittedDefault();
        echo 'bound|';
    } catch (RuntimeException $error) {
        echo 'caught';
    }
}
bindOmittedDefault();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "seen|caught", "{}\n{asm}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), "seen|caught");
}

/// A reference relayed from a managed array element keeps the independent cell alive.
///
/// Element reference binding promotes the slot to a managed reference cell before the relay.
/// The callee can therefore transfer a real owner rather than an interior array address, and a
/// caller write through the returned alias remains visible in the original array.
#[test]
fn test_core_relayed_managed_element_reference_return_preserves_alias() {
    let source = r#"<?php
function &relayReferenceParameter(mixed &$slot): mixed {
    return $slot;
}
function relayThroughElementAlias(): void {
    $numbers = [1, 'two'];
    $borrowed = &$numbers[0];
    try {
        $alias = &relayReferenceParameter($borrowed);
        $alias = 9;
        echo 'bound|', $numbers[0];
    } catch (Error $error) {
        echo 'caught|', $error->getMessage();
    }
}
relayThroughElementAlias();
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\n{asm}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "bound|9",
        "{}\n{asm}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{asm}", out.stderr);
}

/// Cloning an object whose `string` property is reference-bound copies the string block: a
/// string payload has no refcount, so a clone that shared the source's block freed it under the
/// source on the first assignment to either ("free of a still-referenced block").
#[test]
fn test_clone_of_a_reference_bound_string_property_owns_its_own_string() {
    let source = r#"<?php
class Q1 { public string $s = 'x'; function r() { $q = &$this->s; return $q; } }
$o = new Q1;
$o->s = str_repeat("a", 5);
$d = clone $o;
unset($d);
$e = clone $o;
$e->s = "new";
$f = clone $o;
$f->s .= "!";
echo $o->s, "|", $e->s, "|", $f->s;
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "aaaaa|new|aaaaa!", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A second reference to an element of a property array that already is a reference (bead
/// elephc-872, the shape no-interpreter `extract(..., EXTR_REFS)` rewrites into) handed the shared
/// cell back without consuming the owner its ref-cell receiver gave the helper, so the property
/// array leaked whole; the nested and the flat binding both have to come out clean.
#[test]
fn test_core_second_reference_to_a_property_array_element_releases_the_array() {
    let source = r#"<?php
class NestedReferences {
    public $code = [];
    public function nested(array $use): string {
        $this->code['use'] = $use;
        $a = &$this->code['use']['greeting'];
        $n = &$this->code['use']['n'];
        $a .= '!';
        $n *= 2;
        return json_encode($this->code['use']);
    }
    public function same(): string {
        $this->code['k'] = 5;
        $x = &$this->code['k'];
        $y = &$this->code['k'];
        $y++;
        return $x . '|' . $this->code['k'];
    }
}
$o = new NestedReferences();
echo $o->nested(['greeting' => 'hi', 'n' => 21]), "\n";
echo $o->same(), "\n";
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert_eq!(out.stdout, "{\"greeting\":\"hi!\",\"n\":42}\n6|6\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
