---
title: "ftp_nb_put()"
description: "Starts a non-blocking upload of a local file to the FTP server."
---

## ftp_nb_put()

```php
function ftp_nb_put(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): int|false
```

Starts a non-blocking upload of a local file to the FTP server.

**Parameters**:
- `$ftp` (`mixed`)
- `$remote_filename` (`string`)
- `$local_filename` (`string`)
- `$mode` (`int`), default `FTP_BINARY`, optional
- `$offset` (`int`), default `0`, optional

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_nb_put` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_nb_put.md).
