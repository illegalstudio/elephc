---
title: "fgets()"
description: "Gets line from file pointer."
---

## fgets()

```php
function fgets(resource $stream, mixed $length = null): mixed
```

Gets line from file pointer.

**Parameters**:
- `$stream` (`resource`)
- `$length` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `fgets` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/fgets.md).
