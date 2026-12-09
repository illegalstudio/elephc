---
title: "array_intersect_uassoc()"
description: "Computes the intersection of arrays with an additional index check performed by a user callback."
---

## array_intersect_uassoc()

```php
function array_intersect_uassoc(array $array, ...$rest): array
```

Computes the intersection of arrays with an additional index check performed by a user callback.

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

For how `array_intersect_uassoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_intersect_uassoc.md).
