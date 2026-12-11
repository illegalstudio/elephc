---
title: "stristr()"
description: "Returns the matching suffix or preceding prefix from a case-insensitive substring search, or false."
---

## stristr()

```php
function stristr(string $haystack, string $needle, bool $before_needle = false): string|false
```

Returns the matching suffix or preceding prefix from a case-insensitive substring search, or false.

**Parameters**:
- `$haystack` (`string`)
- `$needle` (`string`)
- `$before_needle` (`bool`), default `false`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

**Examples**:

```php
echo stristr("Hello World", "WORLD");  // World
```

## Internals

For how `stristr` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/stristr.md).
