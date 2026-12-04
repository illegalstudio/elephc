---
title: "ftp_rename()"
description: "Renames a remote file or directory."
---

## ftp_rename()

```php
function ftp_rename(mixed $ftp, string $from, string $to): bool
```

Renames a remote file or directory.

**Parameters**:
- `$ftp` (`mixed`)
- `$from` (`string`)
- `$to` (`string`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_rename` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_rename.md).
