<?php
// Keep callback-capable cleanup represented alongside the closed-program fast paths.
class RetiredValue {
    public static int $released = 0;
    public function __construct(public string $value) {}
    public function __destruct() { self::$released++; }
}
$n = (int)$argv[1];
$start = hrtime(true);
for ($i = 0; $i < $n; $i++) {
    $value = new RetiredValue(str_repeat('x', 16));
}
unset($value);
$elapsed = hrtime(true) - $start;
echo $elapsed, "\n", RetiredValue::$released, "\n";
