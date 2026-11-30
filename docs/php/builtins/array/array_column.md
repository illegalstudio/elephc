---
title: "array_column()"
description: "Returns the values from a single column of an array of arrays."
---

## array_column()

```php
function array_column(array $array, string $column_key, mixed $index_key = null): array
```

Returns the values from a single column of an array of arrays.

**Parameters**:
- `$array` (`array`)
- `$column_key` (`string`)
- `$index_key` (`mixed`), default `null`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_column` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_column.md).
