---
title: "ftp_pasv()"
description: "Turns passive mode on or off."
---

## ftp_pasv()

```php
function ftp_pasv(mixed $ftp, bool $enable): bool
```

Turns passive mode on or off.

**Parameters**:
- `$ftp` (`mixed`)
- `$enable` (`bool`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_pasv` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_pasv.md).
