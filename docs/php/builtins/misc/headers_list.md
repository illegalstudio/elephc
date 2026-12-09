---
title: "headers_list()"
description: "Returns the pending response headers as `Name: value` lines."
---

## headers_list()

```php
function headers_list(): array
```

Returns the pending response headers as `Name: value` lines.

**Parameters**: none.

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `headers_list` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/headers_list.md).
