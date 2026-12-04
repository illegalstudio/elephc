---
title: "ftp_fget()"
description: "Downloads a remote file and writes it to an open stream."
---

## ftp_fget()

```php
function ftp_fget(mixed $ftp, mixed $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool
```

Downloads a remote file and writes it to an open stream.

**Parameters**:
- `$ftp` (`mixed`)
- `$stream` (`mixed`)
- `$remote_filename` (`string`)
- `$mode` (`int`), default `FTP_BINARY`, optional
- `$offset` (`int`), default `0`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_fget` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_fget.md).
