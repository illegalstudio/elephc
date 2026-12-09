---
title: "extract()"
description: "Imports array entries as variables in the current scope."
---

## extract()

```php
function extract(mixed $array, int $flags = 0, string $prefix = ''): int
```

Imports array entries as variables in the current scope.

**Parameters**:
- `$array` (`mixed`)
- `$flags` (`int`), default `0`, optional
- `$prefix` (`string`), default `''`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `extract` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/extract.md).
