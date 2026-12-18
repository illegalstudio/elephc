<?php
// A small command-line tool that reads its options with getopt().
//
//   ./getopt -v -o report.txt --mode=fast --tag a --tag b input.csv extra.csv
//
// -v is a flag, -o takes a value, --mode takes an optional (attached) value and
// --tag may be repeated. Everything from the first non-option argument on is left
// to the program: $rest is its index in $argv.

$options = getopt("vo:h", ["mode::", "tag:", "help"], $rest);

if (isset($options["h"]) || isset($options["help"])) {
    echo "usage: getopt [-v] [-o FILE] [--mode[=MODE]] [--tag TAG]... [FILE]...\n";
    exit(0);
}

$verbose = isset($options["v"]);
$output = $options["o"] ?? "stdout";
$mode = "normal";
if (isset($options["mode"])) {
    $mode = $options["mode"] === false ? "default" : $options["mode"];
}
$tags = $options["tag"] ?? [];
if (!is_array($tags)) {
    $tags = [$tags];
}

echo "verbose: ", $verbose ? "yes" : "no", "\n";
echo "output:  ", $output, "\n";
echo "mode:    ", $mode, "\n";
echo "tags:    ", count($tags) > 0 ? implode(", ", $tags) : "(none)", "\n";

$files = array_slice($argv, $rest);
echo "files:   ", count($files) > 0 ? implode(", ", $files) : "(none)", "\n";
