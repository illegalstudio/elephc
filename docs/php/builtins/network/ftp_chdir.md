---
title: "ftp_chdir()"
description: "Changes the current remote directory."
---

## ftp_chdir()

```php
function ftp_chdir(mixed $ftp, string $directory): bool
```

Changes the current remote directory.

**Parameters**:
- `$ftp` (`mixed`)
- `$directory` (`string`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_chdir` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_chdir.md).
