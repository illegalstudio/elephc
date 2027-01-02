<?php
// Array operations

$numbers = [64, 25, 12, 89, 37, 41];
echo "Numbers: ";
foreach ($numbers as $n) {
    echo $n . " ";
}
echo "\n";
echo "Count: " . count($numbers) . "\n";

// Find max
function find_max($arr) {
    $max = $arr[0];
    $i = 1;
    while ($i < count($arr)) {
        if ($arr[$i] > $max) {
            $max = $arr[$i];
        }
        $i++;
    }
    return $max;
}

echo "Max: " . find_max($numbers) . "\n";

// Sum
function sum($arr) {
    $total = 0;
    foreach ($arr as $v) {
        $total += $v;
    }
    return $total;
}

echo "Sum: " . sum($numbers) . "\n";
echo "array_sum: " . array_sum($numbers) . "\n";
echo "array_product([2,3,4]): " . array_product([2, 3, 4]) . "\n";

// Turn aggregate conversion warnings into exceptions while retaining source ownership.
set_error_handler(function(int $level, string $message): bool {
    throw new RuntimeException($message);
});
try {
    array_sum([str_repeat("invalid", 3)]);
} catch (RuntimeException $error) {
    echo "Rejected non-numeric total\n";
}
restore_error_handler();

$numbers[2] += 8;
$numbers[3] >>= 1;
echo "Adjusted slots: " . $numbers[2] . ", " . $numbers[3] . "\n";

// Build array dynamically
$squares = [1];
for ($i = 2; $i <= 5; $i++) {
    $squares[] = $i * $i;
}

echo "Squares: ";
foreach ($squares as $s) {
    echo $s . " ";
}
echo "\n";

$range = range(3, 7);
// An append update starts a fresh counter, not the last element of the list.
$batchCounts = [];
$batchCounts[] += 3;
echo "New batch counter: ", ++$batchCounts[], "\n";
echo "Batch counts: ", implode(", ", $batchCounts), "\n";

// An alias of variadic reference arguments still updates the caller's original labels.
function mark_reviewed(&...$labels): void
{
    $reviewLabels =& $labels;
    $reviewLabels[1] .= " (reviewed)";
}
$firstLabel = "first";
$secondLabel = "second";
mark_reviewed($firstLabel, $secondLabel);
echo "Labels: ", $firstLabel, ", ", $secondLabel, "\n";

echo "Range 3..7: ";
foreach ($range as $value) {
    echo $value . " ";
}
echo "\n";

$slice = array_slice($numbers, 1, 3);
echo "Slice [1,3): ";
foreach ($slice as $value) {
    echo $value . " ";
}
echo "\n";

// array_push() takes any number of values and returns the new element count, so a growing
// list needs one call rather than one per element.
$stack = [1];
$size = array_push($stack, 2, 3, 4);
echo "Pushed: " . implode(", ", $stack) . " (now " . $size . " elements)\n";
// The same slice works on a string array, whose elements are wider than a scalar slot. The
// result owns its own copy of every string, so writing into it leaves the source alone.
$names = ["Ada", "Grace", "Linus", "Barbara"];
$middle = array_slice($names, 1, 2);
$middle[0] = "GRACE";
echo "Sliced names: " . implode(", ", $middle) . " (source still " . implode(", ", $names) . ")\n";

// A PHP array can keep string keys and still append at its next free integer key.
$associative = ["label" => "values", 5 => "first"];
$size = array_push($associative, "next");
echo "Associative push: ";
foreach ($associative as $key => $value) {
    echo $key . "=" . $value . " ";
}
echo "(now " . $size . " elements)\n";

// With no values, array_push() reports the current count and leaves the hash untouched.
$before = count($associative);
$size = array_push($associative);
echo "Zero-value push: " . $before . " -> " . $size . " elements\n";

// array_splice() removes a window IN PLACE and returns what it removed; the optional
// fourth argument is spliced in where the removed window was, so the array can grow.
$queue = [10, 20, 30, 40, 50];
$removed = array_splice($queue, 1, 2, [21, 22, 23]);
echo "Spliced queue: ";
foreach ($queue as $value) {
    echo $value . " ";
}
echo "(removed " . count($removed) . ")\n";

// The same works on a string array, whose elements are wider than a scalar slot, and the
// replacement may change the element type: PHP just makes the array heterogeneous.
$words = ["alpha", "beta", "gamma", "delta"];
$cut = array_splice($words, 1, 2, ["BETA"]);
echo "Spliced words: " . implode(", ", $words) . " (removed " . implode(", ", $cut) . ")\n";

$mixed = [1, 2, 3];
array_splice($mixed, 1, 1, ["two", 2.5]);
echo "Promoted: " . implode(", ", $mixed) . "\n";

// The replacement may even be the receiver itself. PHP evaluates it into its own array
// BEFORE the removal runs, so what gets spliced in is the array as it was on the way in --
// not the shortened one the removal leaves behind.
$self = [1, 2, 3];
array_splice($self, 1, 1, $self);
echo "Self-spliced: " . implode(", ", $self) . "\n";

// A by-reference parameter is the caller's storage, so a builtin that relocates the array
// while prepending still reaches the original variable.
function prepend_all(array &$target): void
{
    array_unshift($target, 9, 8, 7, 6, 5, 4, 3, 2, 1);
}
$counts = [100, 200];
prepend_all($counts);
echo "Unshifted: " . implode(",", $counts) . "\n";

// unset() removes a key without renumbering: the array keeps its other keys (a hole)
unset($squares[1]);
echo "After unset(squares[1]): ";
foreach ($squares as $k => $v) {
    echo "$k=>$v ";
}
echo "\n";

$reversed = array_reverse($numbers);
echo "Reversed: ";
foreach ($reversed as $value) {
    echo $value . " ";
}
echo "\n";

$padded = array_pad([1, 2], 5, 9);
echo "Padded: ";
foreach ($padded as $value) {
    echo $value . " ";
}
echo "\n";

$dupes = [1, 2, 2, 3, 3, 4];
$unique = array_unique($dupes);
echo "Unique: ";
foreach ($unique as $value) {
    echo $value . " ";
}
echo "\n";

// PHP array union: left numeric keys win, missing right keys are appended
$union = [10, 20] + [99, 88, 77];
echo "Union: ";
foreach ($union as $value) {
    echo $value . " ";
}
echo "\n";

// List unpacking
[$first, $second] = [$numbers[0], $numbers[1]];
echo "First two: " . $first . ", " . $second . "\n";

[$first, , $third] = [$numbers[0], $numbers[1], $numbers[2]];
echo "Skipped middle: " . $first . ", " . $third . "\n";

[[$top_left, $top_right], [$bottom_left, $bottom_right]] = [[1, 2], [3, 4]];
echo "Nested: " . $top_left . $top_right . $bottom_left . $bottom_right . "\n";

["name" => $person, "role" => $role] = ["role" => "admin", "name" => "Ada"];
echo "Keyed: " . $person . " is " . $role . "\n";

$picked = [0];
[$picked[0], $picked[]] = [7, 8];
echo "Targets: " . $picked[0] . ", " . $picked[1] . "\n";

// Heterogeneous indexed arrays widen to mixed payloads
$mixed = [1, "two"];
$mixed[] = true;
echo "Mixed indexed: ";
foreach ($mixed as $value) {
    echo $value . " ";
}
echo "\n";

// array_column on associative rows
$users = [
    ["name" => "Ada", "score" => 10],
    ["name" => "Linus", "score" => 12],
    ["name" => "Grace", "score" => 8],
];
$names = array_column($users, "name");
echo "Names: ";
foreach ($names as $name) {
    echo $name . " ";
}
echo "\n";

// Key sorting updates a row inside a declared array property without changing its aliases.
class ScoreReport {
    public array $rows = ["scores" => ["Linus" => 12, "Ada" => 10]];
}
$report = new ScoreReport();
$unsorted = $report->rows;
ksort($report->rows["scores"]);
echo "Sorted names: " . implode(", ", array_keys($report->rows["scores"])) . "\n";
echo "Original order: " . implode(", ", array_keys($unsorted["scores"])) . "\n";
$selectedScore = array_find(
    $report->rows["scores"],
    static fn(int $score, string $name): bool => $score >= 12 && $name === "Linus",
);
echo "Selected score: " . $selectedScore . "\n";
// array_find_key() answers with the key of the first match instead of its value.
$firstTenOrMore = array_find_key($report->rows["scores"], static fn(int $score): bool => $score >= 10);
echo "First name with 10 or more: " . $firstTenOrMore . "\n";
// array_change_key_case() folds string keys; lookups can then ignore the original spelling.
$byLowerName = array_change_key_case($report->rows["scores"], CASE_LOWER);
echo "Score of ada: " . $byLowerName["ada"] . "\n";
echo "Upper-case names: " . implode(", ", array_keys(array_change_key_case($byLowerName, CASE_UPPER))) . "\n";

// Filtering keeps names as keys, and the callback can be omitted to remove empty values.
$highScores = array_filter($report->rows["scores"], static fn(int $score): bool => $score >= 12);
echo "High scorers: " . implode(", ", array_keys($highScores)) . "\n";
// A filter value makes array_keys() answer with every key that holds it.
$votes = ["Ada" => "yes", "Linus" => "no", "Grace" => "yes"];
echo "Voted yes: " . implode(", ", array_keys($votes, "yes", true)) . "\n";
$details = array_filter(["name" => "Ada", "nickname" => "", "language" => "PHP"]);
echo "Available details: " . implode(", ", array_keys($details)) . "\n";

// Elephc currently supports the two-array form of comparator set operations.
// Both functions cast the callback result to int and preserve keys from the first array.
function compare_languages(string $left, string $right): int {
    return strcmp(strtolower($left), strtolower($right));
}
$available = ["primary" => "PHP", 7 => "Rust", "target" => "ARM64"];
$used = ["php", "arm64"];
$unused = array_udiff($available, $used, "compare_languages");
$matched = array_uintersect($available, $used, compare_languages(...));
echo "Unused language keys: " . implode(", ", array_keys($unused)) . "\n";
echo "Matched language keys: " . implode(", ", array_keys($matched)) . "\n";

// The keyed variants also take a comparator for the keys, the values, or both.
$defaults = ["Host" => "localhost", "Port" => "8080", "Debug" => "off"];
$overrides = ["host" => "example.test", "DEBUG" => "off"];
$notOverridden = array_diff_ukey($defaults, $overrides, "strcasecmp");
$sameSetting = array_uintersect_uassoc($defaults, $overrides, "strcmp", "strcasecmp");
echo "Settings left at default: " . implode(", ", array_keys($notOverridden)) . "\n";
echo "Settings repeated unchanged: " . implode(", ", array_keys($sameSetting)) . "\n";

// String array
$langs = ["PHP", "Rust", "ARM64"];
echo "Compiled " . $langs[0] . " to " . $langs[2] . " with " . $langs[1] . "\n";

// An unkeyed value after a spread uses the next integer key at runtime.
$spread_keys = ["label" => "values", ...[3, 4], 5];
echo "Spread keys: ";
foreach ($spread_keys as $key => $value) {
    echo $key . "=" . $value . " ";
}
echo "\n";

// sort() and rsort() order float elements as numbers, not as the bit patterns behind
// them -- which is what puts the negatives in the right place.
$temps = [3.5, -7.75, 0.0, 1.25, -0.5];
sort($temps);
echo "\nColdest first: ";
foreach ($temps as $t) { echo $t, " "; }
rsort($temps);
echo "\nWarmest first: ";
foreach ($temps as $t) { echo $t, " "; }
echo "\n";

// The string-array builtins of #675: reverse, pad, merge and diff all accept
// an indexed array<string> and keep each survivor's original key.
$words = ["alpha", "bravo", "charlie", "delta"];
echo "reverse: " . implode(",", array_reverse($words)) . "\n";
echo "pad: " . implode(",", array_pad($words, 6, "x")) . "\n";
echo "merge: " . implode(",", array_merge($words, ["echo", "foxtrot"])) . "\n";
echo "diff: " . implode(",", array_diff($words, ["bravo", "delta"])) . "\n";
