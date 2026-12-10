---
title: "ftp_site()"
description: "Sends a SITE command to the FTP server."
---

## ftp_site()

```php
function ftp_site(mixed $ftp, string $command): bool
```

Sends a SITE command to the FTP server.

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

For how `ftp_site` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_site.md).
