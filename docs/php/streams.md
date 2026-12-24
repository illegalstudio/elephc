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
| `fopen()` | `fopen($filename, $mode, $use_include_path = false, $context = null): resource\|false` | Open a file, wrapper URL, socket-like wrapper, or temporary/memory stream. Modes `r`, `w`, `a`, `r+`, `w+`, and `a+` are supported. For plain files, `x` creates a new file for writing and `x+` also allows reading. Both fail if the path already exists and leave the existing file intact. The `+` modifier works before or after `b`, so `x+b` and `xb+` both allow reading and writing. The optional args are evaluated in source order; v1 consumers still read options from the single global stream-context slot. |
| `fclose()` | `fclose(resource $handle): bool` | Close a stream. Closing a `phar://` write stream finalizes the archive, and closing a filtered stream runs pending filter cleanup such as user-filter `onClose()`. |
| `fread()` | `fread(resource $handle, $length): string` | Read up to `$length` bytes. Like PHP, a plain file (including `tmpfile()`, `php://memory` and `php://temp`) is read until `$length` bytes arrive or the file ends, so a short read leaves `feof()` true; pipes, sockets, `STDIN` and other `php://` descriptor streams return after one read without setting EOF. Attached read filters and user-wrapper `stream_read()` methods are honored. |
| `fwrite()` | `fwrite(resource $handle, $data): int\|false` | Write bytes and return the byte count. Attached write filters and user-wrapper `stream_write()` methods are honored. A failed descriptor write (for example `EPIPE` on a closed pipe) returns `false` after PHP's `Write of N bytes failed with errno=E <message>` notice (`Send of` on sockets); a full non-blocking stream returns `0` silently. |
| `fputs()` | `fputs(resource $handle, $data): int` | Alias of `fwrite()` |
| `fprintf()` | `fprintf(resource $handle, string $format, ...$values): int` | Format like `sprintf()` and write to the stream. Returns the formatted length even when the write fails, after the same notice as `fwrite()`. |
| `vfprintf()` | `vfprintf(resource $handle, string $format, array $values): int` | Like `fprintf()`, with format values supplied as an array. |
| `fscanf()` | `fscanf(resource $handle, string $format): array` | Read one line and parse it with the `sscanf()` engine. v1 supports the two-argument array-returning form and conversions `%d`, `%f`, `%s`, and `%%`. |
| `fgets()` | `fgets(resource $handle, int $length = null): string\|false` | Read a line until newline, EOF, or `$length`; returns `false` at EOF. Attached read filters are honored. |
| `fgetc()` | `fgetc(resource $handle): string\|false` | Read one byte, or `false` at EOF/failure. |
| `feof()` | `feof(resource $handle): bool` | Report whether a read has hit the end of the stream (a zero-byte read, or a short plain-file `fread()`); `fseek()`/`rewind()` clear it. |
| `fseek()` | `fseek(resource $handle, $offset [, $whence]): int` | Seek a stream. User wrappers route through `stream_seek()`. |
| `ftell()` | `ftell(resource $handle): int` | Return the current stream position. User wrappers route through `stream_tell()`. |
| `rewind()` | `rewind(resource $handle): bool` | Seek to the start of the stream. |
| `fgetcsv()` | `fgetcsv(resource $handle [, ?int $length, $sep, $enclosure, $escape]): array\|false` | Read and parse one CSV record, or `false` at end of file — the arm that terminates the manual's `while (($row = fgetcsv($h)) !== false)` loop. A blank line still returns an array. A quoted field that spans lines keeps reading, and `$length` caps only the first line read. Shares its parser and `\ValueError` checks with `str_getcsv()`. Omitting `$escape` raises PHP 8.4's deprecation. User wrappers are read through `stream_read()`. |
| `fputcsv()` | `fputcsv(resource $handle, array $fields [, $sep, $enclosure, $escape, $eol]): int\|false` | Format and write one CSV record of string fields, followed by `$eol` (default `"\n"`), in a single write. A field is quoted when it contains the separator, enclosure or escape character, a space, a tab, `\r` or `\n`. User wrappers are written through `stream_write()`. A failed descriptor write returns `false` after the same notice as `fwrite()`, naming the whole record's length. |
| `readline()` | `readline(?string $prompt = null): string\|false` | Read a line from standard input, with line editing on a terminal; `false` at end of input. See [Readline](readline.md). |
| `readfile()` | `readfile($filename): int\|false` | Open a path or wrapper URL, stream it to stdout, and return copied bytes; returns `false` when open fails. |
| `fpassthru()` | `fpassthru(resource $handle): int` | Stream the remaining bytes of an open handle to stdout, returning `-1` on read failure. |
| `stream_get_contents()` | `stream_get_contents(resource $handle, ?int $length = null, int $offset = -1): string\|false` | Read remaining bytes from the stream. `$offset >= 0` seeks there first (seekable streams / user wrappers via `stream_seek()`) and returns `false` if that seek fails; a finite `$length` reads at most that many bytes (a `null`/negative `$length` reads to EOF). The bounded form loops through `fread` until it fills `$length`, reaches EOF, or receives an empty read. |
| `stream_copy_to_stream()` | `stream_copy_to_stream(resource $from, resource $to, ?int $length = null, int $offset = -1): int\|false` | Copy bytes from one stream to another, returning the count. `$offset >= 0` seeks the source first (seekable streams / user wrappers via `stream_seek()`) and returns `false` if that seek fails; a finite `$length` copies at most that many bytes (a `null`/negative `$length` copies to EOF). The bounded form drives a chunked read/write loop and clamps wrapper chunks that exceed the requested count. Chunks are 8192 bytes like PHP; a failed destination write stops the copy and returns `false` after the `fwrite()`-style notice. |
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
| `php://filter` | Opens an underlying resource and runs its read chain, for example `php://filter/read=string.toupper|string.rot13/resource=data.txt`. Literal and run-time URLs both work; see [Run-time stream wrappers](#run-time-stream-wrappers). |
| `data://` | RFC 2397 inline payload streams. Base64 and percent-decoded payloads are supported. The URI must be a string literal. |
| `phar://` | Read or write PHAR entries. Literal reads happen at compile time and embed the entry in the binary; non-literal reads happen at runtime. Native PHAR, tar-based PHAR, and zip-based PHAR containers are readable; native PHAR gzip/bzip2 entries and ZIP deflate entries are decoded transparently. |
| `ftp://` | Anonymous binary passive FTP read streams. `fopen()` requires a literal URL; `file_get_contents()` also accepts runtime string URLs. Credentials in the URL are ignored in v1. |
| `ftps://` | Explicit FTP over TLS using `AUTH TLS`, with TLS on both control and data channels. `fopen()` requires a literal URL; `file_get_contents()` also accepts runtime string URLs. |
| `http://` | HTTP/1.0 `GET` read streams. `fopen()` requires a literal URL; `file_get_contents()` also accepts runtime string URLs. v1 does not follow redirects and buffers up to 1 MiB. |
| `https://` | Same as `http://`, but over TLS through the `elephc-tls` static library. Programs using it auto-link `-lelephc_tls`; programs that do not use TLS pay no extra link cost. |
| `compress.zlib://` | Read-only wrapper that decodes gzip data like PHP's `gzread()`; input without a gzip header reads unchanged. |
| `compress.bzip2://` | Read-only wrapper that decodes the first bzip2 stream through libbz2. |
| `glob://` | Directory-style wrapper for iterating paths matching a glob pattern through `opendir()` / `readdir()`. |

The `php://stdin` … `php://temp` names above also work when the URL is a runtime
string (for example taken from an array or a variable), and, like PHP, the
`php://` scheme and the stream name are matched ASCII case-insensitively
(`PHP://MEMORY` works). An unknown name such as `php://nope` warns
`fopen(): Invalid php:// URL specified` and returns `false`. `php://fd/N`
parses `N` like PHP (`strtol`: leading whitespace, a sign and leading zeros are
accepted, so `php://fd/+1` and `php://fd/-0` open descriptors 1 and 0) and
fails like PHP, with PHP's warning text, when the suffix is not a number, when
`N` is negative or not below the descriptor table size (`getdtablesize()`), or
when it names a descriptor that is not open.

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
As PHP's zip loader does, a read refuses the whole archive when any entry uses a
compression method other than stored, deflate or bzip2 (bzip2 entries load and are
listed, but elephc does not decode them yet:
[#2969](https://github.com/illegalstudio/elephc/issues/2969)), has an empty name,
an extra field that does not fit its declared length, or (for a file entry) a
local header past the end of the archive or naming another name length, and when
the end-of-central-directory record does not end the archive, names another disk
or gives two different entry counts. Encrypted entries are the exception: PHP
refuses them, elephc reads them (below). As PHP's zip and tar loaders key a
directory entry without its trailing `/`, a `.phar/stub.php/` directory makes the
archive an executable phar, which `phar.require_hash` refuses when it is unsigned,
and a `.phar/signature.bin/` or `.phar/stub.php/` directory in a zip is the
signature or the stub. Their bytes are read where PHP's zip loader places a
directory's contents, an offset computed from the central record, which starts
before the bytes written for the record unless its central extra field is longer
than the local one: such a signature usually fails to verify (the archive is
refused), and `getStub()` returns the shifted bytes. A zip's signature covers what
PHP hashes (the bytes before the signature's local header, the central records
before its record, and the archive comment), and the archive is refused when the
signature is not the last central record or holds more than 64 KiB. As in PHP's
tar and zip loaders, the digest is read after the signature's eight-byte head,
whatever its length word says, and a zip signature's bytes are read as they are,
whatever compression method its record names.
Elephc does not model `phar.readonly`: archives are written and read as PHP does with
`phar.readonly=0`. With PHP's default `phar.readonly=1`, PHP refuses those writes, and it
refuses every open of a tar or zip without `.phar/stub.php` whose path holds `.phar` after
the first one in a process ([#2975](https://github.com/illegalstudio/elephc/issues/2975)).
Tar archives load as PHP 8.5.10's tar loader loads them. Every header's checksum is
checked, and a mismatch refuses the archive. An archive whose first header lacks the
`ustar` magic loads as an old (v7) tar. A name loses one trailing `/`, and a record is a
directory by its type. The last record of a name is the one read. GNU `L` long names and
pax headers are honored. Hard and symbolic links read their target; a `phar://` read of a
link that names its target relative to its own directory fails, as in PHP. PHP's
`PharFileInfo::getContent()` resolves such a link once and reads it, where elephc's answers
as the `phar://` read does ([#2991](https://github.com/illegalstudio/elephc/issues/2991)).
Only regular-file
records skip their payload. A truncated record, a hard link to a name not yet seen, a
second metadata record, an invalid `.phar/alias.txt`, or anything but a zero block after
the signature refuses the archive. A file whose first header passes the checksum is a
tar, and so is any file whose name holds `.tar` before its end or a `.`, as PHP guesses.
As in PHP, the reserved `.phar/` files of a tar or zip archive read through `phar://` and
answer `stat()` (`.phar/signature.bin` excepted); only the `Phar` API hides them.
The path after the archive in a `phar://` URL is folded as PHP's `phar_fix_filepath()` folds
it: `.` segments and repeated or trailing slashes drop, and a `..` segment (or any segment of
two or more dots) climbs one level, never above the archive root, which `stat()` reports as a
directory and which does not read (an include-style open, such as `parse_ini_file()`, reads
it in PHP as the archive's stub:
[#2978](https://github.com/illegalstudio/elephc/issues/2978)). A path with no `/` after its first segment is kept as
written, so `phar://a.tar//a.ini` reads `a.ini` while its `stat()` finds nothing. Reads,
writes (a literal `phar://` write URL, resolved at compile time, included) and unlinks then
check the name as PHP's `phar_path_check()` does: a name holding `*`,
`\`, a control byte or malformed UTF-8 is refused, and a `?` ends the name. A write whose
name that check leaves empty (`?x`, `?`) is refused, where PHP stores an entry with an empty
name, after which its own loader refuses a native or zip archive
([#3007](https://github.com/illegalstudio/elephc/issues/3007)). `stat()` looks
the folded path up as written, without those checks, and an `include_path` search asks
`stat()` first, as PHP does.
Reading an entry through `phar://` also checks what PHP checks on an entry's first read: a
zip entry's local header must agree with its central record (the CRC-32 and both sizes,
taken from the data descriptor when the header defers them), and the entry's bytes must
match their CRC-32, in a zip and in an unsigned native phar (a signed one is covered by its
signature; tar entries carry no CRC). A failed check fails that read, while `stat()` still
finds the entry, so an `include_path` search ends there as in PHP.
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
metadata. `isset($phar["name"])` (`offsetExists()`) looks the name up as PHP does,
without the `phar://` folding: a name the archive keys an entry or a directory
record under (a tar link included) exists unless it is `.phar` or lies under
`.phar/` (`.pharx` is an ordinary entry), and a path some entry lies under (`sub`
for `sub/d.ini`, `.phar` too) exists as a directory, while `a.ini/`, `./a.ini` and
`/a.ini` do not. The other ArrayAccess methods, `addFromString()` and `delete()`
take the name as PHP does too. `$phar["a.ini/"]` finds `a.ini`, `$phar["./a.ini"]`
throws `BadMethodCallException` ("Entry ./a.ini does not exist"), a name PHP's
path check refuses (`sub/../a.ini`, `s*t`) throws with PHP's reason, and the
stub, the alias and names under `.phar/` throw PHP's refusals. A write stores the
name as PHP stores it (`./w.ini` as written, `/b.ini` as `b.ini`, `q.ini/` as
`q.ini`), `unset($phar["name"])` and `delete()` remove only the entry keyed
exactly by the name (`delete()` throws for any other), and a NUL byte in a name
throws PHP's `ValueError`. A write that fails where PHP throws `PharException`
leaves the archive unchanged without an exception, as elephc has no
`PharException`. A rewrite keeps the regular entries only, dropping a tar's
directory and link records
([#2982](https://github.com/illegalstudio/elephc/issues/2982)); for the same reason a tar
directory's `PharFileInfo` metadata does not persist, where a zip or native directory's
does, kept under its name without the `/` as in PHP. As in PHP, `PharFileInfo::getContent()`
of a directory, and `setMetadata()` or `delMetadata()` of a temporary directory (one with no
record, only entries below it), throw `BadMethodCallException`.
`foreach` over a `Phar` / `PharData`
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
The reserved `.phar/*` control entries are hidden from the entry listing and iteration,
but, as in PHP, `count($phar)` on a tar or zip phar still counts them: the stub of an
executable `Phar` holding at least one entry, the alias, and for tar only the global
metadata and each entry's metadata (a native phar keeps all of those in its manifest header,
so its count is the entry count).

`new Phar($file, $flags, $alias)` accepts PHP's three-argument constructor. A non-null
`$alias` binds `phar://alias/entry` URLs to the archive for the rest of the process
(`getAlias()` returns it); an alias already bound to a different archive, or one that is
empty or contains `/`, throws `UnexpectedValueException`. Aliases resolve for runtime-built
URLs: a string-literal `phar://` URL is still resolved at compile time, so it must name the
archive path. `Phar::setAlias($alias)` rebinds the archive (one alias at a time, an empty
string clears it), validates the name like php (`/`, `\`, `:` and `;` throw
`UnexpectedValueException`), refuses an alias bound to another archive with `PharException`, and
rewrites the archive so the alias is recorded in its manifest; `PharData` refuses it.
`startBuffering()`, `stopBuffering()` and `isBuffering()` track php's flag, but every change is
still written to the archive immediately instead of at `stopBuffering()`. `Phar::apiVersion()`
returns `"1.1.1"`, and `Phar::unlinkArchive($file)` deletes a readable phar and returns
`true`, throwing `PharException` for a missing file or one that is not a phar.

The stat family reads `phar://` URLs like PHP's phar stream wrapper, for literal and
computed paths alike (and through registered aliases): `file_exists()`, `is_file()`,
`is_dir()`, `is_readable()`, `is_writable()`, `is_executable()`, `filesize()`, `filemtime()`,
`fileatime()`, `filectime()`, `fileperms()`, `fileowner()`, `filegroup()`, `fileinode()`,
`stat()` and `lstat()`. An entry reports its uncompressed size, its entry timestamp and its
permission bits (`0444` while `phar.readonly` is on, the default; `ELEPHC_PHAR_READONLY=0`
lifts it), every prefix of an entry name is a directory (`040555`; the mtime of a native
phar's virtual directories is the archive's `max_timestamp`, 0 for tar and zip), and the
archive root is a directory too. `dev` is 12, `nlink` 1, `rdev`/`blksize`/`blocks` -1, and `ino`
follows php's per-entry inode (a hash of the archive name and the entry-name length). A missing
entry or archive is `false`. `filetype()` answers `file` or `dir` for a `phar://` URL (and `false` for a missing entry) through the same path.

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
As PHP's loader does, reads and writes alike take off at most two whole-archive gzip or
bzip2 layers and refuse an archive with a third. When reading a whole-archive gzip or bzip2 wrapper, Elephc limits decompressed output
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

`new Phar(...)` and `new PharData(...)` also throw `UnexpectedValueException` for an
existing archive that PHP's loader refuses whatever its signature: a tar with a corrupted
header (a file whose base name holds `.tar` followed by its end or a `.` is loaded as a
tar even when its first header's checksum fails, as in PHP, also under a whole-archive
gzip or bzip2 layer), a native PHAR with a truncated manifest, an empty ZIP. The message
is then the generic `phar "<path>" is not a valid phar archive`, where PHP names the
loader's error ([#2942](https://github.com/illegalstudio/elephc/issues/2942)).
As in PHP's loader, only a `PK\x03\x04` start makes an archive a zip (a native PHAR whose
stub begins with an empty zip's `PK\x05\x06` end record is a native PHAR), and a zip
directory record needs no local header. A native PHAR is loaded by the rules of PHP's
`phar_parse_pharfile()`: the stub ends after the first `__HALT_COMPILER();` in any case and
an optional ` ?>` line end, and the archive is refused when its manifest is longer than
100 MiB or shorter than it declares, its API version is below 1.0.0, its stored alias holds
`/`, `\`, `:`, `;` or a line break, or a record does not fit in the manifest, has an empty
name, or is uncompressed with sizes that differ. From API 1.1.1 a name ending in `/` is a
directory, and writes store 1.1.1 when the archive holds one, as PHP does. A zip or native
directory record is keyed without its `/`, as in PHP (a native directory named `/` is keyed
as the empty name, a zip one stays `/`): `delete()` and `offsetUnset()` remove it. A `phar://` write onto a zip, native or tar directory record, named with or without the
`/`, is refused as in PHP: `file_put_contents()` and `offsetSet()` fail, a write-mode
`fopen()` returns `false`, and the directory stays. The record that counts is the one PHP's
loader keeps (the first zip or native record of the name, the last tar one), so a zip file
followed by a directory of its name stays writable. Only the first
record of a repeated name is kept, as in PHP's manifest. An entry whose bytes run past the
end of the file is read up to that end when it is uncompressed in a signed archive, as PHP
reads it, and fails otherwise. Listing, `getStub()`, the metadata and `getSignature()` answer
from the manifest as PHP does, so an entry whose payload does not read (a native one past the
end of the file or flagged as compressed over bytes that are not, a zip one written short)
is still listed and only its read fails; a write to such an archive is refused, where PHP
copies that entry's stored bytes ([#3009](https://github.com/illegalstudio/elephc/issues/3009)).
A manifest without entries
reads as an empty archive, where PHP refuses one it did not just write: Elephc rereads the
archive for every operation and writes such a manifest itself. Listing a zip or native PHAR still names a
directory with its trailing `/` and skips tar directory records, and a zip that repeats a
name lists every record and takes the last stub, where PHP keys a directory without the
`/` and keeps the first record of a name
([#3002](https://github.com/illegalstudio/elephc/issues/3002)).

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
verification with `ssl.verify_peer`, `ssl.verify_peer_name`, and
`ssl.allow_self_signed`. As in php, each option relaxes **only its own check**:

| Option (php default) | Effect when it asks for the relaxation | Everything else stays enforced |
|---|---|---|
| `verify_peer` (true) | `false` skips the certificate chain check, expiry included | the host-name check |
| `verify_peer_name` (true) | `false` skips the host-name check | the chain check |
| `allow_self_signed` (false) | `true` accepts a depth-zero self-signed leaf the trust store does not know | its validity window, the host-name check (unless `verify_peer_name` is false), and the handshake signature |

Option values follow php's boolean conversion (`false`, `0`, `"0"`, `""`, `null`
are false); presence alone relaxes nothing. A value of an unsupported type
(array, object) is ignored and keeps the strict default. `ssl.peer_name`
replaces the name the host-name check (and SNI) uses. `ssl.cafile` and
`ssl.capath` replace the built-in trust anchors and combine with the relaxation
options like any other: with a `cafile`, `verify_peer_name = false` still skips
only the name check (internal CA, access by IP), `verify_peer = false` skips the
chain check and never reads the file, and `allow_self_signed` still accepts a
depth-zero self-signed leaf. An unloadable `cafile`/`capath` fails the connection
while the chain check is on. Only the `https://` wrapper
(`file_get_contents`) reads these options; `stream_socket_enable_crypto()` and
`ftps://` always verify strictly against the bundled roots and do not consult
`verify_peer`, `verify_peer_name`, or `allow_self_signed`. Known differences from
php: the host name is matched against subject alternative names, with php's
legacy commonName fallback granted only to a certificate that lists no SAN
dNSName/iPAddress at all (php also accepts a matching CN next to unrelated SAN
names; elephc stays strict there), and `allow_self_signed` compares the issuer
and subject names byte-for-byte rather than through OpenSSL's canonical
comparison. A `cafile` that is the self-signed server certificate itself is
accepted as a trust anchor, like php. Client
certificates are supported when both
`ssl.local_cert` and `ssl.local_pk` point at readable PEM files; encrypted keys
and `ssl.passphrase` are not supported. `ssl.ciphers` and
`ssl.security_level` are accepted as context options for source compatibility
but are no-ops: rustls does not consume OpenSSL cipher-list strings and chooses
its TLS 1.2/1.3 policy internally.

## Run-time stream wrappers

`file_get_contents()` and the reading `fopen()` modes open `compress.zlib://`,
`compress.bzip2://` and `php://filter/.../resource=...` URLs at run time, so the URL can
come from a variable. The wrappers nest (`compress.zlib://php://filter/...` warns like PHP
that a filtered stream cannot be cast) and a `php://filter` resource can be any path or
URL these readers open, `https://`, `phar://` and `data:` included, as can the `php://`
streams (`stdin`, `fd/N`, `input`, `output`, `memory`, `temp`). Like PHP, the compress
wrappers refuse an inner stream that cannot be cast to a descriptor (`phar://`,
`php://memory`, `php://input`, `compress.zlib://`, a filtered stream). Under `php://filter`
layers the stream cast is their final resource, with every layer's filters on it. A refused
stream is opened but not read, so `php://stdin` keeps its bytes. The zlib wrapper opens its
inner stream as seekable, as PHP does: a `compress.bzip2://` stream under it is read whole
into a copy that casts, and `php://output` fails without a warning.

- `compress.zlib://` follows `gzread()` as zlib 1.3.2 runs it (the zlib elephc links):
  gzip members decode one after another, trailing bytes that fail before decoding anything
  are ignored, and input whose first four bytes are not a gzip header passes through. A
  truncated member keeps what decoded. On a data error, gzread() still returns the 8 KiB
  read during which it began decoding the failing 16 KiB block, and PHP's next read fails,
  so the output ends there. A PHP built against zlib 1.3.1 drops that read as well.
- `compress.bzip2://` decodes the first bzip2 stream; plain, truncated or corrupt input
  keeps only PHP's whole 8 KiB reads. An empty path reads standard input.
- `php://filter` applies its `read=` filters (or bare segments) in order and creates the
  `write=` ones only for their warnings. As in PHP, a file or `php://` descriptor resource is
  read after every layer has created its filters, so an error handler that rewrites the file
  during their warnings changes the bytes read. Names are url-decoded, `|` separates filters in
  one segment, unknown names warn PHP's "Unable to locate filter" pair and are skipped,
  and `zlib.inflate` or `bzip2.decompress` failures raise PHP's notice. The `string.*`,
  `convert.base64-*`, `convert.quoted-printable-*`, `dechunk`, `consumed`, `zlib.inflate`
  and `bzip2.decompress` filters run in a read chain.
- `fopen()` accepts PHP's reading modes: for `compress.zlib://` the mode starts with `r`
  and its last `r`, `w` or `a` is `r` (`rb`, `r9`), for `compress.bzip2://` the last `r`
  or `w` is not `w`, and for `php://filter` the mode has an `r` and no `w`, `a` or `+`.
  Modes PHP refuses fail with its warning.
- A user wrapper registered for `compress.zlib`, `compress.bzip2` or `php` takes the
  scheme over for the URLs opened after the registration. Every layer of a nested
  `php://filter` URL opens before any filter warning, so a wrapper an error handler
  registers for `php` during one leaves the open chain as it is, as in PHP.

Differences from PHP:

- The stream is decoded when it opens, so a decoder notice appears at `fopen()` and names
  `fopen()`; on corrupt data, PHP's `fread()` returns `false` for the read that reaches
  the error, while elephc serves the bytes that decoded.
- `zlib.deflate`, `bzip2.compress`, `convert.iconv.*` and user filters are not applied in
  a run-time read chain: they warn "Unable to create filter" and are skipped.
- A compress wrapper over a user wrapper's stream (`compress.zlib://mine://x`) reads the
  bytes through that wrapper. PHP cannot cast a user-space stream to a descriptor: it calls
  `stream_cast()` and fails ("Cannot represent a stream of type user-space as a File
  Descriptor"). A `php://filter` resource is read through a user wrapper in both.
- Writing through `compress.zlib://` or `compress.bzip2://`, and a run-time
  `php://filter` URL opened for writing, fail to open. A literal `php://filter` URL
  opened for writing (or with `+`) still attaches its first filter at compile time; when
  only the mode is a variable, the choice between the two routes is made when the call
  runs.
- `stream_get_meta_data()` does not report these wrappers, and `include` of these URLs
  is not supported.
- Only `file_get_contents()` and `fopen()` read through this layer so far: `file()`,
  `readfile()`, `hash_file()` and the other path readers do not decode these URLs.

## Stream contexts

| Function | Signature | Description |
|---|---|---|
| `stream_context_create()` | `stream_context_create(array $options = [], array $params = []): resource` | Create a stream-context resource and persist `$options` in the single global context slot. A literal `['notification' => <closure>]` in `$params` is captured for HTTP notification callbacks. |
| `stream_context_get_default()` | `stream_context_get_default(array $options = []): resource` | Return the default context resource. The optional arg is evaluated for side effects; v1 does not apply it. |
| `stream_context_set_default()` | `stream_context_set_default(array $options): resource` | Return the default context resource. v1 evaluates `$options` for side effects but does not yet walk and persist the array; use `stream_context_set_option(stream_context_get_default(), ...)` when code needs options stored. |
| `stream_context_set_option()` | `stream_context_set_option(resource $context, ...): bool` | Accepts PHP's two forms: `(ctx, options_array)` replaces the persisted options hash, while `(ctx, wrapper, option, value)` sets one nested option. In the four-arg form, values are stored as strings in v1. |
| `stream_context_set_params()` | `stream_context_set_params(resource $context, array $params): bool` | Captures a literal `notification` closure or first-class callable into the global notification slot and returns `true`. |
| `stream_context_get_options()` | `stream_context_get_options(resource $context): array` | Return the persisted options hash, or an empty hash when no context has been created. |
| `stream_context_get_params()` | `stream_context_get_params(resource $context): array` | v1 stub: returns an empty associative array. |
| `stream_resolve_include_path()` | `stream_resolve_include_path(string $filename): string\|false` | elephc has no runtime `include_path`, so this is equivalent to `realpath($filename)`: canonical path on success, `false` otherwise. |

Active stream-context consumers:

- `fopen("http://...")` reads `http.method`, `http.header`, and `http.content`.
- `fopen("https://...")` reads the `ssl` trust and peer-name options.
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
| `stream_get_filters()` | `stream_get_filters(): array` | Return built-in filters: `string.toupper`, `string.tolower`, `string.rot13`, `convert.base64-encode`, `convert.base64-decode`, `convert.quoted-printable-encode`, `convert.quoted-printable-decode`, `convert.iconv.*`, `dechunk`, `zlib.deflate`, `zlib.inflate`, `bzip2.compress`, and `bzip2.decompress`. Compiled code also includes currently registered user filter patterns; eval filter registration remains a compatibility stub. |
| `stream_filter_append()` | `stream_filter_append(resource $stream, string $filtername, int $read_write = STREAM_FILTER_ALL, mixed $params = null): resource\|false` | Attach a built-in or user-registered filter. `STREAM_FILTER_READ`, `STREAM_FILTER_WRITE`, and `STREAM_FILTER_ALL` select directions. On a user-wrapper or `phar://` stream it returns `false` without attaching the filter, where PHP applies it. |
| `stream_filter_prepend()` | `stream_filter_prepend(resource $stream, string $filtername, int $read_write = STREAM_FILTER_ALL, mixed $params = null): resource\|false` | Same behavior as append in v1's one-filter-per-direction model. |
| `stream_filter_remove()` | `stream_filter_remove(resource $filter): bool` | Remove the attached filter and return `true`. |
| `stream_filter_register()` | `stream_filter_register(string $filter_name, string $class): bool` | Register a user filter class. Up to 128 registrations are stored; a literal class name is validated at compile time. |
| `stream_bucket_new()` | `stream_bucket_new(resource $stream, string $data): object` | Create a stdClass-backed bucket with public `data` and `datalen` properties. |
| `stream_bucket_make_writeable()` | `stream_bucket_make_writeable(resource $brigade): object\|null` | Pop the next bucket from a brigade. |
| `stream_bucket_append()` | `stream_bucket_append(resource $brigade, object $bucket): void` | Push a bucket to the end of a brigade. |
| `stream_bucket_prepend()` | `stream_bucket_prepend(resource $brigade, object $bucket): void` | Push a bucket to the beginning of a brigade. |

`zlib.deflate` and `gzcompress()` use system `libz`. `bzip2.compress`,
`bzip2.decompress`, and `compress.bzip2://` use `libbz2`. `convert.iconv.*`
uses libc `iconv` and auto-links `-liconv` on macOS.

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

Read filters work through a per-stream read-ahead buffer, as in PHP: the
descriptor is read in chunks of `stream_set_chunk_size()` bytes (8 KiB by
default), each chunk passes through the filter once, and every reader
(`fread()`, `fgetc()`, `fgets()`, `fgetcsv()`, `fscanf()`, `stream_get_line()`,
`stream_get_contents()`, `fpassthru()`, and `stream_copy_to_stream()`) consumes
the same filtered bytes, so line and block reads can be mixed on one handle. A
chunk the filter swallows whole is not end of file: reading continues until the
filter produces bytes or the descriptor is exhausted. `ftell()` reports the
logical position (filtered bytes returned so far, PHP's `stream->position`),
`fseek()` with `SEEK_CUR` is relative to it, a forward seek that lands inside
the buffered bytes just skips them, and any other successful seek or `rewind()`
discards the buffer; a failed seek (pipe, socket) keeps it. Before a write
(`fwrite()`, `fputs()`, `fprintf()`, `vfprintf()`, `fputcsv()`, or the
destination of `stream_copy_to_stream()`) on a seekable stream with unread
buffered bytes, the descriptor is moved back to the logical position and the
buffer is dropped; written bytes then add to the logical position, so `ftell()`
stays logical. When a read stream holds unread buffered bytes (also after
`stream_filter_remove()`), `stream_select()` does not wait: as in PHP, it
reports only those read streams and empties the write and except arrays. PHP
refuses to select a stream that still has a filter attached; elephc selects it.
Bytes filtered before `stream_filter_remove()` are still returned afterwards.
Built-in filters transform each chunk independently, so an encoded group split
across a chunk boundary is not reassembled. The buffer is dropped whenever the
descriptor is released (`fclose()`, `pclose()`, or a handle or pipe freed
without closing, which all run the user filters' `onClose()`, or the
per-request reset of a web application), and every opener (`fopen()`, `tmpfile()`, `popen()`, `opendir()`,
`data://`, socket clients, servers, accepts, and pairs) starts the descriptor
with no buffered bytes and no filters even when it reuses a descriptor number.

Known differences from PHP:

- Filters never receive `$closing = true`: not for a read filter at end of file,
  and not for a write filter on `fclose()` or `pclose()`. A filter that holds its
  output until closing produces nothing.
- `ftell()` on an unseekable stream (a pipe or socket) reports failure, where PHP
  reports the number of bytes consumed. `fseek()` on such a stream always fails
  (outside a forward `SEEK_CUR` that lands inside the buffered bytes): PHP
  emulates a forward `SEEK_CUR` by reading and discarding the bytes and succeeds,
  and elephc lacks that emulation. Other seeks fail in both, without PHP's
  "Stream does not support seeking" warning in elephc.
- After a write on an append-mode (`a`/`a+`) stream, `ftell()` reports the end of
  the file, where PHP adds the bytes written to the position before the write.
  This also happens without a filter.
- PHP keeps a filtered stream at end of file after a write, so a following read
  returns `false`; elephc reads whatever the write left after the position.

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
| `stream_socket_server()` | `stream_socket_server($address, &$error_code = null, &$error_message = null, $flags = STREAM_SERVER_BIND \| STREAM_SERVER_LISTEN, $context = null): resource\|false` | Bind a server socket for `[tcp://]host:port`, `udp://host:port`, `unix:///path`, or `udg:///path`. TCP and Unix-stream sockets listen; UDP and Unix-datagram sockets only bind. The by-reference error outputs are filled like php: `0` and `""` on success, and after a failed bind `$error_code` stays `0` while `$error_message` carries the platform's `strerror()` text of the cause (`Address already in use`, `Permission denied`, ...) or `""` for a cause php does not name. `$flags` and `$context` are accepted. |
| `stream_socket_client()` | `stream_socket_client($address, &$error_code = null, &$error_message = null, $timeout = null, $flags = STREAM_CLIENT_CONNECT, $context = null): resource\|false` | Open a client stream for `[tcp://]host:port`, `udp://host:port`, `unix:///path`, or `udg:///path`. Named arguments work, and the by-reference error outputs are filled like `fsockopen()` with the platform's `strerror()` text (a refused connect is `Connection refused`, a connect that does not complete within `$timeout` is `Operation timed out` on macOS and `Connection timed out` on Linux). `$timeout` (int or float seconds, `default_socket_timeout`'s 60 s when `null` or omitted, negative for no limit) bounds the TCP/IPv6 connect through a non-blocking connect and `select()`, then restores blocking mode; `STREAM_CLIENT_ASYNC_CONNECT` returns the stream as soon as the connect is in progress (blocking mode, so a write waits for the connection); `STREAM_CLIENT_PERSISTENT` is accepted. `$context` is applied through the runtime's single global context slot. |
| `stream_socket_accept()` | `stream_socket_accept($socket): resource\|false` | Accept the next pending connection from a listening stream. |
| `stream_socket_enable_crypto()` | `stream_socket_enable_crypto(resource $stream, bool $enable, int $crypto_method = null, resource $session_stream = null): bool` | Attach TLS to an already-connected TCP fd. `$enable=false` unwinds the session (sends `close_notify` and clears the per-fd TLS handle), leaving the fd a plain TCP socket, then reports `true`; it is a no-op when no session is attached. |
| `fsockopen()` | `fsockopen(string $hostname, int $port, int &$error_code = null, string &$error_message = null, float $timeout = null): resource\|false` | Open a TCP connection to `$hostname:$port`, writing optional by-reference error outputs. The timeout arg is evaluated but the OS default connect timeout is used in v1. |
| `pfsockopen()` | `pfsockopen(string $hostname, int $port, int &$error_code = null, string &$error_message = null, float $timeout = null): resource\|false` | Alias of `fsockopen()`; persistent connections are not meaningful for standalone native binaries. |
| `stream_set_blocking()` | `stream_set_blocking($stream, bool $enable): bool` | Toggle `O_NONBLOCK`. Non-blocking read misses return an empty `fread()` result or `false` from `fgetc()`/`fgets()` without setting EOF. User wrappers route through `stream_set_option(STREAM_OPTION_BLOCKING, ...)`. |
| `socket_set_blocking()` | `socket_set_blocking($stream, bool $enable): bool` | Alias of `stream_set_blocking()` |
| `stream_set_timeout()` | `stream_set_timeout($stream, int $seconds, int $microseconds = 0): bool` | Set `SO_RCVTIMEO` on socket streams. User wrappers route through `stream_set_option(STREAM_OPTION_READ_TIMEOUT, ...)`. |
| `socket_set_timeout()` | `socket_set_timeout($stream, int $seconds, int $microseconds = 0): bool` | Alias of `stream_set_timeout()`. Deprecated since PHP 8.5: under `--php 8.5` and later every call, compiled or inside `eval()`, reports `E_DEPRECATED` |
| `stream_select()` | `stream_select(array &$read, array &$write, array &$except, int $seconds, int $microseconds = 0): int` | Wait until stream arrays are ready and rewrite each array to its ready subset. Word-0 only: descriptors must be `0..63`. User wrappers are selectable when `stream_cast(STREAM_CAST_FOR_SELECT)` returns a real stream resource. |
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

## Stream metadata and introspection

| Function | Signature | Description |
|---|---|---|
| `get_resource_type()` | `get_resource_type(resource $handle): string` | Return `"stream"` for an open stream handle and `"Unknown"` after closing it. |
| `get_resource_id()` | `get_resource_id(resource $handle): int` | Return the numeric id shown in `Resource id #N`. |
| `stream_isatty()` | `stream_isatty(resource $stream): bool` | Report whether the stream is connected to an interactive terminal. |
| `stream_is_local()` | `stream_is_local(resource\|string $stream): bool` | Return `true` for local streams. |
| `stream_supports_lock()` | `stream_supports_lock(resource $stream): bool` | Return `true` when a stream supports `flock()`. |
| `stream_get_meta_data()` | `stream_get_meta_data(resource $stream): array` | Return metadata keys `timed_out`, `blocked`, `eof`, `wrapper_type`, `stream_type`, `mode`, `unread_bytes`, `seekable`, and `uri`, in PHP's order and with PHP's per-stream key set. |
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
the live descriptor for ordinary streams. `stream_type` is `"STDIO"` for
seekable streams and `"tcp_socket"` for non-seekable streams. `wrapper_type` is
reported as `"plainfile"` and `uri` as the empty string for ordinary file
descriptors, which do not track their open paths. Registered userspace wrappers
report their actual `mode`, `wrapper_type` (`"user-space"`), and `uri`; saved
metadata owns a copy of the URI so recycling the wrapper handle slot cannot
rewrite it.

Like PHP, `php://memory` and `php://temp` streams (literal or runtime URL)
report `wrapper_type` `"PHP"`, `stream_type` `"MEMORY"` / `"TEMP"`, and PHP's
normalized `mode`: `"a+b"` when the requested mode contains `a`, otherwise
`"w+b"` when it contains `w` or `+`, otherwise `"rb"`. `TEMP` streams omit the
`timed_out`, `blocked`, and `eof` keys exactly like PHP. Their `uri` is the
canonical `"php://memory"` / `"php://temp"`: elephc does not keep the
original spelling, so `php://temp/maxmemory:64` or `PHP://MEMORY` report the
canonical form where PHP echoes the URL as given. `opendir()` handles report
PHP's eight-key directory shape without `uri`: `"plainfile"` / `"dir"`, or
`"glob"` / `"glob"` for `glob://` directories, with mode `"r"` and `eof`
always `false`. `tmpfile()` still reports a plain `"STDIO"` stream.
