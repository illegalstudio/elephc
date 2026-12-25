---
title: "Regex"
description: "PCRE2-backed regular expressions, preg_* functions, SPL regex iterators, and native library requirements."
sidebar:
  order: 7
---

elephc implements PHP regular expressions with PCRE2 through the PCRE2 8-bit
API (`pcre2_compile_8` / `pcre2_match_8`). Regex support is an optional runtime feature:
programs that do not use regex do not link PCRE2, while programs that use
`preg_*`, `mb_ereg_match()`, `RegexIterator`, or `RecursiveRegexIterator`
request PCRE2 during the final native link step.

## Build requirements

Building `elephc` itself does not require PCRE2:

```bash
cargo build
```

PCRE2 is required when compiling a PHP program whose generated binary can call
regex helpers. elephc adds the required native libraries automatically:

```text
-lelephc_pcre2 -lpcre2-8
```

`elephc_pcre2` is a small Rust shim (built as `libelephc_pcre2.a` from
`crates/elephc-pcre2`) that implements the PCRE2 POSIX-wrapper symbols
(`pcre2_regcomp`/`pcre2_regexec`/`pcre2_regfree`) on top of the PCRE2 8-bit API,
so only `libpcre2-8` is required from the system.

Install the PCRE2 development package before compiling regex-using programs:

| Platform | Command |
|---|---|
| macOS with Homebrew | `brew install pcre2` |
| Debian / Ubuntu | `sudo apt install libpcre2-dev` |
| Alpine Linux | `apk add pcre2-dev` |
| Fedora | `sudo dnf install pcre2-devel` |
| Arch Linux | `sudo pacman -S pcre2` |

On macOS, elephc automatically searches `/opt/homebrew/lib` and
`/usr/local/lib` when optional native dependencies are linked. On Linux, the
system package normally installs PCRE2 into the default linker search path. If
PCRE2 is installed in a custom prefix, pass the library directory explicitly:

```bash
cargo run -- --link-path /opt/pcre2/lib path/to/program.php
```

The project Docker images used by `scripts/test-linux-x86_64.sh` and
`scripts/test-linux-arm64.sh` include `pcre2-dev`; rebuild the image after a
Dockerfile change with `--rebuild`.

## Compiling a Regex Program

Example PHP source:

```php
<?php
$subject = "order-42";

if (preg_match('/order-(\d+)/', $subject, $matches)) {
    echo $matches[1];
}
```

Compile and run it the same way as any other elephc program:

```bash
cargo run -- path/to/program.php
./path/to/program
```

No manual `--link pcre2-8` flag is needed when PCRE2 is installed in a known
linker path; elephc requests the shim and `pcre2-8` automatically when regex is
present in the checked program.

Common linker failures mean the native PCRE2 libraries were not found:

| Error shape | Fix |
|---|---|
| `library not found for -lpcre2-8` | Install PCRE2 with Homebrew or pass `--link-path` for a custom prefix |
| `cannot find -lpcre2-8` | Install the platform PCRE2 development package |
| `undefined reference to pcre2_*` | Ensure `pcre2-8` (and the `elephc_pcre2` shim archive) are available when doing manual link experiments |

## Supported Functions

| Function | Signature | Description |
|---|---|---|
| `preg_match()` | `preg_match($pattern, $subject, &$matches = null, $flags = 0, $offset = 0): int\|false` | Test regex match (1 or 0); `$matches` receives the full match and capture groups (named groups also populate string keys). `$flags` supports `PREG_OFFSET_CAPTURE` and `PREG_UNMATCHED_AS_NULL`; `$offset` starts the search at a byte offset (out-of-range offsets throw `ValueError`). Returns `false` with a warning on pattern errors |
| `preg_match_all()` | `preg_match_all($pattern, $subject, &$matches = null, $flags = 0, $offset = 0): int\|false` | Count all non-overlapping matches; `$matches` follows `PREG_PATTERN_ORDER` (default), `PREG_SET_ORDER`, `PREG_OFFSET_CAPTURE`, and `PREG_UNMATCHED_AS_NULL` |
| `preg_replace()` | `preg_replace($pattern, $replacement, $subject, $limit = -1, &$count = null): string\|array\|null` | Replace regex matches; `$pattern`/`$replacement`/`$subject` may each be a string or an array. `$n`, `${n}`, `${name}`, and `\n` backreferences expand captured groups; `$count` receives the replacement count; `$limit` caps replacements |
| `preg_filter()` | `preg_filter($pattern, $replacement, $subject, $limit = -1, &$count = null): string\|array\|null` | Like `preg_replace()` but only returns subjects that had at least one match (string subject with no match yields `null`) |
| `preg_replace_callback()` | `preg_replace_callback($pattern, $callback, $subject, $limit = -1, &$count = null, $flags = 0): string\|array\|null` | Replace regex matches with the callback return value; the callback receives the `$matches` array (`PREG_OFFSET_CAPTURE`/`PREG_UNMATCHED_AS_NULL` shape it with `$flags`) |
| `preg_replace_callback_array()` | `preg_replace_callback_array($pattern, $subject, $limit = -1, &$count = null, $flags = 0): string\|array\|null` | `$pattern` maps each pattern to its own callback; subjects may be a string or an array |
| `preg_split()` | `preg_split($pattern, $subject, $limit = -1, $flags = 0): array\|false` | Split string by regex; supports no-empty, delimiter-capture, offset-capture, and positive limits |
| `preg_quote()` | `preg_quote($string, $delimiter = null): string` | Escape regex metacharacters (`. \ + * ? [ ^ ] $ ( ) { } = ! > < | : - #`), NUL bytes, and the optional delimiter |
| `preg_grep()` | `preg_grep($pattern, $array, $flags = 0): array\|false` | Return the array entries matching the pattern with keys preserved; `PREG_GREP_INVERT` selects non-matching entries |
| `preg_last_error()` | `preg_last_error(): int` | Return the last `PREG_*` error code (`PREG_NO_ERROR`, `PREG_INTERNAL_ERROR`, `PREG_BACKTRACK_LIMIT_ERROR`, `PREG_RECURSION_LIMIT_ERROR`, `PREG_BAD_UTF8_ERROR`, `PREG_BAD_UTF8_OFFSET_ERROR`, `PREG_JIT_STACKLIMIT_ERROR`) |
| `preg_last_error_msg()` | `preg_last_error_msg(): string` | Return the message for the last preg error code |
| `mb_ereg_match()` | `mb_ereg_match($pattern, $subject, $options = null): bool` | Test whether the pattern matches at the **start** of the subject (anchored, like PHP's mbregex). The pattern is a bare mbregex pattern with no delimiters. Runs on the same PCRE2-backed runtime; UTF-8/ASCII patterns are supported, and the `i` option enables case-insensitive matching (other recognized mbregex options are accepted without additional effect) |

## Pattern Syntax

PCRE syntax is passed to PCRE2 directly, so lookahead, lookbehind, lazy
quantifiers, shorthand classes, and Unicode property escapes are available.

### Delimiters

The opening delimiter is the first byte of the pattern. Besides the canonical
`/`, elephc supports any non-alphanumeric, non-whitespace, non-backslash single
character as a delimiter, e.g. `#`, `~`, `!`, `%`, `@`, `|`:

```php
preg_match('#^(\w+):(\w+)$#', 'a:b', $m);
preg_match('~\d+~', 'x42', $m);
```

The closing delimiter is the same character, located past any trailing modifier
letters, skipping backslash-escaped delimiters. Bracket-pair delimiters (`()`,
`{}`, `[]`, `<>`) nest like php-src. A pattern whose first byte is alphanumeric,
a backslash, or NUL fails with `Delimiter must not be alphanumeric, backslash, or
NUL`; a pattern without a closing delimiter fails with `No ending delimiter` /
`No ending matching delimiter`; an empty pattern fails with `Empty regular
expression`.

### Modifiers

elephc maps these trailing modifiers to PCRE2 wrapper flags:

| Modifier | Meaning |
|---|---|
| `i` | Case-insensitive matching |
| `m` | Multiline anchor behavior |
| `n` | Non-capturing groups only (`(?:...)`) participate in captures |
| `s` | Dotall; `.` can match newlines |
| `x` | Extended mode; whitespace and `#` comments in the pattern are ignored |
| `A` | Anchored; the match must start at the offset |
| `D` | `$` matches only at the very end of the subject |
| `J` | Duplicate named groups are allowed |
| `S` | Extra pattern analysis (accepted, no behavioral change) |
| `U` | Ungreedy matching |
| `u` | UTF-8 mode with Unicode properties and UCP classes |
| `X` | Extra PCRE behavior (accepted, no behavioral change) |

Whitespace between modifiers is ignored. The removed `/e` modifier and unknown
modifiers fail with php-src's warning text and return `false`/`null`.

## Captures and Replacements

`preg_match()` supports the optional `$matches` output parameter. `$matches[0]`
is the full match, and `$matches[1]` onward contain compiled numbered capture
groups. Unmatched interior captures are empty strings; trailing unmatched groups
are omitted.

Named capture groups are supported in all three PCRE spellings — `(?P<name>...)`,
`(?<name>...)`, and `(?'name'...)`. A named group's substring appears in
`$matches['name']` in addition to its numeric index (numbering follows PCRE's
left-to-right opening-parenthesis order across named and unnamed groups). Named
string keys are populated when `$matches` is a boxed-`Mixed` destination — a
`?array`/`array` by-reference parameter, as PHP's own `$matches` variables and
symfony's `Parser::preg_match()` wrapper are. A `$matches` variable typed as a
plain indexed array keeps only its numeric keys. A trailing named group that did
not participate in the match is omitted (so `isset($matches['name'])` is false),
matching PHP.

`preg_replace()` expands `$0`..`$99` and `\0`..`\99` to captured groups.
Unmatched optional groups and missing groups expand to an empty string.

`preg_replace_callback()` passes the same `$matches` array shape to the
callback. Descriptor-backed closure captures and first-class-callable receivers
are preserved when callbacks are stored in variables or passed through
`callable` parameters. Runtime string callback variables can target user
functions and public static methods, and callable-array variables such as
`[$object, $method]` and `[$class, $method]` can target public methods when the
runtime strings select them.

## Split Flags

`preg_split()` supports:

| Constant | Behavior |
|---|---|
| `PREG_SPLIT_NO_EMPTY` | Drop empty split elements |
| `PREG_SPLIT_DELIM_CAPTURE` | Include delimiter capture groups in the result |
| `PREG_SPLIT_OFFSET_CAPTURE` | Return value/offset pairs |

Positive limits are supported.

## SPL Regex Iterators

`RegexIterator` and `RecursiveRegexIterator` use the same PCRE2-backed runtime
as the `preg_*` functions. Their supported modes and flags are documented in
[SPL](spl.md). Using either class makes the generated binary request PCRE2 at
link time.

## Current Limitations

- PCRE2 is currently an external native dependency, not a vendored static bundle.
  A future dependency workflow may provide a command such as `elephc lib add
  pcre2`, but that command does not exist yet.
- Regex runtime detection is conservative around dynamic `instanceof`: programs
  that can dynamically reference emitted SPL regex classes may link PCRE2 even
  when they do not call `preg_*` directly.
- Match-time engine limits (`pcre.backtrack_limit`, `pcre.recursion_limit`, JIT)
  follow the linked PCRE2 defaults; `PREG_BACKTRACK_LIMIT_ERROR` and friends are
  reported through `preg_last_error()` when the engine trips them.
