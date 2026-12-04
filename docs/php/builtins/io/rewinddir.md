---
title: "rewinddir()"
description: "Rewinds a directory handle, defaulting to the last directory opened."
---

## rewinddir()

```php
function rewinddir(resource $dir_handle = null): void
```

Rewinds a directory handle, defaulting to the last directory opened.

**Parameters**:
- `$dir_handle` (`resource`), default `null`, optional

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `rewinddir` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/rewinddir.md).
