<?php
// File I/O operations

// Create the file only if it does not already exist.
$greeting = @fopen("greeting.txt", "x");
if (!is_resource($greeting)) {
    exit("Could not create greeting.txt\n");
}
fwrite($greeting, "Hello from elephc!\n");
fclose($greeting);

// Read it back
$content = file_get_contents("greeting.txt");
print $content;

// Read only part of a file: $offset starts the read, $length caps it,
// and a negative $offset counts back from the end of the file.
echo "Bytes 6-9: " . file_get_contents("greeting.txt", false, null, 6, 4) . "\n";
echo "Last line: " . file_get_contents("greeting.txt", false, null, -7);

// Check file properties
if (file_exists("greeting.txt")) {
    echo "File exists, size: " . filesize("greeting.txt") . " bytes\n";
}
if (is_file("greeting.txt")) {
    echo "It is a regular file\n";
}
if (is_readable("greeting.txt")) {
    echo "It is readable\n";
}

// fopen() failures return false
$missing = @fopen("missing.txt", "r");
if ($missing === false) {
    echo "Missing file open failed\n";
}

// Use fopen/fwrite/fclose for line-by-line writing
$f = fopen("numbers.txt", "w");
echo "Handle type: " . gettype($f) . "\n";
$i = 1;
while ($i <= 5) {
    fwrite($f, "Line " . $i . "\n");
    $i++;
}
fclose($f);

// Read file into array of lines
$lines = file("numbers.txt");
echo "Lines in file: " . count($lines) . "\n";

// Read line by line with fgets
$f = fopen("numbers.txt", "r");
while (!feof($f)) {
    $line = fgets($f);
    if (strlen($line) > 0) {
        echo "  " . trim($line) . "\n";
    }
}
fclose($f);

// Directory operations
mkdir("testdir");
if (is_dir("testdir")) {
    echo "Created directory\n";
}
rmdir("testdir");

// Copy and rename
copy("greeting.txt", "backup.txt");
rename("backup.txt", "archive.txt");
echo "Copied and renamed: " . file_get_contents("archive.txt");

// Var dump for debugging
var_dump(42);
var_dump("hello");
var_dump(true);
var_dump(3.14);

// Current working directory
$cwd = getcwd();
echo "Working in: " . $cwd . "\n";

// Temporary files and directory listing
$tmpDir = sys_get_temp_dir();
echo "Temp dir: " . $tmpDir . "\n";
$tmpFile = tempnam($tmpDir, "ele");
echo "Temp file: " . $tmpFile . "\n";
file_put_contents($tmpFile, "temporary\n");

$entries = scandir(".");
echo "Entries in cwd: " . count($entries) . "\n";

$context = stream_context_create();
mkdir("listing", 0755, false, $context);
file_put_contents("listing/one.txt", "1");
file_put_contents("listing/two.txt", "2");
echo "Listing: " . implode(", ", array_diff(scandir("listing"), [".", ".."])) . "\n";
echo "Reversed: " . implode(", ", scandir("listing", SCANDIR_SORT_DESCENDING)) . "\n";
unlink("listing/one.txt");
unlink("listing/two.txt", $context);
rmdir("listing", $context);

$matches = glob("*.txt");
echo "TXT matches: " . count($matches) . "\n";

// Cleanup
unlink("greeting.txt");
unlink("numbers.txt");
unlink("archive.txt");
unlink($tmpFile);
echo "Done!\n";
