---
title: "password_needs_rehash()"
description: "Reports whether a hash does not match the given algorithm and options."
---

## password_needs_rehash()

```php
function password_needs_rehash(string $hash, mixed $algo, array $options = []): bool
```

Reports whether a hash does not match the given algorithm and options.

**Parameters**:
- `$hash` (`string`)
- `$algo` (`mixed`)
- `$options` (`array`), default `[]`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `password_needs_rehash` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/password_needs_rehash.md).
