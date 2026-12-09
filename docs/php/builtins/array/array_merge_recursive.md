---
title: "array_merge_recursive()"
description: "Recursively merges any number of arrays, combining scalar collisions into lists."
---

## array_merge_recursive()

```php
function array_merge_recursive(...$arrays): array
```

Recursively merges any number of arrays, combining scalar collisions into lists.

**Parameters**:
- `...$arrays` - variadic: collects excess arguments into `$arrays`.

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_merge_recursive` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_merge_recursive.md).
