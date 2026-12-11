---
title: "strspn()"
description: "Finds the length of the initial segment of a string consisting entirely of characters contained within a given mask."
---

## strspn()

```php
function strspn(string $string, string $characters, int $offset = 0, ?int $length = null): int
```

Finds the length of the initial segment of a string consisting entirely of characters contained within a given mask.

**Parameters**:
- `$string` (`string`)
- `$characters` (`string`)
- `$offset` (`int`), default `0`, optional
- `$length` (`?int`), default `null`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strspn` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strspn.md).
