---
title: "strrchr()"
description: "Finds the last occurrence of a character in a string."
---

## strrchr()

```php
function strrchr(string $haystack, string $needle, bool $before_needle = false): string|false
```

Finds the last occurrence of a character in a string.

**Parameters**:
- `$haystack` (`string`)
- `$needle` (`string`)
- `$before_needle` (`bool`), default `false`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strrchr` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strrchr.md).
