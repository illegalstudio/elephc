---
title: "ftp_nb_get()"
description: "Starts a non-blocking download of a remote file into a local file."
---

## ftp_nb_get()

```php
function ftp_nb_get(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int|false
```

Starts a non-blocking download of a remote file into a local file.

**Parameters**:
- `$ftp` (`mixed`)
- `$local_filename` (`string`)
- `$remote_filename` (`string`)
- `$mode` (`int`), default `FTP_BINARY`, optional
- `$offset` (`int`), default `0`, optional

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_nb_get` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_nb_get.md).
