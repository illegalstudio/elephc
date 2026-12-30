<?php
class P { public function __construct(public string $b) {} }
function trimTail(string $s): string { $t = substr($s, 0, -1); return $t; }
for ($i = 0; $i < 8; $i++) { $p = new P("abcdef"); echo trimTail($p->b); }
