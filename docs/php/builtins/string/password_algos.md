---
title: "password_algos()"
description: "Returns the identifiers of the available password hashing algorithms (bcrypt)."
---

## password_algos()

```php
function password_algos(): array
```

Returns the identifiers of the available password hashing algorithms (bcrypt).

**Parameters**: none.

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `password_algos` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/password_algos.md).
