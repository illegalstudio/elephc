<?php
// CSV round trip: fputcsv() writes records, fgetcsv() reads them back, and
// str_getcsv() parses a record that is already in memory.
//
// PHP 8.4+ deprecates leaving $escape out because its default will change;
// passing "" selects RFC 4180 behaviour (quotes are only ever doubled).

$path = "inventory.csv";
$out = fopen($path, "w");
fputcsv($out, ["sku", "name", "note"], ",", "\"", "");
fputcsv($out, ["A-1", "Bolt, hex", "fits M6"], ",", "\"", "");
fputcsv($out, ["B-7", "Washer \"flat\"", "two lines:\nsee spec"], ",", "\"", "");
fclose($out);

echo "--- file contents ---\n";
echo file_get_contents($path);

echo "--- rows read back ---\n";
$in = fopen($path, "r");
$header = fgetcsv($in, null, ",", "\"", "");
while (($row = fgetcsv($in, null, ",", "\"", "")) !== false) {
    // A quoted field may span lines; fgetcsv() keeps reading until it closes.
    echo $header[0], "=", $row[0], " | ", $header[1], "=", $row[1], " | ",
        $header[2], "=", str_replace("\n", "\\n", $row[2]), "\n";
}
fclose($in);
unlink($path);

echo "--- str_getcsv with custom controls ---\n";
$fields = str_getcsv("10;'semi;colon';'it''s'", ";", "'", "");
echo count($fields), " fields: ", implode(" / ", $fields), "\n";

// Tab-separated output with a Windows line ending.
$tsv = fopen("php://stdout", "w");
fputcsv($tsv, ["id", "label with space"], "\t", "\"", "", "\r\n");
fclose($tsv);
