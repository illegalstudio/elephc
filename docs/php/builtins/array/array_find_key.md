---
title: "array_find_key()"
description: "Returns the key of the first element satisfying a predicate callback, or null."
---

## array_find_key()

```php
function array_find_key(mixed $array, mixed $callback): mixed
```

Returns the key of the first element satisfying a predicate callback, or null.

**Parameters**:
- `$array` (`mixed`)
- `$callback` (`mixed`)

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_find_key` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_find_key.md).
