---
title: "ftp_put()"
description: "Uploads a local file to the FTP server."
---

## ftp_put()

```php
function ftp_put(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): bool
```

Uploads a local file to the FTP server.

**Parameters**:
- `$ftp` (`mixed`)
- `$remote_filename` (`string`)
- `$local_filename` (`string`)
- `$mode` (`int`), default `FTP_BINARY`, optional
- `$offset` (`int`), default `0`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_put` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_put.md).
