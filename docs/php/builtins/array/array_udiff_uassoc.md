---
title: "array_udiff_uassoc()"
description: "Computes the difference of arrays with an additional index check, comparing data and indexes by user callbacks."
---

## array_udiff_uassoc()

```php
function array_udiff_uassoc(array $array, ...$rest): array
```

Computes the difference of arrays with an additional index check, comparing data and indexes by user callbacks.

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

For how `array_udiff_uassoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_udiff_uassoc.md).
