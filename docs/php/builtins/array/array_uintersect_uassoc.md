---
title: "array_uintersect_uassoc()"
description: "Computes the intersection of arrays with additional index check, comparing data and indexes by separate callback functions."
---

## array_uintersect_uassoc()

```php
function array_uintersect_uassoc(mixed $array, mixed $array2, mixed $value_compare_func, mixed $key_compare_func): array
```

Computes the intersection of arrays with additional index check, comparing data and indexes by separate callback functions.

**Parameters**:
- `$array` (`mixed`)
- `$array2` (`mixed`)
- `$value_compare_func` (`mixed`)
- `$key_compare_func` (`mixed`)

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_uintersect_uassoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_uintersect_uassoc.md).
