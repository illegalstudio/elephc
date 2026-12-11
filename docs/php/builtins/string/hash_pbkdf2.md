---
title: "hash_pbkdf2()"
description: "Derives a key from a password with PBKDF2."
---

## hash_pbkdf2()

```php
function hash_pbkdf2(string $algo, string $password, string $salt, int $iterations, int $length = 0, bool $binary = false, array $options = []): string
```

Derives a key from a password with PBKDF2.

**Parameters**:
- `$algo` (`string`)
- `$password` (`string`)
- `$salt` (`string`)
- `$iterations` (`int`)
- `$length` (`int`), default `0`, optional
- `$binary` (`bool`), default `false`, optional
- `$options` (`array`), default `[]`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hash_pbkdf2` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/hash_pbkdf2.md).
