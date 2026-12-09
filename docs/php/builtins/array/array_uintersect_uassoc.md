---
title: "array_uintersect_uassoc()"
description: "Computes the intersection of arrays with an additional index check, comparing data and indexes by user callbacks."
---

## array_uintersect_uassoc()

```php
function array_uintersect_uassoc(array $array, ...$rest): array
```

Computes the intersection of arrays with an additional index check, comparing data and indexes by user callbacks.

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

For how `array_uintersect_uassoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_uintersect_uassoc.md).
