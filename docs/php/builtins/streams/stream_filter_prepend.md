---
title: "stream_filter_prepend()"
description: "Attaches a filter to a stream (prepend)."
---

## stream_filter_prepend()

```php
function stream_filter_prepend(resource $stream, string $filter_name, int $mode = 0, mixed $params = null): mixed
```

Attaches a filter to a stream (prepend).

**Parameters**:
- `$stream` (`resource`)
- `$filter_name` (`string`)
- `$mode` (`int`), default `0`, optional
- `$params` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `stream_filter_prepend` is implemented in the compiler, see [the internals page](../../../internals/builtins/streams/stream_filter_prepend.md).
