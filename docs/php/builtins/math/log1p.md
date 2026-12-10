---
title: "log1p()"
description: "Returns log(1 + $num), computed accurately when the number is close to zero."
---

## log1p()

```php
function log1p(float $num): float
```

Returns log(1 + $num), computed accurately when the number is close to zero.

**Parameters**:
- `$num` (`float`)

**Returns**: `float`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `log1p` is implemented in the compiler, see [the internals page](../../../internals/builtins/math/log1p.md).
