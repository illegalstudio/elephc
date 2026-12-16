---
title: "ftp_ssl_connect()"
description: "Opens an explicit FTPS connection that negotiates TLS at login, or returns false on failure."
---

## ftp_ssl_connect()

```php
function ftp_ssl_connect(string $hostname, int $port = 21, int $timeout = 90): mixed
```

Opens an explicit FTPS connection that negotiates TLS at login, or returns false on failure.

**Parameters**:
- `$hostname` (`string`)
- `$port` (`int`), default `21`, optional
- `$timeout` (`int`), default `90`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_ssl_connect` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_ssl_connect.md).
