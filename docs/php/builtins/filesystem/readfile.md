---
title: "readfile()"
description: "Outputs a file."
---

## readfile()

```php
function readfile(string $filename, bool $use_include_path = false, mixed $context = null): mixed
```

Outputs a file.

**Parameters**:
- `$filename` (`string`)
- `$use_include_path` (`bool`), default `false`, optional
- `$context` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `readfile` is implemented in the compiler, see [the internals page](../../../internals/builtins/filesystem/readfile.md).
