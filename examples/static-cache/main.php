<?php

// Function `static` locals keep their value between calls, whatever the body
// stored last: a memo table, a lazily built object, or a reset to null.

function word_length(string $word): int {
    static $memo = [];
    static $misses = 0;
    if (!isset($memo[$word])) {
        $misses++;
        $memo[$word] = strlen($word);
    }
    return $memo[$word];
}

class Config {
    public function __construct(public array $values) {}
}

function config(bool $reload = false): Config {
    static $config = null;
    if ($reload) {
        $config = null;
    }
    if ($config === null) {
        echo "loading config\n";
        $config = new Config(["debug" => true]);
    }
    return $config;
}

function running_average(float $sample): float {
    static $total = 0;
    static $count = 0;
    $total = $total + $sample;
    $count++;
    return $total / $count;
}

foreach (["apple", "kiwi", "apple", "kiwi", "fig"] as $word) {
    echo $word, " => ", word_length($word), "\n";
}

var_dump(config()->values["debug"]);
var_dump(config() === config());
config(true);

foreach ([1.5, 2.5, 4.0] as $sample) {
    echo "average: ", running_average($sample), "\n";
}
