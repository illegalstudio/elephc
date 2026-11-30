---
title: "asort()"
description: "Sorts an array and maintains index association."
---

## asort()

```php
function asort(array $array, int $flags = 0): bool
```

Sorts an array and maintains index association.

**Parameters**:
- `$array` (`array`), passed by reference
- `$flags` (`int`), default `0`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `asort` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/asort.md).
