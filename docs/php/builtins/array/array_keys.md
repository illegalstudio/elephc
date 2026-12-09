---
title: "array_keys()"
description: "Returns all the keys of an array."
---

## array_keys()

```php
function array_keys(array $array, mixed $filter_value, bool $strict = false): array
```

Returns all the keys of an array.

**Parameters**:
- `$array` (`array`)
- `$filter_value` (`mixed`)
- `$strict` (`bool`), default `false`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_keys` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_keys.md).
