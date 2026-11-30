---
title: "header_remove()"
description: "Removes one or all pending HTTP response headers."
---

## header_remove()

```php
function header_remove(string $name = null): void
```

Removes one or all pending HTTP response headers.

**Parameters**:
- `$name` (`string`), default `null`, optional

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `header_remove` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/header_remove.md).
