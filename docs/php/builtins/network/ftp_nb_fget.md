---
title: "ftp_nb_fget()"
description: "Starts a non-blocking download of a remote file into an open stream."
---

## ftp_nb_fget()

```php
function ftp_nb_fget(mixed $ftp, mixed $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int
```

Starts a non-blocking download of a remote file into an open stream.

**Parameters**:
- `$ftp` (`mixed`)
- `$stream` (`mixed`)
- `$remote_filename` (`string`)
- `$mode` (`int`), default `FTP_BINARY`, optional
- `$offset` (`int`), default `0`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_nb_fget` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_nb_fget.md).
