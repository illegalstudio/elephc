---
title: "ftp_nb_fput()"
description: "Starts a non-blocking upload of an open stream to a remote file."
---

## ftp_nb_fput()

```php
function ftp_nb_fput(mixed $ftp, string $remote_filename, mixed $stream, int $mode = FTP_BINARY, int $offset = 0): int
```

Starts a non-blocking upload of an open stream to a remote file.

**Parameters**:
- `$ftp` (`mixed`)
- `$remote_filename` (`string`)
- `$stream` (`mixed`)
- `$mode` (`int`), default `FTP_BINARY`, optional
- `$offset` (`int`), default `0`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_nb_fput` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_nb_fput.md).
