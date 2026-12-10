---
title: "ftp_size()"
description: "Returns the size of a remote file, or -1 on error."
---

## ftp_size()

```php
function ftp_size(mixed $ftp, string $filename): int
```

Returns the size of a remote file, or -1 on error.

**Parameters**:
- `$ftp` (`mixed`)
- `$filename` (`string`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_size` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_size.md).
