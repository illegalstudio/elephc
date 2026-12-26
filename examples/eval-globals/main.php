<?php
$score = 10;

function apply_bonus() {
    global $score;

    if ($score < 0) {
        echo "unexpected\n";
    }

    eval('global $score; $score = $score + 5;');
}

// Superglobals need no `global` statement, inside eval as anywhere else.
function describe_run() {
    eval('echo "arguments=" . $_SERVER["argc"] . "\n";');
}

// A compiled function called by eval'd code shares the same globals with it.
function double_score() {
    global $score;
    $score *= 2;
}

function run_fragment(string $code) {
    eval($code);
}

apply_bonus();
echo "score=" . $score . "\n";
describe_run();
run_fragment($argc > 0 ? 'global $score; double_score(); echo "doubled=$score\n";' : '');
echo "score=" . $score . "\n";
