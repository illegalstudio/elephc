---
title: "assert()"
description: "Checks an assertion: a falsy one throws AssertionError, or warns, as the assert.* directives select; zend.assertions=-1 compiles the call away and 0 skips it at run time."
---

## assert()

```php
function assert(mixed $assertion, Throwable|string|null $description = null): bool
```

Checks an assertion: a falsy one throws AssertionError, or warns, as the assert.* directives select; zend.assertions=-1 compiles the call away and 0 skips it at run time.

**Parameters**:
- `$assertion` (`mixed`)
- `$description` (`Throwable|string|null`), default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `assert` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/assert.md).
