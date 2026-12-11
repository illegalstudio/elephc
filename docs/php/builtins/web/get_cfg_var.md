---
title: "get_cfg_var()"
description: "Returns a directive's configured value: the --ini or elephc.toml setting, since a compiled program reads no php.ini; false when it was not configured."
---

## get_cfg_var()

```php
function get_cfg_var(string $option): string|array|false
```

Returns a directive's configured value: the --ini or elephc.toml setting, since a compiled program reads no php.ini; false when it was not configured.

**Parameters**:
- `$option` (`string`)

**Returns**: `string|array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `get_cfg_var` is implemented in the compiler, see [the internals page](../../../internals/builtins/web/get_cfg_var.md).
