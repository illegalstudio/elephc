---
title: "flush()"
description: "Flushes the SAPI write buffer, which elephc does not have."
---

## flush()

```php
function flush(): void
```

Flushes the SAPI write buffer, which elephc does not have.

**Parameters**: none.

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `flush` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/flush.md).
