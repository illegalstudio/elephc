---
title: "array_intersect_uassoc()"
description: "Computes the intersection of arrays with additional index check, comparing indexes by a callback function."
---

## array_intersect_uassoc()

```php
function array_intersect_uassoc(mixed $array, mixed $array2, mixed $key_compare_func): array
```

Computes the intersection of arrays with additional index check, comparing indexes by a callback function.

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

For how `array_intersect_uassoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_intersect_uassoc.md).
