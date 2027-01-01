<?php
// Renders snippet.php as an HTML page: the source coloured as PHP's highlight_file() colours
// it, under a dark theme set through the highlight.* directives, then its size once
// php_strip_whitespace() has removed the comments and folded the whitespace.
//
//   ./examples/source-highlight/main > snippet.html
//
// snippet.php sits beside this file, so it is found from any working directory; its #! line is
// skipped, as PHP skips it.

$theme = [
    "highlight.comment" => "#6A9955",
    "highlight.default" => "#9CDCFE",
    "highlight.html" => "#D4D4D4",
    "highlight.keyword" => "#C586C0",
    "highlight.string" => "#CE9178",
];
foreach ($theme as $directive => $colour) {
    ini_set($directive, $colour);
}

$html = highlight_file("snippet.php", true);
if ($html === false) {
    exit(1);
}
$source = file_get_contents(__DIR__ . "/snippet.php");
$stripped = php_strip_whitespace("snippet.php");

echo "<!DOCTYPE html>\n<html><body style=\"background: #1E1E1E\">\n";
echo $html, "\n";
printf("<p style=\"color: #D4D4D4\">%d bytes of source, %d without comments and spare whitespace</p>\n",
    strlen($source), strlen($stripped));
echo highlight_string('<?php echo "rendered by elephc";', true), "\n";
echo "</body></html>\n";
