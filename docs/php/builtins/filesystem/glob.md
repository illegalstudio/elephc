---
title: "glob()"
description: "Finds pathnames matching a pattern."
---

## glob()

```php
function glob(string $pattern, int $flags = 0): mixed
```

Finds pathnames matching a pattern.

**Parameters**:
- `$pattern` (`string`)
- `$flags` (`int`), default `0`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `glob` is implemented in the compiler, see [the internals page](../../../internals/builtins/filesystem/glob.md).
