---
title: "hash()"
description: "Generates a hash value using the given algorithm."
---

## hash()

```php
function hash(string $algo, string $data, bool $binary = false, array $options = []): string
```

Generates a hash value using the given algorithm.

**Parameters**:
- `$algo` (`string`)
- `$data` (`string`)
- `$binary` (`bool`), default `false`, optional
- `$options` (`array`), default `[]`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- A compiled call that passes `$options` is served by an injected elephc-PHP helper instead of the native runtime routine. A callable string (`$f = "hash"; $f(...)`) reaches the native routine, which does not take `$options`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hash` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/hash.md).
