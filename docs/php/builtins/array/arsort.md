---
title: "arsort()"
description: "Sorts an array in descending order and maintains index association."
---

## arsort()

```php
function arsort(array $array, int $flags = 0): bool
```

Sorts an array in descending order and maintains index association.

**Parameters**:
- `$array` (`array`), passed by reference
- `$flags` (`int`), default `0`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `arsort` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/arsort.md).
