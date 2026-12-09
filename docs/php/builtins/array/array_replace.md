---
title: "array_replace()"
description: "Replaces elements from passed arrays into the first array."
---

## array_replace()

```php
function array_replace(array $array, ...$replacements): array
```

Replaces elements from passed arrays into the first array.

**Parameters**:
- `$array` (`array`)
- `...$replacements` - variadic: collects excess arguments into `$replacements`.

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_replace` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_replace.md).
