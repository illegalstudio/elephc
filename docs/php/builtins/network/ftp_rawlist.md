---
title: "ftp_rawlist()"
description: "Returns the detailed listing lines of a remote directory."
---

## ftp_rawlist()

```php
function ftp_rawlist(mixed $ftp, string $directory, bool $recursive = false): array|false
```

Returns the detailed listing lines of a remote directory.

**Parameters**:
- `$ftp` (`mixed`)
- `$directory` (`string`)
- `$recursive` (`bool`), default `false`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_rawlist` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_rawlist.md).
