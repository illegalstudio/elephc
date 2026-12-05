---
title: "closedir()"
description: "Closes a directory handle, defaulting to the last directory opened."
---

## closedir()

```php
function closedir(resource $dir_handle = null): void
```

Closes a directory handle, defaulting to the last directory opened.

**Parameters**:
- `$dir_handle` (`resource`), default `null`, optional

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `closedir` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/closedir.md).
