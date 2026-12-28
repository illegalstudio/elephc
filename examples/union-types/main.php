<?php

function show_union_state() {
    ?int $count = null;
    echo $count ?? 41;
    echo ":";

    int|string $status = "ready";
    echo gettype($status);
    echo ":";
    echo $status;
}

// `int|false` is PHP's classic "index, or false when not found" return shape.
function index_of(string $haystack, string $needle): int|false {
    return strpos($haystack, $needle);
}

// `string|null` is identical to the nullable shorthand `?string`.
function trimmed_or_null(string $value): string|null {
    $value = trim($value);
    return $value === "" ? null : $value;
}

// Called through `array_map()`, a union converts like a direct call: "5" becomes int 5 and
// "2.5" float 2.5.
function numeric(int|float $x): int|float {
    return $x;
}

show_union_state();
echo ":";
$pos = index_of("elephant", "ph");
echo $pos === false ? "miss" : $pos;
echo ":";
echo trimmed_or_null("  hi  ") ?? "none";
echo ":";
echo trimmed_or_null("   ") ?? "none";
echo "\n";
$inputs = $argc > 0 ? ["5", "2.5", 7] : [];
foreach (array_map('numeric', $inputs) as $number) {
    echo gettype($number), " ", $number, "\n";
}
