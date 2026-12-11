---
title: "phpcredits()"
description: "Prints the credits of PHP's authors, modules and teams, as the PHP CLI does."
---

## phpcredits()

```php
function phpcredits(int $flags = 4294967295): bool
```

Prints the credits of PHP's authors, modules and teams, as the PHP CLI does.

**Parameters**:
- `$flags` (`int`), default `4294967295`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `phpcredits` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/phpcredits.md).
