---
title: "Sessions"
description: "PHP session functions for persistent state across HTTP requests under --web."
sidebar:
  order: 12
---

elephc provides PHP session support when compiling with `--web`. Sessions allow
your application to persist state across HTTP requests using the standard PHP
session functions and the `$_SESSION` superglobal.

Sessions are only available under `--web` — they require the HTTP request/response
lifecycle provided by the web server binary. A CLI-compiled program has no session
context. The full implementation specification lives in
[PHP Session Support](../specs/session-support.md).

Select the PHP minor whose observable session behavior should be compiled with
`--php-version=8.2`, `8.3`, `8.4`, or `8.5`. The default is `8.5`. PHP 8.4
enables the upstream session deprecations and stricter GC configuration checks;
PHP 8.5 additionally exposes CHIPS (`cookie_partitioned`) and the hardened
`session_start()` option-map rules.

## Session lifecycle

A session follows three phases within each request:

1. **Start** — `session_start()` loads (or creates) the session identified by the
   `PHPSESSID` cookie and populates `$_SESSION`.
2. **Use** — read and write `$_SESSION` like any other array.
3. **Write close** — `session_write_close()` flushes `$_SESSION` back to the
   session file and releases the lock. elephc calls this automatically at handler
   end via a finally block, so you rarely need to call it yourself.

```php
<?php
session_start();

$_SESSION['user'] = 'alice';
$_SESSION['last_seen'] = time();

echo "Hello, " . $_SESSION['user'] . "!\n";
```

## The `$_SESSION` superglobal

`$_SESSION` is a superglobal associative array, readable in any function scope
without a `global` declaration. It is populated by `session_start()` and flushed
by `session_write_close()`.

```php
<?php
session_start();

function greet() {
    // No `global` needed — $_SESSION is a superglobal
    if (isset($_SESSION['name'])) {
        echo "Welcome back, " . $_SESSION['name'] . "!\n";
    }
}
```

`$session = &$_SESSION` and by-reference parameters write to the superglobal itself, in any
scope and before or after `session_start()`. References between entries are
kept too: `$_SESSION['b'] = &$_SESSION['a']` is saved with `R:1;`, and the two still share writes
after a reload. An object held by two entries stays one object, as in PHP.

## Session status constants

| Constant | Value | Meaning |
|---|---|---|
| `PHP_SESSION_DISABLED` | `0` | Sessions are disabled (never returned by elephc). |
| `PHP_SESSION_NONE` | `1` | Sessions are enabled but none is active. |
| `PHP_SESSION_ACTIVE` | `2` | A session is active (`session_start()` has been called). |

Use `session_status()` to check the current state.

## Function reference

This table explains what the most used functions do. Exact signatures are not repeated
here: the generated [Functions](#functions) section at the end of this page is the
authoritative list of every session function elephc provides, straight from the shared
catalog (`session_start()` deliberately takes `mixed $options` so a non-array argument
raises PHP's `TypeError` at runtime instead of failing the compile).

| Function | Description |
|---|---|
| `session_start()` | Start a new or resume an existing session. Returns `true` on success. |
| `session_id()` | Get or set the current session ID. With no active session the getter normally returns an empty string. With a string, sets the ID before `session_start()`. |
| `session_name()` | Get or set the session name (used as the cookie name). Default is `PHPSESSID`. Must be called before `session_start()`. |
| `session_status()` | Returns `PHP_SESSION_NONE` or `PHP_SESSION_ACTIVE`. |
| `session_save_path()` | Get or set the configured files-handler path. An empty configured value resolves to `sys_get_temp_dir()` when opened. |
| `session_write_close()` | Write session data and end the session. Called automatically at handler end. |
| `session_regenerate_id()` | Generate a new session ID, optionally deleting the old session file. |
| `session_unset()` | Unset all `$_SESSION` variables (the array stays, values are removed). |
| `session_destroy()` | Destroy the session. Does not unset `$_SESSION` — call `session_unset()` first if needed. |
| `session_set_cookie_params()` | Set session cookie parameters. The array form supports lifetime, path, domain, secure, httponly, and samesite, plus partitioned on PHP 8.5; the positional form matches PHP's five arguments. |
| `session_get_cookie_params()` | Returns the current session cookie parameters as an associative array. |
| `session_start()` options | Accepts the supported `session.*` runtime directives without the `session.` prefix, plus `read_and_close`. |

## Cookie handling

On the first request (no `PHPSESSID` cookie), `session_start()` generates a
random session ID and sends a `Set-Cookie: PHPSESSID=<id>` header. On subsequent
requests the browser sends the cookie back and `session_start()` loads the
matching session file.

Customize the cookie with `session_set_cookie_params()` or by passing an
`$options` array to `session_start()`:

```php
<?php
session_start([
    'cookie_lifetime' => 3600,
    'cookie_secure' => true,
    'cookie_partitioned' => true,
    'cookie_httponly' => true,
    'cookie_samesite' => 'Lax',
]);
```

`cookie_partitioned` requires the PHP 8.5 profile and also requires
`cookie_secure=true`. Across every maintained profile, PHP's defaults are
`cookie_httponly=0`, an empty SameSite value, and `use_strict_mode=0`.
Those defaults are preserved for compatibility, not presented as secure
deployment guidance. Internet-facing applications should normally enable
`cookie_httponly`, `use_strict_mode`, `cookie_secure` on HTTPS, and an
appropriate SameSite policy explicitly.

## File storage

Session data is stored in files using PHP's default `session.save_handler = files`
model. Each session is a single file named `sess_<id>` containing the serialized
`$_SESSION` array.

The configured default is the empty string, which the files handler resolves to
`sys_get_temp_dir()`. Change the directory with `session_save_path()`:

```php
<?php
session_save_path('/var/www/sessions');
session_start();
```

The directory must exist and be writable by the server process.

Like php-src's files handler, the path may use `[depth;[mode;]]path`. For
example, `2;0640;/var/www/sessions` stores ID `abcdef` at
`/var/www/sessions/a/b/sess_abcdef` with creation mode `0640`. Sharding
directories must already exist. Expiry GC follows the configured directory
depth recursively.

File locking (`flock`) is used during `session_start()` and
`session_write_close()` to prevent concurrent requests on the same session ID
from corrupting each other's data.

## Custom save handlers

Register a custom storage backend (database, Redis, etc.) with
`session_set_save_handler()` using the object form — a class implementing
`SessionHandlerInterface`:

```php
<?php
class RedisSessionHandler implements SessionHandlerInterface {
    public function open(string $path, string $name): bool { /* connect */ return true; }
    public function close(): bool { return true; }
    public function read(string $id): string|false { /* fetch */ return ''; }
    public function write(string $id, string $data): bool { /* store */ return true; }
    public function destroy(string $id): bool { /* delete */ return true; }
    public function gc(int $max_lifetime): int|false { /* purge */ return 0; }
}
session_set_save_handler(new RedisSessionHandler());
session_start();
```

A handler that returns `false` from `read()` aborts `session_start()` (it returns
`false` and the status stays `PHP_SESSION_NONE`), matching PHP. A handler may
also implement `SessionIdInterface` (`create_sid()`) to customize session ID
generation, and `SessionUpdateTimestampHandlerInterface` (`validateId()`,
`updateTimestamp()`) to participate in strict-mode validation and `lazy_write`.
`session_module_name()` returns `"user"` once a handler is registered. The
built-in `SessionHandler` class wraps the default file storage and can be
subclassed to decorate it (e.g. encrypt on `write()`, decrypt on `read()`).

The legacy 6-callable form (deprecated in PHP 8.4) is also supported: pass six
callables — `$open`, `$close`, `$read`, `$write`, `$destroy`, `$gc` — plus the
optional `$create_sid`, `$validate_id`, `$update_timestamp`:

```php
<?php
function my_open(string $path, string $name): bool { /* connect */ return true; }
function my_close(): bool { return true; }
function my_read(string $id): string|false { /* fetch */ return ''; }
function my_write(string $id, string $data): bool { /* store */ return true; }
function my_destroy(string $id): bool { /* delete */ return true; }
function my_gc(int $max_lifetime): int|false { /* purge */ return 0; }
session_set_save_handler('my_open', 'my_close', 'my_read', 'my_write', 'my_destroy', 'my_gc');
session_start();
```

Each callable may be a function-name string, a closure, an invokable object, an
instance array callable (`[$object, 'method']`), or a static array callable
(`['Class', 'method']`). An optional callback left out keeps the one an earlier call registered.

The end of a request follows PHP's order. The session is still open in the functions
`register_shutdown_function()` registered and in the destructors, so both can change `$_SESSION`.
A handler object writes right after the shutdown functions, unless
`session_set_save_handler($handler, false)` left that to the program; the default file storage
and handlers registered as callbacks write after the destructors. An `exit()` inside a handler closes the session, and the response keeps
what was printed.

## Serialize handlers, strict mode, and GC

- **Serialize handler** — `session.serialize_handler` (`php`, `php_serialize`,
  `php_binary`) is selectable via the `session_start(['serialize_handler' => …])`
  option. The default `php` handler rejects `$_SESSION` keys containing `|`;
  `php_serialize` has no key restrictions.
- **Strict mode** — `session.use_strict_mode` defaults to off, matching PHP. When enabled it rejects
  client-supplied session IDs that do not already exist server-side and
  generates a fresh ID instead (session-fixation defense).
- **Garbage collection** — `session_start()` runs GC probabilistically per
  `gc_probability`/`gc_divisor` (defaults `1`/`100`); `gc_maxlifetime` (default
  `1440` s) sets the expiry. All three are settable via `session_start()`
  options. `session_gc()` runs it manually.
- **Cache limiter** — `session_cache_limiter()` / the `cache_limiter` option
  control client-cache headers (`nocache`, `public`, `private`,
  `private_no_expire`, `''`); `session_cache_expire()` sets the lifetime in
  minutes.

## Runtime configuration (`ini_get` / `ini_set`)

Under `--web`, elephc exposes the `session.*` directive surface through
`ini_get()`, `ini_set()`, and `ini_get_all()`. Values follow PHP's `ini_get`
string convention — integers as decimals, booleans as `'1'`/`''`, strings
verbatim — and `ini_set()` returns the previous value.

The layer also carries the compile-time-baked `opcache.*` block (see
[OPcache](opcache.md)):
`ini_get('opcache.enable')` reports its raw INI string,
`ini_set()` on an `opcache.*` key reports failure because the value is baked
into the binary, and the unfiltered `ini_get_all()` returns both blocks together
with the Core, `standard` and mbstring directives elephc models (`memory_limit`,
`include_path`, `max_execution_time`, `zend.assertions`, `assert.*`,
`highlight.*`, `mbstring.*`), all sorted ascending by name. A directive elephc
does not model still returns `false` from `ini_get()`/`ini_set()`.

`ini_get_all($extension)` filters by module name the way php-src does: the name
is matched VERBATIM against the lowercase module registry with no case folding,
so `'session'` and `'zend opcache'` select their blocks while `'Zend OPcache'`
is not found. A module that is known but registers no INI directives yields
`[]`; a module that is not registered at all yields `false` plus an `E_WARNING`
(`ini_get_all(): Extension "…" cannot be found`). `'core'` selects the whole
unfiltered surface, reproducing php-src's rule that Core's module number is 0.
`ini_get_all()` is therefore `array|false` — narrow with `is_array()` before
counting or indexing.

```php
ini_set('session.gc_maxlifetime', '3600');
$ttl = ini_get('session.gc_maxlifetime');   // "3600"
$all = ini_get_all('session');              // details array of every session.* key
$oc  = ini_get_all('zend opcache');         // the opcache.* block, keys sorted
$no  = ini_get_all('Zend OPcache');         // false + E_WARNING (matched verbatim)
```

Directives cover `name`, `save_path`, `save_handler`, `cache_limiter`,
`cache_expire`, the `cookie_*` parameters (`cookie_partitioned` on PHP 8.5),
`use_cookies`, `use_strict_mode`, `use_only_cookies`, `lazy_write`,
`serialize_handler`, `gc_probability`,
`gc_divisor`, `gc_maxlifetime`, `sid_length`, `sid_bits_per_character`, plus:

- **`session.auto_start`** — the `php.ini`-`PERDIR` analog. Because a compiled
  binary has no `php.ini`, it is seeded before request handling from the
  `ELEPHC_SESSION_AUTO_START` environment variable (`1`/`on`/`true` → on). When
  on, the request bootstrap calls `session_start()` automatically before your
  handler body runs. Matching PHP's `PERDIR` semantics,
  `ini_set('session.auto_start', …)` returns `false`; the same applies to the
  `session.upload_progress.*` PERDIR directives.
- **`session.referer_check`** — matching php-src, this legacy check is evaluated
  only when `session.use_only_cookies=0`. In that mode, a supplied session ID
  (including one found in a cookie) is discarded when a non-empty request
  `Referer` does not contain the configured substring. With PHP's default
  `use_only_cookies=1` it is inert, so it must not be treated as a replacement
  for strict mode or modern cookie controls. PHP 8.4 deprecates the directive.

## Upload progress

Under `--web`, elephc implements PHP's `session.upload_progress` as real
streaming progress. When a `multipart/form-data` upload arrives with a session
ID supplied by a cookie, query parameter, or earlier multipart field, the
server reads the body frame-by-frame and, before
your handler runs, writes a progress array into the session file so a concurrent
poll request can observe how far the upload has advanced.

Tracking is **off by default** since PHP 8.5.13 (the serializer-mismatch
advisory, CVE-2026-115560). It activates only when
`session.upload_progress.enabled` is on, the request is a multipart upload, and
it supplies a valid session ID. Non-cookie IDs are accepted when
`session.use_only_cookies` is off. The progress key is
taken from a form field named `session.upload_progress.name` (default
`PHP_SESSION_UPLOAD_PROGRESS`), which must appear **before** the file fields, as
in PHP. The value is stored under `$_SESSION[session.upload_progress.prefix . $value]`
(default prefix `upload_progress_`):

```php
$_SESSION["upload_progress_" . $value] = [
  "start_time"      => 1234567890,   // request time
  "content_length"  => 57343257,     // request Content-Length
  "bytes_processed" => 453489,       // POST bytes received so far
  "done"            => false,        // true once the body is fully received
  "files"           => [
    0 => [
      "field_name"      => "file1",
      "name"            => "foo.avi",
      "tmp_name"        => "",
      "error"           => 0,
      "done"            => false,
      "start_time"      => 1234567890,
      "bytes_processed" => 68767,
    ],
  ],
];
```

Writes are throttled by `session.upload_progress.freq` (a byte count, or a
percentage of `content_length` such as `"1%"`) and `session.upload_progress.min_freq`
(minimum seconds between writes), and use short independent file-lock cycles so
the lock is never held across the whole upload. When the body is fully received,
every file and the whole entry are marked `done => true`. If
`session.upload_progress.cleanup` is on (the default), the entry is then removed,
so the upload request's own handler never sees it — matching PHP, where only a
concurrent poll request observes the intermediate states.

The trigger-field value becomes part of a `$_SESSION` key, so it is written with
the same structural rules as a session key: a value containing the `php`
serializer's `|` entry separator (or a NUL) is not tracked, and `php_binary` keys
above 127 bytes are skipped. The upload itself still completes; only its progress
report is unavailable. Client filenames and field names in the progress snapshot
have `|` and NUL percent-encoded as `%7C` and `%00`, so a session file written
with one serializer can never smuggle an extra serialized entry into a `php`
reader configured with a different serializer. `$_FILES['name']` still carries
the exact client filename.

Because elephc has no `php.ini`, the `enabled` and `cleanup` directives can be
seeded before the worker/broker/handler process tree is created from the
`ELEPHC_SESSION_UPLOAD_PROGRESS_ENABLED` /
`ELEPHC_SESSION_UPLOAD_PROGRESS_CLEANUP` environment variables (mirroring
`session.auto_start`); when unset, progress tracking is **disabled** and cleanup
is enabled, matching PHP 8.5.13. Configuration needed
before the body drain can also be supplied through `ELEPHC_SESSION_NAME`,
`ELEPHC_SESSION_SAVE_PATH`, `ELEPHC_SESSION_SERIALIZE_HANDLER`, and
`ELEPHC_SESSION_USE_ONLY_COOKIES`. These deployment values seed both the
pre-handler upload tracker and the request's later `session_start()`, so the
cookie name, file path, serializer, and transport policy cannot diverge between
the two phases.

While `session.upload_progress.enabled` is on, PHP 8.5.13 rejects runtime
changes to session ini settings, and elephc does the same. `ini_set()`,
`ini_restore()`, `session_start([...])` options, `session_name()`,
`session_save_path()`, `session_cache_limiter()`, `session_cache_expire()`,
`session_set_cookie_params()`, `session_module_name()`, and
`session_set_save_handler()` throw
`Error: Session ini settings cannot be changed at runtime when session.upload_progress.enabled is On`.
The upload-progress rule runs before the active-session `false` path, matching
php-src's modify handlers, so an active session throws rather than silently
returning `false`.
Configure `session.serialize_handler` and the other session directives in the
deployment environment before the worker starts instead of changing them from
request code.

Notes and limitations specific to elephc:

- Progress writes support `php`, `php_serialize`, and `php_binary` session
  serialization.
- `tmp_name` is always the empty string: uploads are buffered in memory rather
  than spooled to a temporary file, so there is no temp path to report.
- `ELEPHC_SESSION_SERIALIZE_HANDLER` must be identical for every server that
  shares a `save_path`. Mixing serializers over one session store is not a
  supported deployment: a file written by one format can be ambiguous to a
  reader configured for another (the same guidance applies to PHP's
  `session.serialize_handler`).
- The web worker buffers a request's body before its handler runs, so an
  upload request cannot observe its **own** intermediate progress; a separate
  concurrent request must poll the session to read live progress.

### Session security boundaries

- `session_start()` deserializes stored values and runs `__wakeup()` /
  `__unserialize()` on stored objects. As in PHP, do not put untrusted data into
  `$_SESSION` in a shape that could hydrate an object, and never share a
  `save_path` with a deployment whose `ELEPHC_SESSION_SERIALIZE_HANDLER` differs.
- Session IDs are validated as a whole, including embedded NUL bytes: a
  client-supplied value such as `validprefix\0junk` is rejected instead of being
  truncated to the valid prefix. Only `a-zA-Z0-9,-` IDs of 1-256 bytes are
  accepted.
- The `php` and `php_binary` readers refuse a file that is exactly one complete
  serialized value (the `php_serialize` layout) instead of splitting it into
  `key|value` entries. A file written by the wrong handler therefore cannot
  inject an object even when application data happens to contain `|`.
- Prefer `session.use_strict_mode=1`, keep `save_path` outside the document root
  and private to the server user, and enable `session.upload_progress` only
  when progress reporting is actually needed.

## URL rewriting (`session.use_trans_sid`)

When cookies are unavailable, PHP can propagate the session id through the page
itself by appending it to same-origin URLs and injecting a hidden field into
forms. elephc implements this output rewriting under `--web`.

It is **off by default** and only activates when **all** of the following hold:

- `session.use_trans_sid` is `1`, **and**
- `session.use_only_cookies` is `0` (its default `1` disables URL propagation), **and**
- a session is active (`session_start()` ran) with a non-empty id, **and**
- the request did **not** resume through an accepted session cookie (a Cookie
  header is ignored when `session.use_cookies=0`).

```php
<?php
session_start(['use_trans_sid' => 1, 'use_only_cookies' => 0]);
echo '<a href="/next">next</a><form action="/post"></form>';
// cookie-less response body becomes:
// <a href="/next?PHPSESSID=<id>">next</a>
// <form action="/post"><input type="hidden" name="PHPSESSID" value="<id>" /></form>
```

Behavior:

- Only `text/html` responses (or responses with no `Content-Type`) have their
  body rewritten; other content types are never touched.
- The tags/attributes rewritten come from `session.trans_sid_tags` (default
  `"a=href,area=href,frame=src,form="`). An entry with an empty attribute
  (`form=`) injects the hidden SID field instead of rewriting an attribute.
- Only **same-origin** URLs are rewritten: relative URLs, protocol-relative URLs
  matching the request host, and absolute URLs whose host is the request host or
  is listed in `session.trans_sid_hosts` (comma-separated). Off-host URLs are
  never rewritten, so the id cannot leak to third-party hosts.
- `mailto:`, `javascript:`, fragment-only (`#…`) links, and URLs that already
  carry the session name are left untouched. The SID is inserted before any
  `#fragment`, using `?` when the URL has no query or `&` otherwise.
- A same-origin `Location:` redirect header is rewritten the same way.
- The `SID` constant holds `name=id` while the request came without the session cookie, and
  is empty otherwise. PHP 8.4 deprecates it, and so does elephc from that profile on. Reading it
  before a session started throws `Undefined constant "SID"`.

## Examples

Three runnable `--web` examples live under `examples/`:

- **`examples/web-session`** — a per-visitor counter that also demonstrates the
  `ini_set()` / `ini_get()` runtime configuration layer.
- **`examples/web-session-upload`** — streaming `session.upload_progress`: an
  upload form whose progress bar is driven by a concurrent `/progress` poll
  reading the live entry the server writes into the session file.
- **`examples/web-session-trans-sid`** — cookieless `session.use_trans_sid` URL
  rewriting: same-origin links, forms, and a `Location:` redirect gain the
  session id while off-host and `mailto:` URLs are left untouched.

Each compiles with `cargo run -- build --web examples/<name>/main.php` and runs as a
standalone server binary.

## Limitations

- **`--web` only** — sessions require the HTTP request lifecycle. A CLI-compiled
  binary has no session context.
- **`get_defined_constants(true)`** groups the session constants other than `SID` under `Core`,
  not under `session`. `SID` is listed under `session`, as in PHP.
- **An empty session ID** — `session_start()` returns `false` when a handler's `create_sid()`
  returns an empty string. PHP starts a session it can never store.
- **`session_set_save_handler($handler, false)`** — a session still open at the end of the request
  is saved before the destructor of the handler runs. PHP runs that destructor first.

Session warnings are ordinary PHP diagnostics: a user error handler, `@`, `error_reporting` and
`display_errors` apply to them, and one raised while the request ends names
`Unknown on line 0`. `session_start()` after the first output returns
`false` with PHP's "headers have already been sent" warning.

<!-- elephc:generated:symbols:begin -->

## Functions {#functions}

Generated from the shared symbol catalog by `scripts/docs/gen_module_sections.py`; do not edit this section by hand. Each function links to its reference page.

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`session_abort()`](./builtins/web/session_abort.md) | `(): bool` | `bool` | ✓ | - |
| [`session_cache_expire()`](./builtins/web/session_cache_expire.md) | `(?int $value = null): mixed` | `mixed` | ✓ | - |
| [`session_cache_limiter()`](./builtins/web/session_cache_limiter.md) | `(?string $value = null): mixed` | `mixed` | ✓ | - |
| [`session_commit()`](./builtins/web/session_commit.md) | `(): bool` | `bool` | ✓ | - |
| [`session_create_id()`](./builtins/web/session_create_id.md) | `(string $prefix = ''): mixed` | `mixed` | ✓ | - |
| [`session_decode()`](./builtins/web/session_decode.md) | `(string $data): bool` | `bool` | ✓ | - |
| [`session_destroy()`](./builtins/web/session_destroy.md) | `(): bool` | `bool` | ✓ | - |
| [`session_encode()`](./builtins/web/session_encode.md) | `(): mixed` | `mixed` | ✓ | - |
| [`session_gc()`](./builtins/web/session_gc.md) | `(): mixed` | `mixed` | ✓ | - |
| [`session_get_cookie_params()`](./builtins/web/session_get_cookie_params.md) | `(): array` | `array` | ✓ | - |
| [`session_id()`](./builtins/web/session_id.md) | `(?string $id = null): mixed` | `mixed` | ✓ | - |
| [`session_module_name()`](./builtins/web/session_module_name.md) | `(?string $module = null): mixed` | `mixed` | ✓ | - |
| [`session_name()`](./builtins/web/session_name.md) | `(?string $name = null): mixed` | `mixed` | ✓ | - |
| [`session_regenerate_id()`](./builtins/web/session_regenerate_id.md) | `(bool $delete_old = false): bool` | `bool` | ✓ | - |
| [`session_register_shutdown()`](./builtins/web/session_register_shutdown.md) | `(): void` | `void` | ✓ | - |
| [`session_reset()`](./builtins/web/session_reset.md) | `(): bool` | `bool` | ✓ | - |
| [`session_save_path()`](./builtins/web/session_save_path.md) | `(?string $path = null): mixed` | `mixed` | ✓ | - |
| [`session_set_cookie_params()`](./builtins/web/session_set_cookie_params.md) | `(...$args): bool` | `bool` | ✓ | - |
| [`session_set_save_handler()`](./builtins/web/session_set_save_handler.md) | `(mixed $handler_or_open = null, mixed $register_or_close = true, mixed $read = null, mixed $write = null, mixed $destroy = null, mixed $gc = null, mixed $create_sid = null, mixed $validate_id = null, mixed $update_timestamp = null): bool` | `bool` | ✓ | - |
| [`session_start()`](./builtins/web/session_start.md) | `(mixed $options = []): bool` | `bool` | ✓ | - |
| [`session_status()`](./builtins/web/session_status.md) | `(): int` | `int` | ✓ | - |
| [`session_unset()`](./builtins/web/session_unset.md) | `(): bool` | `bool` | ✓ | - |
| [`session_write_close()`](./builtins/web/session_write_close.md) | `(): bool` | `bool` | ✓ | - |

Classes: `SessionHandler`, `SessionHandlerInterface`, `SessionIdInterface`, `SessionUpdateTimestampHandlerInterface`.

Constants: `PHP_SESSION_ACTIVE`, `PHP_SESSION_DISABLED`, `PHP_SESSION_NONE`, `SID`.

<!-- elephc:generated:symbols:end -->
