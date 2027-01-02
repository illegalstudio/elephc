---
title: "Strings"
description: "String types, escape sequences, interpolation, heredoc/nowdoc, and built-in string functions."
sidebar:
  order: 6
---

## Double-quoted strings

Support escape sequences:

```php
<?php
echo "Hello\n";      // newline
echo "Tab\there";    // tab
echo "Return\r";     // carriage return
echo "Vert\v";       // vertical tab
echo "Esc\e";        // escape byte
echo "Form\f";       // form feed
echo "Quote: \"";    // escaped quote
echo "Backslash: \\"; // backslash
echo "\x41";         // hex byte: A
echo "\101";         // octal byte: A
echo "\u{1F600}";    // Unicode codepoint: 😀
```

## Single-quoted strings

No escape sequences except `\\` and `\'`:

```php
<?php
echo 'Hello\n';      // prints: Hello\n (literal)
echo 'It\'s here';   // prints: It's here
```

## String interpolation

Double-quoted strings and heredocs interpolate variables. Both the simple and complex
syntaxes are supported:

```php
<?php
$name = "World";
echo "Hello, $name\n";          // simple: $variable

$user = ["name" => "Ada", "age" => 36];
echo "Name: $user[name]\n";     // simple: one $var[offset] (bareword key, no quotes)

class Point { public int $x = 1; }
$p = new Point();
echo "x = $p->x\n";             // simple: one $var->prop

echo "Sum: {$user['age']}\n";   // complex: {$expr} allows full expressions

// PHP 8.x deprecated forms are accepted for compatibility:
echo "Hello, ${name}\n";        // deprecated ${var}
echo "Sum: ${1 + 2}\n";         // deprecated ${expr}
```

The `${var}` and `${expr}` forms behave like PHP 8.x: they still work, but are
deprecated. Prefer `$var` or `{$expr}` in new code.

As in PHP, a `$` interpolates only when an identifier start (a letter, `_` or a
non-ASCII byte) follows it. Anything else leaves the `$` as literal text, so
`"$5.00"` and a `preg_replace()` replacement such as `"[$1]"` keep their `$`.

Variable and identifier names may contain non-ASCII letters, matching PHP:

```php
<?php
$café = "espresso";
echo "Order: $café\n";
```

## Heredoc strings

Multi-line with escape processing (like double-quoted):

```php
<?php
echo <<<EOT
Hello World
This is line 2
EOT;
```

The closing label closes the heredoc when it is at the start of a line and followed by any
non-identifier character, so a heredoc can be used as an expression — for example as a
function argument or in a concatenation:

```php
<?php
echo strtoupper(<<<EOT
hello
EOT) . "!";
```

PHP 7.3+ flexible (indented) heredocs are supported: the closing marker may be indented,
and that indentation is stripped from every body line.

```php
<?php
function describe(): string {
    return <<<EOT
        line one
        line two
        EOT;   // -> "line one\nline two"
}
```

## Nowdoc strings

Multi-line without escape processing (like single-quoted):

```php
<?php
echo <<<'EOT'
Hello World
No escapes: \n \t stay literal
EOT;
```

## String indexing

```php
<?php
$s = "hello";
echo $s[1];    // e
echo $s[-1];   // o
echo "[" . $s[99] . "]";  // []
```

Negative indices count from end. An out-of-bounds read warns `Uninitialized string offset N`
and returns an empty string. The same reads work through a `mixed` receiver, including a
`mixed` parameter or global that currently holds a string; `isset()` stays quiet and false for
a missing offset.

### Writing to a string offset

Assigning to an offset replaces one byte, exactly as in PHP:

```php
<?php
$s = "abc";
$s[1] = "Z";      // aZc
$s[-1] = "q";     // aZq   (negative offsets count from the end)
$s[5] = "x";      // aZq  x (writing past the end pads with spaces)
$s[0] = "hello";  // hZq  x + Warning: Only the first byte will be assigned to the string offset
$s[0] = 7;        // 7Zq  x (the value converts to a string first)

$copy = $s;
$copy[0] = "!";   // $s is unchanged: strings are copied on write
```

- Only the first byte of the value is written; a longer value warns
  `Only the first byte will be assigned to the string offset`.
- An empty value (including `null` and `false`) throws `Error: Cannot assign an empty string
  to a string offset`.
- An offset still before the start after counting from the end warns
  `Illegal string offset -N` and writes nothing, even for an empty value. The RHS is not
  converted to a string on this path, so a Stringable object's `__toString()` is skipped.
- The offset follows the string read's rules: an integer, a float (truncated, with
  `String offset cast occurred`), or a numeric string literal such as `"1"`. Other offset
  expressions are compile errors.
- The expression `($s[$i] = $v)` evaluates to the one-byte string that was written, or to
  `null` when an offset before the start wrote nothing. On a `mixed` variable it evaluates to
  that byte while the variable holds a string, and to `$v` while it holds an array.
- Compound assignment (`$s[0] .= "x"`), `++`/`--` (`$s[0]++`) and `$s[] = $v` on a
  concrete string local are compile errors carrying PHP's own `Error` text.
- The write works on string locals, `mixed` parameters, `global` variables and strings stored
  in array elements (`$a["k"][0] = "x"`). A string offset used as an array (`$s[0][0] = $v`)
  raises a catchable `Error`, preserving the existing nested-write behavior.
- Boxed and nested string writes accept runtime keys through the same offset conversion:
  numeric strings select an offset, leading-integer strings such as `"1x"` warn, and invalid
  string or container keys throw `TypeError`. Boolean, null and float keys warn on conversion.
- Direct writes through a property (`$o->s[0] = "x"`, `C::$s[0] = "x"`) remain unsupported;
  copy the string into a local, write the offset, and store it back.

## Incrementing a string

`++` on a string uses PHP's perl-style alphanumeric carry, which is how the
spreadsheet-column idiom works:

```php
<?php
$col = "A";
for ($i = 0; $i < 30; $i++) { echo $col, " "; $col++; }
// A B C ... Z AA AB AC AD
```

The carry runs over raw bytes from the end: `a`–`y`, `A`–`Y` and `0`–`8` advance in
place; `z`, `Z` and `9` wrap to `a`, `A` and `0` and carry left; a carry out of the
front prepends `a`, `A` or `1` (`"zz"++` is `"aaa"`, `"Zz"++` is `"AAa"`, `"9z"++` is
`"10a"`). Any other byte stops the carry, so `"a-"++` is unchanged while `"-a"++` is
`"-b"`, and `""++` is `"1"`.

A *numeric* string increments as a number and therefore changes type — `"9"++` is
`int(10)`, `"1.5"++` is `float(2.5)`. `--` never carries: it decrements a numeric
string, turns `""` into `int(-1)`, and leaves every other string alone.

See [Operators](./operators.md#increment--decrement) for the full rules and the one
documented divergence (PHP's `E_DEPRECATED` notices are not emitted).

## Built-in string functions

`mb_parse_str($string, &$result)` decodes a URL-encoded query into the output
array, including nested keys and repeated `[]` entries. AOT and `eval()` use the
same encoding detection, substitution settings, and Core INI query limits.
Ordinary `parse_str()` is byte-preserving: it does not run mbstring input
detection, does not change the state `mb_http_input()` reads, and keeps the first
`max_input_vars` fields before warning.
The example in `examples/mbstring/main.php` parses a product search and tags.

The current AOT output adapter accepts local variables and managed aliases, while
opaque eval also supports a by-reference function parameter. Raw AOT by-reference
function parameters, property-backed references, and generic callable wrappers
still require additional output adapters. PHP error-handler routing and shared
indexed-array root promotion also remain incomplete. These are documented
call-shape limitations, not missing symbols: all 65 PHP 8.5.10 mbstring functions
and all 9 constants are registered for native compilation and `eval()`.

A program whose only mbstring calls are UTF-8 case mapping or UTF-8 validation over
values typed `string` does not carry the mbstring engine: `mb_strtolower()`,
`mb_strtoupper()`, `mb_convert_case()` with a constant mode, `mb_stripos()`,
`mb_strripos()` and `mb_check_encoding($s, 'UTF-8')` then run on small native helpers,
with identical results. This holds while the encoding is omitted, `null` or a literal
`UTF-8`; any other mbstring call, a dynamic encoding, an untyped operand or an mbstring
`--ini` setting brings the full engine back, several megabytes of codec tables.
`examples/unicode-search/main.php` is such a program.

Programs using mbstring retain response MIME metadata when `header()` accepts a
header, including in CLI builds. Output buffering and `print_r(..., true)` keep
headers mutable until nonempty bytes reach the final output destination. Startup
`default_mimetype` and `default_charset` settings initialize the response defaults.
`mb_output_handler($string, $status)` converts buffer phases using the shared
internal/output encodings, MIME selection, and substitution settings. Direct,
named, unpacked, and callable calls work in AOT and `eval()`. Use
`ob_start("mb_output_handler")` to convert buffered output automatically, as in
`examples/mbstring/main.php`. The contract-owned default MIME expression needs no
native package. A custom `mbstring.http_output_conv_mimetypes` expression inside
opaque eval requires the complete `--with-mbstring` capability and managed PCRE2.

Runtime mutation of the Core response settings remains incomplete. Eval handler
registrations release their retained callback when the individual buffer closes,
with context teardown handling registrations that remain active. PHP error-handler
routing and web transport verification remain open.

| Function | Signature | Description |
|---|---|---|
| `strlen()` | `strlen($str): int` | Returns string length |
| `mb_strlen()` | `mb_strlen($str, $encoding = null): int` | Character count through the shared mbstring engine, covering all 79 PHP encoding names and their aliases. An omitted or `null` encoding uses the request internal encoding, initially UTF-8. Invalid names throw `\\ValueError` with the original name in the message. AOT and eval share the same codec behavior and deprecated-encoding lookup cache |
| `mb_strwidth()` | `mb_strwidth($str, $encoding = null): int` | Counts East Asian wide/fullwidth characters as two display columns and other characters as one |
| `mb_strtoupper()` / `mb_strtolower()` | `mb_strtoupper($str, $encoding = null): string` | Unicode case conversion, including expanding mappings and contextual Greek sigma |
| `mb_convert_case()` | `mb_convert_case($str, $mode, $encoding = null): string` | Applies `MB_CASE_UPPER`, `LOWER`, `TITLE`, or `FOLD`, including all four `_SIMPLE` variants |
| `mb_ucfirst()` / `mb_lcfirst()` | `mb_ucfirst($str, $encoding = null): string` | Changes the first character using Unicode title case or lowercase |
| `mb_strimwidth()` | `mb_strimwidth($str, $start, $width, $trim_marker = "", $encoding = null): string` | Trims by display columns and includes the marker in the width budget; offsets count characters |
| `mb_substr()` | `mb_substr($string, $start, $length = null, $encoding = null): string` | Select characters by signed start and nullable length |
| `mb_str_split()` | `mb_str_split($string, $length = 1, $encoding = null): array` | Split into indexed strings of at most the requested character count; empty input returns an empty array |
| `mb_list_encodings()` | `mb_list_encodings(): array` | List all canonical encoding names in PHP order; returned arrays can be copied and changed independently |
| `mb_encoding_aliases()` | `mb_encoding_aliases($encoding): array` | List aliases in PHP catalog order; invalid encoding names throw ValueError |
| `mb_preferred_mime_name()` | `mb_preferred_mime_name($encoding): string\|false` | Return the preferred MIME name, or warn and return false when none exists |
| `mb_strcut()` | `mb_strcut($string, $start, $length = null, $encoding = null): string` | Select whole encoded characters within byte boundaries |
| `mb_scrub()` | `mb_scrub($string, $encoding = null): string` | Replace malformed units with the current substitution setting |
| `mb_trim()` | `mb_trim($string, $characters = null, $encoding = null): string` | Trim Unicode whitespace or an explicit character set from both ends |
| `mb_ltrim()` | `mb_ltrim($string, $characters = null, $encoding = null): string` | Trim Unicode whitespace or an explicit set from the beginning |
| `mb_rtrim()` | `mb_rtrim($string, $characters = null, $encoding = null): string` | Trim Unicode whitespace or an explicit set from the end |
| `mb_str_pad()` | `mb_str_pad($string, $length, $pad_string = " ", $pad_type = 1, $encoding = null): string` | Pad to a character count using STR_PAD_LEFT, STR_PAD_RIGHT, or STR_PAD_BOTH |
| `mb_convert_kana()` | `mb_convert_kana($string, $mode = "KV", $encoding = null): string` | Convert Japanese width and kana; defaults to KV |
| `mb_substr_count()` | `mb_substr_count($haystack, $needle, $encoding = null): int` | Count non-overlapping encoded substring occurrences |
| `mb_ord()` | `mb_ord($string, $encoding = null): int\|false` | Read the first Unicode codepoint; an empty string throws ValueError |
| `mb_chr()` | `mb_chr($codepoint, $encoding = null): string\|false` | Encode a Unicode codepoint; unrepresentable values return false |
| `mb_strpos()` | `mb_strpos($haystack, $needle, $offset = 0, $encoding = null): int\|false` | Find the first character position |
| `mb_stripos()` | `mb_stripos($haystack, $needle, $offset = 0, $encoding = null): int\|false` | Find the first character position using simple case folding |
| `mb_strrpos()` | `mb_strrpos($haystack, $needle, $offset = 0, $encoding = null): int\|false` | Find the last character position |
| `mb_strripos()` | `mb_strripos($haystack, $needle, $offset = 0, $encoding = null): int\|false` | Find the last character position using simple case folding |
| `mb_strstr()` | `mb_strstr($haystack, $needle, $before_needle = false, $encoding = null): string\|false` | Select text before or from the first matching substring |
| `mb_stristr()` | `mb_stristr($haystack, $needle, $before_needle = false, $encoding = null): string\|false` | Select text around the first case-insensitive substring match |
| `mb_strrchr()` | `mb_strrchr($haystack, $needle, $before_needle = false, $encoding = null): string\|false` | Select text around the last matching substring |
| `mb_strrichr()` | `mb_strrichr($haystack, $needle, $before_needle = false, $encoding = null): string\|false` | Select text around the last case-insensitive substring match |
| `mb_language()` | `mb_language($language = null): string\|bool` | Get the current language, or set it and return true |
| `mb_internal_encoding()` | `mb_internal_encoding($encoding = null): string\|bool` | Get the default text encoding, or set it and return true |
| `mb_http_output()` | `mb_http_output($encoding = null): string\|bool` | Get or set the encoding selected for HTTP output conversion |
| `iconv_strlen()` | `iconv_strlen($str, $encoding = null): int\|false` | Character count through the platform `iconv`. See [iconv](./iconv.md) for the whole extension |
| `substr()` | `substr($str, $start [, $len]): string` | Extract a substring. Negative `$start` counts from the end; a negative `$len` omits that many trailing bytes from the selected suffix, matching PHP |
| `strpos()` | `strpos($haystack, $needle, $offset = 0): int\|false` | Find first occurrence at or after `$offset`. A negative `$offset` counts from the end; one outside the haystack raises `ValueError`. Returns `false` if not found |
| `strrpos()` | `strrpos($haystack, $needle, $offset = 0): int\|false` | Find last occurrence. A non-negative `$offset` starts the search there; a negative one stops it that many bytes before the end. Returns `false` if not found |
| `stripos()` | `stripos($haystack, $needle, $offset = 0): int\|false` | Case-insensitive `strpos()`. Folding is ASCII-only (`A`-`Z`), so non-ASCII bytes are matched verbatim. `$offset` behaves exactly as in `strpos()` |
| `strripos()` | `strripos($haystack, $needle, $offset = 0): int\|false` | Case-insensitive `strrpos()`. Folding is ASCII-only (`A`-`Z`). `$offset` behaves exactly as in `strrpos()` |
| `strpbrk()` | `strpbrk($string, $characters): string\|false` | Return the suffix from the first byte in `$characters`; an empty character set raises `ValueError` |
| `strstr()` | `strstr($hay, $needle, $before_needle = false): string\|false` | Find first occurrence and return the rest, or the part before it when `$before_needle` is truthy. Returns `false` if not found |
| `strchr()` | `strchr($hay, $needle, $before_needle = false): string\|false` | Alias of `strstr()` |
| `stristr()` | `stristr($haystack, $needle, $before_needle = false): string\|false` | Case-insensitive `strstr()`. Searches with ASCII-only case folding and returns the original bytes; `$before_needle` selects the prefix. Returns `false` if not found |
| `str_replace()` | `str_replace($search, $replace, $subject): string` | Replace all occurrences. Array searches are supported only as a non-empty literal array of strings with a literal replacement and three positional arguments; other array-search forms are rejected during type checking |
| `str_ireplace()` | `str_ireplace($search, $replace, $subject): string` | Case-insensitive replace |
| `substr_replace()` | `substr_replace($str, $repl, $start [, $len]): string` | Replace a substring. Negative `$start` counts from the end; a negative `$len` preserves that many trailing bytes after the replacement, matching PHP |
| `strtolower()` | `strtolower($str): string` | Convert to lowercase |
| `strtoupper()` | `strtoupper($str): string` | Convert to uppercase |
| `ucfirst()` | `ucfirst($str): string` | Uppercase first character |
| `lcfirst()` | `lcfirst($str): string` | Lowercase first character |
| `ucwords()` | `ucwords($string, $separators = " \t\r\n\f\v"): string` | Uppercase the first letter of each word. `$separators` is a byte set |
| `trim()` | `trim($str [, $chars]): string` | Strip the default mask (`" \n\r\t\v\f\0"`) or explicit characters from both ends |
| `ltrim()` | `ltrim($str [, $chars]): string` | Strip the default mask (`" \n\r\t\v\f\0"`) or explicit characters from the left |
| `rtrim()` | `rtrim($str [, $chars]): string` | Strip the default mask (`" \n\r\t\v\f\0"`) or explicit characters from the right |
| `chop()` | `chop($str [, $chars]): string` | Alias of `rtrim()` |
| `str_repeat()` | `str_repeat($str, $times): string` | Repeat a string. A negative `$times` throws `\ValueError`. |
| `str_pad()` | `str_pad($str, $len [, $pad, $type]): string` | Pad string to length. When padding is actually needed, an empty `$pad` or a `$type` outside `STR_PAD_LEFT`/`STR_PAD_RIGHT`/`STR_PAD_BOTH` throws `\ValueError`. |
| `str_getcsv()` | `str_getcsv($string, $separator = ",", $enclosure = "\"", $escape = "\\"): array` | Parse one CSV record into an array of strings with the same parser as `fgetcsv()`. A quoted field may span lines. A separator or enclosure that is not one byte, or an escape longer than one byte, throws `\ValueError`. Omitting `$escape` raises PHP 8.4's deprecation. An empty string gives `[""]` (PHP: `[null]`). |
| `str_split()` | `str_split($str [, $len]): array` | Split into chunks. A `$len` of `0` or less throws `\ValueError`. |
| `strrev()` | `strrev($str): string` | Reverse a string |
| `str_rot13()` | `str_rot13(string $string): string` | Rotate ASCII letters by 13 places; punctuation and other bytes are unchanged. Applying it twice restores the original string. |
| `strrchr()` | `strrchr($haystack, $needle, $before_needle = false): string\|false` | Portion of `$haystack` from the last occurrence of the first byte of `$needle`, or the part before it |
| `strspn()` | `strspn($string, $characters, $offset = 0, $length = null): int` | Length of the initial segment made only of bytes from `$characters` |
| `strcspn()` | `strcspn($string, $characters, $offset = 0, $length = null): int` | Length of the initial segment with no byte from `$characters` |
| `substr_compare()` | `substr_compare($haystack, $needle, $offset, $length = null, $case_insensitive = false): int` | Compare `$haystack` from `$offset` with `$needle`. Returns 0, the difference of the first differing bytes, or -1 / 1 when one compared part is a prefix of the other, like PHP; an offset past the end or a negative length throws `ValueError` |
| `strcoll()` | `strcoll($string1, $string2): int` | Compare with the collation of the current locale (libc `strcoll`, so `setlocale(LC_COLLATE, ...)` applies). Stops at a NUL byte |
| `strnatcmp()` | `strnatcmp($string1, $string2): int` | Natural order comparison: digit runs compare as numbers (`img2` before `img10`) |
| `strnatcasecmp()` | `strnatcasecmp($string1, $string2): int` | Case-insensitive natural order comparison |
| `version_compare()` | `version_compare($version1, $version2, $operator = null): int\|bool` | Compare version strings with PHP's rules (`dev < alpha < beta < RC < # < pl`). With an operator (`<`, `lt`, `<=`, `le`, `>`, `gt`, `>=`, `ge`, `==`, `eq`, `!=`, `<>`, `ne`) returns bool; an unknown operator throws `ValueError` |
| `strtok()` | `strtok($string, $token = null): string\|false` | Tokenize a string. The two-argument call starts a new string; the one-argument call takes `$string` as the delimiter set and continues |
| `str_shuffle()` | `str_shuffle($string): string` | Shuffle the bytes of a string with `mt_rand()`, so `mt_srand()` makes it repeatable |
| `str_increment()` | `str_increment($string): string` | Increment an ASCII alphanumeric string (`"Az"` becomes `"Ba"`, `"zz"` becomes `"aaa"`). PHP 8.3+ |
| `str_decrement()` | `str_decrement($string): string` | Decrement an ASCII alphanumeric string; `ValueError` when it is out of range. PHP 8.3+ |
| `levenshtein()` | `levenshtein($string1, $string2, $insertion_cost = 1, $replacement_cost = 1, $deletion_cost = 1): int` | Levenshtein distance in bytes |
| `similar_text()` | `similar_text($string1, $string2, &$percent = null): int` | Number of matching bytes; `$percent` receives the similarity as a float. Called through a callable (`'similar_text'`, `similar_text(...)`), it takes the two strings only |
| `soundex()` | `soundex($string): string` | Soundex key of the ASCII letters of a string |
| `stripcslashes()` | `stripcslashes($string): string` | Reverse `addcslashes()`: C escapes, `\\xHH` and octal sequences |
| `quoted_printable_decode()` | `quoted_printable_decode($string): string` | Decode a quoted-printable string, including soft line breaks |
| `htmlspecialchars_decode()` | `htmlspecialchars_decode($string, $flags = ENT_QUOTES \| ENT_SUBSTITUTE \| ENT_HTML401): string` | Decode `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&#039;` and, outside HTML 4.01, `&apos;`, honouring the quote flags |
| `utf8_encode()` | `utf8_encode($string): string` | ISO-8859-1 to UTF-8. Deprecated since PHP 8.2, reported at run time |
| `utf8_decode()` | `utf8_decode($string): string` | UTF-8 to ISO-8859-1; invalid or unrepresentable sequences become `?`. Deprecated since PHP 8.2 |
| `metaphone()` | `metaphone($string, $max_phonemes = 0): string` | Metaphone key of the ASCII letters of a string, optionally limited to `$max_phonemes` |
| `hebrev()` | `hebrev($string, $max_chars_per_line = 0): string` | Convert logical Hebrew text (ISO-8859-8 bytes) to visual text |
| `convert_uuencode()` | `convert_uuencode($string): string` | Uuencode a string |
| `convert_uudecode()` | `convert_uudecode($string): string\|false` | Decode a uuencoded string; a malformed input warns and returns `false` |
| `http_build_query()` | `http_build_query($data, $numeric_prefix = "", $arg_separator = null, $encoding_type = PHP_QUERY_RFC1738): string` | Build a URL-encoded query string from an array or an object's public properties. Nested values become `a[b]=c`; `null` values are skipped; `PHP_QUERY_RFC3986` encodes spaces as `%20` |
| `unpack()` | `unpack($format, $string, $offset = 0): array\|false` | Unpack a binary string by a `pack()` format. Supports every PHP format code (`a A Z h H c C s S n v i I l L N V q Q J P f g G d e E x X @`), repeaters, `*` and named elements |
| `get_html_translation_table()` | `get_html_translation_table($table = HTML_SPECIALCHARS, $flags = ENT_QUOTES \| ENT_SUBSTITUTE \| ENT_HTML401, $encoding = "UTF-8"): array` | Return PHP's character-to-entity table: the special characters, or the HTML 4.01 / XHTML / HTML5 named entities with `HTML_ENTITIES`, keyed in the given charset |
| `grapheme_strrev()` | `grapheme_strrev($str): string\|false` | Reverse a UTF-8 string by grapheme clusters, preserving embedded NUL bytes and keeping combining marks, emoji modifiers, and ZWJ sequences with their base cluster. Returns `false` on malformed UTF-8. |
| `strcmp()` | `strcmp($a, $b): int` | Binary-safe string comparison |
| `strcasecmp()` | `strcasecmp($a, $b): int` | Case-insensitive comparison |
| `str_contains()` | `str_contains($hay, $needle): bool` | Check if string contains substring |
| `str_starts_with()` | `str_starts_with($hay, $prefix): bool` | Check prefix |
| `str_ends_with()` | `str_ends_with($hay, $suffix): bool` | Check suffix |
| `ord()` | `ord($char): int` | ASCII value of first character |
| `chr()` | `chr($code): string` | Character from ASCII code |
| `explode()` | `explode($separator, $str [, $limit]): array` | Split string into array. An empty `$separator` throws `\ValueError`. |
| `implode()` | `implode($separator, $array): string`<br>`implode($array): string` | Join array into string; the one-argument form joins with an empty separator. Takes an indexed or associative array (keys are ignored) of any element type, including one reached through a `?array`, `mixed` or union slot whose shape is only known at run time. A value that is not an array throws `\TypeError`. |
| `number_format()` | `number_format($n [, $dec [, $dec_point, $thou_sep]]): string` | Format number. A negative `$dec` is not an error: it rounds to that power of ten and formats with no decimals. |
| `sprintf()` | `sprintf($fmt, ...): string` | Format string (%s, %d, %f, %x, %e, %g, %o, %c, %%) |
| `printf()` | `printf($fmt, ...): int` | Format and print |
| `vsprintf()` | `vsprintf($fmt, array $values): string` | Like `sprintf()`, with the arguments supplied as an array. Each element becomes one format argument — int/float/bool/string, including the elements of a mixed array. |
| `vprintf()` | `vprintf($fmt, array $values): int` | Like `printf()`, with the arguments supplied as an array; prints the result and returns the byte count. |
| `sscanf()` | `sscanf($str, $fmt): array` | Parse string with format (%d, %f, %s, %%). Matched fields are returned as substrings (e.g. `%f` yields `"3.14"`), mirroring the existing `%d` behavior. |
| `addslashes()` | `addslashes($str): string` | Escape quotes and backslashes |
| `stripslashes()` | `stripslashes($str): string` | Remove escape backslashes |
| `nl2br()` | `nl2br($string, $use_xhtml = true): string` | Insert `<br />`, or `<br>` when `$use_xhtml` is false, before each line end: `\n`, `\r`, `\r\n` or `\n\r` |
| `wordwrap()` | `wordwrap($str [, $width [, $break [, $cut]]]): string` | Wrap text at word boundaries; set `$cut` to break over-long words. An empty `$break`, or a `$width` of `0` together with `$cut`, throws `\ValueError`. |
| `chunk_split()` | `chunk_split($str [, $length [, $separator]]): string` | Split into fixed-length chunks, appending `$separator` after every chunk including the last. Defaults to 76-byte chunks joined by `\r\n`. An empty subject yields a single separator; a `$length` below `1` throws `\ValueError`. |
| `quotemeta()` | `quotemeta($str): string` | Prefix each of `. \ + * ? [ ^ ] $ ( )` with a backslash |
| `strtr()` | `strtr($str, $from, $to): string`<br>`strtr($str, array $pairs): string` | Translate bytes pairwise, truncated to the shorter of `$from`/`$to` (a later pair for the same source byte wins), or apply replacement `$pairs` longest-match-first in a single left-to-right pass with no re-substitution. Empty keys and keys longer than the subject are ignored. `$pairs` must have string values. |
| `str_word_count()` | `str_word_count($str [, $format [, $characters]]): array\|int` | Count words (`$format` 0), return them as a list (1), or map each word to its byte offset (2). A word is letters plus interior `'` and `-`, widened by every byte of `$characters`. `$format` must be an integer literal, and a value outside `0..2` throws `\ValueError`. |
| `count_chars()` | `count_chars($str [, $mode]): array\|string` | Byte-frequency information: `$mode` 0 tallies all 256 byte values, 1 only the used ones, 2 only the unused ones, 3 renders the used byte values as a string, and 4 the unused ones. `$mode` must be an integer literal, and a value outside `0..4` throws `\ValueError`. |
| `bin2hex()` | `bin2hex($str): string` | Convert binary to hex |
| `hex2bin()` | `hex2bin($str): string` | Convert hex to binary |
| `long2ip()` | `long2ip($ip): string` | Format a 32-bit integer as a dotted-quad IPv4 address |
| `ip2long()` | `ip2long($ip): int\|false` | Parse a decimal dotted-quad IPv4 string into an integer, or `false` if invalid |
| `inet_pton()` | `inet_pton($ip): string\|false` | Pack an IPv4 or IPv6 address into its network-order binary string -- 4 bytes for IPv4, 16 for IPv6 -- or `false` if invalid. A `:` anywhere selects the IPv6 family, as in PHP. `::` compression and the embedded-IPv4 form (`::ffff:192.0.2.128`) are accepted everywhere. A zone identifier (`fe80::1%eth0`) is passed through to the platform's `inet_pton(3)`, which takes it on macOS and refuses it on Linux — the same split PHP itself has, for the same reason. **Divergence:** the input is bounded at 255 bytes and anything longer is `false` without being parsed, where PHP passes a string of any length to `inet_pton(3)`. See the note below the table. |
| `inet_ntop()` | `inet_ntop($binary): string\|false` | Render a packed address as text: a 4-byte string as a dotted quad, a 16-byte string as IPv6 in PHP's canonical spelling (longest zero run compressed to `::`, an IPv4-mapped address keeping its dotted-quad tail). Any other length is `false`. |
| `md5()` | `md5($str, $binary = false): string` | MD5 hash — 32-char lowercase hex by default, or the raw 16 digest bytes when `$binary` is `true` |
| `sha1()` | `sha1($str, $binary = false): string` | SHA1 hash — 40-char lowercase hex by default, or the raw 20 digest bytes when `$binary` is `true` |
| `crc32()` | `crc32($str): int` | CRC-32 checksum (standard zlib/PHP polynomial), returned as a non-negative 32-bit integer |
| `crypt()` | `crypt($string, $salt): string` | One-way hash of `$string` with the algorithm `$salt` names: standard or extended DES, MD5, bcrypt, SHA-256 or SHA-512. Returns `"*0"` (or `"*1"` when the salt starts with `*0`) when the salt names no algorithm. See [`crypt`](#crypt) below. |
| `hash()` | `hash($algo, $data, $binary = false, $options = []): string` | Hash `$data` with the named algorithm (md5, sha1, sha2 family, sha3 family, ripemd, crc32/crc32b, and more). Algorithm names are case-insensitive. Returns lowercase hex by default, or the raw digest bytes when `$binary` is `true`. `$options` takes the `seed` of MurmurHash3 and xxHash and the `secret` of xxh3/xxh128. An unknown algorithm throws `\ValueError`. |
| `hash_hmac()` | `hash_hmac($algo, $data, $key, $binary = false): string` | Keyed-hash message authentication code of `$data` under `$key` using the named cryptographic algorithm. Returns lowercase hex by default, or the raw digest bytes when `$binary` is `true`. An unknown algorithm, or a non-cryptographic checksum (crc32/adler/fnv/joaat), throws `\ValueError`. |
| `hash_file()` | `hash_file($algo, $filename, $binary = false, $options = []): string\|false` | Hash a file's contents with the named algorithm; returns the digest (hex, or raw bytes when `$binary`), or `false` if the file cannot be read. `$options` is the same as for `hash()`. |
| `hash_equals()` | `hash_equals($known, $user): bool` | Timing-safe string comparison — constant-time for equal-length strings, returns `false` immediately on a length mismatch. |
| `hash_algos()` | `hash_algos(): array` | Return the list of supported hash algorithm names. |
| `hash_init()` | `hash_init($algo, $flags = 0, $key = "", $options = []): HashContext` | Open an incremental hashing context. `HASH_HMAC` in `$flags` opens an HMAC context keyed by `$key`; `$options` takes the same `seed` / `secret` as `hash()`. An unknown algorithm, a checksum or an empty key with `HASH_HMAC` throws `\ValueError`. |
| `hash_update()` | `hash_update($context, $data): bool` | Feed data into an incremental hashing context. |
| `hash_final()` | `hash_final($context, $binary = false): string` | Finalize a context and return the digest (hex, or raw bytes when `$binary`). |
| `hash_copy()` | `hash_copy($context): HashContext` | Clone an incremental hashing context so the original and copy can diverge. |
| `hash_update_file()` | `hash_update_file($context, $filename, $stream_context = null): bool` | Feed the contents of a file into an incremental hashing context; `false` (with a warning) if the file cannot be opened. |
| `hash_update_stream()` | `hash_update_stream($context, $stream, $length = -1): int` | Feed up to `$length` bytes from an open stream into a context (the rest of the stream when negative) and return the number of bytes consumed. |
| `hash_hmac_file()` | `hash_hmac_file($algo, $filename, $key, $binary = false): string\|false` | HMAC of a file's contents; `false` (with a warning) if the file cannot be opened. |
| `hash_hmac_algos()` | `hash_hmac_algos(): array` | Return the algorithms `hash_hmac()` accepts: `hash_algos()` without the non-cryptographic checksums. |
| `hash_pbkdf2()` | `hash_pbkdf2($algo, $password, $salt, $iterations, $length = 0, $binary = false, $options = []): string` | Derive a key with PBKDF2. `$length` counts hex digits unless `$binary` is `true`; `0` returns the whole digest. |
| `hash_hkdf()` | `hash_hkdf($algo, $key, $length = 0, $info = "", $salt = ""): string` | Derive raw key material with HKDF (RFC 5869). `$length` is at most 255 times the digest size. |
| `md5_file()` | `md5_file($filename, $binary = false): string\|false` | MD5 of a file's contents; `false` (with a warning) if the file cannot be opened. |
| `sha1_file()` | `sha1_file($filename, $binary = false): string\|false` | SHA-1 of a file's contents; `false` (with a warning) if the file cannot be opened. |
| `mhash()` | `mhash($algo, $data, $key = null): string\|false` | Deprecated since PHP 8.1. Raw digest by `MHASH_*` id, or the raw HMAC when `$key` is not `null`; `false` for an unassigned id. |
| `mhash_count()` | `mhash_count(): int` | Deprecated since PHP 8.1. The highest `MHASH_*` id. |
| `mhash_get_block_size()` | `mhash_get_block_size($algo): int\|false` | Deprecated since PHP 8.1. The digest size of a `MHASH_*` id. |
| `mhash_get_hash_name()` | `mhash_get_hash_name($algo): string\|false` | Deprecated since PHP 8.1. The mhash name of a `MHASH_*` id (`SHA256`). |
| `mhash_keygen_s2k()` | `mhash_keygen_s2k($algo, $password, $salt, $length): string\|false` | Deprecated since PHP 8.1. Salted S2K key generation. |
| `openssl_encrypt()` | `openssl_encrypt($data, $cipher_algo, $passphrase, $options = 0, $iv = "", &$tag = null, $aad = "", $tag_length = 16): string\|false` | Encrypt data with a cipher from the OpenSSL 3.6.4 default-provider catalog. |
| `openssl_decrypt()` | `openssl_decrypt($data, $cipher_algo, $passphrase, $options = 0, $iv = "", $tag = null, $aad = ""): string\|false` | Decrypt and authenticate AEAD data with the supplied tag and AAD. |
| `openssl_cipher_iv_length()` | `openssl_cipher_iv_length($cipher_algo): int\|false` | Return the default IV length for a supported cipher. |
| `openssl_get_cipher_methods()` | `openssl_get_cipher_methods($aliases = false): array` | Return PHP's 135-name OpenSSL 3.6.4 default-provider cipher catalog. |
| `htmlspecialchars()` | `htmlspecialchars($string, $flags = ENT_QUOTES \| ENT_SUBSTITUTE \| ENT_HTML401, $encoding = null, $double_encode = true): string` | Escape HTML special chars: `&` `<` `>` always, `"` under `ENT_COMPAT`, `'` under `ENT_QUOTES`; `ENT_NOQUOTES` leaves both quotes literal. The single quote is `&#039;` under `ENT_HTML401` and `&apos;` under `ENT_HTML5`, `ENT_XHTML` or `ENT_XML1`. With `$double_encode` false, an entity already in the text is kept: a numeric one up to `&#x10FFFF;` (under `ENT_DISALLOWED`, only a character the document type allows) or a name of the document type. The `ENT_*` flag constants are defined with PHP's values; `$encoding` is accepted but not applied |
| `htmlentities()` | `htmlentities($string, $flags = ENT_QUOTES \| ENT_SUBSTITUTE \| ENT_HTML401, $encoding = null, $double_encode = true): string` | Alias for htmlspecialchars: characters with a named entity, such as `é`, are not converted |
| `html_entity_decode()` | `html_entity_decode($string, $flags = ENT_QUOTES \| ENT_SUBSTITUTE \| ENT_HTML401, $encoding = null): string` | Decode HTML entities with the HTML 4.01 doctype and a UTF-8 encoding; see the incompatibilities in [Types](types.md#known-incompatibilities-with-php) for the decoded entities and the refused flags |
| `strip_tags()` | `strip_tags(string $string, array\|string\|null $allowed_tags = null): string` | Strip HTML and PHP tags. Comments and PHP tags are always removed. `$allowed_tags` is a string like `"<p><a>"` or an array of tag names (`["p", "a"]`). `<` followed by whitespace is left as literal text (`"1 < 2"`). |
| `parse_url()` | `parse_url(string $url, int $component = -1): array\|string\|int\|null\|false` | Parse present URL components without decoding them; `PHP_URL_*` selects one component |
| `urlencode()` | `urlencode($str): string` | URL-encode (spaces as +) |
| `urldecode()` | `urldecode($str): string` | URL-decode |
| `rawurlencode()` | `rawurlencode($str): string` | URL-encode (spaces as %20) |
| `rawurldecode()` | `rawurldecode($str): string` | URL-decode (RFC 3986) |
| `base64_encode()` | `base64_encode($str): string` | Base64 encode |
| `base64_decode()` | `base64_decode($string, $strict = false): string\|false` | Base64 decode. Whitespace inside the payload is skipped and missing padding is tolerated; the default (lax) mode also drops any other character outside the Base64 alphabet, while `$strict = true` returns `false` for such a character, for data after a padding character, for a truncated final group, and for an invalid amount of padding |
| `quoted_printable_encode()` | `quoted_printable_encode($string): string` | MIME quoted-printable encode. Control bytes, `0x7F`, high-bit bytes, `=`, and a space directly before a `CR` become `=XX`; an embedded `CRLF` is kept as a hard line break; lines are folded at 75 columns with a trailing `=` |
| `gzcompress()` | `gzcompress(string $data, int $level = -1): string` | Compress a string with zlib (system `libz`); `$level` is `-1` (default) or `0`–`9` |
| `gzuncompress()` | `gzuncompress(string $data): string\|false` | Decompress a `gzcompress()`-produced string; `false` on a zlib error |
| `gzdeflate()` | `gzdeflate(string $data, int $level = -1): string` | Compress a string into raw DEFLATE — no zlib header or trailer; `$level` is `-1` (default) or `0`–`9` |
| `gzinflate()` | `gzinflate(string $data): string\|false` | Decompress a raw DEFLATE string from `gzdeflate()` or the `zlib.deflate` stream filter; `false` on a zlib error |
| `ctype_alnum()` | `ctype_alnum(mixed $text): bool` | All chars are alphanumeric |
| `ctype_alpha()` | `ctype_alpha(mixed $text): bool` | All bytes are letters under the active `LC_CTYPE` (A-Z/a-z in the C locale) |
| `ctype_cntrl()` | `ctype_cntrl(mixed $text): bool` | All chars are control characters |
| `ctype_digit()` | `ctype_digit(mixed $text): bool` | All chars are 0-9 |
| `ctype_graph()` | `ctype_graph(mixed $text): bool` | All chars are printable and not space |
| `ctype_lower()` | `ctype_lower(mixed $text): bool` | All bytes are lowercase letters under the active `LC_CTYPE` (a-z in the C locale) |
| `ctype_print()` | `ctype_print(mixed $text): bool` | All chars are printable |
| `ctype_punct()` | `ctype_punct(mixed $text): bool` | All chars are punctuation |
| `ctype_space()` | `ctype_space(mixed $text): bool` | All chars are whitespace |
| `ctype_upper()` | `ctype_upper(mixed $text): bool` | All bytes are uppercase letters under the active `LC_CTYPE` (A-Z in the C locale) |
| `ctype_xdigit()` | `ctype_xdigit(mixed $text): bool` | All chars are hexadecimal digits |

`strrchr()` through `get_html_translation_table()` in the table above are native runtime routines, like the rest of the string functions (`strcoll()` hands its operands to libc's function). Inside `eval()` they run the same compiled routine, with one limit: `similar_text()` takes the two strings only there, and a third argument throws `ArgumentCountError`. A `$data` argument of `http_build_query()` whose static type is neither an array, an object nor `mixed` is a compile error; a `mixed` one that holds a scalar raises PHP's `TypeError`.

The `ctype_*` functions follow php-src 8.5 exactly: the empty string is always
`false`, every byte must satisfy the class, and a non-string argument emits
`E_DEPRECATED` naming its runtime type. The deprecated integer fallback accepts
`0`–`255` as a character code, wraps `-128`–`-1` into `128`–`255`, answers
`true` for larger non-negative values only on the classes that allow digits
(`ctype_alnum`, `ctype_digit`, `ctype_graph`, `ctype_print`, `ctype_xdigit`),
and answers `true` for values below `-128` only on `ctype_graph` and
`ctype_print`. Other types answer `false`.

Byte classification is delegated to libc's `is*` predicates under the active
`LC_CTYPE`, and `setlocale()` is a real libc call. Non-ASCII behavior therefore
matches the host locale exactly, including `de_DE`'s Latin-1 class table. Like the
PHP CLI, a compiled program starts with `LC_CTYPE=C.UTF-8`, or `C` where the C
library has no such locale; every other category starts as `C`. glibc classifies
single bytes identically under both, while Darwin's `C.UTF-8` maps Latin-1, exactly
as PHP sees it there. `preg_*` keeps PCRE2's built-in ASCII tables under `C` and
`C.UTF-8`, as php-src does, and builds tables with `pcre2_maketables()` once
`setlocale()` selects any other `LC_CTYPE`. `LC_COLLATE` is a real libc category
too, so `ksort()`/`krsort()` with `SORT_LOCALE_STRING` collate under the locale
`setlocale()` selected; see [arrays](./arrays.md#sorting-an-associative-array).

`localeconv()` and `nl_langinfo()` read the C library's data for the current locale,
as php-src does. `localeconv(): array` answers php-src's 18 keys in its order: the
eight formatting strings, the eight `char` fields as integers, then `grouping` and
`mon_grouping` as lists of their group sizes. A field the locale leaves unset holds
`CHAR_MAX`: 127, or 255 on linux-aarch64, where `char` is unsigned, as PHP built
there reports. `nl_langinfo(int $item): string|false` answers libc's string for any
item the target's C library defines; any other item warns
`nl_langinfo(): Item 'N' is not valid` and answers `false`. The item constants
(`ABDAY_1` to `YESEXPR`, `CODESET`, `DECIMAL_POINT`, ...) carry the target libc's
numbers: glibc's on Linux, Apple's on macOS and iOS. Like PHP built on Apple
platforms, those targets leave undefined the 19 items Apple's libc lacks: `ERA_YEAR`,
the 15 monetary items from `INT_CURR_SYMBOL` through `N_SIGN_POSN` except `CRNCYSTR`
(which Apple's libc has), `DECIMAL_POINT`, `THOUSANDS_SEP` and `GROUPING`. Naming one
there is the compiler's `Undefined constant` error, and `defined()` answers `false`.

```php
<?php
setlocale(LC_ALL, "C");
echo nl_langinfo(ABMON_1), " ", nl_langinfo(DAY_1), "\n";   // Jan Sunday
$conv = localeconv();
echo $conv["decimal_point"], " ", count($conv["grouping"]), "\n"; // . 0
```

`trim()`, `ltrim()`, and `rtrim()` expand PHP's `start..end` character ranges
(for example `"a..z"`) using the same rules as `php_charmask()`: only an
increasing range is expanded, and an invalid range leaves its bytes literal.
Invalid ranges emit PHP's warning with the called function's name in compiled
and `eval()` code. The shared warning formatter currently omits the source-file
and line suffix.

#### Known divergence: `inet_pton()` caps its argument at 255 bytes

PHP hands the whole string argument to `inet_pton(3)`, whatever its length.
elephc copies it into a 255-byte-plus-NUL stack buffer first and answers `false`
for anything longer, without parsing it.

The two only disagree for input that the platform parser would have accepted
above 255 bytes. A full IPv6 address with an embedded IPv4 tail is 45 bytes, so
the only way past the bound is a very long zone identifier — and glibc rejects
zone identifiers outright, while Darwin's accepts interface names far shorter
than this. Anything else that long is not an address, and both implementations
answer `false` for it; elephc just does so without calling the parser.

```php
var_dump(inet_pton(str_repeat("a", 300)));   // false on both
var_dump(inet_pton("::1"));                  // 16 bytes on both
```

#### `explode()` and the `$limit` argument

`explode()` takes PHP's optional third argument:

```php
explode(",", "a,b,c");      // ["a", "b", "c"]
explode(",", "a,b,c", 2);   // ["a", "b,c"]  — the last element keeps the rest
explode(",", "a,b,c", 0);   // ["a,b,c"]     — 0 behaves exactly like 1
explode(",", "a,b,c", -1);  // ["a", "b"]    — drops the last element
explode(",", "a,b,c", -9);  // []            — drops every element
```

An empty `$separator` throws `\ValueError: explode(): Argument #1 ($separator) must not be empty`.

#### `str_pad()` padding modes

`STR_PAD_RIGHT` (`1`, the default), `STR_PAD_LEFT` (`0`), and `STR_PAD_BOTH` (`2`)
are predefined constants:

```php
str_pad("x", 4, "-", STR_PAD_LEFT);  // "---x"
str_pad("x", 5, "ab", STR_PAD_BOTH); // "abxab"
```

Both value checks follow PHP's order: a `$len` that cannot grow the input returns
the input untouched *before* either check runs, so `str_pad("xyz", 1, "")` is
`"xyz"` and not an error. Once padding is actually required, an empty `$pad`
throws `\ValueError: str_pad(): Argument #3 ($pad_string) must not be empty` and a
`$type` outside `0..2` throws
`\ValueError: str_pad(): Argument #4 ($pad_type) must be STR_PAD_LEFT, STR_PAD_RIGHT, or STR_PAD_BOTH`.

#### `number_format()` and negative `$decimals`

A negative `$decimals` is not an error in PHP. The number is rounded to that power
of ten (half away from zero, applied to the magnitude) and then formatted with no
decimals:

```php
number_format(1234.5678, -1);  // "1,230"
number_format(1234.5678, -2);  // "1,200"
number_format(-1234.5678, -1); // "-1,230"
number_format(-4.9, -1);       // "0"  — never "-0"
number_format(1234.5678, -9);  // "0"
```

#### The `HashContext` object

`hash_init()` returns a real `HashContext` **object**, matching PHP 8 (which
migrated incremental hashing from a resource to an object, exactly as GD did with
`GdImage`). It behaves like any other object:

```php
$c = hash_init('md5');
var_dump(is_object($c));            // bool(true)
var_dump(gettype($c));              // string(6) "object"
var_dump(get_class($c));            // string(11) "HashContext"
var_dump($c instanceof HashContext) // bool(true)
var_dump($c);                       // object(HashContext)#1 (1) { ["algo"]=> string(3) "md5" }
```

The class is declared by a compiler-injected prelude that is added **only when the
program references it**: one of the functions written in elephc-PHP (`hash_init`,
`hash_update`, `hash_update_file`, `hash_update_stream`, `hash_final`, `hash_copy`,
`hash_hmac_algos`, `hash_hmac_file`, `hash_pbkdf2`, `hash_hkdf`, `md5_file`,
`sha1_file`, the `mhash*` family), the `HashContext` class, a `hash()` /
`hash_file()` call that passes `$options`, or a `use function` import of either.
Programs that only use the one-shot builtins do not declare the class.

Supported and matching PHP:

- `is_object()`, `gettype()`, `get_class()`, `instanceof`, and a parameter or return
  typed `HashContext`.
- `var_dump()`, including the object handle: a context is drawn from the same handle
  pool as ordinary objects, and consumes **no** resource id, so it does not shift the
  ids of surrounding `fopen()` streams.
- `hash_copy()` returns an independent object — feeding the original after copying
  does not affect the copy, and finalizing the original leaves the copy usable.
- Direct construction is rejected. PHP raises `Error: Call to private
  HashContext::__construct() from global scope` at runtime; elephc rejects it at
  compile time. `hash_init()` is the only way to obtain one on either side.
- Using a context after `hash_final()` raises PHP's exact catchable
  `TypeError: hash_update(): Argument #1 ($context) must be a valid, non-finalized HashContext`
  (likewise for `hash_final()`, `hash_copy()`, `hash_update_file()` and
  `hash_update_stream()`).
- `clone $context` gives the copy its own state, like `hash_copy()`. Cloning a
  finalized context throws `ValueError: Cannot clone a finalized HashContext`.
- The context is freed automatically when the object goes out of scope.

Known divergences:

- **`serialize()` throws.** PHP serializes a `HashContext` together with its full
  internal digest state so it round-trips. elephc holds an opaque bridge handle and
  cannot reproduce that, so `__serialize()` raises an `Exception` rather than emitting
  a reduced string that would look like a serialized context without being one.
- **The object has public properties.** PHP's `HashContext` declares none: `isset()`,
  `get_object_vars()`, an `(array)` cast, `foreach` and `json_encode()` see an empty
  object, and `var_dump()` shows `algo` through its debug handler alone. elephc keeps
  the algorithm name and its internal state in public properties (`$algo` and two
  named `$__elephc_...`) so the hashing functions can read them, which makes them
  visible to those operations. Treat them as read-only: writing to one corrupts the
  context.
- **Inside `eval()`**, `hash_init()` still returns a resource: the eval interpreter has
  its own hashing implementation that has not been moved to the object model, so
  `clone` does not apply there (use `hash_copy()`). `hash_update_file()`, `md5_file()`,
  `sha1_file()` and `hash_hmac_file()` read local files only, and `hash_update_stream()`
  reads streams opened inside the `eval()`.
- **Three-argument `hash_file()` reports through the shared file reader.** Without
  `$options` the file is read by the same runtime helper as `file_get_contents()`, so a
  missing file or a directory yields `false` with
  `Warning: file_get_contents(): Failed to open stream` where PHP names `hash_file()`,
  and a `file://` URL is not opened. Passing `$options` (an empty array is enough)
  selects the stream-based path, which matches PHP.

#### HMAC streaming

`HASH_HMAC` in the `$flags` of `hash_init()` turns the context into an HMAC keyed by
`$key`. Feeding it in pieces gives the digest of `hash_hmac()`:

```php
$c = hash_init('sha256', HASH_HMAC, 'the key');
hash_update($c, 'the ');
hash_update($c, 'message');
echo hash_final($c);   // same as hash_hmac('sha256', 'the message', 'the key')
```

Only cryptographic algorithms can key an HMAC (`hash_hmac_algos()` lists them), and
the key must not be empty; both mistakes throw `ValueError` with PHP's message.

#### Seeds and secrets

MurmurHash3 (`murmur3a`, `murmur3c`, `murmur3f`) and xxHash (`xxh32`, `xxh64`, `xxh3`,
`xxh128`) read a `seed` from the `$options` of `hash()`, `hash_file()` and
`hash_init()`. `xxh3` and `xxh128` alternatively take a `secret` of at least 136 bytes.
Every other algorithm ignores `$options`.

```php
echo hash('xxh32', 'hello', false, ['seed' => 42]);     // 4d02c966
echo hash('xxh64', 'hello', options: ['seed' => 42]);   // c3629e6318d53932
```

As in PHP, `murmur3a`, `murmur3c` and `xxh32` use the low 32 bits of the seed, a seed
that is not an `int` counts as `0` (with a deprecation notice from PHP 8.4), bytes of a
secret past the first 256 are discarded with a warning, and passing both `seed` and
`secret` throws `Error`.

`hash()` and `hash_file()` are native routines; a direct call that passes `$options` is
compiled to an elephc-PHP helper instead. A callable (`$f = "hash"; $f(...)`,
`hash(...)`, `call_user_func("hash", ...)`) reaches the native routine, which takes
`$algo`, `$data` and `$binary`: passing `$options` that way is refused at compile
time, where PHP accepts it.

#### Key derivation

```php
$key  = hash_pbkdf2('sha256', $password, $salt, 600000, 32, true);  // 32 raw bytes
$okm  = hash_hkdf('sha256', $input_key, 42, 'context info', $salt); // 42 raw bytes
```

`hash_pbkdf2()` returns hex digits unless `$binary` is `true`, and `$length` then
counts hex digits. `hash_hkdf()` always returns raw bytes. Both accept only the
algorithms of `hash_hmac_algos()`. A derived key larger than 1 GiB is refused with
`ValueError` rather than attempted.

#### Hashing files and streams

`md5_file()`, `sha1_file()`, `hash_hmac_file()` and `hash_update_file()` read the file
in chunks through PHP streams, so a large file is never held in memory.
`hash_update_stream()` reads from a stream you opened and reports how many bytes it
consumed. A file that cannot be opened raises PHP's `Failed to open stream` warning
and yields `false`; a filename containing a NUL byte throws `ValueError`. A `file://`
URL names a local path when nothing, a slash or `localhost/` follows the scheme; any
other host is refused with PHP's `Remote host file access not supported` warning.

A directory the process may read opens and cannot be read (one it may not read fails to
open, with `Permission denied`). As in PHP, that raises the notice
`Read of 8192 bytes failed with errno=21 Is a directory`; `md5_file()` then returns the
digest of the empty input it read, and `sha1_file()`, `hash_hmac_file()`,
`hash_update_file()` and `hash_file()` called with `$options` return `false`.

`hash_update_file()` takes a stream context as its third argument: any other resource
throws `TypeError: hash_update_file(): supplied resource is not a valid Stream-Context
resource`.

A user error handler receives one warning for a local file that does not open, under
the name of the function called, as in PHP. For a URL that does not open (`php://`,
`http://`, an unknown scheme) the handler is also called for the underlying
`fopen(): Failed to open stream`, and the reason reported is `operation failed`.

#### `mhash`

The `mhash*()` functions and the `MHASH_*` constants are provided for old code. As in
PHP, every `mhash*()` call reports a deprecation naming the function called (for
example `Function mhash_count() is deprecated since 8.1`) and, from PHP 8.5, every
read of a `MHASH_*` constant reports its own deprecation. Use
`hash()` and `hash_hmac()` with `$binary = true` instead.

#### `crypt`

`crypt()` computes the hashes of php-src's own implementation, which PHP uses on every
platform, so a compiled program prints the same hash on every target whatever the C
library's `crypt(3)` supports. The salt chooses the algorithm:

| Salt | Algorithm |
|---|---|
| two characters of `./0-9A-Za-z` | standard DES (only the first 8 password bytes count) |
| `_` + 4 count + 4 salt characters | extended DES |
| `$1$` + up to 8 characters | MD5 |
| `$2a$`, `$2b$`, `$2x$` or `$2y$` + 2-digit cost (04 to 31) + `$` + 22 characters | bcrypt (only the first 72 password bytes count) |
| `$5$` or `$6$`, optional `rounds=N$` (1000 to 999999999), up to 16 characters | SHA-256 or SHA-512 |

As in PHP:

- Both strings end at their first NUL byte, and the salt is cut to `CRYPT_SALT_LENGTH`
  (123) bytes.
- A salt that names no algorithm, or names one with an invalid setting (a bcrypt cost
  outside 04 to 31, SHA rounds outside their range), returns `"*0"`, or `"*1"` when the
  salt itself starts with `*0`, so the failure string never equals the salt. No warning
  is raised.
- The `CRYPT_*` constants are `1` (every algorithm is available) and
  `CRYPT_SALT_LENGTH` is `123`.

To verify a password, hash it with the stored hash as the salt and compare with
`hash_equals()`. New code should prefer `password_hash()` and `password_verify()`.

```php
<?php
$hash = crypt("secret", '$6$rounds=5000$somesalt$');
echo hash_equals($hash, crypt("secret", $hash)) ? "ok" : "denied";
```

### Symmetric encryption (OpenSSL-compatible)

elephc implements `openssl_encrypt()`, `openssl_decrypt()`,
`openssl_cipher_iv_length()`, and `openssl_get_cipher_methods()` on both compiled
and `eval()` paths. The compiled AOT path links the managed `openssl-crypto`
package — a libcrypto-only OpenSSL 3.6.4 build — through the `elephc-openssl`
bridge and reports PHP's exact 135-name default-provider catalog. It does not use
a system OpenSSL, and programs that do not use cipher builtins do not link
libcrypto. Declare the package in the project manifest:

```toml
[native.dependencies]
openssl-crypto = "3.6.4"
zlib = "1.3.2"
```

The AOT catalog is exactly what `openssl_get_cipher_methods()` returns: AES,
ARIA, Camellia, ChaCha20, DES-EDE/EDE3, NULL, and SM4 in CBC, CTS, CFB/CFB1/CFB8,
CTR, ECB, GCM, CCM, OCB, OFB, SIV, GCM-SIV, wrap, and XTS modes, plus the
AES-CBC-HMAC composite entries. The legacy provider is deliberately not loaded;
PHP's default-provider list does not include BF/CAST/DES/IDEA/RC2/RC4/SEED.

The `eval()` interpreter retains its smaller pure-Rust cipher implementation
(the 12 AES CBC/CTR/ECB/GCM methods) so eval-only programs stay free of the
libcrypto native package. AOT code has the full 135-method surface.

Cipher names are case-insensitive. Without `OPENSSL_RAW_DATA`, encryption returns
Base64 and decryption accepts Base64. With the flag, both functions exchange raw
bytes. The supported option constants are:

| Constant | Value | Behavior |
|---|---:|---|
| `OPENSSL_RAW_DATA` | 1 | Exchange raw ciphertext instead of Base64. |
| `OPENSSL_ZERO_PADDING` | 2 | Disable PKCS#7 padding for CBC/ECB; plaintext must be block-aligned. |
| `OPENSSL_DONT_ZERO_PAD_KEY` | 4 | Reject a short key instead of zero-padding it. |

Short keys are zero-padded by default and long keys are truncated.

CBC and CTR IVs are zero-padded or truncated to 16 bytes. GCM accepts every
non-empty IV length, reports 12 as its default, writes a 1–16 byte authentication
tag through encrypt's by-reference `$tag`, and authenticates the supplied `$tag`
and `$aad` during decryption. Unknown ciphers, invalid tag/IV lengths, padding
errors, and GCM authentication failures return `false`.

PHP's warning text is not yet reproduced for OpenSSL failures or successful
CBC/CTR IV normalization; the cryptographic result and `false` return behavior
match the supported PHP fixtures. See the
[`examples/openssl_crypt`](https://github.com/illegalstudio/elephc/tree/main/examples/openssl_crypt)
program for CBC and GCM round trips.

`parse_url()` follows PHP's component shapes: without a selector (or with any
negative selector) it returns an associative array containing only present keys,
with `port` stored as an integer. `PHP_URL_SCHEME` through `PHP_URL_FRAGMENT`
select one string or integer component, returning `null` when that component is
absent. A malformed URL returns `false` in either mode; selectors greater than
`PHP_URL_FRAGMENT` raise a catchable `ValueError`. Query and fragment bytes are
returned verbatim rather than decoded.

Regex functions are documented separately in [Regex](regex.md), including the
managed `pcre2` declaration required when a `preg_*` program is finally linked.
