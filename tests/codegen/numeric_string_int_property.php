class NsT { public int $i = 0; public ?int $n = null; public int|string $u = 0; public float $f = 0.0; }
abstract class NsB {
    function set(NsT $o, string $k, mixed $v): void { $o->$k = $v; }
    function setN(NsT $o, mixed $v): void { $o->n = $v; }
}
class NsC extends NsB {}
function nsTry(callable $f): void {
    try { $f(); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
set_error_handler(function (int $no, string $msg): bool { echo "E$no: $msg\n"; return true; });
$c = new NsC();
$o = new NsT();
foreach ([
    "12", "-7", " 5", "5 ", "1.0", "1.5", "1e3", "-2.5e1", "0.0", ".5", "12abc", "abc", "", "0x1A", "1e19",
    "9007199254740991", "9007199254740992", "9007199254740993", "-9007199254740991", "-9007199254740992",
    "-9007199254740993",
] as $s) {
    echo "[", $s, "]\n";
    nsTry(function () use ($c, $o, $s) { $c->set($o, "i", $s); var_dump($o->i); });
    nsTry(function () use ($c, $o, $s) { $c->setN($o, $s); var_dump($o->n); });
}
$c->set($o, "u", "7");
var_dump($o->u);
$c->set($o, "f", "2.5");
var_dump($o->f);
