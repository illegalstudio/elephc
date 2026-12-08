---
title: "gzpassthru()"
description: "Outputs all remaining data on a gz-file pointer."
---

## gzpassthru()

```php
function gzpassthru(mixed $stream): int
```

Outputs all remaining data on a gz-file pointer.

**Parameters**:
- `$stream` (`mixed`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `gzpassthru` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/gzpassthru.md).
