---
title: "rmdir()"
description: "Removes a directory."
---

## rmdir()

```php
function rmdir(string $directory, mixed $context = null): bool
```

Removes a directory.

**Parameters**:
- `$directory` (`string`)
- `$context` (`mixed`), default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `rmdir` is implemented in the compiler, see [the internals page](../../../internals/builtins/filesystem/rmdir.md).
