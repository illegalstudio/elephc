---
title: "ftp_mlsd()"
description: "Returns the machine-readable listing of a remote directory as arrays of facts."
---

## ftp_mlsd()

```php
function ftp_mlsd(mixed $ftp, string $directory): array|false
```

Returns the machine-readable listing of a remote directory as arrays of facts.

**Parameters**:
- `$ftp` (`mixed`)
- `$directory` (`string`)

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_mlsd` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_mlsd.md).
