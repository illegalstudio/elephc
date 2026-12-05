---
title: "readdir()"
description: "Reads the next entry from a directory handle, defaulting to the last directory opened."
---

## readdir()

```php
function readdir(resource $dir_handle = null): mixed
```

Reads the next entry from a directory handle, defaulting to the last directory opened.

**Parameters**:
- `$dir_handle` (`resource`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `readdir` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/readdir.md).
