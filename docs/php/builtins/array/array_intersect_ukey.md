---
title: "array_intersect_ukey()"
description: "Computes the intersection of arrays using a user callback to compare keys."
---

## array_intersect_ukey()

```php
function array_intersect_ukey(array $array, ...$rest): array
```

Computes the intersection of arrays using a user callback to compare keys.

**Parameters**:
- `$array` (`array`)
- `...$rest` - variadic: collects excess arguments into `$rest`.

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_intersect_ukey` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_intersect_ukey.md).
