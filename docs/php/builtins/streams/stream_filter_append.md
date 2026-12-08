---
title: "stream_filter_append()"
description: "Attaches a filter to a stream."
---

## stream_filter_append()

```php
function stream_filter_append(resource $stream, string $filter_name, int $mode = 0, mixed $params = null): mixed
```

Attaches a filter to a stream.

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

For how `stream_filter_append` is implemented in the compiler, see [the internals page](../../../internals/builtins/streams/stream_filter_append.md).
