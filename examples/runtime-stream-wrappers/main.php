<?php
// compress.zlib://, compress.bzip2:// and php://filter URLs open at run time, so a
// program can build the URL from data instead of writing it as a literal.

$text = "Stream wrappers decode while they read.\nEach line arrives already decoded.\n";
file_put_contents("wrappers-example.txt", $text);

// A gzip file is a 10-byte header, a raw deflate body, then the CRC-32 and the length.
$gzip = "\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03" . gzdeflate($text)
    . pack("V", crc32($text)) . pack("V", strlen($text));
file_put_contents("wrappers-example.gz", $gzip);

$filters = ["string.toupper", "string.rot13|string.toupper", "convert.base64-encode"];
foreach ($filters as $filter) {
    $url = "php://filter/read=" . $filter . "/resource=wrappers-example.txt";
    echo $filter, ": ", strtok(file_get_contents($url), "\n"), "\n";
}

// Wrappers nest: the filter reads the gzip file through compress.zlib://.
$scheme = "compress.zlib";
$decoded = file_get_contents("php://filter/read=string.toupper/resource=" . $scheme . "://wrappers-example.gz");
echo "nested: ", strtok($decoded, "\n"), "\n";

// fopen() returns an ordinary stream over the decoded bytes.
$handle = fopen($scheme . "://wrappers-example.gz", "r");
while (($line = fgets($handle)) !== false) {
    echo "line: ", $line;
}
fclose($handle);

// The other path readers open the same URLs, and scheme names ignore ASCII case.
$url = strtoupper($scheme) . "://wrappers-example.gz";
echo "file(): ", count(file($url)), " lines\n";
echo "hash_file(): ", hash_file("crc32b", $url) === hash("crc32b", $text) ? "matches" : "differs", "\n";
echo "readfile(): ";
readfile("php://filter/read=string.toupper/resource=" . $url);

unlink("wrappers-example.txt");
unlink("wrappers-example.gz");
