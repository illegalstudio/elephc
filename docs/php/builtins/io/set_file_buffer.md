---
title: "set_file_buffer()"
description: "Alias of stream_set_write_buffer()."
---

## set_file_buffer()

```php
function set_file_buffer(mixed $stream, int $size): int
```

Alias of stream_set_write_buffer().

**Parameters**:
- `$stream` (`mixed`)
- `$size` (`int`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `set_file_buffer` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/set_file_buffer.md).
