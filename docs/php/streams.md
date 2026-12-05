---
title: "Streams"
description: "Stream resources, wrappers, contexts, filters, sockets, TLS, and process pipes."
sidebar:
  order: 14
---

## Resource model

Streams are PHP `resource` values. File handles, standard streams, directory
streams, socket streams, process pipes, stream contexts, and stream filters all
use the resource runtime tag instead of plain integers.

`fopen()` returns `resource|false`: successful opens produce a stream resource,
while failed opens emit a suppressible runtime warning and return `false`.
Passing that `false` value to a stream builtin is a fatal runtime TypeError, so
code should guard failed opens before using the handle.

`STDIN`, `STDOUT`, and `STDERR` are stream resources. `gettype(STDIN)` returns
`"resource"`, `is_resource(STDIN)` returns `true`, and
`get_resource_type(STDIN)` returns `"stream"`.

## Basic stream I/O

| Function | Signature | Description |
|---|---|---|
| `fopen()` | `fopen($filename, $mode, $use_include_path = false, $context = null): resource\|false` | Open a file, wrapper URL, socket-like wrapper, or temporary/memory stream. Modes `r`, `w`, `a`, `r+`, `w+`, and `a+` are supported. The optional args are evaluated in source order; v1 consumers still read options from the single global stream-context slot. |
| `fclose()` | `fclose(resource $handle): bool` | Close a stream. Closing a `phar://` write stream finalizes the archive, and closing a filtered stream runs pending filter cleanup such as user-filter `onClose()`. |
| `fread()` | `fread(resource $handle, $length): string` | Read up to `$length` bytes. Like PHP, a plain file (including `tmpfile()`, `php://memory` and `php://temp`) is read until `$length` bytes arrive or the file ends, so a short read leaves `feof()` true; pipes, sockets, `STDIN` and other `php://` descriptor streams return after one read without setting EOF. Attached read filters and user-wrapper `stream_read()` methods are honored. |
| `fwrite()` | `fwrite(resource $handle, $data): int` | Write bytes and return the byte count. Attached write filters and user-wrapper `stream_write()` methods are honored. |
| `fputs()` | `fputs(resource $handle, $data): int` | Alias of `fwrite()` |
| `fprintf()` | `fprintf(resource $handle, string $format, ...$values): int` | Format like `sprintf()` and write to the stream. |
| `vfprintf()` | `vfprintf(resource $handle, string $format, array $values): int` | Like `fprintf()`, with format values supplied as an array. |
| `fscanf()` | `fscanf(resource $handle, string $format): array` | Read one line and parse it with the `sscanf()` engine. v1 supports the two-argument array-returning form and conversions `%d`, `%f`, `%s`, and `%%`. |
| `fgets()` | `fgets(resource $handle, int $length = null): string\|false` | Read a line until newline, EOF, or `$length`; returns `false` at EOF. |
| `fgetc()` | `fgetc(resource $handle): string\|false` | Read one byte, or `false` at EOF/failure. |
| `feof()` | `feof(resource $handle): bool` | Report whether a read has hit the end of the stream (a zero-byte read, or a short plain-file `fread()`); `fseek()`/`rewind()` clear it. |
| `fseek()` | `fseek(resource $handle, $offset [, $whence]): int` | Seek a stream. User wrappers route through `stream_seek()`. |
| `ftell()` | `ftell(resource $handle): int` | Return the current stream position. User wrappers route through `stream_tell()`. |
| `rewind()` | `rewind(resource $handle): bool` | Seek to the start of the stream. |
| `fgetcsv()` | `fgetcsv(resource $handle [, ?int $length, $sep, $enclosure, $escape]): array\|false` | Read and parse one CSV record, or `false` at end of file — the arm that terminates the manual's `while (($row = fgetcsv($h)) !== false)` loop. A blank line still returns an array. A quoted field that spans lines keeps reading, and `$length` caps only the first line read. Shares its parser and `\ValueError` checks with `str_getcsv()`. Omitting `$escape` raises PHP 8.4's deprecation. User wrappers are read through `stream_read()`. |
| `fputcsv()` | `fputcsv(resource $handle, array $fields [, $sep, $enclosure, $escape, $eol]): int` | Format and write one CSV record of string fields, followed by `$eol` (default `"\n"`), in a single write. A field is quoted when it contains the separator, enclosure or escape character, a space, a tab, `\r` or `\n`. User wrappers are written through `stream_write()`. |
| `readline()` | `readline(?string $prompt = null): string\|false` | Read a line from standard input, with line editing on a terminal; `false` at end of input. See [Readline](readline.md). |
| `readfile()` | `readfile($filename): int\|false` | Open a path or wrapper URL, stream it to stdout, and return copied bytes; returns `false` when open fails. |
| `fpassthru()` | `fpassthru(resource $handle): int` | Stream the remaining bytes of an open handle to stdout, returning `-1` on read failure. |
| `stream_get_contents()` | `stream_get_contents(resource $handle, ?int $length = null, int $offset = -1): string\|false` | Read remaining bytes from the stream. `$offset >= 0` seeks there first (seekable streams / user wrappers via `stream_seek()`) and returns `false` if that seek fails; a finite `$length` reads at most that many bytes (a `null`/negative `$length` reads to EOF). The bounded form loops through `fread` until it fills `$length`, reaches EOF, or receives an empty read. |
| `stream_copy_to_stream()` | `stream_copy_to_stream(resource $from, resource $to, ?int $length = null, int $offset = -1): int\|false` | Copy bytes from one stream to another, returning the count. `$offset >= 0` seeks the source first (seekable streams / user wrappers via `stream_seek()`) and returns `false` if that seek fails; a finite `$length` copies at most that many bytes (a `null`/negative `$length` copies to EOF). The bounded form drives a chunked read/write loop and clamps wrapper chunks that exceed the requested count. |
| `stream_get_line()` | `stream_get_line(resource $handle, int $length [, string $ending]): string` | Read up to `$length` bytes, stopping at and consuming `$ending` when supplied. |
| `flock()` | `flock(resource $handle, int $op, &$would_block = null): bool` | Advisory locking. `LOCK_SH`, `LOCK_EX`, `LOCK_UN`, and `LOCK_NB` are supported; user wrappers route through `stream_lock(int $operation)`. |
| `tmpfile()` | `tmpfile(): resource\|false` | Create an anonymous temporary stream backed by a `/tmp/elephc-XXXXXX` file that is immediately unlinked. |
| `fstat()` | `fstat(resource $handle): array\|false` | Return the same stat shape as `stat()`, but for an open stream. User wrappers route through `stream_stat()`. |
| `ftruncate()` | `ftruncate(resource $handle, $size): bool` | Truncate or extend a stream. User wrappers route through `stream_truncate(int $new_size)`. |
| `fflush()` | `fflush(resource $handle): bool` | Flush buffered output. elephc streams are unbuffered, so this maps to `fsync()`. |
| `fsync()` | `fsync(resource $handle): bool` | Flush data and metadata to durable storage. |
| `fdatasync()` | `fdatasync(resource $handle): bool` | Flush data only. On macOS, this falls back to `fsync()`. |

`stream_set_chunk_size($stream, $size)` returns the previous chunk size for the
stream. The first call reports the default `8192`; later calls report the value
set by the previous call. v1 tracks the value per fd but does not yet change read
granularity.

`stream_set_read_buffer()` and `stream_set_write_buffer()` return `0`. elephc
streams are unbuffered, so the accepted buffer size does not change behavior.
`set_file_buffer()` is an alias of `stream_set_write_buffer()`.

## Built-in wrappers

| Wrapper | Description |
|---|---|
| `file` | Normal filesystem streams. |
| `php://stdin`, `php://stdout`, `php://stderr` | Standard descriptors 0, 1, and 2. `php://input` aliases stdin, and `php://output` aliases stdout. |
| `php://memory`, `php://temp` | Seekable in-memory streams backed by an anonymous temporary buffer. `php://temp/maxmemory:N` is accepted and ignored. |
| `php://filter` | Opens an underlying resource and attaches a built-in filter chain at open time. `\|`-separated filters, multiple `read=`/`write=`/bare segments, and nested `php://filter` resources compose in order, for example `php://filter/read=string.toupper\|string.rot13/resource=php://temp`. The URL is parsed at compile time, so `fopen()` and `file_get_contents()` need a literal path. Under `--php-version=8.6`, the `filter.max_filter_count` context option (default 16, `-1` disables) rejects longer chains with `too many filters`; `stream_filter_append()` chains are not limited. |
| `data://` | RFC 2397 inline payload streams. Base64 and percent-decoded payloads are supported. The URI must be a string literal. |
| `phar://` | Read or write PHAR entries. Literal reads happen at compile time and embed the entry in the binary; non-literal reads happen at runtime. Native PHAR, tar-based PHAR, and zip-based PHAR containers are readable; native PHAR gzip/bzip2 entries and ZIP deflate entries are decoded transparently. |
| `ftp://` | Anonymous binary passive FTP read streams. `fopen()` requires a literal URL; `file_get_contents()` also accepts runtime string URLs. Credentials in the URL are ignored in v1. |
| `ftps://` | Explicit FTP over TLS using `AUTH TLS`, with TLS on both control and data channels. `fopen()` requires a literal URL; `file_get_contents()` also accepts runtime string URLs. |
| `http://` | HTTP/1.0 `GET` read streams. `fopen()` requires a literal URL; `file_get_contents()` also accepts runtime string URLs. v1 does not follow redirects and buffers up to 1 MiB. |
| `https://` | Same as `http://`, but over TLS through the `elephc-tls` static library. Programs using it auto-link `-lelephc_tls`; programs that do not use TLS pay no extra link cost. A program that names `ssl.session_data` instead links the libssl-backed `elephc-tls-openssl` bridge plus the managed `openssl-crypto` package. |
| `compress.zlib://` | Read-only wrapper that opens the underlying file and applies `zlib.inflate`. |
| `compress.bzip2://` | Read-only wrapper that opens the underlying file and decompresses it through libbz2. |
| `glob://` | Directory-style wrapper for iterating paths matching a glob pattern through `opendir()` / `readdir()`. |

`phar://` write streams buffer one uncompressed entry in memory. `fclose()` and
`file_put_contents("phar://archive.phar/entry", $data)` insert or replace that
entry in a signed PHAR archive while preserving existing entries. New archives
default to SHA-256, and an implicit rebuild preserves the archive's existing
hash algorithm (or its unsigned state) instead of downgrading it.
`file_put_contents()` and write-mode `fopen()` also accept runtime-built
`phar://` URLs. Native PHAR, tar-based PHAR, and zip-based PHAR containers are
writable; ZIP writes preserve stored/deflated entries and compression controls
can rewrite ZIP entries between stored and deflated forms. ZIP entries written
with a streaming data descriptor are read transparently, and ZIP64 archives
(over 65535 entries, or sizes/offsets over 4 GiB) are both read and written.
Traditional-PKWARE (ZipCrypto) encrypted ZIP entries can be read and written
after calling the `setZipPassword(string $password)` compiler extension on a
`Phar`/`PharData` object: once a password is set, encrypted entries are decrypted
on read and zip entries are encrypted on write (the stub is encrypted too; the
`.phar/signature.bin` entry stays in the clear). ZipCrypto is cryptographically
weak — it is kept for compatibility with legacy archives, not as a real
confidentiality mechanism. `Phar` and `PharData` expose a
baseline OOP surface with constructors, format/compression/signature constants,
`addFromString()`, `delete()`, `compressFiles()`, `decompressFiles()`,
mixed metadata/string stub accessors, path helpers, and ArrayAccess read/write/isset
over the same `phar://` paths. ArrayAccess reads return `PharFileInfo` objects
with `getContent()` for payload reads and
`setMetadata()`/`getMetadata()`/`hasMetadata()`/`delMetadata()` for per-file
metadata. `foreach` over a `Phar` / `PharData`
object visits entries scanned from the archive at construction time plus entries
written through that object, yielding `entryName => PharFileInfo`.
`unlink("phar://archive/entry")` and `unset($phar["entry"])` remove entries
while preserving sibling entries. Native PHAR compression controls support
`Phar::GZ`, `Phar::BZ2`, and `Phar::NONE`; ZIP compression controls support
`Phar::GZ` and `Phar::NONE`.

`setMetadata()`/`getMetadata()`/`hasMetadata()`/`delMetadata()` and
`setStub()`/`getStub()` **persist into the archive file** for all three families,
so the global metadata and stub round-trip across fresh `Phar`/`PharData` objects
and across processes (and are interchangeable with the PHP interpreter). Metadata
is stored PHP-`serialize()`d — in the manifest metadata field for native PHAR, in a
`.phar/.metadata.bin` entry for tar, and in the ZIP archive comment for zip; the stub
is stored as the byte prefix for native PHAR and as a `.phar/stub.php` entry for
tar/zip. `setStub()` requires the stub to contain `__HALT_COMPILER();` (matching PHP).
`PharData::setStub()` is rejected with `UnexpectedValueException`, as in PHP, because a
plain tar/zip container has no executable stub; `PharData::getStub()` reports `""` until
an archive that carries one is opened.
The reserved `.phar/*` control entries are hidden from the entry listing and iteration.

Per-file metadata persists the same way through the `PharFileInfo` returned by
ArrayAccess: `$phar["entry"]->setMetadata(...)`, `getMetadata()`, `hasMetadata()`,
and `delMetadata()` round-trip across fresh objects and the PHP interpreter. It is
stored in the per-entry manifest field for native PHAR, in a
`.phar/.metadata/<entry>/.metadata.bin` side entry for tar, and in the per-entry ZIP
central-directory file comment for zip.

Whole-archive compression is supported on tar-based `PharData`: `compress(Phar::GZ)`
and `compress(Phar::BZ2)` write a sibling `.tar.gz` / `.tar.bz2` and return a fresh
`PharData` for it, while `decompress()` writes the plain `.tar` back; the compressed
archives are read transparently (and are interchangeable with the PHP interpreter).
When reading a whole-archive gzip or bzip2 wrapper, Elephc limits decompressed output
to the smaller of 1024x the compressed size and 64 MiB. The same 1024x ratio and
64 MiB absolute ceiling apply independently to every compressed native PHAR or ZIP
entry. Native PHAR, tar, and ZIP lookup scan and authenticate the container but materialize
only the requested entry, so unrelated payloads are not copied or decompressed. These
Elephc-specific safety ceilings intentionally diverge
from PHP: PHP may accept a highly expanding or larger archive that Elephc rejects.
Per-entry compression for native PHAR / zip stays on `compressFiles()` /
`decompressFiles()`.

Signatures are supported through `setSignatureAlgorithm()` / `getSignature()` across
native PHAR, tar, and zip phars. `setSignatureAlgorithm(Phar::MD5|Phar::SHA1|Phar::SHA256|Phar::SHA512)`
applies a hash signature. `setSignatureAlgorithm(Phar::OPENSSL, $privateKey)` signs
with RSA-SHA1, while `Phar::OPENSSL_SHA256` and `Phar::OPENSSL_SHA512` sign with
RSA-SHA256 and RSA-SHA512, all using a PEM private key (PKCS#1 or PKCS#8). Native PHARs
store the signature in their trailer; tar and zip phars store it in a
`.phar/signature.bin` control entry. The resulting signature is verifiable by the PHP
interpreter (for OpenSSL, place the matching public key in `<archive>.pubkey`; signing
does not create this sidecar). Elephc also
requires that sidecar when opening an
OpenSSL-signed archive: reads, entry listings, metadata access, mutations, compression,
and `getSignature()` fail closed when the key is missing, malformed, or does not verify
the archive. PEM public keys may use SubjectPublicKeyInfo (`BEGIN PUBLIC KEY`) or PKCS#1
(`BEGIN RSA PUBLIC KEY`) encoding. APIs that receive archive bytes without a filesystem
path cannot locate a sidecar and therefore reject OpenSSL-signed input.
Switching an OpenSSL-signed archive to a hash algorithm with
`setSignatureAlgorithm(Phar::SHA256)` rewrites the signature but leaves the
`<archive>.pubkey` sidecar in place; because a present sidecar requires an OpenSSL
signature, the archive then fails closed until the sidecar is removed. PHP behaves the
same way.
`getSignature()` returns `['hash' => <uppercase hex>,
'hash_type' => 'MD5'|'SHA-1'|'SHA-256'|'SHA-512'|'OpenSSL'|'OpenSSL_SHA256'|'OpenSSL_SHA512']`.

By default elephc enforces PHP's `phar.require_hash=1`: opening an executable
phar without a signature fails, and `new Phar(...)` on an unsigned existing archive
throws `UnexpectedValueException` instead of presenting an empty object. The
message uses php-src's wording for a missing signature and for a keyless signature
downgraded under a trusted `<archive>.pubkey`. This applies
to native PHARs and to tar/zip archives that contain `.phar/stub.php`; a plain tar/zip
data archive without a stub remains readable, matching PHP's `PharData` behavior.
`new PharData(...)` accepts unsigned containers and only authenticates a signature
that is present. Set `ELEPHC_PHAR_REQUIRE_HASH=0` before compiling for literal
`phar://` reads and before starting the program for runtime reads; the variable is
read once per thread, on first use. Elephc has no `ini_set('phar.require_hash', ...)`
equivalent: the environment variable is the only switch. New archives are still
written SHA-256-signed by default, and an
archive with an adjacent `<archive>.pubkey` requires an OpenSSL signature even
under the relaxed policy.

Because the byte-level reader cannot know whether the caller used `Phar` or
`PharData`, elephc uses the presence of `.phar/stub.php` as the executable/data
discriminator for tar/zip. PHP instead distinguishes by the construction class and
the file extension (`.phar`). The two rules agree for containers elephc writes; an
unsigned stub-bearing tar/zip opened through `PharData` is treated as executable and
rejected under `phar.require_hash=1`, while PHP would accept it as data.

The `<archive>.pubkey` sidecar is the trust anchor for OpenSSL-signed archives.
Deleting it removes the OpenSSL requirement and lets a self-consistent hash
signature be accepted, so the sidecar must be protected alongside the archive.
PHP behaves the same way: a missing sidecar only fails to *downgrade* an archive
that still declares an OpenSSL signature.

> **Security note on OpenSSL signing.** The RSA implementation behind
> `setSignatureAlgorithm(Phar::OPENSSL, …)` — and behind the `OPENSSL_SHA256` /
> `OPENSSL_SHA512` variants, which share the same PKCS#1 v1.5 signing path — carries a
> known timing side-channel on
> private-key operations ([RUSTSEC-2023-0071], the Marvin attack), and no fixed release of
> that crate exists. Recovering a key through it requires an attacker who can submit many
> chosen inputs to the signing operation **and** measure how long each one takes. Signing a
> phar is an authoring-time operation on a key the program supplies itself, so elephc
> exposes no such oracle on its own — but a program that turns phar signing into a remote,
> attacker-triggerable service would. Sign during a build, not in response to a request.
> Verification (`getSignature()`, opening a signed archive) uses only the **public** key and
> is unaffected.

[RUSTSEC-2023-0071]: https://rustsec.org/advisories/RUSTSEC-2023-0071

Metadata persistence covers the same scalar+array subset as
[`serialize()`/`unserialize()`](system-and-io.md#serialization); object metadata is not
serialized.

`file_get_contents($url)` recognizes runtime `http://`, `https://`, `ftp://`,
and `ftps://` strings before falling back to `phar://`/filesystem handling.
Because the scheme is not known statically, non-literal `file_get_contents()`
conservatively links `elephc-tls`, `elephc-phar`, zlib, and libbz2.

`https://`, `ftps://`, and `stream_socket_enable_crypto()` use `elephc-tls`
(rustls, the `ring` crypto provider, and Mozilla webpki roots). TLS contexts can
override trust with `ssl.cafile` or `ssl.capath`, set `ssl.peer_name`, or relax
verification with `ssl.verify_peer = "0"`, `ssl.allow_self_signed`, or
`ssl.verify_peer_name = "0"`. Client certificates are supported when both
`ssl.local_cert` and `ssl.local_pk` point at readable PEM files; encrypted keys
and `ssl.passphrase` are not supported. `ssl.ciphers` and
`ssl.security_level` are accepted as context options for source compatibility
but are no-ops: rustls does not consume OpenSSL cipher-list strings and chooses
its TLS 1.2/1.3 policy internally.

`stream_socket_enable_crypto($stream, true, STREAM_CRYPTO_METHOD_TLS_SERVER)`
promotes an accepted socket to server TLS through the rustls `elephc-tls` bridge.
`ssl.local_cert` and `ssl.local_pk` must point at readable PEM files in the active
stream context; a missing pair makes the enable call return `false`. The handshake
completes on the first encrypted read/write, and subsequent `fread()`/`fwrite()`
calls route through the same per-fd TLS session as the client path. The server
path is selected when the crypto method is a compile-time `*_SERVER` constant; a
run-time method expression keeps the client path. This works on the default
rustls backend. Naming `ssl.session_id_context`, `ssl.session_new_cb`,
`ssl.session_get_cb`, or `ssl.session_remove_cb` selects the managed libssl
server context instead, applies the value to `SSL_CTX_set_session_id_context`,
and keeps the same per-fd stream routing. OpenSSL limits that context to 32
bytes; a longer value fails the enable call.

PHP 8.6's `ssl.session_data` resumes a TLS session. Pass an `Openssl\Session`
object (a string or any other non-null value raises `TypeError`; `null` is
ignored); the stream-context wrapper exports the object to PEM for the TLS layer
while `stream_context_get_options()` keeps returning the object. A program whose source names `session_data` links the libssl-backed
`elephc-tls-openssl` bridge and the managed `openssl-crypto` package, so the
project must declare it (`elephc native add openssl-crypto`). The session path
honours `ssl.verify_peer = "0"`; it does not yet consume `ssl.cafile`,
`ssl.capath`, `ssl.peer_name`, or client certificates, and the rustls bridge
cannot import an OpenSSL session. Because the libssl bridge replaces rustls for
that whole program, `stream_socket_enable_crypto()`, `ssl.capath`,
`ssl.peer_name`, and client-certificate connect paths in the same build report
a TLS backend error rather than falling back.

PHP 8.6's `ssl.psk_client_cb` installs a callback that returns an
`Openssl\Psk` (or `null` to abort) for external-PSK authentication. It is invoked
during the TLS handshake through the shared callable adapter; TLS 1.3 uses
`SSL_CTX_set_psk_use_session_callback` and TLS 1.2 uses
`SSL_CTX_set_psk_client_callback`. elephc passes `null` as the callback's
`$stream` argument because the TLS socket has no PHP stream resource before the
handshake completes. `ssl.psk_server_cb` is the server-side counterpart: it
receives the client identity and returns an `Openssl\Psk` (or `null` for an
unknown identity), and is installed for TLS 1.3
(`SSL_CTX_set_psk_find_session_callback`) and TLS 1.2 and below
(`SSL_CTX_set_psk_server_callback`).

PHP 8.6's `ssl.session_new_cb` receives each new TLS session ticket as an
`Openssl\Session` object. The libssl bridge exports the `SSL_SESSION` to PEM and
re-enters compiled PHP through the shared callable adapter; the prelude imports
the PEM and invokes `callback($stream, $session)`. The callback receives `null`
instead of the live stream resource.

PHP 8.6's `ssl.session_get_cb` and `ssl.session_remove_cb` provide the server
half of session resumption. They are installed on the libssl server context
through `SSL_CTX_sess_set_get_cb` and `SSL_CTX_sess_set_remove_cb`, with
`session_get_cb` returning `null` or the resumed `Openssl\Session` and
`session_remove_cb` receiving the removed id. Setting `session_get_cb` requires
`session_new_cb` (`ValueError` otherwise), disables the internal cache and the
session tickets so every lookup goes through PHP, and reuses one server
`SSL_CTX` per certificate/key/`session_id_context` so the cache survives across
accepts. Both callbacks receive `null` instead of the live stream resource.

PHP 8.6's `ssl.session_cache` enables the libssl server's internal session cache
only when explicitly truthy; without it (and without `session_get_cb`) the cache
is off, matching php-src's internal-cache branch. `ssl.session_cache_size`
(positive, default 20480) and `ssl.session_timeout` (positive, default 300)
configure that cache, while `ssl.num_tickets` sets the TLS 1.3 ticket count and
`ssl.no_ticket` disables tickets. Setting `no_ticket = false` together with
`session_get_cb` raises `ValueError`; `session_id_context` must be a non-empty
string (`TypeError`). The server `SSL_CTX` is reused per
certificate/key/`session_id_context`.

PHP 8.6's `ssl.max_early_data` enables TLS 1.3 0-RTT on the libssl server
context and must be `0..4294967295` (`ValueError` otherwise); it sets both the
advertised and the accepted limit. `ssl.early_data_cb` is invoked with
`($stream, $data)` for each early-data chunk received before the handshake
completes, and a callback without an explicit limit enables 0-RTT with the
16384-byte default. The callbacks receive `null` instead of the live stream
resource. The server `SSL_CTX` is reused per certificate/key/`session_id_context`,
so the internal session cache and ticket keys survive across accepts.

`ssl.early_data` sends a client 0-RTT payload with `SSL_write_early_data` when
the resumed session or external PSK advertises early-data support. The
`stream_get_meta_data()` result of an `fopen('https://...')` stream exposes
`crypto.early_data` as `accepted`, `rejected`, or `not_sent`. The HTTPS wrapper
buffers the response body into a temporary stream, so the PHP-visible resource
is a buffered body stream rather than the live TLS socket. The server-side
`max_early_data`/`early_data_cb` pair is delivered beside the session cache
callbacks.

## Stream contexts

| Function | Signature | Description |
|---|---|---|
| `stream_context_create()` | `stream_context_create(array $options = [], array $params = []): resource` | Create a stream-context resource and persist `$options` in the single global context slot. A literal `['notification' => <closure>]` in `$params` is captured for HTTP notification callbacks. |
| `stream_context_get_default()` | `stream_context_get_default(array $options = []): resource` | Return the default context resource. The optional arg is evaluated for side effects; v1 does not apply it. |
| `stream_context_set_default()` | `stream_context_set_default(array $options): resource` | Return the default context resource. v1 evaluates `$options` for side effects but does not yet walk and persist the array; use `stream_context_set_option(stream_context_get_default(), ...)` when code needs options stored. |
| `stream_context_set_option()` | `stream_context_set_option(resource $context, ...): bool` | Accepts PHP's two forms: `(ctx, options_array)` replaces the persisted options hash, while `(ctx, wrapper, option, value)` sets one nested option. Values are stored as strings in v1; an `Openssl\Session` passed as `ssl.session_data` is exported to PEM for the TLS layer and kept as the object in `stream_context_get_options()` on PHP 8.6. |
| `stream_context_set_options()` | `stream_context_set_options(resource $context, array $options): bool` | Two-argument options-array form; keeps the same persisted options hash and per-context dispatch map as `stream_context_set_option()`. |
| `stream_context_set_params()` | `stream_context_set_params(resource $context, array $params): bool` | Captures a literal `notification` closure or first-class callable into the global notification slot and returns `true`. |
| `stream_context_get_options()` | `stream_context_get_options(resource $context): array` | Return the persisted options hash, or an empty hash when no context has been created. |
| `stream_context_get_params()` | `stream_context_get_params(resource $context): array` | v1 stub: returns an empty associative array. |
| `stream_resolve_include_path()` | `stream_resolve_include_path(string $filename): string\|false` | elephc has no runtime `include_path`, so this is equivalent to `realpath($filename)`: canonical path on success, `false` otherwise. |

Active stream-context consumers:

- `fopen("http://...")` reads `http.method`, `http.header`, and `http.content`.
- `fopen("https://...")` reads the `ssl` trust, peer-name, and PHP 8.6 `session_data` options.
- `fopen("ftp://...")` reads `ftp.resume_pos`.
- `file_get_contents()` over `https://` reads the same `ssl` options; over
  `ftp://` or `ftps://` it reads `ftp.resume_pos`.
- `stream_socket_server()` reads `socket.backlog`.
- `stream_socket_enable_crypto()` reads TLS peer and client-certificate options.

v1 has one active context slot. Creating or setting a context overwrites the
global options used by subsequent consumers.

## Notification callbacks

HTTP streams can fire a context notification callback:

```php
$ctx = stream_context_create([], [
    'notification' => function (int $code, int $severity, ?string $message,
                                int $message_code, int $bytes_transferred,
                                int $bytes_max): void {
        if ($code === STREAM_NOTIFY_CONNECT)   { echo "connected\n"; }
        if ($code === STREAM_NOTIFY_COMPLETED) { echo "done\n"; }
        if ($code === STREAM_NOTIFY_FAILURE)   { echo "failed\n"; }
    },
]);

$body = fopen('http://example.com/', 'r');
```

`http://` fires `STREAM_NOTIFY_CONNECT`, `STREAM_NOTIFY_COMPLETED`, and
`STREAM_NOTIFY_FAILURE`. v1 captures only literal closure or first-class
callable entries. String function names, `[object, method]` arrays, variable
callbacks, HTTPS/FTP notifications, progress/file-size/mime/redirect/auth
milestones, `$message`, `$message_code`, and `$bytes_max` are deferred.

## Filters and buckets

| Function | Signature | Description |
|---|---|---|
| `stream_get_filters()` | `stream_get_filters(): array` | Return built-in filters: `string.toupper`, `string.tolower`, `string.rot13`, `string.strip_tags`, `convert.base64-encode`, `convert.base64-decode`, `convert.quoted-printable-encode`, `convert.quoted-printable-decode`, `convert.iconv.*`, `dechunk`, `zlib.deflate`, `zlib.inflate`, `bzip2.compress`, and `bzip2.decompress`. Compiled code also includes currently registered user filter patterns; eval filter registration remains a compatibility stub. |
| `stream_filter_append()` | `stream_filter_append(resource $stream, string $filtername, int $read_write = STREAM_FILTER_ALL, mixed $params = null): resource\|false` | Attach a built-in or user-registered filter. `STREAM_FILTER_READ`, `STREAM_FILTER_WRITE`, and `STREAM_FILTER_ALL` select directions. |
| `stream_filter_prepend()` | `stream_filter_prepend(resource $stream, string $filtername, int $read_write = STREAM_FILTER_ALL, mixed $params = null): resource` | Prepend the filter to the selected direction's chain; filters after a compressor or transcoder write filter stay unapplied. |
| `stream_filter_remove()` | `stream_filter_remove(resource $filter): bool` | Remove the attached filter and return `true`. |
| `stream_filter_register()` | `stream_filter_register(string $filter_name, string $class): bool` | Register a user filter class. Up to 128 registrations are stored; a literal class name is validated at compile time. |
| `stream_bucket_new()` | `stream_bucket_new(resource $stream, string $data): object` | Create a stdClass-backed bucket with public `data` and `datalen` properties. |
| `stream_bucket_make_writeable()` | `stream_bucket_make_writeable(resource $brigade): object\|null` | Pop the next bucket from a brigade. |
| `stream_bucket_append()` | `stream_bucket_append(resource $brigade, object $bucket): void` | Push a bucket to the end of a brigade. |
| `stream_bucket_prepend()` | `stream_bucket_prepend(resource $brigade, object $bucket): void` | Push a bucket to the beginning of a brigade. |

Per-descriptor stream state (the EOF flag, chunk size, attached filter chain and
its extra heads, filter seek modes, and the TLS/connection/user-filter tables) lives
in growable tables keyed by the descriptor number. Any descriptor the operating
system returns can carry state, so holding more than 1024 file streams does not
disable `feof()`, `stream_get_meta_data()`, or filter attachment. `stream_select()`
remains limited to `0..1023` by `FD_SETSIZE`, independent of this capacity.

`zlib.deflate` and `gzcompress()` use system `libz`. `bzip2.compress`,
`bzip2.decompress`, and `compress.bzip2://` use `libbz2`. `convert.iconv.*`
uses libc `iconv` and auto-links `-liconv` on macOS. A `convert.iconv.<from>/<to>`
name held in a variable splits at run time, including the `//TRANSLIT` and
`//IGNORE` target suffixes; the parsed options drive the same per-descriptor
restore the literal filter uses on Apple targets.

Compression filter params can be a bare integer or a literal array. `zlib.deflate`
reads `level` (`-1..9`). `bzip2.compress` reads `blocks` (`1..9`) and `work`
(`0..250`). Non-literal params keep defaults.

User filters can implement either `filter(string $data): string` or PHP's
four-argument `filter($in, $out, &$consumed, $closing): int` bucket form.
Classes may extend PHP's `php_user_filter` base class; the fourth
`stream_filter_append`/`prepend` `$params` argument is available as
`$this->params` before `onCreate()` runs. Optional `onCreate(): bool` and
`onClose(): void` hooks are honored. v1 seeds one input bucket per dispatch;
`PSFS_FEED_ME` does not request more input, and
`PSFS_ERR_FATAL` does not propagate as a stream error.

## User stream wrappers

| Function | Signature | Description |
|---|---|---|
| `stream_get_wrappers()` | `stream_get_wrappers(): array` | Return built-in wrappers: `file`, `php`, `data`, `ftp`, `http`, `https`, `ftps`, `compress.zlib`, `compress.bzip2`, `phar`, and `glob`. The returned array also includes currently registered user protocols. |
| `stream_wrapper_register()` | `stream_wrapper_register(string $protocol, string $class, int $flags = 0): bool` | Register a userspace wrapper class for `$protocol://` URLs. Up to 64 registrations are stored. |
| `stream_register_wrapper()` | `stream_register_wrapper(string $protocol, string $class, int $flags = 0): bool` | Alias of `stream_wrapper_register()` |
| `stream_wrapper_unregister()` | `stream_wrapper_unregister(string $protocol): bool` | Remove a user-registered wrapper; built-in wrappers cannot be unregistered in v1. |
| `stream_wrapper_restore()` | `stream_wrapper_restore(string $protocol): bool` | v1 no-op that reports success because built-in wrappers are always present. |

When `fopen("$protocol://...")` matches a registered wrapper, elephc creates an
instance through the runtime class registry. Declared property defaults are
applied, but `__construct` is not invoked on this path.

php-src first assigns the stream context resource to the wrapper object's
`context` property, before calling `stream_open()`. A registered SimpleXML class
rejects that write because the instance has no XML document, so elephc raises the
same two-stage failure as PHP: `TypeError: It's not possible to assign a complex
type to properties, resource given`, whose `getPrevious()` is
`Error: SimpleXMLElement is not properly initialized`.

Supported wrapper methods include `stream_open`, `stream_read`, `stream_write`,
`stream_close`, `stream_eof`, `stream_seek`, `stream_tell`, `stream_flush`,
`stream_stat`, `stream_lock`, `stream_truncate`, `stream_metadata`,
`stream_set_option`, `stream_cast`, `url_stat`, and the directory methods
`dir_opendir`, `dir_readdir`, `dir_rewinddir`, and `dir_closedir`.

`file_get_contents()` on a registered wrapper path opens the wrapper and drains
`stream_read()` to EOF through the same stream helper as `fopen()`. A refused
`stream_open()` returns `false` after the usual failed-open warning. If
`stream_read()` or `stream_eof()` throws, the exception propagates and a cleanup
guard closes the hidden wrapper handle before the catch runs, so repeated caught
failures do not exhaust the 256 handle slots.

`url_stat` is consulted by the whole stat family: `stat()`, `lstat()`,
`file_exists()`, the integer getters (`filesize()`, `filemtime()`, `fileatime()`,
`filectime()`, `fileperms()`, `fileowner()`, `filegroup()`, and `fileinode()`),
`is_file()`, `is_dir()`, `is_readable()`, `is_writable()`, `is_writeable()`, and
`is_executable()`. Each one hands the wrapper the same `STREAM_URL_STAT_*` flag
values reference PHP passes. See [System & I/O](system-and-io.md) for the
per-builtin semantics.

Wrapper methods should declare return types that match their PHP contracts.
`stream_stat()` and `url_stat()` are exceptions: declare them without a return
type, or as `mixed`, when returning associative stat arrays with string keys.

## Sockets and process streams

| Function | Signature | Description |
|---|---|---|
| `stream_get_transports()` | `stream_get_transports(): array` | Return recognized socket transports: `tcp`, `udp`, `unix`, `udg`, `tls`, `ssl`, `sslv2`, `sslv3`, `tlsv1.0`, `tlsv1.1`, `tlsv1.2`, and `tlsv1.3`. TLS-version names all use rustls default negotiation. |
| `stream_socket_server()` | `stream_socket_server(string $address, mixed &$error_code = null, mixed &$error_message = null): resource\|false` | Bind a server socket for `[tcp://]host:port`, `udp://host:port`, `unix:///path`, or `udg:///path`. TCP and Unix-stream sockets listen; UDP and Unix-datagram sockets only bind. The error outputs are accepted so the arity matches PHP; they are not written back yet. |
| `stream_socket_client()` | `stream_socket_client($address): resource\|false` | Open a client stream for `[tcp://]host:port`, `udp://host:port`, `unix:///path`, or `udg:///path`. |
| `stream_socket_accept()` | `stream_socket_accept($socket): resource\|false` | Accept the next pending connection from a listening stream. |
| `stream_socket_enable_crypto()` | `stream_socket_enable_crypto(resource $stream, bool $enable, int $crypto_method = null, resource $session_stream = null): bool` | Attach TLS to an already-connected TCP fd. `$enable=false` unwinds the session (sends `close_notify` and clears the per-fd TLS handle), leaving the fd a plain TCP socket, then reports `true`; it is a no-op when no session is attached. |
| `fsockopen()` | `fsockopen(string $hostname, int $port, int &$error_code = null, string &$error_message = null, float $timeout = null): resource\|false` | Open a TCP connection to `$hostname:$port`, writing optional by-reference error outputs. The timeout arg is evaluated but the OS default connect timeout is used in v1. |
| `pfsockopen()` | `pfsockopen(string $hostname, int $port, int &$error_code = null, string &$error_message = null, float $timeout = null): resource\|false` | Alias of `fsockopen()`; persistent connections are not meaningful for standalone native binaries. |
| `stream_set_blocking()` | `stream_set_blocking($stream, bool $enable): bool` | Toggle `O_NONBLOCK`. Non-blocking read misses return an empty `fread()` result or `false` from `fgetc()`/`fgets()` without setting EOF. User wrappers route through `stream_set_option(STREAM_OPTION_BLOCKING, ...)`. |
| `socket_set_blocking()` | `socket_set_blocking($stream, bool $enable): bool` | Alias of `stream_set_blocking()` |
| `stream_set_timeout()` | `stream_set_timeout($stream, int $seconds, int $microseconds = 0): bool` | Set `SO_RCVTIMEO` on socket streams. User wrappers route through `stream_set_option(STREAM_OPTION_READ_TIMEOUT, ...)`. |
| `socket_set_timeout()` | `socket_set_timeout($stream, int $seconds, int $microseconds = 0): bool` | Alias of `stream_set_timeout()`. Deprecated since PHP 8.5: under `--php 8.5` and later every call, compiled or inside `eval()`, reports `E_DEPRECATED` |
| `stream_select()` | `stream_select(array &$read, array &$write, array &$except, int $seconds, int $microseconds = 0, mixed $context = null): int\|false` | Wait until stream arrays are ready and rewrite each array to its ready subset. Descriptors `0..1023` (`FD_SETSIZE`) are selectable. A higher descriptor emits PHP's `You MUST recompile PHP with a larger value of FD_SETSIZE` warning once and the call returns `false` without waiting. User wrappers are selectable when `stream_cast(STREAM_CAST_FOR_SELECT)` returns a real stream resource. |

| `stream_socket_shutdown()` | `stream_socket_shutdown($stream, int $mode): bool` | Shut down socket reads (`0`), writes (`1`), or both (`2`). |
| `stream_socket_sendto()` | `stream_socket_sendto($socket, string $data, int $flags = 0, string $address = ""): int\|false` | Send bytes to the connected peer or to an explicit datagram address. |
| `stream_socket_recvfrom()` | `stream_socket_recvfrom($socket, int $length, int $flags = 0, string &$address = ""): string\|false` | Receive bytes and optionally write back the sender address as `host:port`. |
| `stream_socket_get_name()` | `stream_socket_get_name($socket, bool $remote): string\|false` | Return local or remote socket name as `host:port`. |
| `stream_socket_pair()` | `stream_socket_pair(int $domain, int $type, int $protocol): array` | Create a pair of connected socket streams, for example `STREAM_PF_UNIX`, `STREAM_SOCK_STREAM`, `0`. |
| `popen()` | `popen(string $command, string $mode): resource\|false` | Open a pipe to a process in read (`"r"`) or write (`"w"`) mode. |
| `pclose()` | `pclose($handle): int` | Close a process pipe and return its termination status. |
| `proc_open()` | `proc_open(array\|string $command, array $descriptor_spec, &$pipes, ?string $cwd = null, ?array $env_vars = null, ?array $options = null): resource\|false` | Spawn a command with a descriptor table; `$pipes` receives the parent ends of every `pipe` descriptor as ordinary streams. See [Processes](#processes-with-proc_open). |
| `proc_get_status()` | `proc_get_status($process): array` | PHP 8.5's nine-key status array (`command`, `pid`, `cached`, `running`, `signaled`, `stopped`, `exitcode`, `termsig`, `stopsig`). |
| `proc_close()` | `proc_close($process): int` | Close the remaining pipes, wait for the child, and return its exit code (`-1` when it can no longer be waited for). |
| `proc_terminate()` | `proc_terminate($process, int $signal = 15): bool` | Send a signal to the child. |
| `proc_nice()` | `proc_nice(int $priority): bool` | Change the current process's priority. |

Socket addresses use `[tcp://]host:port`, `udp://host:port`, `unix:///path`, or
`udg:///path`. Host names are resolved through the system resolver to IPv4.

## Processes with proc_open()

`proc_open()` spawns with `posix_spawn` (`posix_spawnp` for an array command, which
runs without a shell; a string command runs as `/bin/sh -c`), exactly as PHP 8.5 does on
macOS and Linux, so a command that cannot be started is PHP's
`proc_open(): posix_spawn() failed: ...` warning plus `false`. Descriptor specs accept
`['pipe', 'r'|'w']`, `['file', $path, $mode]`, `['null']`, `['redirect', $n]`,
`['socket']` (a Unix-domain socket pair whose parent end lands in `$pipes`) and an
open stream resource (a file, a socket, a pipe from an earlier `proc_open()`, or a
variable holding `STDIN`/`STDOUT`/`STDERR`). A `file` spec's path goes through PHP's
stream wrappers: `file://` URLs, `php://stdin`/`stdout`/`stderr`/`fd/N`, `php://temp` and
`data:` URLs reach the child as descriptors, while `php://memory`, `php://output`,
`php://input`, `php://filter` and `compress.zlib://` fail with PHP's "cannot represent"
warnings. The pipes are ordinary streams:
`fread()`, `fwrite()`, `fgets()`, `stream_get_contents()`, `stream_set_blocking()`,
`stream_select()`, `feof()` and `fclose()` all work on them. `$cwd` and `$env_vars` apply
to the child, and an `$env_vars` array replaces the environment. `$options` is accepted
and ignored, as on every non-Windows PHP.

`proc_get_status()` follows PHP 8.3+'s cached exit code: once the child's normal exit has
been observed it is reported again by later calls (`cached` is `true`) and returned by
`proc_close()`. A signal death is reported once, and `proc_close()` then answers `-1`,
also as PHP does.

A process resource released without `proc_close()` (it goes out of scope) releases its
pipes and reaps the child only if it has already exited, as PHP's resource destructor does.

Differences from PHP:

- `['pty']` descriptors raise PHP's `PTY (pseudoterminal) not supported on this system`
  warning and `proc_open()` answers `false`, as on a PHP build without PTY support.
- `proc_close()` releases the parent ends of the pipes (the child sees EOF), but the
  `$pipes` streams still read as open afterwards: each now reads EOF and discards writes,
  and a later `fclose()` succeeds instead of PHP's `TypeError`. Close them with `fclose()`
  before `proc_close()`, as PHP's manual recommends.
- `$pipes` must be a variable (a local, `static`, `global` or by-reference binding). PHP
  also accepts a property, an array element or a static property
  (`proc_open($cmd, $spec, $this->pipes)`); elephc rejects those at compile time, so
  collect the pipes in a variable and assign them afterwards.
- A `file` spec naming an `http(s)://`, `ftp(s)://`, `phar://`, `zip://` or
  `compress.bzip2://` URL is opened as a plain file path rather than through that wrapper.
- `STDIN`/`STDOUT`/`STDERR` written directly inside an array literal that also holds
  arrays (`[0 => ['pipe', 'r'], 2 => STDERR]`) currently lose their resource type, so
  pass them through a variable there (`$err = STDERR;`). A spec made only of streams
  (`[STDIN, STDOUT, STDERR]`) works as written.
- An open `php://memory` stream passed as a descriptor reaches the child with its
  contents, where PHP warns `Cannot represent a stream of type MEMORY as a File Descriptor`
  and returns `false`: elephc backs `php://memory` and `php://temp` with the same temp
  file. A directory handle gets PHP's `type dir` warning and `false`.
- Resource ids keep PHP's creation order (the `$pipes` streams, then the process), but
  a process opened before the program's first `fopen()` reports an id one higher than
  PHP's, because elephc's ids always start after the default stream context's.
- elephc programs do not ignore `SIGPIPE`, so children inherit its default action: a
  child writing to a closed pipe dies of `SIGPIPE` (and `proc_close()` reports it), where
  under the PHP CLI it inherits `SIG_IGN` and gets `EPIPE`. `popen()` behaves the same.
- `get_resources('process')` does not list process resources yet.
- The family is not available inside `eval()` yet, and process spawning is refused at
  compile time on the iOS targets.

## Directory streams

Directory handles are stream resources too. `opendir()`, `readdir()`,
`rewinddir()`, and `closedir()` are documented with filesystem functions in
[System & I/O](system-and-io.md). Registered userspace wrappers can implement
`dir_opendir`, `dir_readdir`, `dir_rewinddir`, and `dir_closedir`; the `glob://`
wrapper exposes glob matches through the same directory-stream API.

## Stream error handling (PHP 8.6)

PHP 8.6 adds a structured stream error surface. elephc implements it for `fopen()`:

```php
<?php
$context = stream_context_create([
    'stream' => [
        'error_mode' => StreamErrorMode::Exception,
    ],
]);

try {
    fopen('/nonexistent', 'r', false, $context);
} catch (StreamException $e) {
    $error = $e->getErrors()[0];
    echo $error->code->name, ': ', $error->message; // OpenFailed: ...
}
```

| Surface | Behavior |
|---|---|
| `StreamErrorMode` | `Error` (default, warning), `Exception` (throw `StreamException` for a terminating failure), `Silent` (no warning). |
| `StreamErrorStore` | `Auto`, `None`, `NonTerminating`, `Terminating`, `All`. `Auto` stores terminating errors in `Silent` mode and non-terminating errors in `Exception` mode. |
| `StreamError` | Final readonly value with `code`, `message`, `wrapperName`, `severity`, and `terminating`. |
| `StreamException` | Extends `Exception`; `getErrors()` returns the operation's `StreamError` objects; the first error supplies the message and code 21. |
| `stream_last_errors()` | Returns the errors stored by the most recent stream operation. |
| `stream_clear_errors()` | Clears that list. |
| `error_handler` context option | Callable invoked with the operation's error array, regardless of the error mode. |

The `stream.error_mode`, `stream.error_store`, and `stream.error_handler` options are read from
the active stream context. Setting any of them through `stream_context_set_default()` raises
`ValueError`. An option of the wrong type raises `TypeError` when a stream operation reads it.
`StreamErrorCode` contains the upstream case list.

Only `fopen()` is wrapped in this pass. Other stream operations keep their PHP 8.5 warning
behavior, and user-stream-wrapper multi-error reporting (for example
`stream_select()`'s cast errors or an over-reading `stream_read()`) is not accumulated yet.
`stream_select()` accepts its new optional sixth `$context` argument, but ignores it.

## Stream metadata and introspection

| Function | Signature | Description |
|---|---|---|
| `get_resource_type()` | `get_resource_type(resource $handle): string` | Return `"stream"` for an open stream handle and `"Unknown"` after closing it. |
| `get_resource_id()` | `get_resource_id(resource $handle): int` | Return the numeric id shown in `Resource id #N`. |
| `stream_isatty()` | `stream_isatty(resource $stream): bool` | Report whether the stream is connected to an interactive terminal. |
| `stream_is_local()` | `stream_is_local(resource\|string $stream): bool` | Return `true` for local streams. |
| `stream_supports_lock()` | `stream_supports_lock(resource $stream): bool` | Return `true` when a stream supports `flock()`. |
| `stream_get_meta_data()` | `stream_get_meta_data(resource $stream): array` | Return metadata keys `timed_out`, `blocked`, `eof`, `unread_bytes`, `stream_type`, `wrapper_type`, `mode`, `seekable`, and `uri`. |
| `socket_get_status()` | `socket_get_status(resource $stream): array` | Alias of `stream_get_meta_data()` |

Closing a stream makes `is_resource($handle)` return `false` and
`gettype($handle)` return `"resource (closed)"`. After `fclose()`,
`pclose()` or `closedir()`, `get_resource_type($handle)` returns `"Unknown"` and
`var_dump($handle)` prints `resource(N) of type (Unknown)` — matching PHP 8.5.6,
which renames every closed resource that way regardless of what it was. The id
`N` is unchanged, `get_resource_id()` still answers it, and `"$handle"` still
renders `Resource id #N`, because php-src leaves `zend_resource.handle` alone on
close. Open stream handles share the type name `"stream"`; PHP's further
names (`"stream-context"`, `"stream filter"`) are not distinguished yet.

`stream_get_meta_data()` derives `eof`, `seekable`, `blocked`, and `mode` from
the live descriptor. `stream_type` is `"STDIO"` for seekable streams and
`"tcp_socket"` for non-seekable streams. `wrapper_type` is reported as
`"plainfile"` and `uri` as the empty string for ordinary file descriptors, which
do not track their open paths. Registered userspace wrappers report their actual
`mode`, `wrapper_type` (`"user-space"`), and `uri`; saved metadata owns a copy of
the URI so recycling the wrapper handle slot cannot rewrite it.
