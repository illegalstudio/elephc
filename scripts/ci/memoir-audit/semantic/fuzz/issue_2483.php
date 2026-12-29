<?php
function k(array $p, string $s): ?string {
    foreach ($p as $re => $cb) {
        $s = preg_replace_callback(
            (string) $re,
            function (array $m) use ($cb) { return (string) call_user_func($cb, $m); },
            $s
        );
    }
    return $s;
}
for ($i = 0; $i < 50; $i++) { $r = k(['/a/' => fn($m) => 'X'], 'aab'); }
echo $r;
