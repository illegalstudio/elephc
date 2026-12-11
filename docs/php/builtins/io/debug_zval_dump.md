---
title: "debug_zval_dump()"
description: "Dumps a value like var_dump(), adding each string, array, object and resource's reference count."
---

## debug_zval_dump()

```php
function debug_zval_dump(mixed $value, ...$values): void
```

Dumps a value like var_dump(), adding each string, array, object and resource's reference count.

**Parameters**:
- `$value` (`mixed`)
- `...$values` - variadic: collects excess arguments into `$values`.

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `debug_zval_dump` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/debug_zval_dump.md).
