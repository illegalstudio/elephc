---
title: "array_udiff_uassoc()"
description: "Computes the difference of arrays with additional index check, comparing data and indexes by callback functions."
---

## array_udiff_uassoc()

```php
function array_udiff_uassoc(mixed $array, mixed $array2, mixed $value_compare_func, mixed $key_compare_func): array
```

Computes the difference of arrays with additional index check, comparing data and indexes by callback functions.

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

For how `array_udiff_uassoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_udiff_uassoc.md).
