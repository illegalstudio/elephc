---
title: "ftp_append()"
description: "Appends the contents of a local file to a remote file."
---

## ftp_append()

```php
function ftp_append(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY): bool
```

Appends the contents of a local file to a remote file.

**Parameters**:
- `$ftp` (`mixed`)
- `$remote_filename` (`string`)
- `$local_filename` (`string`)
- `$mode` (`int`), default `FTP_BINARY`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_append` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_append.md).
