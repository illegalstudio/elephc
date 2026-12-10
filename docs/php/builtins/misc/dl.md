---
title: "dl()"
description: "Loads a PHP extension at runtime; a compiled program has none to load, so it warns and returns false as PHP does with enable_dl off."
---

## dl()

```php
function dl(string $extension_filename): bool
```

Loads a PHP extension at runtime; a compiled program has none to load, so it warns and returns false as PHP does with enable_dl off.

**Parameters**:
- `$extension_filename` (`string`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `dl` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/dl.md).
