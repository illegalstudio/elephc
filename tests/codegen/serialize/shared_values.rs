//! Purpose:
//! Checks the `r:` and `R:` markers `serialize()` writes for shared objects and references, and
//! the identity `unserialize()` rebuilds from them.
//!
//! Called from:
//! - The `serialize` codegen integration test module.
//!
//! Key details:
//! - The expected output was produced by the local `php` binary from the same source.
//! - Malformed back references are compared through `@unserialize()`.

use crate::support::*;

/// Verifies an object met twice is one object again, a cycle ends, and a back reference that names
/// no earlier value refuses the payload.
#[test]
fn test_serialize_keeps_shared_values_shared() {
    let out = compile_and_run(
        r##"<?php
class P { public $a; public $b; protected $c = 1; public ?P $next = null; }
$x = 1;
echo $s = serialize([&$x, &$x, 2]), "\n", json_encode(unserialize($s)), "\n";
$p = new P;
$p->a = 5;
$p->next = $p;
echo str_replace("\0", '~', $s = serialize($p)), "\n";
$u = unserialize($s);
$u->a = 'n';
var_dump($u->next === $u, $u->next->a);
$o = new P;
echo str_replace("\0", '~', $s = serialize([$o, $o, [$o], new ArrayObject([$o, 1])])), "\n";
$u = unserialize($s);
var_dump($u[0] === $u[1], $u[2][0] === $u[1], $u[3][0] === $u[0]);
$k = ['v' => 1];
echo str_replace("\0", '~', $s = serialize(['k' => &$k, 'r' => &$k, 'o' => $o, 'p' => $o])), "\n", json_encode(unserialize($s)), "\n";
foreach (['a:1:{i:0;R:5;}', 'r:1;', 'a:2:{i:0;i:1;i:1;R:9;}', 'a:1:{i:0;r:7;}'] as $bad) {
    var_dump(@unserialize($bad));
}
"##,
    );
    assert_eq!(
        out,
        r##"a:3:{i:0;i:1;i:1;R:2;i:2;i:2;}
[1,1,2]
O:1:"P":4:{s:1:"a";i:5;s:1:"b";N;s:4:"~*~c";i:1;s:4:"next";r:1;}
bool(true)
string(1) "n"
a:4:{i:0;O:1:"P":4:{s:1:"a";N;s:1:"b";N;s:4:"~*~c";i:1;s:4:"next";N;}i:1;r:2;i:2;a:1:{i:0;r:2;}i:3;O:11:"ArrayObject":4:{i:0;i:0;i:1;a:2:{i:0;r:2;i:1;i:1;}i:2;a:0:{}i:3;N;}}
bool(true)
bool(true)
bool(true)
a:4:{s:1:"k";a:1:{s:1:"v";i:1;}s:1:"r";R:2;s:1:"o";O:1:"P":4:{s:1:"a";N;s:1:"b";N;s:4:"~*~c";i:1;s:4:"next";N;}s:1:"p";r:4;}
{"k":{"v":1},"r":{"v":1},"o":{"a":null,"b":null,"next":null},"p":{"a":null,"b":null,"next":null}}
bool(false)
bool(false)
bool(false)
bool(false)
"##
    );
}
