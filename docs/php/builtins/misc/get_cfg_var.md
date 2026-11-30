---
title: "get_cfg_var()"
description: "Returns a php.ini option's value, or false when it is not set."
---

## get_cfg_var()

```php
function get_cfg_var(string $option): mixed
```

Returns a php.ini option's value, or false when it is not set.

**Parameters**:
- `$option` (`string`)

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `get_cfg_var` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/get_cfg_var.md).
