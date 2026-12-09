---
title: "var_export()"
description: "Renders a parsable string representation of a variable."
---

## var_export()

```php
function var_export(mixed $value, bool $return = false): mixed
```

Renders a parsable string representation of a variable.

**Parameters**:
- `$value` (`mixed`)
- `$return` (`bool`), default `false`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `var_export` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/var_export.md).
