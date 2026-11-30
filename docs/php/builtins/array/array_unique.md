---
title: "array_unique()"
description: "Removes duplicate values from an array."
---

## array_unique()

```php
function array_unique(array $array, int $flags = 2): array
```

Removes duplicate values from an array.

**Parameters**:
- `$array` (`array`)
- `$flags` (`int`), default `2`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_unique` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_unique.md).
