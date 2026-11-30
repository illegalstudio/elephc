---
title: "preg_last_error()"
description: "Returns the error code of the last PCRE regex execution."
---

## preg_last_error()

```php
function preg_last_error(): int
```

Returns the error code of the last PCRE regex execution.

**Parameters**: none.

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `preg_last_error` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/preg_last_error.md).
