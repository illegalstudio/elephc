<?php

// Some builtins have no implementation inside the eval interpreter. When eval'd
// code calls one, elephc runs the same native routine compiled code uses, so the
// result is identical on both sides.

/** Runs a fragment whose source is only known at run time. */
function evaluate(string $code): mixed
{
    return eval($code);
}

// The fragments are built at run time, so the interpreter executes them.
$word = count($argv) > 1 ? $argv[1] : "kitten";

// Compiled code and eval'd code agree.
echo "compiled: ", levenshtein($word, "sitting"), "\n";
echo "eval:     ", evaluate('return levenshtein("' . $word . '", "sitting");'), "\n";

// Natural ordering, phonetic keys and version comparison.
echo evaluate('return strnatcmp("img12.png", "img10.png");'), "\n";
echo evaluate('return soundex("Robert") . " " . metaphone("Thompson");'), "\n";
echo evaluate('return version_compare("8.4.0", "8.5.0", "<") ? "older" : "newer";'), "\n";

// strtok() keeps its position between calls made from the same fragment.
echo evaluate('$parts = []; for ($t = strtok("a,b;c", ",;"); $t !== false; $t = strtok(",;")) { $parts[] = $t; } return implode(" ", $parts);'), "\n";

// Callbacks may be function names or closures.
echo evaluate('return json_encode(array_diff_ukey(["a" => 1, "b" => 2], ["A" => 9], "strcasecmp"));'), "\n";
echo evaluate('return array_find_key([3, 8, 12], function ($v) { return $v > 5; });'), "\n";

// They are also callables by name.
echo evaluate('return call_user_func("str_increment", "Az");'), "\n";
