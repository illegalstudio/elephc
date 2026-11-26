<?php
// A by-reference callee reached through a callable resolved only at run time writes through the
// element, property or static property it was handed. No SimpleXMLElement is involved.
final class Box { public $items = [[1, 'two', [3]]]; public $p = 'x'; public static $s = 5; public ?int $typed = 7; public int $strict = 1; }
final class R { public function __construct(public readonly int $x = 1) {} }
final class Bag implements ArrayAccess {
    public array $d = ['k' => 'bag-k'];
    public function offsetExists(mixed $o): bool { return isset($this->d[$o]); }
    public function offsetGet(mixed $o): mixed { return $this->d[$o] ?? null; }
    public function offsetSet(mixed $o, mixed $v): void { $this->d[$o] = $v; }
    public function offsetUnset(mixed $o): void { unset($this->d[$o]); }
}
function show(mixed $v): string { return json_encode($v); }
function vref(&...$vs) { $vs[0] = 'w'; $vs[1] = 'w'; }
function named(&$a, &$b) { $a = 'A'; $b = 'B'; }
function pickKey(string $m, int $v): int { echo "[$m]"; return $v; }
function run(callable $bump, callable $set, callable $val, callable $vr, callable $nm, callable $boom) {
    $rows = [[1, 'two'], ['a']];
    $bump($rows[0][0]); $bump($rows[0][1]); $bump($rows[1][0]);
    echo show($rows), "\n";
    $bump($rows[5]);
    echo show($rows), "\n";
    $a = ['k' => 'v'];
    $bump($a['new']); $bump($a['k']);
    echo show($a), "\n";
    $ints = [1, 2, 3];
    $bump($ints[1]); $set($ints[2]);
    echo show($ints), "\n";
    $map = ['a' => 1];
    $bump($map['a']); $bump($map['b']);
    echo show($map), "\n";
    $o = new Box;
    $bump($o->items[0][0]); $bump($o->p); $bump($o->items[0][1]);
    echo show($o->items), $o->p, "\n";
    $bump(Box::$s);
    echo Box::$s, "\n";
    $set($o->items[0][2]);
    echo show($o->items), "\n";
    for ($i = 0; $i < 3; $i++) { $bump($rows[0][0]); }
    echo show($rows[0]), "\n";
    echo $val($rows[0][0]), show($rows[0]), "\n";
    $std = new stdClass; $std->n = 1;
    $bump($std->n); $bump($std->m);
    echo show($std), "\n";
    $bump($o->typed);
    echo show($o->typed), "\n";
    try { $set($o->strict); } catch (TypeError $e) { echo "TypeError\n"; }
    echo show($o->strict), "\n";
    $name = 'p';
    $bump($o->$name);
    echo $o->p, "\n";
    $arr = [1, 2, 3];
    $vr($arr[0], $arr[1]);
    echo show($arr), "\n";
    $nm(b: $arr[0], a: $arr[2]);
    echo show($arr), "\n";
    $bump($arr[pickKey('k', 2)]);
    echo show($arr), "\n";
    $bag = new Bag;
    $bump($bag['k']);
    echo show($bag->d), "\n";
    $r = new R(5);
    try { $bump($r->x); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    echo $r->x, "\n";
    $m = [[1]];
    $bump($m[0][0]); $bump($m[0][1]);
    echo show($m), "\n";
    for ($i = 0; $i < 2; $i++) {
        try { $boom($m[0][0]); } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
    }
    // A property bound by copy-in/write-back loses what a throwing callee wrote before it threw
    // (php keeps it): only elements, bound as real references, are exercised here.
    echo show($m), "\n";
}
run(
    static function (&$v) { if (is_int($v)) { $v++; } elseif (is_string($v)) { $v .= '!'; } else { $v = 'was-null'; } },
    static function (&$v) { $v = ['replaced']; },
    static fn ($v) => 'val:' . json_encode($v) . ' ',
    'vref', 'named',
    static function (&$v) { $v = 'before-throw'; throw new RuntimeException('boom'); }
);

// A property with a hook cannot be bound by reference: php throws when the argument is bound,
// whichever hook it has, and the hook does not run.
final class Hooked {
    private int $store = 1;
    public int $virt { get => $this->store; set { echo '[set]'; $this->store = $value; } }
    public int $getOnly { get => 5; }
    public int $backed = 2 { set { echo '[bset]'; $this->backed = $value; } }
    public int $plain = 3;
}
function hooks(callable $bump) {
    $h = new Hooked;
    foreach ([0, 1, 2] as $i) {
        try {
            if ($i === 0) { $bump($h->virt); } elseif ($i === 1) { $bump($h->getOnly); } else { $bump($h->backed); }
            echo "no error\n";
        } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    }
    $bump($h->plain);
    echo $h->plain, "\n";
}
hooks(static function (&$v) { $v = 9; });

// The same hooked and readonly properties named at run time are rejected when bound.
final class Frozen { public function __construct(public readonly int $fixed = 4, public int $free = 5, public $note = "n") {} }
function dynamicNames(callable $bump) {
    $h = new Hooked;
    $f = new Frozen;
    foreach (['virt', 'getOnly', 'backed', 'plain'] as $name) {
        try { $bump($h->$name); echo $name, '=', $h->$name, "\n"; }
        catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    }
    foreach (['fixed', 'free'] as $name) {
        try { $bump($f->$name); echo $name, '=', $f->$name, "\n"; }
        catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    }
}
dynamicNames(static function (&$v) { $v = 9; });

// What a callee wrote through a bound property or element before it threw is kept, as php's
// shared reference keeps it; the exception still propagates.
final class Thrown { public $p = 'x'; public int $n = 1; public static $s = 5; public $items = [[1, 2]]; public ?int $maybe = null; }
function writesThenThrows(callable $f) {
    $b = new Thrown;
    for ($i = 0; $i < 2; $i++) {
        try { $f($b->p); } catch (RuntimeException $e) { echo 'caught1 '; }
        try { $f($b->n); } catch (RuntimeException $e) { echo 'caught2 '; }
        try { $f(Thrown::$s); } catch (RuntimeException $e) { echo 'caught3 '; }
        try { $f($b->items[0][1]); } catch (RuntimeException $e) { echo 'caught4 '; }
        try { $f($b->maybe); } catch (RuntimeException $e) { echo 'caught5 '; }
    }
    echo json_encode([$b->p, $b->n, Thrown::$s, $b->items, $b->maybe]), "\n";
}
writesThenThrows(static function (&$v) { $v = $v === null ? 3 : (is_int($v) ? $v + 1 : 'w'); throw new RuntimeException('boom'); });
writesThenThrows(static function (&$v) { $v = $v === null ? 3 : (is_int($v) ? $v + 1 : 'w'); });
