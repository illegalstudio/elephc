---
title: "ftp_get()"
description: "Downloads a remote file and saves it to a local file."
---

## ftp_get()

```php
function ftp_get(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool
```

Downloads a remote file and saves it to a local file.

**Parameters**:
- `$ftp` (`mixed`)
- `$local_filename` (`string`)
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

For how `ftp_get` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_get.md).
