---
title: "getrusage()"
description: "Gets the resource usage of the process or of its terminated children."
---

## getrusage()

```php
function getrusage(int $mode = 0): array|false
```

Gets the resource usage of the process or of its terminated children.

**Parameters**:
- `$mode` (`int`), default `0`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `getrusage` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/getrusage.md).
