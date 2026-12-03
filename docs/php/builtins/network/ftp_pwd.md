---
title: "ftp_pwd()"
description: "Returns the current remote directory name."
---

## ftp_pwd()

```php
function ftp_pwd(mixed $ftp): string|false
```

Returns the current remote directory name.

**Parameters**:
- `$ftp` (`mixed`)

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_pwd` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_pwd.md).
