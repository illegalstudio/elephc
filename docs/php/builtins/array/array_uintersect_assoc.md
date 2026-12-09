---
title: "array_uintersect_assoc()"
description: "Computes the intersection of arrays with additional index check, comparing data by a callback function."
---

## array_uintersect_assoc()

```php
function array_uintersect_assoc(mixed $array, mixed $array2, mixed $value_compare_func): array
```

Computes the intersection of arrays with additional index check, comparing data by a callback function.

**Parameters**:
- `$array` (`mixed`)
- `$array2` (`mixed`)
- `$value_compare_func` (`mixed`)

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_uintersect_assoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_uintersect_assoc.md).
