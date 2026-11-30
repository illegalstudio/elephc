---
title: "addcslashes()"
description: "Quotes the listed characters with C-style backslash escapes."
---

## addcslashes()

```php
function addcslashes(string $string, string $characters): string
```

Quotes the listed characters with C-style backslash escapes.

**Parameters**:
- `$string` (`string`)
- `$characters` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `addcslashes` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/addcslashes.md).
