---
title: "chown()"
description: "Changes file owner."
---

## chown()

```php
function chown(string $filename, string|int $user): bool
```

Changes file owner.

**Parameters**:
- `$filename` (`string`)
- `$user` (`string|int`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `chown` is implemented in the compiler, see [the internals page](../../../internals/builtins/filesystem/chown.md).
