---
title: "ftp_chmod()"
description: "Sets the permissions of a remote file with SITE CHMOD."
---

## ftp_chmod()

```php
function ftp_chmod(mixed $ftp, int $permissions, string $filename): int|false
```

Sets the permissions of a remote file with SITE CHMOD.

**Parameters**:
- `$ftp` (`mixed`)
- `$permissions` (`int`)
- `$filename` (`string`)

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_chmod` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_chmod.md).
