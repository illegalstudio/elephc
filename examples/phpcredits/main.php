<?php

// phpcredits() prints the credits of PHP's authors, as the PHP CLI does. The
// CREDITS_* flags select the sections; CREDITS_ALL is the default.

phpcredits(CREDITS_GROUP | CREDITS_QA);

// The output goes through output buffering like echo, so it can be captured.
ob_start();
phpcredits();
$credits = ob_get_clean();

$lines = explode("\n", trim($credits));
echo "\nThe full credits have ", count($lines), " lines.\n";
echo "The first module listed is: ", $lines[array_search("Module => Authors", $lines) + 1], "\n";
