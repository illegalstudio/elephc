---
title: "set_include_path()"
description: "Sets the include_path directive and returns its previous value, or false for an empty path."
---

## set_include_path()

```php
function set_include_path(string $include_path): string|false
```

Sets the include_path directive and returns its previous value, or false for an empty path.

**Parameters**:
- `$include_path` (`string`)

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `set_include_path` is implemented in the compiler, see [the internals page](../../../internals/builtins/web/set_include_path.md).
