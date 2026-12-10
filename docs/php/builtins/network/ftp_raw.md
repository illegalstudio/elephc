---
title: "ftp_raw()"
description: "Sends an arbitrary command to the FTP server and returns the reply lines."
---

## ftp_raw()

```php
function ftp_raw(mixed $ftp, string $command): ?array
```

Sends an arbitrary command to the FTP server and returns the reply lines.

**Parameters**:
- `$ftp` (`mixed`)
- `$command` (`string`)

**Returns**: `?array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_raw` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_raw.md).
