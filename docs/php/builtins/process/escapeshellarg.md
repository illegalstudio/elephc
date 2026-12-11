---
title: "escapeshellarg()"
description: "Escapes a string to be used as a shell argument."
---

## escapeshellarg()

```php
function escapeshellarg(string $arg): string
```

Escapes a string to be used as a shell argument.

**Parameters**:
- `$arg` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `escapeshellarg` is implemented in the compiler, see [the internals page](../../../internals/builtins/process/escapeshellarg.md).
