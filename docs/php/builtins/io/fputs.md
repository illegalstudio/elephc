---
title: "fputs()"
description: "Binary-safe file write (alias of fwrite)."
---

## fputs()

```php
function fputs(mixed $stream, string $data, mixed $length = null): mixed
```

Binary-safe file write (alias of fwrite).

**Parameters**:
- `$stream` (`mixed`)
- `$data` (`string`)
- `$length` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `fputs` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/fputs.md).
