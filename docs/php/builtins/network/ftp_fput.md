---
title: "ftp_fput()"
description: "Uploads the contents of an open stream to a remote file."
---

## ftp_fput()

```php
function ftp_fput(mixed $ftp, string $remote_filename, mixed $stream, int $mode = FTP_BINARY, int $offset = 0): bool
```

Uploads the contents of an open stream to a remote file.

**Parameters**:
- `$ftp` (`mixed`)
- `$remote_filename` (`string`)
- `$stream` (`mixed`)
- `$mode` (`int`), default `FTP_BINARY`, optional
- `$offset` (`int`), default `0`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_fput` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_fput.md).
