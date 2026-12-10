---
title: "FTP"
description: "PHP's ftp extension: FTP and explicit FTPS clients, the FTP\\Connection class, blocking and non-blocking transfers, and the FTP_* constants."
sidebar:
  order: 30
---

Elephc implements PHP's `ext/ftp`: all 36 `ftp_*` functions, the `FTP\Connection`
class and the eleven `FTP_*` constants. The surface is available on every supported
target, in compiled code and inside `eval()`.

## Setup

There is nothing to install. A program that calls an `ftp_*` function, or names
`FTP\Connection`, links the `elephc_ftp` bridge automatically:

```bash
elephc build main.php
```

The bridge is written in Rust and needs no native package: it speaks FTP over plain
sockets and uses rustls for TLS, so the compiled binary has no OpenSSL dependency.
A program that only reads the `FTP_*` constants links nothing.

Use `--with-ftp` when the only use of the surface is in `eval()` source the compiler
cannot read:

```bash
elephc build main.php --with-ftp
```

## A session

```php
<?php
$ftp = ftp_connect("ftp.example.org");
if ($ftp === false) {
    exit("Could not connect\n");
}
if (!ftp_login($ftp, "anonymous", "guest@example.org")) {
    exit("Login failed\n");
}
ftp_pasv($ftp, true);

echo ftp_pwd($ftp), "\n";
foreach (ftp_nlist($ftp, ".") ?: [] as $name) {
    echo $name, "\n";
}

ftp_get($ftp, "/tmp/README", "README", FTP_BINARY);
ftp_close($ftp);
```

`ftp_connect()` and `ftp_ssl_connect()` return an `FTP\Connection`, or `false` when
the server cannot be reached. A refused or timed-out connection returns `false`
without a diagnostic; a host name that does not resolve raises PHP's
`php_network_getaddresses: getaddrinfo for <host> failed` warning. The third
argument is the timeout in seconds of every later network operation and defaults
to 90.

A failed command returns `false` and raises a warning carrying the server's reply
text, under the name of the function the program called and the line of the call:

```text
Warning: ftp_rename(): No such file or directory in /app/main.php on line 10
```

## Transfers

`ftp_get()` and `ftp_put()` transfer between a remote file and a local file;
`ftp_fget()` and `ftp_fput()` use a stream the program opened; `ftp_append()` adds
a local file to the end of a remote one. The `$mode` argument is `FTP_BINARY`
(the default) or `FTP_ASCII`, which converts line endings. `$offset` restarts a
transfer at a byte position, and `FTP_AUTORESUME` picks the position from the
size of the destination. `FTP_AUTOSEEK`, on by default, moves the local stream
to that position first.

Local files and streams go through PHP streams, so stream wrappers and filters
apply. `ftp_get()` deletes the local file when the download fails.

The `ftp_nb_*` functions transfer one chunk per call, which lets a program report
progress or do other work in between:

```php
<?php
$status = ftp_nb_get($ftp, "/tmp/archive.zip", "archive.zip", FTP_BINARY);
while ($status === FTP_MOREDATA) {
    echo ".";
    $status = ftp_nb_continue($ftp);
}
echo $status === FTP_FINISHED ? " done\n" : " failed\n";
```

They return `FTP_MOREDATA`, `FTP_FINISHED` or `FTP_FAILED`. One connection runs
one transfer at a time.

## Passive mode and IPv6

A new connection uses active mode: the client announces a port with `PORT` and
the server connects back. `ftp_pasv($ftp, true)` switches to passive mode
(`PASV`), where the client opens the data connection; that is the mode that works
from behind a firewall or NAT. By default the client connects to the address the
`PASV` reply names. Setting `FTP_USEPASVADDRESS` to `false` with
`ftp_set_option()` makes it reuse the address of the control connection instead.

Over IPv6 the client sends `EPRT` and `EPSV` in place of `PORT` and `PASV`.

## TLS

`ftp_ssl_connect()` opens an explicit FTPS session: the connection starts in
plain text, `ftp_login()` sends `AUTH TLS` before the credentials, and data
connections are protected with `PROT P`. A data connection resumes the TLS session
of the control connection, which servers such as vsftpd require
(`require_ssl_reuse`).

As in PHP, `ftp_ssl_connect()` verifies the handshake signature against the key
in the certificate presented by the server. It skips certificate trust and
hostname checks and omits the server name (SNI). The session provides
confidentiality on a trusted network path without authenticating the server.

## The connection object

`FTP\Connection` is a final class with no methods and no properties. An instance
comes only from `ftp_connect()` or `ftp_ssl_connect()`: `new FTP\Connection()`
throws, and the object cannot be cloned, serialized or given dynamic properties.
`var_dump()`, array casts and `json_encode()` show an empty object.

The connection is closed by `ftp_close()` (or its alias `ftp_quit()`), which sends
`QUIT`, or when the last reference to the object goes away, which closes the
socket without sending `QUIT`. Calling `ftp_close()` again returns `true`; any
other function throws `ValueError: FTP\Connection is already closed`. Passing a
value that is not a connection throws PHP's `TypeError`:

```text
ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, string given
```

## PHP version profiles

The surface is the same on every `--php-version`. Transfer guards and timeout
validation follow the maintained PHP minor branches:

- PHP 8.4 and later reject closing a connection while a stream callback is
  handling a transfer. In PHP 8.4 and 8.5, starting an `ftp_nb_*` transfer during
  that callback raises the warning `FTP\Connection is already in use` and returns
  `false`. PHP 8.6 throws `Error: Cannot start a transfer while another transfer
  is in progress`. Older profiles allow the call to proceed.
- All profiles require a positive timeout. The upper limit applies to
  `ftp_connect()` from PHP 8.3 and to `ftp_ssl_connect()` and
  `ftp_set_option(FTP_TIMEOUT_SEC)` from PHP 8.4.
- A blocking `FTP_ASCII` download keeps a carriage return that is not followed
  by a line feed. Earlier profiles drop it.

## Known divergences

- The compiler declares the result of `ftp_connect()` and `ftp_ssl_connect()`,
  and every `$ftp` parameter, as `mixed`, and checks the class at run time with
  PHP's `TypeError`. A connection still passes to a parameter, property or return
  type declared `FTP\Connection` without a cast. Reflection shows the difference:
  `ReflectionFunction` reports `mixed` where PHP reports `FTP\Connection` and
  `FTP\Connection|false`, reports `ftp_alloc()`'s `$response` as typed `mixed`,
  and reports the functions as user functions (`isInternal()` is `false`).
- `FTP\Connection` is an object on every profile. PHP 8.0 returned a resource
  from `ftp_connect()`; the `--php-version 8.0` profile returns the object too.
- TLS is limited to TLS 1.2 and TLS 1.3 with the cipher suites rustls provides.
  PHP uses the system's OpenSSL, which may still be configured to talk to servers
  that only offer older protocol versions or legacy ciphers.
- An `FTP_ASCII` upload converts each line feed to CR LF and fills a data buffer
  of up to 4096 bytes per step. The prelude bounds each read to the space
  available after conversion. PHP reads line by line, so user stream wrappers
  can observe different read request sizes.
- User stream wrapper methods need declared parameter and return types
  (`stream_write(string $data): int`), as everywhere in elephc.
- Inside `eval()`, pass `ftp_fget()`, `ftp_fput()`, `ftp_nb_fget()` and
  `ftp_nb_fput()` a stream that compiled code opened. A stream opened by
  `fopen()` inside the evaluated source cannot yet be used by compiled I/O, in
  ftp or anywhere else. Every other function, including the transfers that take
  file names, works in evaluated source.

## Compliance

The php-src `ext/ftp/tests` corpus is migrated into ordinary Rust `#[test]`
functions in `tests/codegen/ftp_php_src_cases.rs`: all 64 cases of PHP 8.5.10, and
five cases of PHP 8.6.0 compiled with the PHP 8.6 profile (the three cases 8.6
added and the two whose expected behavior it changed). Each test carries its PHP
source and expectation inline and runs against an in-process Rust port of
php-src's fake server, `ext/ftp/tests/server.inc`. The adaptations are listed in
`tests/codegen/ftp_php_src/README.md`.

```bash
cargo test --test codegen_tests_ext ftp_php_src
cargo test -p elephc-ftp
```

<!-- elephc:generated:symbols:begin -->

## Functions {#functions}

Generated from the shared symbol catalog by `scripts/docs/gen_module_sections.py`; do not edit this section by hand. Each function links to its reference page.

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`ftp_alloc()`](./builtins/network/ftp_alloc.md) | `(mixed $ftp, int $size, mixed &$response = null): bool` | `bool` | ✓ | ✓ |
| [`ftp_append()`](./builtins/network/ftp_append.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY): bool` | `bool` | ✓ | ✓ |
| [`ftp_cdup()`](./builtins/network/ftp_cdup.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_chdir()`](./builtins/network/ftp_chdir.md) | `(mixed $ftp, string $directory): bool` | `bool` | ✓ | ✓ |
| [`ftp_chmod()`](./builtins/network/ftp_chmod.md) | `(mixed $ftp, int $permissions, string $filename): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_close()`](./builtins/network/ftp_close.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_connect()`](./builtins/network/ftp_connect.md) | `(string $hostname, int $port = 21, int $timeout = 90): mixed` | `mixed` | ✓ | ✓ |
| [`ftp_delete()`](./builtins/network/ftp_delete.md) | `(mixed $ftp, string $filename): bool` | `bool` | ✓ | ✓ |
| [`ftp_exec()`](./builtins/network/ftp_exec.md) | `(mixed $ftp, string $command): bool` | `bool` | ✓ | ✓ |
| [`ftp_fget()`](./builtins/network/ftp_fget.md) | `(mixed $ftp, mixed $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_fput()`](./builtins/network/ftp_fput.md) | `(mixed $ftp, string $remote_filename, mixed $stream, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_get()`](./builtins/network/ftp_get.md) | `(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_get_option()`](./builtins/network/ftp_get_option.md) | `(mixed $ftp, int $option): int|bool` | `int|bool` | ✓ | ✓ |
| [`ftp_login()`](./builtins/network/ftp_login.md) | `(mixed $ftp, string $username, string $password): bool` | `bool` | ✓ | ✓ |
| [`ftp_mdtm()`](./builtins/network/ftp_mdtm.md) | `(mixed $ftp, string $filename): int` | `int` | ✓ | ✓ |
| [`ftp_mkdir()`](./builtins/network/ftp_mkdir.md) | `(mixed $ftp, string $directory): string|false` | `string|false` | ✓ | ✓ |
| [`ftp_mlsd()`](./builtins/network/ftp_mlsd.md) | `(mixed $ftp, string $directory): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_nb_continue()`](./builtins/network/ftp_nb_continue.md) | `(mixed $ftp): int` | `int` | ✓ | ✓ |
| [`ftp_nb_fget()`](./builtins/network/ftp_nb_fget.md) | `(mixed $ftp, mixed $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int` | `int` | ✓ | ✓ |
| [`ftp_nb_fput()`](./builtins/network/ftp_nb_fput.md) | `(mixed $ftp, string $remote_filename, mixed $stream, int $mode = FTP_BINARY, int $offset = 0): int` | `int` | ✓ | ✓ |
| [`ftp_nb_get()`](./builtins/network/ftp_nb_get.md) | `(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_nb_put()`](./builtins/network/ftp_nb_put.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_nlist()`](./builtins/network/ftp_nlist.md) | `(mixed $ftp, string $directory): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_pasv()`](./builtins/network/ftp_pasv.md) | `(mixed $ftp, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`ftp_put()`](./builtins/network/ftp_put.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_pwd()`](./builtins/network/ftp_pwd.md) | `(mixed $ftp): string|false` | `string|false` | ✓ | ✓ |
| [`ftp_quit()`](./builtins/network/ftp_quit.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_raw()`](./builtins/network/ftp_raw.md) | `(mixed $ftp, string $command): ?array` | `?array` | ✓ | ✓ |
| [`ftp_rawlist()`](./builtins/network/ftp_rawlist.md) | `(mixed $ftp, string $directory, bool $recursive = false): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_rename()`](./builtins/network/ftp_rename.md) | `(mixed $ftp, string $from, string $to): bool` | `bool` | ✓ | ✓ |
| [`ftp_rmdir()`](./builtins/network/ftp_rmdir.md) | `(mixed $ftp, string $directory): bool` | `bool` | ✓ | ✓ |
| [`ftp_set_option()`](./builtins/network/ftp_set_option.md) | `(mixed $ftp, int $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`ftp_site()`](./builtins/network/ftp_site.md) | `(mixed $ftp, string $command): bool` | `bool` | ✓ | ✓ |
| [`ftp_size()`](./builtins/network/ftp_size.md) | `(mixed $ftp, string $filename): int` | `int` | ✓ | ✓ |
| [`ftp_ssl_connect()`](./builtins/network/ftp_ssl_connect.md) | `(string $hostname, int $port = 21, int $timeout = 90): mixed` | `mixed` | ✓ | ✓ |
| [`ftp_systype()`](./builtins/network/ftp_systype.md) | `(mixed $ftp): string|false` | `string|false` | ✓ | ✓ |

Classes: `FTP\Connection`.

Constants: `FTP_ASCII`, `FTP_AUTORESUME`, `FTP_AUTOSEEK`, `FTP_BINARY`, `FTP_FAILED`, `FTP_FINISHED`, `FTP_IMAGE`, `FTP_MOREDATA`, `FTP_TEXT`, `FTP_TIMEOUT_SEC`, `FTP_USEPASVADDRESS`.

<!-- elephc:generated:symbols:end -->
