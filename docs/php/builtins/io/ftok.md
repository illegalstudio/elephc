---
title: "ftok()"
description: "Derives an IPC key from a path and project identifier."
---

## ftok()

```php
function ftok(string $filename, string $project_id): int
```

Derives an IPC key from a path and project identifier.

**Parameters**:
- `$filename` (`string`)
- `$project_id` (`string`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftok` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/ftok.md).
