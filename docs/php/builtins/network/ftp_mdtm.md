---
title: "ftp_mdtm()"
description: "Returns the last modification time of a remote file as a Unix timestamp, or -1 on error."
---

## ftp_mdtm()

```php
function ftp_mdtm(mixed $ftp, string $filename): int
```

Returns the last modification time of a remote file as a Unix timestamp, or -1 on error.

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

For how `ftp_mdtm` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_mdtm.md).
