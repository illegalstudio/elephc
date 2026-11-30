---
title: "array_udiff_assoc()"
description: "Computes the difference of arrays with an additional index check, comparing data by a user callback."
---

## array_udiff_assoc()

```php
function array_udiff_assoc(array $array, ...$rest): array
```

Computes the difference of arrays with an additional index check, comparing data by a user callback.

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

For how `array_udiff_assoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_udiff_assoc.md).
