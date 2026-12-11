---
title: "array_intersect_ukey()"
description: "Computes the intersection of arrays using a callback function on the keys for comparison."
---

## array_intersect_ukey()

```php
function array_intersect_ukey(mixed $array, mixed $array2, mixed $key_compare_func): array
```

Computes the intersection of arrays using a callback function on the keys for comparison.

**Parameters**:
- `$array` (`mixed`)
- `$array2` (`mixed`)
- `$key_compare_func` (`mixed`)

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_intersect_ukey` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_intersect_ukey.md).
