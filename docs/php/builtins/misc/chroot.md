---
title: "chroot()"
description: "Changes the root directory of the process and moves into it."
---

## chroot()

```php
function chroot(string $directory): bool
```

Changes the root directory of the process and moves into it.

**Parameters**:
- `$directory` (`string`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `chroot` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/chroot.md).
