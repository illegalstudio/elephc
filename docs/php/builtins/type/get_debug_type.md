---
title: "get_debug_type()"
description: "Returns the type name of a value in the form PHP uses in type errors."
---

## get_debug_type()

```php
function get_debug_type(mixed $value): string
```

Returns the type name of a value in the form PHP uses in type errors.

**Parameters**:
- `$value` (`mixed`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `get_debug_type` is implemented in the compiler, see [the internals page](../../../internals/builtins/type/get_debug_type.md).
