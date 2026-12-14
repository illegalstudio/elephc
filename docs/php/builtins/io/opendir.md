---
title: "opendir()"
description: "Open directory handle."
---

## opendir()

```php
function opendir(string $directory, mixed $context = null): mixed
```

Open directory handle.

**Parameters**:
- `$directory` (`string`)
- `$context` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `opendir` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/opendir.md).
