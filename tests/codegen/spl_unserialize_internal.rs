//! Purpose:
//! Regression tests for `unserialize()` of the internal SPL containers: every payload shape must
//! come back as a usable object or be refused exactly like PHP, never as a half-initialized one.
//!
//! Called from:
//! - The codegen integration test harness (`tests/codegen_tests_ext.rs`).
//!
//! Key details:
//! - Expected output is what PHP 8.5 prints for the same script; each case iterates, counts,
//!   re-serializes and destroys what it got, so a null vtable slot or an uninitialized typed
//!   storage property fails the case instead of passing silently.
//! - `SplFixedArray`, `SplDoublyLinkedList`, `SplQueue` and `SplStack` came back with their payload
//!   dropped or a null `getIterator()` slot (a crash on the first `foreach`) when the program never
//!   named the class; `ArrayObject`, `ArrayIterator`, `SplObjectStorage`, `SplMinHeap` and
//!   `SplPriorityQueue` came back with uninitialized storage where PHP throws or builds an object.

use crate::support::*;

/// Every internal SPL container against the payload shapes the audit listed, byte for byte
/// against PHP 8.5: empty payloads, wrong member types, odd/non-object storage pairs, forged
/// heaps, huge counts, truncation, bad back-references, and the classes PHP refuses.
#[test]
fn test_unserialize_internal_spl_containers_match_php() {
    let out = compile_and_run(
        r##"<?php
$cases = [
 'fixed empty' => 'O:13:"SplFixedArray":0:{}',
 'fixed two' => 'O:13:"SplFixedArray":2:{i:0;i:5;i:1;i:6;}',
 'fixed C' => 'C:13:"SplFixedArray":0:{}',
 'ao empty' => 'O:11:"ArrayObject":0:{}',
 'ao ok' => 'O:11:"ArrayObject":4:{i:0;i:0;i:1;a:2:{i:0;i:1;i:1;i:2;}i:2;a:0:{}i:3;N;}',
 'ao keys' => 'O:11:"ArrayObject":4:{i:0;i:2;i:1;a:2:{s:1:"a";i:1;s:1:"b";i:2;}i:2;a:0:{}i:3;N;}',
 'ao flags type' => 'O:11:"ArrayObject":4:{i:0;s:1:"x";i:1;a:0:{}i:2;a:0:{}i:3;N;}',
 'ao storage type' => 'O:11:"ArrayObject":4:{i:0;i:0;i:1;i:5;i:2;a:0:{}i:3;N;}',
 'ao three' => 'O:11:"ArrayObject":3:{i:0;i:0;i:1;a:0:{}i:2;a:0:{}}',
 'ao dup keys' => 'O:11:"ArrayObject":4:{i:0;i:0;i:1;a:2:{i:0;i:1;i:0;i:2;}i:2;a:0:{}i:3;N;}',
 'ao truncated' => 'O:11:"ArrayObject":4:{i:0;i:0;i:1;a:2:{i:0;i:1;',
 'ao huge count' => 'O:11:"ArrayObject":99999999999:{i:0;i:0;}',
 'ao bad ref' => 'O:11:"ArrayObject":4:{i:0;i:0;i:1;R:5;i:2;a:0:{}i:3;N;}',
 'ai empty' => 'O:13:"ArrayIterator":0:{}',
 'ai ok' => 'O:13:"ArrayIterator":4:{i:0;i:0;i:1;a:2:{i:0;i:1;i:1;i:2;}i:2;a:0:{}i:3;N;}',
 'sos empty' => 'O:16:"SplObjectStorage":0:{}',
 'sos ok' => 'O:16:"SplObjectStorage":2:{i:0;a:0:{}i:1;a:0:{}}',
 'sos odd' => 'O:16:"SplObjectStorage":2:{i:0;a:1:{i:0;i:1;}i:1;a:0:{}}',
 'sos non-object' => 'O:16:"SplObjectStorage":2:{i:0;a:2:{i:0;i:1;i:1;i:2;}i:1;a:0:{}}',
 'sos with object' => 'O:16:"SplObjectStorage":2:{i:0;a:2:{i:0;O:8:"stdClass":0:{}i:1;s:4:"info";}i:1;a:0:{}}',
 'dll empty' => 'O:19:"SplDoublyLinkedList":0:{}',
 'dll ok' => 'O:19:"SplDoublyLinkedList":3:{i:0;i:0;i:1;a:2:{i:0;i:1;i:1;i:2;}i:2;a:0:{}}',
 'dll flags type' => 'O:19:"SplDoublyLinkedList":3:{i:0;s:1:"x";i:1;a:0:{}i:2;a:0:{}}',
 'queue empty' => 'O:8:"SplQueue":0:{}',
 'queue ok' => 'O:8:"SplQueue":3:{i:0;i:4;i:1;a:2:{i:0;i:1;i:1;i:2;}i:2;a:0:{}}',
 'stack empty' => 'O:8:"SplStack":0:{}',
 'stack ok' => 'O:8:"SplStack":3:{i:0;i:6;i:1;a:3:{i:0;i:1;i:1;i:2;i:2;i:3;}i:2;a:0:{}}',
 'minheap empty' => 'O:10:"SplMinHeap":0:{}',
 'minheap old shape' => 'O:10:"SplMinHeap":3:{i:0;i:0;i:1;a:0:{}i:2;a:0:{}}',
 'minheap ok' => 'O:10:"SplMinHeap":2:{i:0;a:0:{}i:1;a:2:{s:5:"flags";i:0;s:13:"heap_elements";a:3:{i:0;i:2;i:1;i:5;i:2;i:9;}}}',
 'maxheap ok' => 'O:10:"SplMaxHeap":2:{i:0;a:0:{}i:1;a:2:{s:5:"flags";i:0;s:13:"heap_elements";a:3:{i:0;i:9;i:1;i:5;i:2;i:2;}}}',
 'minheap bad elements' => 'O:10:"SplMinHeap":2:{i:0;a:0:{}i:1;a:2:{s:5:"flags";i:0;s:13:"heap_elements";i:5;}}',
 'pq empty' => 'O:16:"SplPriorityQueue":0:{}',
 'pq ok' => 'O:16:"SplPriorityQueue":2:{i:0;a:0:{}i:1;a:2:{s:5:"flags";i:1;s:13:"heap_elements";a:2:{i:0;a:2:{s:4:"data";s:1:"b";s:8:"priority";i:7;}i:1;a:2:{s:4:"data";s:1:"a";s:8:"priority";i:3;}}}}',
 'pq bad element' => 'O:16:"SplPriorityQueue":2:{i:0;a:0:{}i:1;a:2:{s:5:"flags";i:1;s:13:"heap_elements";a:1:{i:0;i:5;}}}',
 'closure' => 'O:7:"Closure":0:{}',
 'generator' => 'O:9:"Generator":0:{}',
 'array count' => 'a:99999999999:{i:0;i:1;}',
];
foreach ($cases as $name => $payload) {
  echo $name, ": ";
  try {
    $r = @unserialize($payload);
    if ($r === false) { echo "false\n"; continue; }
    echo get_class($r);
    if ($r instanceof SplHeap || $r instanceof SplPriorityQueue) {
      echo " count=", count($r), " items=";
      $copy = clone $r;
      while (!$copy->isEmpty()) { echo json_encode($copy->extract()), ","; }
    } else {
      if ($r instanceof Countable) { echo " count=", count($r); }
      if ($r instanceof Traversable) {
        echo " items=";
        foreach ($r as $k => $v) { echo $k, "=>", is_object($v) ? get_class($v) : json_encode($v), ","; }
      }
    }
    echo " reserialize=", strlen(serialize($r)) > 0 ? "ok" : "empty";
    $r = null;
    echo "\n";
  } catch (Throwable $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
  }
}
"##,
    );
    assert_eq!(
        out,
        r##"fixed empty: SplFixedArray count=0 items= reserialize=ok
fixed two: SplFixedArray count=2 items=0=>5,1=>6, reserialize=ok
fixed C: SplFixedArray count=0 items= reserialize=ok
ao empty: UnexpectedValueException: Incomplete or ill-typed serialization data
ao ok: ArrayObject count=2 items=0=>1,1=>2, reserialize=ok
ao keys: ArrayObject count=2 items=a=>1,b=>2, reserialize=ok
ao flags type: UnexpectedValueException: Incomplete or ill-typed serialization data
ao storage type: InvalidArgumentException: Passed variable is not an array or object
ao three: ArrayObject count=0 items= reserialize=ok
ao dup keys: ArrayObject count=1 items=0=>2, reserialize=ok
ao truncated: false
ao huge count: false
ao bad ref: false
ai empty: UnexpectedValueException: Incomplete or ill-typed serialization data
ai ok: ArrayIterator count=2 items=0=>1,1=>2, reserialize=ok
sos empty: UnexpectedValueException: Incomplete or ill-typed serialization data
sos ok: SplObjectStorage count=0 items= reserialize=ok
sos odd: UnexpectedValueException: Odd number of elements
sos non-object: UnexpectedValueException: Non-object key
sos with object: SplObjectStorage count=1 items=0=>stdClass, reserialize=ok
dll empty: UnexpectedValueException: Incomplete or ill-typed serialization data
dll ok: SplDoublyLinkedList count=2 items=0=>1,1=>2, reserialize=ok
dll flags type: UnexpectedValueException: Incomplete or ill-typed serialization data
queue empty: UnexpectedValueException: Incomplete or ill-typed serialization data
queue ok: SplQueue count=2 items=0=>1,1=>2, reserialize=ok
stack empty: UnexpectedValueException: Incomplete or ill-typed serialization data
stack ok: SplStack count=3 items=2=>3,1=>2,0=>1, reserialize=ok
minheap empty: Exception: Invalid serialization data for SplMinHeap object
minheap old shape: Exception: Invalid serialization data for SplMinHeap object
minheap ok: SplMinHeap count=3 items=2,5,9, reserialize=ok
maxheap ok: SplMaxHeap count=3 items=9,5,2, reserialize=ok
minheap bad elements: Exception: Invalid serialization data for SplMinHeap object
pq empty: Exception: Invalid serialization data for SplPriorityQueue object
pq ok: SplPriorityQueue count=2 items="b","a", reserialize=ok
pq bad element: Exception: Invalid serialization data for SplPriorityQueue object
closure: Exception: Unserialization of 'Closure' is not allowed
generator: Exception: Unserialization of 'Generator' is not allowed
array count: false
"##
    );
}

/// A list, queue or stack holding arrays and objects is accepted like php does: the elements read
/// back in order, re-serialize to the same payload and survive a second round trip.
#[test]
fn test_unserialize_spl_list_family_keeps_array_and_object_elements() {
    let out = compile_and_run(
        r##"<?php
class P { public $a = 0; }
$cases = [
 'dll mixed' => 'O:19:"SplDoublyLinkedList":3:{i:0;i:0;i:1;a:4:{i:0;i:1;i:1;a:2:{i:0;i:7;i:1;i:8;}i:2;s:2:"hi";i:3;O:1:"P":1:{s:1:"a";i:5;}}i:2;a:0:{}}',
 'queue mixed' => 'O:8:"SplQueue":3:{i:0;i:4;i:1;a:3:{i:0;a:1:{i:0;s:1:"x";}i:1;O:1:"P":1:{s:1:"a";i:6;}i:2;d:1.5;}i:2;a:0:{}}',
 'stack mixed' => 'O:8:"SplStack":3:{i:0;i:6;i:1;a:3:{i:0;a:0:{}i:1;O:1:"P":1:{s:1:"a";i:7;}i:2;N;}i:2;a:0:{}}',
 'dll nested' => 'O:19:"SplDoublyLinkedList":3:{i:0;i:0;i:1;a:2:{i:0;a:1:{i:0;a:1:{i:0;i:9;}}i:1;b:1;}i:2;a:0:{}}',
];
foreach ($cases as $name => $payload) {
  echo $name, ": ";
  try {
    $r = unserialize($payload);
    echo get_class($r), " count=", count($r), " items=";
    foreach ($r as $k => $v) { echo $k, "=>", json_encode($v), ","; }
    $s = serialize($r);
    echo " reserialize=", $s === $payload ? "same" : $s;
    $r2 = unserialize($s);
    echo " again=", count($r2);
    $r = null;
    echo "\n";
  } catch (Throwable $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
  }
}
"##,
    );
    assert_eq!(
        out,
        r##"dll mixed: SplDoublyLinkedList count=4 items=0=>1,1=>[7,8],2=>"hi",3=>{"a":5}, reserialize=same again=4
queue mixed: SplQueue count=3 items=0=>["x"],1=>{"a":6},2=>1.5, reserialize=same again=3
stack mixed: SplStack count=3 items=2=>null,1=>{"a":7},0=>[], reserialize=same again=3
dll nested: SplDoublyLinkedList count=2 items=0=>[[9]],1=>true, reserialize=same again=2
"##
    );
}

/// A container the program unserializes without ever naming it must be fully usable: the very
/// payload of the audit report, `O:13:"SplFixedArray":0:{}` followed by `foreach`, used to jump
/// through a null `getIterator()` slot, and a valid list payload lost its elements.
#[test]
fn test_unserialize_unnamed_spl_container_is_usable() {
    let out = compile_and_run(
        r#"<?php
$s = $argc > 5 ? 'x' : 'O:13:"SplFixedArray":0:{}';
$r = unserialize($s);
echo get_class($r), count($r);
foreach ($r as $v) { echo "never"; }
$d = unserialize($argc > 5 ? 'x' : 'O:19:"SplDoublyLinkedList":3:{i:0;i:0;i:1;a:2:{i:0;i:1;i:1;i:2;}i:2;a:0:{}}');
echo "|", count($d), "|";
foreach ($d as $v) { echo $v; }
$q = new SplQueue(); $q->enqueue(7); $q->enqueue(8);
$e = unserialize(serialize($q));
echo "|", get_class($e), count($e), "|", $e->dequeue();
"#,
    );
    assert_eq!(out, "SplFixedArray0|2|12|SplQueue2|7");
}
