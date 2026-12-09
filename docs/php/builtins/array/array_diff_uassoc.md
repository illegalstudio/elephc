---
title: "array_diff_uassoc()"
description: "Computes the difference of arrays with additional index check performed by a callback function."
---

## array_diff_uassoc()

```php
function array_diff_uassoc(mixed $array, mixed $array2, mixed $key_compare_func): array
```

Computes the difference of arrays with additional index check performed by a callback function.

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

For how `array_diff_uassoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_diff_uassoc.md).
