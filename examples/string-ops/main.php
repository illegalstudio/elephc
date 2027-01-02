<?php
// String operations

$str = "Hello, World!";

// Searching
echo "--- Search ---\n";
echo "strpos: " . strpos($str, "World") . "\n";
// stripos()/strripos() are the case-insensitive twins of strpos()/strrpos();
// the optional $offset works the same way, negative values included
echo "stripos: " . stripos($str, "WORLD") . "\n";
echo "strripos: " . strripos($str, "O") . "\n";
echo "stripos(offset): " . stripos($str, "L", 4) . "\n";
echo "str_contains: " . (str_contains($str, "World") ? "yes" : "no") . "\n";
echo "str_starts_with: " . (str_starts_with($str, "Hello") ? "yes" : "no") . "\n";
echo "str_ends_with: " . (str_ends_with($str, "!") ? "yes" : "no") . "\n";

// Extracting
echo "\n--- Extract ---\n";
echo "strrchr(/): " . strrchr("/var/log/app.log", "/") . "\n";
echo "strspn(digits): " . strspn("2026-12-06", "0123456789") . "\n";
echo "strcspn(@): " . strcspn("user@example.com", "@") . "\n";
echo "substr(7): " . substr($str, 7) . "\n";
echo "substr(0, 5): " . substr($str, 0, 5) . "\n";
echo "strstr(@): " . strstr("user@example.com", "@") . "\n";
echo "stristr(world): " . stristr($str, "WORLD") . "\n";
echo "strpbrk(ow): " . strpbrk("hello world", "ow") . "\n";
echo "index[1]: " . $str[1] . "\n";
echo "index[-1]: " . $str[-1] . "\n";
// Reading past the end returns an empty string and warns on stderr:
// Warning: Uninitialized string offset 99
echo "index[99]: [" . $str[99] . "]\n";
// isset, empty, and ?? probe that same offset quietly.
echo "isset[99]: " . (isset($str[99]) ? "yes" : "no") . "\n";
echo "empty[99]: " . (empty($str[99]) ? "yes" : "no") . "\n";
echo "coalesce[99]: " . ($str[99] ?? "missing") . "\n";
// A float offset truncates toward zero, so 1.9 selects the same byte as 1
// and warns once on stderr: Warning: String offset cast occurred
echo "index[1.9]: " . $str[1.9] . "\n";
// Writing an offset replaces one byte; a copy keeps the old bytes, and writing past the
// end pads with spaces
$word = "hello";
$copy = $word;
$word[0] = "J";
$word[-1] = "y";
$word[7] = "!";
echo "offset write: [" . $word . "] copy: " . $copy . "\n";

// Case
echo "\n--- Case ---\n";
echo "strtolower: " . strtolower($str) . "\n";
echo "strtoupper: " . strtoupper($str) . "\n";
echo "ucfirst: " . ucfirst("hello") . "\n";
echo "lcfirst: " . lcfirst("HELLO") . "\n";

// Unicode product names and compact display labels
$product = "Straße 東京";
echo "Unicode uppercase: " . mb_strtoupper($product) . "\n";
echo "Unicode lowercase: " . mb_strtolower("ΑΘΗΝΑ") . "\n";
echo "Case-folded search key: " . mb_convert_case($product, MB_CASE_FOLD) . "\n";
echo "Display width: " . mb_strwidth($product) . "\n";
echo "Compact label: " . mb_strimwidth($product, 0, 9, "..") . "\n";
echo "Display name: " . mb_ucfirst("éloïse") . "\n";
echo "Lowercase initial: " . mb_lcfirst("Éloïse") . "\n";

// Trimming
echo "\n--- Trim ---\n";
echo "trim: [" . trim("  spaced  ") . "]\n";
echo "trim form-feed: [" . trim("\f boxed \f") . "]\n";
echo "ltrim form-feed: [" . ltrim("\fleft") . "]\n";
echo "rtrim form-feed: [" . rtrim("right\f") . "]\n";
echo "chop form-feed: [" . chop("tail\f") . "]\n";

// Transform
echo "\n--- Transform ---\n";
echo "str_repeat: " . str_repeat("ha", 3) . "\n";
echo "strrev: " . strrev("desserts") . "\n";
echo "str_rot13: " . str_rot13("Hello, PHP!") . "\n";
echo "grapheme_strrev: " . grapheme_strrev("A\u{0065}\u{0301}\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}") . "\n";
echo "str_replace: " . str_replace("World", "PHP", $str) . "\n";
// Arrays pair searches with replacements by position; the fourth argument counts them
echo "str_replace(arrays): " . str_replace(["Hello", "World"], ["Bonjour", "le monde"], $str, $replaced) . "\n";
echo "replacements: " . $replaced . "\n";
// An array subject answers an array with the same keys
echo "str_replace(list): " . implode(" ", str_replace("o", "0", ["foo", "bob"])) . "\n";

// Wrapping (word-aware; cut_long_words breaks over-long words)
echo "\n--- Wrap ---\n";
echo "wordwrap(15):\n" . wordwrap("The quick brown fox jumped", 15) . "\n";
echo "wordwrap(8, cut):\n" . wordwrap("A verylongword", 8, "\n", true) . "\n";

// Chunking and escaping
echo "\n--- Chunk/Escape ---\n";
// chunk_split() appends the separator after every chunk, including the trailing partial one
echo "chunk_split(3): " . chunk_split("abcdefgh", 3, "-") . "\n";
// quotemeta() backslash-escapes the regular-expression metacharacters
echo "quotemeta: " . quotemeta('cost: $5 (approx.) [net]') . "\n";

// preg_quote() escapes a value before it is placed inside a PCRE pattern
echo "preg_quote: " . preg_quote('path/to/file.txt (v1.0)', '/') . "\n";
// A $length below 1 is a catchable \ValueError
try {
    chunk_split("abc", 0);
} catch (\ValueError $e) {
    echo "caught: " . $e->getMessage() . "\n";
}

// Word and byte statistics
echo "\n--- Stats ---\n";
$sentence = "Hello friend, you're looking good today!";
// Format 0 counts words, 1 returns the list, 2 keys every word by its byte offset
echo "str_word_count: " . str_word_count($sentence) . "\n";
echo "str_word_count(1): " . implode(", ", str_word_count($sentence, 1)) . "\n";
foreach (str_word_count("one two", 2) as $offset => $word) {
    echo "  offset $offset => $word\n";
}
// $characters widens the word alphabet beyond letters, ' and -
echo "str_word_count digits: " . implode(", ", str_word_count("fri3nd", 1, "3")) . "\n";
// count_chars() mode 1 tallies only the byte values the string actually uses
foreach (count_chars("hello", 1) as $byte => $count) {
    echo "  " . chr($byte) . " x $count\n";
}
// modes 3 and 4 render the used / unused byte values as a string
echo "count_chars(3): " . count_chars("hello world", 3) . "\n";
// A mode outside 0..4 is a catchable \ValueError
try {
    count_chars("abc", 9);
} catch (\ValueError $e) {
    echo "caught: " . $e->getMessage() . "\n";
}

// Translation
echo "\n--- Translate ---\n";
// Three arguments translate bytes pairwise, truncated to the shorter list
echo "strtr(pairwise): " . strtr("abcd", "abc", "xy") . "\n";
// Two arguments apply replacement pairs longest-match-first, in one left-to-right pass
echo "strtr(pairs): " . strtr("foo bar", ["foo" => "bar", "bar" => "baz"]) . "\n";
echo "strtr(longest): " . strtr("abc", ["a" => "b", "ab" => "X"]) . "\n";
echo "strtr(numbers): " . strtr("%n of %t", ["%n" => 3, "%t" => 10]) . "\n";

// Split and join
echo "\n--- Split/Join ---\n";
$csv = "one,two,three";
$parts = explode(",", $csv);
echo "explode: " . count($parts) . " parts\n";
echo "implode: " . implode(" | ", $parts) . "\n";
// implode() takes the array through any slot, including one whose shape is only known at run
// time -- a ?array, a mixed, a union -- and renders each element type the way echo does:
// ints and floats as their decimal text, true as "1" and false as the empty string.
function joined(?array $values): string { return implode(",", $values); }
echo "implode(?array ints): " . joined([1, 2, 3]) . "\n";
echo "implode(?array floats): " . joined([1.5, 2.5]) . "\n";
echo "implode(?array bools): [" . joined([true, false]) . "]\n";
// Keys are ignored, values are joined in insertion order.
echo "implode(?array hash): " . joined(["a" => 1, "b" => "x", "c" => 2.5]) . "\n";
// A value that is not an array is PHP's TypeError, not a crash.
try { joined(null); } catch (TypeError $e) { echo "implode(null): " . $e->getMessage() . "\n"; }

// Character functions
echo "\n--- Char ---\n";
echo "ord('A'): " . ord("A") . "\n";
echo "chr(65): " . chr(65) . "\n";

// String interpolation
echo "\n--- Interpolation ---\n";
$name = "PHP";
echo "Hello $name!\n";

// Escape sequences
echo "\n--- Escapes ---\n";
$binary = "A\x00B";
echo "hex/octal/unicode: " . "\x41\101\u{1F600}" . "\n";
echo "null byte length: " . strlen($binary) . ", ord: " . ord($binary[1]) . "\n";

// Formatting
echo "\n--- Formatting ---\n";
echo sprintf("Name: %s, Age: %d", "Alice", 30) . "\n";
echo sprintf("Hex: %x", 255) . "\n";

// Hashing — hash() exposes the full elephc-crypto algorithm set
echo "\n--- Hashing ---\n";
echo "md5('hello'): " . md5("hello") . "\n";
echo "sha1('hello'): " . sha1("hello") . "\n";
echo "hash('sha1', 'hello'): " . hash("sha1", "hello") . "\n";
echo "hash('sha256', 'hello'): " . hash("sha256", "hello") . "\n";
echo "hash('sha512', 'hello'): " . hash("sha512", "hello") . "\n";
echo "hash('sha3-256', 'hello'): " . hash("sha3-256", "hello") . "\n";
echo "hash('crc32b', 'hello'): " . hash("crc32b", "hello") . "\n";
// $binary=true returns the raw digest bytes; bin2hex renders them readable
echo "raw sha256 length: " . strlen(hash("sha256", "hello", true)) . "\n";
echo "raw sha256 hex: " . bin2hex(hash("sha256", "hello", true)) . "\n";
// hash_hmac() computes a keyed message authentication code
echo "hmac sha256: " . hash_hmac("sha256", "what do ya want for nothing?", "Jefe") . "\n";
echo "hmac sha1: " . hash_hmac("sha1", "hello", "key") . "\n";
// An unknown algorithm throws a catchable \ValueError
try {
    hash("definitely-not-an-algo", "hello");
} catch (\ValueError $e) {
    echo "caught: " . $e->getMessage() . "\n";
}
// hash_hmac() additionally rejects non-cryptographic checksums with \ValueError
try {
    hash_hmac("crc32b", "hello", "key");
} catch (\ValueError $e) {
    echo "caught: " . $e->getMessage() . "\n";
}

// Encoding
echo "\n--- Encoding ---\n";
echo "mb_strlen UTF-8: " . mb_strlen("héllo", "UTF-8") . "\n";
echo "mb_strlen bytes: " . mb_strlen("héllo", "8bit") . "\n";
// Count Japanese text from a legacy Shift-JIS export without converting the file.
$legacyName = "\x82\xA0\x82\xA2\x82\xA4";
echo "mb_strlen Shift-JIS: " . mb_strlen($legacyName, "SJIS") . "\n";
echo "htmlspecialchars: " . htmlspecialchars("<b>bold</b>") . "\n";
echo "strip_tags: " . strip_tags("<p>Hello <b>World</b></p>") . "\n";
echo "strip_tags(allow): " . strip_tags("<p>Hello <b>World</b></p>", "<p>") . "\n";
// Weak calls accept a Stringable allow-list; strict callers require the declared union.
class HtmlAllowList {
    public function __toString(): string { return "<p>"; }
}
echo "strip_tags(object): " . strip_tags("<p>Hello <b>World</b></p>", new HtmlAllowList()) . "\n";
echo "urlencode: " . urlencode("hello world") . "\n";
echo "base64: " . base64_encode("Hello") . "\n";
// base64_decode() skips whitespace and tolerates missing padding; $strict = true
// instead returns false for anything outside the Base64 alphabet
echo "base64_decode: " . base64_decode("SGVs bG8") . "\n";
var_dump(base64_decode("SGVsbG8*", true));
// quoted_printable_encode() escapes control, high-bit, and "=" bytes as =XX
echo "quoted_printable_encode: " . quoted_printable_encode("caf\xC3\xA9 = 1\tunit") . "\n";

// Validation
echo "\n--- Validation ---\n";
echo "ctype_alpha('abc'): " . (ctype_alpha("abc") ? "yes" : "no") . "\n";
echo "ctype_digit('123'): " . (ctype_digit("123") ? "yes" : "no") . "\n";

// Parsing
echo "\n--- Parsing ---\n";
$parsed = sscanf("X=42 Y=99", "X=%d Y=%d");
echo "sscanf count: " . count($parsed) . "\n";
echo "sscanf values: " . $parsed[0] . ", " . $parsed[1] . "\n";

// Increment (PHP's perl-style alphanumeric carry)
echo "\n--- Increment ---\n";
$col = "A";
$cols = [];
for ($i = 0; $i < 28; $i++) { $cols[] = $col; $col++; }
echo "columns: " . implode(" ", $cols) . "\n";
$word = "az";
$word++;
echo "'az'++ : " . $word . "\n";
$wrap = "Zz";
$wrap++;
echo "'Zz'++ : " . $wrap . "\n";
$num = "9";
$num++;
echo "'9'++  : ";
var_dump($num);

// Comparing versions and natural order
echo "\n--- Versions and natural order ---\n";
echo "version_compare(8.5.10, 8.6.0-dev): " . version_compare("8.5.10", "8.6.0-dev") . "\n";
echo "1.0.0 >= 1.0.0-rc1: " . (version_compare("1.0.0", "1.0.0-rc1", ">=") ? "yes" : "no") . "\n";
$files = ["img12.png", "img10.png", "img2.png", "img1.png"];
usort($files, "strnatcmp");
echo "natural order: " . implode(", ", $files) . "\n";
echo "substr_compare: " . substr_compare("Hello, World!", "world", -6, 5, true) . "\n";

// Tokenizing keeps its position between calls
echo "\n--- Tokens ---\n";
$word = strtok("alpha beta\tgamma", " \t");
while ($word !== false) {
    echo "token: " . $word . "\n";
    $word = strtok(" \t");
}

// Distances, keys and counters
echo "\n--- Similarity ---\n";
echo "levenshtein: " . levenshtein("kitten", "sitting") . "\n";
echo "similar_text: " . similar_text("World", "Word", $percent) . " (" . round($percent, 2) . "%)\n";
echo "soundex: " . soundex("Robert") . " " . soundex("Rupert") . "\n";
echo "str_increment: " . str_increment("Az") . ", str_decrement: " . str_decrement("Ba") . "\n";
echo "htmlspecialchars_decode: " . htmlspecialchars_decode("&lt;b&gt;Tom &amp; Jerry&lt;/b&gt;") . "\n";
echo "stripcslashes: " . stripcslashes('tab\\there') . "\n";
echo "http_build_query: " . http_build_query(["q" => "elephc compiler", "page" => 2, "tags" => ["php", "native"]]) . "\n";
$header = unpack("Cversion/nlength/a4tag", "\x01\x00\x2aELPH");
if ($header !== false) {
    echo "unpack: v" . $header["version"] . " len=" . $header["length"] . " tag=" . $header["tag"] . "\n";
}
echo "get_html_translation_table: " . strtr("Crème brûlée & <tea>", get_html_translation_table(HTML_ENTITIES)) . "\n";
