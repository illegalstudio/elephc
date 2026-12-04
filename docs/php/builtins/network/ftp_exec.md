---
title: "ftp_exec()"
description: "Requests execution of a command on the FTP server with SITE EXEC."
---

## ftp_exec()

```php
function ftp_exec(mixed $ftp, string $command): bool
```

Requests execution of a command on the FTP server with SITE EXEC.

**Parameters**:
- `$ftp` (`mixed`)
- `$command` (`string`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_exec` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_exec.md).
