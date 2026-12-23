<?php

// Decoded JSON and untyped constructor parameters hand back `mixed`. PHP lets such a value
// reach an `array` parameter and checks at run time that it really is an array.

final class Report {
    public function __construct(private array $rows) {}

    public function total(): int { return array_sum($this->rows); }
}

// `$rows` has no type and no default, so it is `mixed`; the parent constructor checks it.
final class LooseReport extends RuntimeException {
    public Report $report;

    public function __construct($rows, $message, $previous) {
        parent::__construct($message, 0, $previous);
        $this->report = new Report($rows);
    }
}

function average(array $values): float {
    return $values === [] ? 0.0 : array_sum($values) / count($values);
}

function describe(?array $tags): string {
    return $tags === null ? "untagged" : implode(", ", $tags);
}

$payload = json_decode('{"scores":[8,9,10],"tags":["fast","native"],"owner":"ada"}', true);

echo average($payload["scores"]), "\n";
echo describe($payload["tags"]), "\n";
echo describe($payload["missing"] ?? null), "\n";

try {
    echo average($payload["owner"]), "\n";
} catch (TypeError $e) {
    echo explode(", called in", $e->getMessage())[0], "\n";
}

$loose = new LooseReport($payload["scores"], "weekly", new LogicException("stale cache"));
echo $loose->getMessage(), " ", $loose->report->total(), " ", $loose->getPrevious()->getMessage(), "\n";

try {
    new LooseReport($payload["owner"], "broken", null);
} catch (TypeError $e) {
    echo explode(", called in", $e->getMessage())[0], "\n";
}

try {
    new LooseReport([1], "chained", "not an exception");
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

// The same check guards an `array` return and an `iterable` parameter.
function decodeList(string $json): array {
    return json_decode($json, true);
}

function joinAll(iterable $items): string {
    $out = "";
    foreach ($items as $item) { $out .= "[" . $item . "]"; }
    return $out;
}

echo joinAll(decodeList('["x","y"]')), " ", joinAll($payload["tags"]), "\n";
foreach (['3', '"text"'] as $json) {
    try {
        echo joinAll(json_decode($json, true)), decodeList($json), "\n";
    } catch (TypeError $e) {
        echo explode(", called in", $e->getMessage())[0], "\n";
    }
}
try {
    decodeList('false');
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
