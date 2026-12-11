---
title: "strnatcasecmp()"
description: "Case insensitive string comparisons using a natural order algorithm."
---

## strnatcasecmp()

```php
function strnatcasecmp(string $string1, string $string2): int
```

Case insensitive string comparisons using a natural order algorithm.

**Parameters**:
- `$string1` (`string`)
- `$string2` (`string`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strnatcasecmp` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strnatcasecmp.md).
