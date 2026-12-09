---
title: "fpow()"
description: "Raises a number to a power with IEEE 754 semantics."
---

## fpow()

```php
function fpow(float $num, float $exponent): float
```

Raises a number to a power with IEEE 754 semantics.

**Parameters**:
- `$num` (`float`)
- `$exponent` (`float`)

**Returns**: `float`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `fpow` is implemented in the compiler, see [the internals page](../../../internals/builtins/math/fpow.md).
