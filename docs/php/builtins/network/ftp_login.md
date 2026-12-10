---
title: "ftp_login()"
description: "Logs in to an FTP connection."
---

## ftp_login()

```php
function ftp_login(mixed $ftp, string $username, string $password): bool
```

Logs in to an FTP connection.

**Parameters**:
- `$ftp` (`mixed`)
- `$username` (`string`)
- `$password` (`string`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_login` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_login.md).
