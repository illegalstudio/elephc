---
title: "ftp_alloc()"
description: "Allocates space for a file to be uploaded and optionally captures the server reply."
---

## ftp_alloc()

```php
function ftp_alloc(mixed $ftp, int $size, mixed &$response = null): bool
```

Allocates space for a file to be uploaded and optionally captures the server reply.

**Parameters**:
- `$ftp` (`mixed`)
- `$size` (`int`)
- `$response` (`mixed`), passed by reference, default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_alloc` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_alloc.md).
