---
title: "strrchr()"
description: "Returns the suffix starting at the final occurrence of the needle's first byte, or false."
---

## strrchr()

```php
function strrchr(string $haystack, string $needle): mixed
```

Returns the suffix starting at the final occurrence of the needle's first byte, or false.

**Parameters**:
- `$haystack` (`string`)
- `$needle` (`string`)

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strrchr` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strrchr.md).
