<?php
// Globals and function statics shared through PHP references.

$settings = ["theme" => "light"];
$total = 0;

function report(): void
{
    global $settings, $total;
    echo $settings["theme"], " / ", $total, "\n";
}

function add(&$counter, int $amount): void
{
    $counter += $amount;
}

function apply_theme(array &$target, string $theme): void
{
    $target["theme"] = $theme;
}

// By-reference arguments reach the global that report() reads.
add($total, 5);
apply_theme($settings, "dark");
report();                        // dark / 5

// An alias and an array element share the same value.
$alias = &$total;
$tracked = ["total" => &$total];
$alias += 10;
$tracked["total"] *= 2;
report();                        // dark / 30

// A static keeps what a reference wrote during an earlier call.
function visits(): int
{
    static $count = 0;
    $counter = &$count;
    $counter++;
    return $count;
}

visits();
visits();
echo "visits: ", visits(), "\n"; // visits: 3

// Removing the global leaves its other references alone.
function forget_total(): void
{
    unset($GLOBALS["total"]);
}

forget_total();
$total = 1;
report();                        // dark / 1
echo "alias: ", $alias, "\n";    // alias: 30
