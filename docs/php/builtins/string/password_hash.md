---
title: "password_hash()"
description: "Creates a bcrypt password hash with a random salt."
---

## password_hash()

```php
function password_hash(string $password, mixed $algo, array $options = []): string
```

Creates a bcrypt password hash with a random salt.

**Parameters**:
- `$password` (`string`)
- `$algo` (`mixed`)
- `$options` (`array`), default `[]`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `password_hash` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/password_hash.md).
