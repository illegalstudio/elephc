---
title: "expm1()"
description: "Returns exp($num) - 1, computed accurately when the number is close to zero."
---

## expm1()

```php
function expm1(float $num): float
```

Returns exp($num) - 1, computed accurately when the number is close to zero.

**Parameters**:
- `$num` (`float`)

**Returns**: `float`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `expm1` is implemented in the compiler, see [the internals page](../../../internals/builtins/math/expm1.md).
