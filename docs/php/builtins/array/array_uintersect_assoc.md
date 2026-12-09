---
title: "array_uintersect_assoc()"
description: "Computes the intersection of arrays with an additional index check, comparing data by a user callback."
---

## array_uintersect_assoc()

```php
function array_uintersect_assoc(array $array, ...$rest): array
```

Computes the intersection of arrays with an additional index check, comparing data by a user callback.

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

For how `array_uintersect_assoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_uintersect_assoc.md).
