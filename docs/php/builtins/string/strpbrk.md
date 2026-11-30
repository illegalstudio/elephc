---
title: "strpbrk()"
description: "Returns the suffix beginning at the first byte found in a character list, or false."
---

## strpbrk()

```php
function strpbrk(string $string, string $characters): mixed
```

Returns the suffix beginning at the first byte found in a character list, or false.

**Parameters**:
- `$string` (`string`)
- `$characters` (`string`)

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strpbrk` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strpbrk.md).
