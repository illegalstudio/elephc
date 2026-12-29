<?php
class Item {
    public function __construct(public string $v) {}
}

class Holder {
    public $slot;
}

function pick(int $i): mixed {
    return $i >= 0 ? new Item("x") : null;
}

$total = 0;
for ($i = 0; $i < 200; $i++) {
    $h = new Holder();
    $h->slot = new Item("seed");
    $h->slot = pick($i);
    $total = $total + strlen($h->slot->v);
}
echo $total, "\n";
