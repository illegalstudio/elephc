---
title: "ini_parse_quantity()"
description: "Parses an ini quantity such as 128M with PHP's prefixes and multipliers, warning about invalid input."
---

## ini_parse_quantity()

```php
function ini_parse_quantity(string $shorthand): int
```

Parses an ini quantity such as 128M with PHP's prefixes and multipliers, warning about invalid input.

**Parameters**:
- `$shorthand` (`string`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ini_parse_quantity` is implemented in the compiler, see [the internals page](../../../internals/builtins/web/ini_parse_quantity.md).
