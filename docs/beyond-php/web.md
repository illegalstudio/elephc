---
title: "Web Server (--web)"
description: "Compile a PHP program into a standalone prefork HTTP server binary with --web."
sidebar:
  order: 7
---

`--web` is an elephc compiler extension: it compiles a standard PHP file into a
standalone prefork HTTP server binary instead of a plain CLI executable. The PHP
source you compile is standard PHP — the same file would also run under the PHP
interpreter or php-fpm — but the compile-and-serve mechanism is specific to
elephc.

## Compiling a web server

```bash
elephc build --web app.php
# app.php -> app  (a self-contained HTTP server binary)
```

Plain `--web` selects the original high-throughput in-process worker model. The
isolation model is a **compile-time** choice, not a runtime server switch:

```bash
elephc build --web --web-isolation=worker app.php   # same as plain --web
elephc build --web --web-isolation=pool app.php     # persistent handler pool
elephc build --web --web-isolation=request app.php  # disposable child per request
```

The generated process entry calls a different bridge symbol for each model, so
the default worker request path does not pay an isolation branch or IPC cost.
`--web-isolation` without `--web` (or its `--with-web` alias) is an error.

The independent `--web-lifecycle=request|application` option controls PHP state
lifetime. `request` is the default. Opt into `application` with worker isolation
to bootstrap one typed application after fork and reuse it across requests.
See [Persistent Web Applications](web-application.md) for registration,
ownership, failure, shutdown, and recycling semantics.

The produced binary has no PHP runtime dependency. Run it with `--listen`:

```bash
./app --listen 127.0.0.1:8080
./app --listen 127.0.0.1:8080 --workers 4
./app --listen unix:/run/elephc/app.sock
```

## Runtime arguments

The produced binary accepts these arguments at runtime:

| Argument | Required | Default | Description |
|---|---|---|---|
| `--listen host:port \| unix:/path` | Yes | — | TCP address to bind, or a Unix-domain socket path. Missing `--listen` prints an error to stderr and exits non-zero. Unix socket paths are limited to 100 bytes; a stale socket file is replaced, but a regular file at the path is refused. |
| `--trusted-proxy LIST` | No | — | Comma-separated IPv4/IPv6 addresses, CIDRs, or `unix` allowed to supply `Forwarded` / `X-Forwarded-*`; repeatable. Without it, forwarded headers do not change `$_SERVER`. |
| `--workers N` | No | CPU count | Number of worker processes to prefork. Minimum 1. |
| `--max-body-size N` | No | `8388608` (8 MiB) | Max request body in bytes. A request whose body exceeds the cap gets `413 Payload Too Large` and the PHP handler never runs. `0` removes the cap in `worker` only: `pool` and `request` hand the body to a separate handler process over the broker protocol, which refuses anything above its own 64 MiB frame limit with the same `413`. |
| `--max-file-uploads N` | No | `20` | Non-empty file parts accepted per `multipart/form-data` request, PHP's `max_file_uploads`; later parts are skipped without being written. `0` accepts none. See [`$_FILES`](#request-input). |
| `--max-requests N` | No | `0` (never) | Recycle each worker after N completed requests. It stops accepting, drains active HTTP connections, and exits after isolated handlers/brokers are reaped; the master then respawns it. |
| `--access-log` | No | off | Log one line per request to stderr (`<ip> "<method> <path>" <status> <ms>`). |
| `--max-execution-time N` | No | `0` (none) | In `worker`, terminate and respawn the worker. In `pool`/`request`, terminate only the timed-out handler process. |
| `--handler-concurrency N` | No | `1` | Handler processes per web worker. Available only in `pool` and `request`. |
| `--max-handler-requests N` | No | `1000` | Requests served by one persistent handler before replacement; `0` disables recycling. Available only in `pool`. |
| `--body-read-timeout N` | No | `30` | Seconds allowed to receive a request body; `0` means unlimited. Enforced in every isolation mode, including the default `worker`. Expiry answers `408 Request Timeout` and closes the connection. |
| `--response-write-timeout N` | No | `30` | Seconds an isolated response may remain blocked by client backpressure; `0` means unlimited. Available only in `pool` and `request`. |
| `--gzip` | No | off | Compress responses when the client sends `Accept-Encoding: gzip`. |
| `--apm` | No | off | Count every request per route (status class, wall time, latency histogram) for [`elephc monitor --apm`](apm.md). Needs a binary built with `--with-apm` or `--with-monitoring`; any other binary refuses it with exit code 2. |
| `--help`, `--version` | No | — | Print usage / version and exit 0. |

Mode-specific runtime flags are rejected by binaries that cannot implement
them; they are never silently ignored.

## HTTP request lifecycle

The default request lifecycle follows PHP-FPM / `php -S`: each incoming HTTP request
re-runs the program's top-level code from a completely fresh state. Whatever
the script writes via `echo` or `print` becomes the HTTP response body. The
default response is `200 OK` with no `Content-Type` set; the program controls
the status and headers with `http_response_code()` and `header()` (see
[Response control](#response-control)).

```php
<?php
echo "Hello from elephc-web!";
```

Compiled with `--web`, the binary above serves `Hello from elephc-web!` for
every request.

See `examples/web-hello/` for a minimal runnable demo.

## Request input

The HTTP request is exposed through standard PHP superglobals, rebuilt fresh on
every request and readable inside any function scope (no `global` needed):

- **`$_SERVER`** — `REQUEST_METHOD`, `REQUEST_URI`, `QUERY_STRING`, the request
  headers as `HTTP_*` keys (e.g. `HTTP_USER_AGENT`), `CONTENT_TYPE` /
  `CONTENT_LENGTH` when present, plus `REMOTE_ADDR`, `REMOTE_PORT`, `SERVER_ADDR`,
  `SERVER_PORT`, `SERVER_NAME`, `SERVER_PROTOCOL`, `REQUEST_TIME`, `REQUEST_TIME_FLOAT`,
  `REQUEST_SCHEME`, `GATEWAY_INTERFACE`, `SERVER_SOFTWARE`, `DOCUMENT_ROOT`,
  `SCRIPT_FILENAME`, `SCRIPT_NAME` and `PHP_SELF`.
- **`$_GET`** — the query string, parsed by the same engine as `parse_str()` and with
  PHP's rules (`php -S` 8.5 was the reference): `a[b]=1` is `$_GET['a']['b']`, `c[]=2&c[]=3`
  is the list `[2, 3]`, a `.` or space in a name becomes `_`, leading spaces are dropped,
  a name that starts with `[` or is empty is ignored, and a scalar and an array under the
  same name replace each other in order. Fields split on `&` only (`arg_separator.input`).
  See [input limits](#input-limits) for what is bounded.
- **`$_POST`** — the `application/x-www-form-urlencoded` body of a `POST` request, parsed the
  same way; a `multipart/form-data` body also fills `$_POST` from its text fields, with
  the same rules (`name="a[b]"` nests, a repeated name keeps its last value).
  Other content types leave `$_POST` empty — read the raw body via `php://input`. So do
  other methods, as in PHP: use [`request_parse_body()`](#request-parse-body) for them.
- **`$_FILES`** — `multipart/form-data` file uploads, each as
  `['name' => …, 'full_path' => …, 'type' => …, 'tmp_name' => …, 'error' => 0, 'size' => …]`,
  with PHP's rules (`php -S` 8.5 was the reference):
  - `name` is the basename of the client's file name, split on both `/` and `\`, so
    `../../tmp/evil.php` and `C:\dir\evil.php` both give `evil.php`; `full_path` keeps the
    name as sent (cut at a NUL byte). `type` is the part's `Content-Type` up to its first
    `;`, and is `''` when the entry is an error.
  - `name="f[]"` and `name="f[a][b]"` build PHP's nested shape
    (`$_FILES['f']['name'][0]`, `$_FILES['f']['name']['a']['b']`). A form name PHP does not
    register (`e[f`, `[g]`, `h[i]j`, `u]v`) is dropped.
  - A file input submitted empty (`filename=""`) is `error` 4 with empty `name`, `full_path`,
    `type`, `tmp_name` and `size` 0. A part larger than the last `MAX_FILE_SIZE` form field
    before it (case-insensitive, read like `atol`; `0` means no limit) is `error` 2 with its
    names kept, no `tmp_name` and `size` 0, and is never written to disk.
  - At most `--max-file-uploads` parts with a non-empty file name are accepted per request
    (default 20, PHP's `max_file_uploads`; `0` accepts none). The parts after the limit get no
    `$_FILES` entry, are never written, and the request logs one
    `PHP Warning:  PHP Request Startup: Maximum number of allowable file uploads has been exceeded`
    line on stderr. Empty file inputs do not count. Every part, empty ones included, counts
    against PHP's `max_multipart_body_parts` (1000 + the upload limit): the parts after it are
    ignored with a warning, so a body of 100,000 empty parts costs the same as one of 1,020.
    A part header block over 16 KiB is ignored.
  - Each accepted upload is written to a private (`0600`) temp file at `tmp_name`, before PHP
    code runs. Read it with `file_get_contents()`, or keep it with `rename()` / `copy()` after
    validating the upload. Every temp file still at its `tmp_name` is deleted when the request
    ends — normal end, `exit`, an uncaught exception — and before the worker takes the next
    request; a file you renamed away is untouched. A handler killed by `--max-execution-time`
    or a crash cannot clean up and leaves its files in the temp directory, as `php` does when
    it is killed.
  - `move_uploaded_file()` and `is_uploaded_file()` are currently unavailable.
  - The `$_FILES` registration of one form name goes through the `parse_str()` engine, whose
    `max_input_vars` limit of 1000 variables is six per entry: the first 166 entries of the
    same name (`f[]`) are registered, where PHP registers up to its 1,020-part limit.
    Different form names are independent.
- **`$_COOKIE`** — the `Cookie` request header, with PHP's cookie syntax: fields split on
  `;` only and leading white space is dropped, the name is taken as sent (no `+` or `%XX`
  decoding) and goes through the same `a[b]` / `c[]` / name-mangling rules as `$_GET`, the
  value is `rawurldecode`d (`+` stays a plus) and is not trimmed, and a plain cookie
  (`a=2`) is ignored when the name is already set, so the first of `a=1; a=2` wins. A
  cookie with brackets (`a[b]=1; a[b]=2`) keeps the last value, as in PHP.
- **`$_REQUEST`** — `$_GET` overlaid with `$_POST`, matching PHP's default
  `request_order = "GP"` (cookies are not part of it). The overlay is recursive, as in
  PHP: with `?a[b]=1&a[c]=2` and a body `a[b]=3`, `$_REQUEST['a']` is `['b' => 3, 'c' => 2]`.

<a id="input-limits"></a>
#### Input limits

`$_GET`, `$_POST` and `$_COOKIE` are bounded before any array is built, so a hostile request
costs a fixed amount, not an amount proportional to its size (a 7 MB body of 700,000 keys is
read as far as the limit and no further):

- `max_input_vars` (default 1000, PHP's) is the number of fields read per superglobal,
  counted on the raw fields (a repeated name counts each time, an empty name counts too).
  The fields after the limit are ignored and the request logs one
  `PHP Warning:  PHP Request Startup: Input variables exceeded 1000. To increase the limit change max_input_vars in php.ini. in Unknown on line 0`
  line on stderr per superglobal. The multipart part bound (`max_input_vars` plus
  `--max-file-uploads`) follows it.
- `max_input_nesting_level` (default 64, PHP's) is the number of bracket pairs a name may
  carry (`a[x]…[x]` with 64 pairs is kept, 65 drops the variable and any earlier value of
  that name from the same superglobal). PHP only warns about it when `display_errors` is
  off.

Both are php.ini directives, so they are set at compile time like every other ini
directive of a build, with `--ini max_input_vars=5000` and `--ini max_input_nesting_level=32`
(the value takes PHP's quantity syntax, `5K` included), and `ini_get()` reports them. There
is no runtime flag for them.

Not like PHP: a urlencoded `$_POST` of more than `max_input_vars` fields keeps exactly
`max_input_vars`, where PHP 8.5 keeps one more (`max_input_vars` + 1 — its POST reader checks
the count after storing the field). `ini_get('request_order')` and `ini_get('variables_order')`
answer `false`, where PHP answers `''` and `'EGPCS'`.
- **`$_ENV`** - the process environment. The compiler omits the environment
  copy when the program cannot observe it. Direct access, global-table access,
  variable-table inspection, and eval retain a fresh copy for every request.
  This detection includes Composer and SPL autoloaded code.
  Calls through computed or escaped callable values conservatively retain the copy.
  Opaque callback calls in unreferenced helpers do not force a copy. This proof
  keeps referenced or escaped helper names, magic methods, and methods with
  inheritance, interface, or trait obligations conservative. Reflection and
  runtime symbol discovery also disable this exclusion.
  A callable parameter can also avoid the copy when every possible source call
  supplies a literal closure, first-class callable, or simple callable name.
  This proof checks all source callers and isolates local bindings by callable
  scope. Escaped helper identities, implicit method entries, by-reference
  parameters, mutations, and unresolved named/spread inputs remain conservative.
  Captures account for writes throughout their enclosing callable, including loop
  back edges. Mutating a callable array through dimensions or references also
  invalidates its proof.
  `getenv()` reads the process environment independently of this copy.
- **`php://input`** — `file_get_contents('php://input')` returns the raw request
  body (e.g. a JSON payload). An empty body returns `false`.

A superglobal can be aliased (`$session = &$_SESSION`) and passed to a by-reference parameter
in any scope: writes through the alias or the parameter reach the superglobal. While a typed
(`array` or `mixed`) by-reference parameter holds it, every read of the superglobal sees the
parameter's writes, including when an `=&` alias of it also goes to an array function taking its
argument by reference (`sort($session)`). A superglobal only holds an array. Putting such a
reference inside an array or a property (`['s' => &$_SESSION]`) still stores a copy, as it does
for any other global variable.

```php
<?php
echo "Hello, " . ($_GET['name'] ?? 'world') . "!\n";
if ($_SERVER['REQUEST_METHOD'] === 'POST') {
    echo "Raw body: " . file_get_contents('php://input') . "\n";
}
```

<a id="request-parse-body"></a>
**`request_parse_body(?array $options = null): array`** parses the body of any method, and returns
`[$post, $files]` without touching `$_POST` or `$_FILES`:

```php
<?php
if ($_SERVER['REQUEST_METHOD'] === 'PUT') {
    [$post, $files] = request_parse_body(['max_input_vars' => 50]);
    echo $post['title'], ' ', count($files);
}
```

It can read the body once, throws PHP's `RequestParseBodyException` for a content type or a body
it cannot parse, and `ValueError` for a wrong option. The options `post_max_size`,
`max_file_uploads`, `max_input_vars`, `max_multipart_body_parts` and `upload_max_filesize` replace
the server's limits for one call. Without them, the limits come from `--max-body-size`,
`--max-file-uploads` and `--ini max_input_vars`; there is no default `upload_max_filesize`. Outside
`--web`, there is no request, and the function throws as it does in the PHP CLI.

See `examples/web-request/` for a runnable demo covering `$_SERVER`, `$_GET`,
`$_POST`, and `php://input`.

## Response control

The response status and headers are controlled with the standard PHP builtins,
behaving as they do under PHP-FPM:

- **`http_response_code(int $code = 0): int`** — with a code, sets the response
  status and returns the previous code; with no argument (or `0`), returns the
  current status without changing it. The default status is `200`.
- **`header(string $header, bool $replace = true, int $response_code = 0): void`** —
  adds a response header. The argument is the full `"Name: Value"` line, exactly
  as in PHP:
  - By default (`$replace = true`) a later `header()` with the same field name
    replaces earlier ones; pass `$replace = false` to send duplicates.
  - A `"HTTP/1.1 404 ..."` or `"Status: 404 ..."` line sets the status code
    instead of adding a header.
  - A `"Location: ..."` header also sets the status to `302`, or to `303` for an HTTP/1.1
    request with a method other than `GET` and `HEAD`, unless the status is already `201`/`3xx`
    or the third `$response_code` argument overrides it. `WWW-Authenticate` sets `401`.
  - A line that holds a second header or a NUL byte is refused with PHP's warning.
  - The third `$response_code` argument, when non-zero, forces the status.
- **`header_remove(?string $name = null): void`** — removes the pending headers with
  that name, compared without case, or every pending header when `$name` is omitted
  or `null`. This includes `Set-Cookie` headers. The status is kept: after
  `header('Location: /x')`, removing `Location` leaves `302`. A name that contains a
  colon removes nothing and raises PHP's "Header to delete may not contain colon."
  warning.
- **`headers_list(): array`** — returns the pending headers in the order they will be
  sent, each line spelled as the program wrote it, without trailing whitespace. It starts
  with the `X-Powered-By` header PHP adds. In a
  program built without `--web`, it is always empty, as in the PHP CLI, and
  `header_remove()` does nothing.
- **`headers_sent(&$filename = null, &$line = null): bool`** — tells whether the
  headers are sent, and writes the file and line of the first output, or `""` and `0`
  when there is none.
- **`setcookie(string $name, string $value = "", array|int $expires_or_options = 0,
  string $path = "", string $domain = "", bool $secure = false, bool $httponly = false): bool`**
  — adds a `Set-Cookie` header with the value percent-encoded. `setrawcookie()` takes the
  same arguments and leaves the value alone. An options array accepts `expires`, `path`,
  `domain`, `secure`, `httponly`, `samesite` and, from PHP 8.5, `partitioned`, in any
  case. An empty value deletes the cookie. An invalid name, value or option throws PHP's
  `ValueError`, and the result is `false` once the headers are sent.
- **`ob_gzhandler(string $data, int $flags): string|false`** — pass it to `ob_start()` to
  compress the page with `gzip` or `deflate`, whichever the client's `Accept-Encoding`
  allows first. It adds `Content-Encoding` and `Vary`. Each `ob_flush()` sends the
  text so far in a form the client can decode at once.

All of these work the same from `eval()` and from compiled code, on the same response.

As in PHP, the first output sends the headers in every model: a later `header()`,
`header_remove()`, `setcookie()` or `http_response_code()` changes nothing and raises
PHP's "headers already sent" warning, which names the file and line where the output
started. `headers_list()` still returns what was sent. Buffer the output with
`ob_start()` to edit headers later. For output that starts inside an `eval()`,
the file is PHP's `app.php(12) : eval()'d code`. `flush()` sends the headers the
same way without writing a body. In `pool` and `request`, the client then gets the status
and headers before a slow handler produces output (see `examples/web-flush/`); the default
`worker` model buffers the whole response until the handler returns.

```php
<?php
header('Content-Type: application/json');
if (!isset($_GET['id'])) {
    http_response_code(400);
    echo '{"error":"missing id"}';
} else {
    echo '{"id":' . (int) $_GET['id'] . '}';
}
```

As in PHP, a response starts with `X-Powered-By: PHP/<version>` and gets
`Content-type: text/html; charset=UTF-8` when the program sends no `Content-Type` of its own.
Three startup settings change that, with PHP's names:

- `--ini expose_php=0` drops `X-Powered-By`; so does `header_remove('X-Powered-By')`.
- `--ini default_mimetype=…` and `--ini default_charset=…` choose the default type. An empty
  `default_mimetype` sends none. Both can also change during a request, with `ini_set()`.
- `--ini output_buffering=4096` opens every request with a buffer of that size (`On` for one
  without a limit), so headers can still change until it fills.

Remove a header set earlier, and inspect what will be sent:

```php
<?php
header('X-Debug: on');
header('X-Powered-By: elephc');   // replaces PHP's
header_remove('x-debug');
$pending = headers_list();        // ["X-Powered-By: elephc"]
header_remove();                  // nothing is left to send
```

See `examples/web-response/` for a runnable demo.

### `exit()` and `die()`

`exit` / `die` ends the **request**, never the worker, in all three modes (default worker,
`pool`, `request`). The response is what the script had produced: the status and headers
already set (`header('Location: /x'); exit;` answers `302` with that header),
the body printed so far plus a string status (`exit("gone")`), and nothing for an integer
status (`exit(3)` prints nothing and the response is still `200`: a web response has no
process status). Open output buffers are flushed, the session is saved, upload temp files are
removed, and the worker serves the next request from the same process (a loop of requests that
each call `exit` never changes the worker's pid).

The unwind skips every `catch` and `finally` between the `exit` and the request, as php does:
`try { exit("x"); } finally { echo "f"; }` prints `x` only. Destructors of objects the unwind
abandons run, and so do those of the objects still alive at the end of the request.

Open output buffers are flushed at the end of every request, an `exit` or not, after the
destructors have run, so `ob_start(); echo "x";` sends `x`. An `exit` raised while the request is
ending (inside a destructor, or an output callback running at that point) also ends only the
request: php stops running further destructors there, and so does the unwind.

An `exit` inside `eval()` code takes the same path.

Functions registered with
[`register_shutdown_function()`](../php/system-and-io.md#system-functions) run at the end of
every request, before the destructors of the objects still alive. An `exit` inside one ends the
request and skips the callbacks still queued, as in php.

What is different from php:

- An `exit` raised where no request handler is active (the `opcache.preload` script, which runs
  once in the master before serving) ends the process, as in a CLI program.

### Running out of memory

A request that exceeds `memory_limit` is answered with status `500`, and the response carries
PHP's `Fatal error: Allowed memory size of N bytes exhausted` report (subject to
`display_errors`). Open output buffers are discarded, and neither destructors nor shutdown
functions run. If part of the response already reached the client (pool and request
isolation, after a `flush()` or an early write), the status cannot change and the response is
cut off instead. The process that served the request is then replaced, so the next request
starts on a clean heap.

## A fuller example

`examples/web-framework/` builds a tiny Laravel-style framework on top of `--web`
— namespaced `Request`/`Response`/`Router` classes, single-action controllers
behind a `Handler` interface, a middleware onion (`Middleware` interface, e.g. an
API-key guard), `:param` route matching, and JSON responses — to show how the
pieces fit together in a real-ish application.

## Per-request fresh state

This section describes the default `--web-lifecycle=request`. Application
lifecycle preserves application owners and prepares request state separately.

Between requests, the generated PHP runtime resets its request-visible state so
request N+1 sees the same PHP environment request N did:

- **Global variables** — reset to their uninitialized state.
- **Function `static` variables** — released and zero-initialized; their
  initializers re-run on first call.
- **Static class properties** — released; their initializers re-run at the
  start of the handler body.
- **Output buffers and `print_r(..., true)` capture** — discarded, so a request
  that ends with an open buffer cannot route the next request's output into
  reclaimed request memory.
- **Request-scoped extension state** — stream context options and notification
  callbacks, user wrapper/filter registrations and instances, per-descriptor
  stream tables, and abandoned JSON/serialize/exception parser state are cleared
  before the request heap is reclaimed. The clears are repeated after the
  cleanup destructors run, so a destructor cannot republish request memory into
  the next request.
- **`include_path` and `max_execution_time`** — returned to their startup values.
  The CPU-time limit of `max_execution_time` (`set_time_limit()`) is armed when a
  request starts and disarmed when it ends, so it counts only the time requests
  run. A request that reaches it ends the process running it with PHP's fatal
  error on the server's stdout or stderr, and the server replaces that process as
  it does after a crash. This is separate from `--max-execution-time`, the
  wall-clock limit the server itself enforces.
- **Assertion directives and `highlight.*` colours**: `zend.assertions`, the
  `assert.*` directives and the `highlight.*` colours return to their startup
  values, like the two directives above.
- **The process environment**: every `putenv()` is undone at the end of its request.
- **What `eval()` declared**: functions, classes and constants declared by evaluated code
  end with their request.
- **Tick functions, shutdown functions and the last error**: the functions
  registered with `register_tick_function()` and the tick counter are dropped,
  the `register_shutdown_function()` queue is emptied after it ran, and
  `error_get_last()` answers `null` again.

This matches PHP-FPM for PHP globals and statics in all three models. Native
bridge state that intentionally lives outside the PHP heap follows the selected
process lifetime; see [Concurrency model](#concurrency-model).

## Concurrency model

All models start with a prefork master and `--workers N` web workers. On Linux,
each worker binds its own `SO_REUSEPORT` socket and the kernel hashes new
connections across the group. On Apple targets the master binds the only TCP
listener and accepts every connection itself, then passes the descriptor to a
worker over a per-worker Unix datagram channel with `SCM_RIGHTS`. Each
descriptor carries an id; the master holds its copy until the worker
acknowledges installation, drains acknowledgements between accepts, and releases
a reaped worker's pending descriptors so clients retry instead of hanging.
Handoff is round-robin and skips a worker whose channel is full, which avoids
both Darwin's per-client-address `SO_REUSEPORT` hash and a shared accept queue
that lets one worker pin its keep-alive connections. The compile-time isolation
model decides where PHP executes:

| Model | PHP process lifetime | Maximum parallel handlers | Response | Operational trade-off |
|---|---|---:|---|---|
| `worker` (default) | The web worker itself | `workers` | Buffered | Original main performance and process-global persistence; a crash/timeout recycles the worker. |
| `pool` | Persistent supervised handler children | `workers × handler-concurrency` | Streaming | No per-request fork; bridge/process state persists inside each pool child. A crashed, cancelled, timed-out, or quota-retired child is reaped and replaced. |
| `request` | One disposable child per request | `workers × handler-concurrency` | Streaming | Strongest process-global isolation, with fork/COW/page-fault overhead on every request. |

### Choosing a model

If in doubt, start with `worker`. With the default request lifecycle, all three models reset PHP globals, function
statics, and static properties between requests; selecting `request` is necessary
only when state outside that PHP heap must also disappear after every response.

- **Typical JSON API or dashboard — `worker`.** Use this for trusted application
  code when throughput and latency matter most. Add web workers to increase PHP
  parallelism. A handler crash or execution timeout replaces the whole web worker.
- **PDO/FFI application needing containment — `pool`.** Persistent children avoid
  the fork-per-request cost, a faulty handler is replaced without killing its web
  worker, and `--handler-concurrency` allows several PHP handlers below each web
  worker. PDO and other native caches are per pool child: they can be reused, but
  requests have no affinity to a particular child.
- **Fragile native integration or strict process reset — `request`.** Use this when
  a request may leave unwanted state in a native library, allocator, FFI dependency,
  or other process-global bridge and that state must never reach the next request.
  Every request pays the fork/COW/page-fault cost, and persistent PDO connections
  cannot survive, so this should not be the general-purpose performance choice.

Example deployments:

```bash
# Fast stateless API: four independent in-process PHP workers.
elephc build --web api.php
./api --listen 0.0.0.0:8080 --workers 4 --max-execution-time 30

# Database-backed service: two web workers, four persistent handlers each
# (at most eight concurrent PHP handlers), recycled after 1,000 requests.
elephc build --web --web-isolation=pool service.php
./service --listen 0.0.0.0:8080 --workers 2 \
  --handler-concurrency 4 --max-handler-requests 1000 --max-execution-time 30

# Native/FFI endpoint: every completed request discards its handler process.
elephc build --web --web-isolation=request native-endpoint.php
./native-endpoint --listen 127.0.0.1:8080 --workers 2 \
  --handler-concurrency 2 --max-execution-time 10
```

`pool` and `request` add one threadless broker below each web worker. The broker
owns every handler PID. Dispatches have unique IDs; client disconnects and
response-write timeouts cancel the exact live or queued request, and shutdown
terminates and reaps the complete descendant tree. Descriptor handoffs are
acknowledged before the sender closes its copy. A broker failure exits its web
worker so the master reconstructs a clean worker/broker pair.

## Robustness

- **Graceful shutdown** — the master shuts down cleanly on `SIGINT` (Ctrl-C) and
  `SIGTERM`: it forwards termination to the workers, reaps them, and exits `0`. An
  in-flight request may be dropped with the default request lifecycle. The
  [application lifecycle](web-application.md) drains active requests before its shutdown hook.
- **Process supervision** — the master replaces failed web workers. In isolated
  modes, the broker separately tracks, reaps, and replaces handler children.
- **Planned recycling** — `--max-requests` stops new accepts at the quota, asks
  keep-alive connections to close after their current responses, drains in-flight
  work, and reaps the isolated broker before the worker exits for replacement.
- **Request body cap** — see `--max-body-size`; oversized bodies are rejected with
  `413` before the handler runs.
- **Slow-connection bound** — HTTP/1.1 keep-alive is enabled, but a connection that
  does not send the next request's headers within 30 s is closed. Isolated modes
  additionally bound body reads and stalled response writes by default.

## Sessions

Sessions are available under `--web` via PHP's standard session functions,
providing persistent state across HTTP requests.

- `session_start()` initializes the session, populates the `$_SESSION`
  superglobal, and sends a `Set-Cookie: PHPSESSID=...` header on the first
  request (when no session cookie is present).
- Data persists across requests via a session cookie (`PHPSESSID` by default).
  Subsequent requests carry the cookie and `session_start()` loads the matching
  session file.
- Session data is stored in files, matching PHP's default
  `session.save_handler = files`.
- The configured save path defaults to an empty string, which the files handler
  resolves to `sys_get_temp_dir()`. It also accepts php-src's
  `[depth;[mode;]]path` sharding grammar.
- `session_write_close()` is called automatically at handler end via a finally
  block, so session data is flushed even if the handler exits early or throws.
- File locking (`flock`) prevents concurrent requests from overwriting each
  other's session data.
- Custom object and legacy callable save handlers are supported alongside the
  built-in files handler, including strict-ID and lazy-timestamp interfaces.
- Serialized payloads use a binary-safe pointer/length bridge, so embedded NUL
  bytes and all three PHP session serializers round-trip exactly.

```php
<?php
session_start();

if (!isset($_SESSION['count'])) {
    $_SESSION['count'] = 0;
}
$_SESSION['count']++;

header('Content-Type: text/plain');
echo "Visits: " . $_SESSION['count'] . "\n";
echo "Session ID: " . session_id() . "\n";
```

See `examples/web-session/` for a runnable demo, and [Sessions](../php/sessions.md)
for the full function reference.

## Limitations

The serve loop, per-request fresh state, request input (`$_SERVER` / `$_GET` /
`$_POST` / `$_COOKIE` / `$_REQUEST` / `$_ENV` / `$_FILES` / `php://input`),
response control (`http_response_code()` / `header()` / `header_remove()` /
`headers_list()` / `setcookie()`), and
sessions (`session_start()` / `$_SESSION` / `session_write_close()`) are
available. The following are not yet available:

- **`$argc` / `$argv` not populated** — the binary's own argv is consumed by the
  server and is not forwarded to the script body (PHP-FPM does not set them either).
  For the same reason `getopt()` returns `false` and sets `$rest_index` to 1, as it does
  under PHP-FPM and `php -S`.
- **Default worker mode has no intra-worker concurrency** — `handler()` runs
  synchronously. Use more workers or compile with `pool`/`request` and set
  `--handler-concurrency`.
- **In-flight requests may drop on shutdown with the default request lifecycle**:
  `SIGINT`/`SIGTERM` terminate workers promptly. The application lifecycle drains
  active requests before shutdown.
- **Worker mode does not stream responses** — `pool` and `request` do.
- **An uncaught exception answers `500` without PHP's report in the body**, whatever
  `display_errors` says. `set_exception_handler()` still runs and may write its own response.
- **Execution is intentionally unbounded when `--max-execution-time 0`** — a
  handler that never returns keeps its process slot while its client remains
  connected. Client disconnect and response-write timeout cancellation still
  reclaim isolated handlers.
- **Not supported in this release:** static file serving, in-process
  TLS, HTTP/2–3 — front the server with a reverse proxy for these (below).

## Behind a reverse proxy

elephc-web speaks HTTP/1.1 in cleartext only. For TLS, HTTP/2-3, static asset
serving, or virtual hosting, run it behind an edge (Ferron, nginx, Caddy,
HAProxy) that terminates TLS and forwards to `--listen`. See
[Edge Deployment (Ferron)](web-edge.md) for the full two-process profile, Unix
socket setup, trust boundary, systemd, and containers.

A Unix-domain socket avoids exposing a TCP port:

```bash
./app --listen unix:/run/elephc/app.sock
```

The origin creates the socket with owner/group read-write permissions (`0660`),
so run the origin and the edge under the same group (or a shared runtime
directory). A Unix-domain peer has no IP
address, so `REMOTE_ADDR` and `SERVER_ADDR` are empty and `REMOTE_PORT` /
`SERVER_PORT` are `0`; use the `--trusted-proxy` section below to derive the
client facts from forwarded headers.

## Trusted proxies

By default the origin trusts only the socket peer. Forwarded headers are
accepted from that peer but do not change `$_SERVER`: behind a proxy,
`REMOTE_ADDR` is the proxy address (or empty for a Unix socket),
`REQUEST_SCHEME` stays `http`, `HTTPS` is absent, and `SERVER_PORT` is the bound
port (or `0`). This is the same baseline as PHP-FPM behind a proxy that does not
pass real-IP parameters; frameworks such as Symfony and Laravel can still
resolve the client from `HTTP_X_FORWARDED_*` with their own trusted-proxy
configuration.

Opt in when the origin should derive the facts itself:

```bash
./app --listen 127.0.0.1:8080 --trusted-proxy 127.0.0.1/32
./app --listen unix:/run/elephc/app.sock --trusted-proxy unix
```

`--trusted-proxy` is repeatable and accepts comma-separated IPv4/IPv6
addresses, CIDRs, or the token `unix` for a Unix-domain peer. Only peers in the
allowlist may supply `Forwarded` or `X-Forwarded-*`; headers from any other peer
are ignored entirely. A present RFC 7239 `Forwarded` header is authoritative:
`X-Forwarded-*` is only consulted when no `Forwarded` header is present. The
chain is walked right-to-left, so trusted intermediates are skipped and the
rightmost untrusted client address is used. An entry that does not parse ends
the walk and keeps the socket peer instead of discarding the whole chain;
`ip:port` and `[v6]:port` entries are accepted. When the selected client address
has no source port, `REMOTE_PORT` is `0` rather than the proxy's ephemeral port.
`X-Forwarded-Proto` drives `REQUEST_SCHEME` and `HTTPS=on` (`HTTPS` is absent for
HTTP), while `X-Forwarded-Port`, a forwarded `host=` port, or the scheme default
(443/80) drives `SERVER_PORT`. Repeated scalar headers use the last line and its
rightmost token, so a proxy that appends wins over the client-supplied value.
`X-Forwarded-Host` is not used as a port authority. `HTTP_HOST` is not rewritten;
the raw `HTTP_FORWARDED` and `HTTP_X_FORWARDED_*` keys remain visible exactly as
sent. The edge must overwrite or remove client-supplied forwarded headers,
including `Forwarded`, `X-Forwarded-Port`, `X-Forwarded-Host`, and `X-Real-IP`;
otherwise a client can choose `REMOTE_ADDR`, `SERVER_PORT`, or the apparent
authority.

The closest PHP-FPM/nginx equivalents are:

| PHP-FPM / nginx | elephc |
|---|---|
| `set_real_ip_from 10.0.0.0/8; real_ip_header X-Forwarded-For; real_ip_recursive on;` | `--trusted-proxy 10.0.0.0/8` |
| `fastcgi_param REMOTE_ADDR $remote_addr;` after `realip` | `--trusted-proxy <proxy CIDR>` |
| `fastcgi_param HTTPS $https if_not_empty;` | `--trusted-proxy <proxy CIDR>` with `X-Forwarded-Proto: https` |
| `fastcgi_param SERVER_PORT $server_port;` | `--trusted-proxy <proxy CIDR>` with `X-Forwarded-Port` or the scheme default |
| PHP-FPM over a Unix socket | `--trusted-proxy unix` |

Do not trust a broad range such as `0.0.0.0/0`: any client that can reach the
origin could then forge its own address and scheme. Use the narrowest CIDR that
contains the proxy, or `unix` when the proxy connects over a socket. Without the
flag, behavior is unchanged byte for byte.

## Mutual exclusions

`--web` cannot be combined with `--check`, `--emit cdylib`, `--emit-asm`, or
`--emit-ir`.
