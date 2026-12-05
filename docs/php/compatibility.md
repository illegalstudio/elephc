---
title: "PHP Compatibility"
description: "How much of PHP elephc covers: functions, classes, and constants by module, language constructs, extensions, and known limitations."
sidebar:
  order: 21
---

<!-- GENERATED FILE - do not edit by hand. -->
<!-- Regenerate with: python3 scripts/docs/gen_php_comparison.py -->

Baseline: **PHP 8.5.10** (CLI snapshot of 2026-12-02, 68 extensions, 2175 functions, 329 classes, 3189 constants).

Overall coverage: functions **1711 / 2175** (79%), classes **220 / 329** (67%), constants **2055 / 3189** (64%).

## Coverage by PHP module

Each cell counts the PHP-visible symbols a compiled elephc program has, against the symbols the module exposes in the baseline build. Any compile-time route counts once (registry builtin, injected prelude, name-resolver rewrite, or the dedicated language-construct path behind a name PHP lists as a function, such as `exit()`); symbols that exist only inside `eval()` are listed separately below. `—` marks a kind the module does not have.

| PHP module | Functions | Classes | Constants |
|---|---|---|---|
| [`bcmath`](./bcmath.md#functions) | 14 / 14 · 100% | 1 / 1 · 100% | - |
| `bz2` | 0 / 10 · 0% | - | - |
| [`calendar`](./calendar.md#functions) | 18 / 18 · 100% | - | 21 / 21 · 100% |
| `core` | 62 / 62 · 100% | 40 / 40 · 100% | 89 / 89 · 100% |
| `ctype` | 11 / 11 · 100% | - | - |
| [`curl`](./curl.md#functions) | 35 / 35 · 100% | 6 / 6 · 100% | 689 / 689 · 100% |
| [`date`](./datetime.md#functions) | 48 / 48 · 100% | 15 / 15 · 100% | 17 / 17 · 100% |
| `dba` | 0 / 15 · 0% | 0 / 1 · 0% | - |
| [`dom`](./dom-html.md#functions) | 0 / 2 · 0% | 10 / 50 · 20% | 0 / 61 · 0% |
| `enchant` | 0 / 25 · 0% | 0 / 2 · 0% | 0 / 3 · 0% |
| [`exif`](./image.md#functions) | 4 / 4 · 100% | - | 1 / 1 · 100% |
| `ffi` | - | 5 / 5 · 100% | - |
| [`fileinfo`](./fileinfo.md#functions) | 6 / 6 · 100% | 1 / 1 · 100% | 11 / 11 · 100% |
| [`filter`](./filter.md#functions) | 7 / 7 · 100% | 2 / 2 · 100% | 56 / 56 · 100% |
| [`ftp`](./ftp.md#functions) | 36 / 36 · 100% | 1 / 1 · 100% | 11 / 11 · 100% |
| [`gd`](./image.md#functions) | 83 / 106 · 78% | 1 / 2 · 50% | 67 / 89 · 75% |
| `gettext` | 0 / 10 · 0% | - | - |
| `gmp` | 51 / 51 · 100% | 1 / 1 · 100% | 9 / 9 · 100% |
| `hash` | 20 / 20 · 100% | 1 / 1 · 100% | 40 / 40 · 100% |
| [`iconv`](./iconv.md#functions) | 10 / 10 · 100% | - | 4 / 4 · 100% |
| [`intl`](./intl.md#functions) | 187 / 187 · 100% | 0 / 22 · 0% | 0 / 170 · 0% |
| `json` | 5 / 5 · 100% | 2 / 2 · 100% | 29 / 29 · 100% |
| `ldap` | 0 / 55 · 0% | 0 / 3 · 0% | 0 / 92 · 0% |
| `libxml` | 0 / 8 · 0% | 0 / 1 · 0% | 18 / 29 · 62% |
| `mbstring` | 65 / 65 · 100% | - | 9 / 9 · 100% |
| [`mysqli`](./mysqli.md#functions) | 106 / 106 · 100% | 6 / 6 · 100% | 110 / 110 · 100% |
| `odbc` | 0 / 48 · 0% | 0 / 2 · 0% | 0 / 57 · 0% |
| `openssl` | 4 / 64 · 6% | 0 / 3 · 0% | 6 / 70 · 9% |
| [`pcntl`](./pcntl.md#functions) | 28 / 28 · 100% | 1 / 1 · 100% | 0 / 129 · 0% |
| [`pcre`](./regex.md#functions) | 8 / 11 · 73% | - | 18 / 19 · 95% |
| [`pdo`](./pdo.md#functions) | 1 / 1 · 100% | 4 / 4 · 100% | - |
| [`pdo_dblib`](./pdo.md#functions) | - | 1 / 1 · 100% | - |
| [`pdo_firebird`](./pdo.md#functions) | - | 1 / 1 · 100% | - |
| [`pdo_mysql`](./pdo.md#functions) | - | 1 / 1 · 100% | - |
| [`pdo_odbc`](./pdo.md#functions) | - | 1 / 1 · 100% | 0 / 1 · 0% |
| [`pdo_pgsql`](./pdo.md#functions) | - | 1 / 1 · 100% | - |
| [`pdo_sqlite`](./pdo.md#functions) | - | 1 / 1 · 100% | - |
| [`pgsql`](./pgsql.md#functions) | 123 / 123 · 100% | 3 / 3 · 100% | 76 / 76 · 100% |
| `phar` | - | 4 / 4 · 100% | - |
| [`posix`](./pcntl.md#functions) | 9 / 41 · 22% | - | 0 / 43 · 0% |
| `random` | 9 / 9 · 100% | 11 / 11 · 100% | 2 / 2 · 100% |
| [`readline`](./readline.md#functions) | 13 / 13 · 100% | - | 1 / 1 · 100% |
| `reflection` | - | 17 / 26 · 65% | - |
| [`session`](./sessions.md#functions) | 23 / 23 · 100% | 4 / 4 · 100% | 3 / 3 · 100% |
| `shmop` | 0 / 6 · 0% | 0 / 1 · 0% | - |
| [`simplexml`](./xml.md#functions) | 3 / 3 · 100% | 2 / 2 · 100% | - |
| `snmp` | 0 / 24 · 0% | 0 / 2 · 0% | 0 / 21 · 0% |
| `soap` | 0 / 2 · 0% | 0 / 8 · 0% | 0 / 81 · 0% |
| `sockets` | 0 / 37 · 0% | 0 / 2 · 0% | 0 / 243 · 0% |
| `sodium` | 110 / 110 · 100% | 1 / 1 · 100% | 102 / 102 · 100% |
| [`spl`](./spl.md#functions) | 15 / 15 · 100% | 54 / 55 · 98% | - |
| `sqlite3` | - | 0 / 4 · 0% | 0 / 12 · 0% |
| `standard` | 467 / 545 · 86% | 3 / 6 · 50% | 318 / 400 · 80% |
| [`sysvmsg`](./sysv.md#functions) | 7 / 7 · 100% | 1 / 1 · 100% | 5 / 5 · 100% |
| [`sysvsem`](./sysv.md#functions) | 4 / 4 · 100% | 1 / 1 · 100% | - |
| [`sysvshm`](./sysv.md#functions) | 7 / 7 · 100% | 1 / 1 · 100% | - |
| [`tidy`](./tidy.md#functions) | 24 / 24 · 100% | 2 / 2 · 100% | 161 / 161 · 100% |
| [`tokenizer`](./tokenizer.md#functions) | 2 / 2 · 100% | 1 / 1 · 100% | 154 / 154 · 100% |
| `uri` | - | 9 / 9 · 100% | - |
| [`xml`](./xml.md#functions) | 22 / 22 · 100% | 1 / 1 · 100% | 28 / 28 · 100% |
| `xmlreader` | - | 0 / 1 · 0% | - |
| [`xmlwriter`](./xml.md#functions) | 42 / 42 · 100% | 1 / 1 · 100% | - |
| `xsl` | - | 0 / 1 · 0% | 0 / 14 · 0% |
| [`zend opcache`](./opcache.md#functions) | 8 / 8 · 100% | - | - |
| `zip` | 10 / 10 · 100% | 1 / 1 · 100% | - |
| `zlib` | 4 / 30 · 13% | 0 / 2 · 0% | 0 / 27 · 0% |

The counts above are what a compiled program has. Exported backend support differs in these modules (compiled / eval()):

- `core` constants: 89 / 86
- `exif` functions: 4 / 0
- `exif` constants: 1 / 0
- `gd` functions: 83 / 0
- `gd` constants: 67 / 0
- `gmp` constants: 9 / 0
- `intl` functions: 187 / 0
- `mysqli` functions: 106 / 0
- `mysqli` constants: 110 / 0
- `pdo` functions: 1 / 0
- `random` functions: 9 / 3
- `session` functions: 23 / 0
- `sodium` constants: 102 / 0
- `standard` functions: 467 / 415
- `standard` constants: 318 / 288
- `zip` functions: 10 / 0

Of those functions, 233 from `exif`, `gd`, `mysqli`, `pdo`, `random`, `session`, `zip` are implemented by PHP preludes and have no shared `eval_builtin!` binding. This count is separate from OPcache's dedicated interpreter handlers and native prelude dispatch, which are counted as supported inside `eval()`. See **eval() coverage of the prelude-implemented modules** under [Known limitations](#known-limitations) for what is tracked.

The remaining 2 baseline extensions expose no functions, classes, or constants of their own, so they have no row above: `lexbor`, `mysqlnd`.

In addition, elephc implements 3 PHP language constructs that PHP does not count as functions: `empty()`, `isset()`, `unset()`.

elephc also defines 1 constant(s) at runtime that PHP registers only in specific states and never lists statically: `SID`.

elephc also implements 98 symbol(s) that PHP added AFTER this baseline release, so they cannot be counted against it: `CURLINFO_SIZE_DELIVERED` (PHP 8.6), `CURLOPT_SEEKFUNCTION` (PHP 8.6), `CURL_READFUNC_ABORT` (PHP 8.6), `CURL_SEEKFUNC_CANTSEEK` (PHP 8.6), `CURL_SEEKFUNC_FAIL` (PHP 8.6), `CURL_SEEKFUNC_OK` (PHP 8.6), `MYSQLI_OPT_COMPRESS` (PHP 8.6), `Openssl\OpensslException` (PHP 8.6), `Openssl\Psk` (PHP 8.6), `Openssl\Session` (PHP 8.6), `PGSQL_CONNECTION_SSL_STARTUP` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_BYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_KEYBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_NDX_INPUTBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_NDX_KEYBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_NDX_OUTPUTBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_NDX_TWEAKBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_ND_INPUTBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_ND_KEYBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_ND_OUTPUTBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_ND_TWEAKBYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_PFX_BYTES` (PHP 8.6), `SODIUM_CRYPTO_IPCRYPT_PFX_KEYBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_CIPHERTEXTBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_KEYPAIRBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_MLKEM768_CIPHERTEXTBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_MLKEM768_KEYPAIRBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_MLKEM768_PUBLICKEYBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_MLKEM768_SECRETKEYBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_MLKEM768_SEEDBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_MLKEM768_SHAREDSECRETBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_PUBLICKEYBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_SECRETKEYBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_SEEDBYTES` (PHP 8.6), `SODIUM_CRYPTO_KEM_SHAREDSECRETBYTES` (PHP 8.6), `SODIUM_CRYPTO_XOF_SHAKE128_BLOCKBYTES` (PHP 8.6), `SODIUM_CRYPTO_XOF_SHAKE128_STATEBYTES` (PHP 8.6), `SODIUM_CRYPTO_XOF_SHAKE256_BLOCKBYTES` (PHP 8.6), `SODIUM_CRYPTO_XOF_SHAKE256_STATEBYTES` (PHP 8.6), `SODIUM_CRYPTO_XOF_TURBOSHAKE128_BLOCKBYTES` (PHP 8.6), `SODIUM_CRYPTO_XOF_TURBOSHAKE128_STATEBYTES` (PHP 8.6), `SODIUM_CRYPTO_XOF_TURBOSHAKE256_BLOCKBYTES` (PHP 8.6), `SODIUM_CRYPTO_XOF_TURBOSHAKE256_STATEBYTES` (PHP 8.6), `STREAM_CRYPTO_STATUS_NONE` (PHP 8.6), `STREAM_CRYPTO_STATUS_WANT_READ` (PHP 8.6), `STREAM_CRYPTO_STATUS_WANT_WRITE` (PHP 8.6), `SortDirection` (PHP 8.6), `Time\Duration` (PHP 8.6), `Time\TimeException` (PHP 8.6), `clamp()` (PHP 8.6), `gmp_powm_sec()` (PHP 8.6), `gmp_prevprime()` (PHP 8.6), `grapheme_strrev()` (PHP 8.6), `mysqli_quote_string()` (PHP 8.6), `sodium_bin2ip()` (PHP 8.6), `sodium_crypto_ipcrypt_decrypt()` (PHP 8.6), `sodium_crypto_ipcrypt_encrypt()` (PHP 8.6), `sodium_crypto_ipcrypt_keygen()` (PHP 8.6), `sodium_crypto_ipcrypt_nd_decrypt()` (PHP 8.6), `sodium_crypto_ipcrypt_nd_encrypt()` (PHP 8.6), `sodium_crypto_ipcrypt_nd_keygen()` (PHP 8.6), `sodium_crypto_ipcrypt_ndx_decrypt()` (PHP 8.6), `sodium_crypto_ipcrypt_ndx_encrypt()` (PHP 8.6), `sodium_crypto_ipcrypt_ndx_keygen()` (PHP 8.6), `sodium_crypto_ipcrypt_pfx_decrypt()` (PHP 8.6), `sodium_crypto_ipcrypt_pfx_encrypt()` (PHP 8.6), `sodium_crypto_ipcrypt_pfx_keygen()` (PHP 8.6), `sodium_crypto_kem_dec()` (PHP 8.6), `sodium_crypto_kem_enc()` (PHP 8.6), `sodium_crypto_kem_keypair()` (PHP 8.6), `sodium_crypto_kem_mlkem768_dec()` (PHP 8.6), `sodium_crypto_kem_mlkem768_enc()` (PHP 8.6), `sodium_crypto_kem_mlkem768_keypair()` (PHP 8.6), `sodium_crypto_kem_mlkem768_publickey()` (PHP 8.6), `sodium_crypto_kem_mlkem768_secretkey()` (PHP 8.6), `sodium_crypto_kem_mlkem768_seed_keypair()` (PHP 8.6), `sodium_crypto_kem_publickey()` (PHP 8.6), `sodium_crypto_kem_secretkey()` (PHP 8.6), `sodium_crypto_kem_seed_keypair()` (PHP 8.6), `sodium_crypto_xof_shake128()` (PHP 8.6), `sodium_crypto_xof_shake128_init()` (PHP 8.6), `sodium_crypto_xof_shake128_squeeze()` (PHP 8.6), `sodium_crypto_xof_shake128_update()` (PHP 8.6), `sodium_crypto_xof_shake256()` (PHP 8.6), `sodium_crypto_xof_shake256_init()` (PHP 8.6), `sodium_crypto_xof_shake256_squeeze()` (PHP 8.6), `sodium_crypto_xof_shake256_update()` (PHP 8.6), `sodium_crypto_xof_turboshake128()` (PHP 8.6), `sodium_crypto_xof_turboshake128_init()` (PHP 8.6), `sodium_crypto_xof_turboshake128_squeeze()` (PHP 8.6), `sodium_crypto_xof_turboshake128_update()` (PHP 8.6), `sodium_crypto_xof_turboshake256()` (PHP 8.6), `sodium_crypto_xof_turboshake256_init()` (PHP 8.6), `sodium_crypto_xof_turboshake256_squeeze()` (PHP 8.6), `sodium_crypto_xof_turboshake256_update()` (PHP 8.6), `sodium_ip2bin()` (PHP 8.6), `stream_socket_get_crypto_status()` (PHP 8.6), `url_percent_encode()` (PHP 8.6).

The baseline PHP build does not expose these platform-dependent symbols, so they are excluded from its coverage percentages: `pcntl_getcpu()` (PHP build guard HAVE_SCHED_GETCPU), `pcntl_getqos_class()` (target-specific), `pcntl_setns()` (PHP build guard HAVE_PIDFD_OPEN), `pcntl_setqos_class()` (target-specific).

elephc also provides 91 symbols from PECL extensions php-src does not bundle, which the baseline cannot measure: `cairo` (48 functions, 26 classes), `gmagick` (6 classes), `imagick` (10 classes), `pdo_ibm` (1 classes).

## Language constructs

| Feature | Status | Notes |
|---|---|---|
| [Classes & objects](./classes.md) ([PHP](https://www.php.net/manual/en/language.oop5.php)) | ✅ Supported |  |
| [Inheritance, interfaces, abstract classes](./classes.md) ([PHP](https://www.php.net/manual/en/language.oop5.inheritance.php)) | ✅ Supported |  |
| [Traits](./classes.md) ([PHP](https://www.php.net/manual/en/language.oop5.traits.php)) | ✅ Supported |  |
| [Enums](./classes.md) ([PHP](https://www.php.net/manual/en/language.enumerations.php)) | ✅ Supported |  |
| [Anonymous classes](./classes.md) ([PHP](https://www.php.net/manual/en/language.oop5.anonymous.php)) | ✅ Supported |  |
| [Constructor property promotion](./classes.md) ([PHP](https://www.php.net/manual/en/language.oop5.decon.php)) | ✅ Supported |  |
| [Property hooks](./classes.md) ([PHP](https://www.php.net/manual/en/language.oop5.property-hooks.php)) | ✅ Supported |  |
| [Attributes](./classes.md) ([PHP](https://www.php.net/manual/en/language.attributes.php)) | ✅ Supported |  |
| [Magic methods](./classes.md) ([PHP](https://www.php.net/manual/en/language.oop5.magic.php)) | ✅ Supported | See the classes page for the supported set |
| [Static properties, methods, late static binding](./classes.md) ([PHP](https://www.php.net/manual/en/language.oop5.static.php)) | ✅ Supported |  |
| [Union & intersection types](./types.md) ([PHP](https://www.php.net/manual/en/language.types.type-system.php)) | ✅ Supported |  |
| [Closures & arrow functions](./functions.md) ([PHP](https://www.php.net/manual/en/functions.anonymous.php)) | ✅ Supported |  |
| [First-class callable syntax](./functions.md) ([PHP](https://www.php.net/manual/en/functions.first_class_callable_syntax.php)) | ✅ Supported |  |
| [Generators](./generators.md) ([PHP](https://www.php.net/manual/en/language.generators.php)) | ✅ Supported | Lowered onto stackful coroutines |
| [Fibers](./fibers.md) ([PHP](https://www.php.net/manual/en/language.fibers.php)) | ✅ Supported |  |
| [Exceptions (try / catch / finally)](./control-structures.md) ([PHP](https://www.php.net/manual/en/language.exceptions.php)) | ✅ Supported |  |
| [match expressions](./control-structures.md) ([PHP](https://www.php.net/manual/en/control-structures.match.php)) | ✅ Supported |  |
| References (&) ([PHP](https://www.php.net/manual/en/language.references.php)) | ✅ Supported |  |
| [Namespaces](./namespaces.md) ([PHP](https://www.php.net/manual/en/language.namespaces.php)) | ✅ Supported |  |
| include / require ([PHP](https://www.php.net/manual/en/function.include.php)) | ✅ Supported | Static, compile-time resolved paths |
| [eval()](./eval.md) ([PHP](https://www.php.net/manual/en/function.eval.php)) | 🟡 Partial | Compiles eligible literal fragments to native code and runs other supported fragments in the embedded Magician interpreter |

## Extensions

| Feature | Status | Notes |
|---|---|---|
| [PDO](./pdo.md) ([PHP](https://www.php.net/manual/en/book.pdo.php)) | ✅ Supported | Driver matrix documented on the PDO page |
| [mysqli](./mysqli.md) ([PHP](https://www.php.net/manual/en/book.mysqli.php)) | 🟡 Partial | Complete selected-profile function, class, method and constant surface over the elephc-pdo bridge; behavioral divergences remain documented on the mysqli page |
| [Sessions](./sessions.md) ([PHP](https://www.php.net/manual/en/book.session.php)) | ✅ Supported | In --web binaries |
| [Streams](./streams.md) ([PHP](https://www.php.net/manual/en/book.stream.php)) | 🟡 Partial |  |
| [SPL](./spl.md) ([PHP](https://www.php.net/manual/en/book.spl.php)) | 🟡 Partial |  |
| [Reflection](./classes.md) ([PHP](https://www.php.net/manual/en/book.reflection.php)) | 🟡 Partial |  |
| [DateTime](./datetime.md) ([PHP](https://www.php.net/manual/en/book.datetime.php)) | 🟡 Partial |  |
| [Calendar](./calendar.md) ([PHP](https://www.php.net/manual/en/book.calendar.php)) | ✅ Supported |  |
| [iconv](./iconv.md) ([PHP](https://www.php.net/manual/en/book.iconv.php)) | ✅ Supported |  |
| [GD / image](./image.md) ([PHP](https://www.php.net/manual/en/book.image.php)) | 🟡 Partial | Enabled with --with-image |
| [PCNTL](./pcntl.md) ([PHP](https://www.php.net/manual/en/book.pcntl.php)) | ✅ Supported | Target-aware Unix process control; auto-linked or forced with --with-pcntl |
| [XML](./xml.md) ([PHP](https://www.php.net/manual/en/book.xml.php)) | ✅ Supported | ext/xml SAX parser (22 functions, XMLParser, 28 constants) and ext/xmlwriter (42 functions, XMLWriter) on a pinned static libxml2 2.15.3 from the native catalog (elephc native add libxml2); auto-linked or forced with --with-xml, identical inside eval(); the SURFACE INVENTORY is complete — every function, class and constant exists — which is not behavioural parity: see Differences from PHP in docs/php/xml.md, and Runtime limits there for the per-handler-invocation heap cost |
| [SimpleXML](./xml.md) ([PHP](https://www.php.net/manual/en/book.simplexml.php)) | ✅ Supported | Three functions and two classes on the managed libxml2 bridge; supports element and attribute selections, mutation, namespace queries, XPath, and recursive iteration. Auto-linked or forced with --with-xml. |
| [Tidy](./tidy.md) ([PHP](https://www.php.net/manual/en/book.tidy.php)) | ✅ Supported | ext/tidy (24 functions, tidy/tidyNode, 161 TIDY_* constants) on a pinned static libtidy 5.8.0 from the native catalog (elephc native add libtidy); auto-linked or forced with --with-tidy; the full php-src ext/tidy case corpus is migrated into Rust codegen tests |
| [FTP](./ftp.md) ([PHP](https://www.php.net/manual/en/book.ftp.php)) | ✅ Supported | ext/ftp (36 functions, FTP\Connection, 11 FTP_* constants) through a pure-Rust FTP and explicit-FTPS client with no native package: blocking and non-blocking transfers through PHP streams, passive and active mode, IPv6, TLS session reuse on data connections; auto-linked or forced with --with-ftp; the full php-src ext/ftp case corpus is migrated into Rust codegen tests |
| [Readline](./readline.md) ([PHP](https://www.php.net/manual/en/book.readline.php)) | ✅ Supported | ext/readline as a GNU Readline build exposes it (13 functions, READLINE_LIB) through a pure-Rust line editor with no native package: emacs key bindings, history and history files, completion callbacks, the callback interface and readline_info(); terminal sessions are checked screen by screen against PHP 8.5 with GNU Readline 8.3; redirected input is read without echo; auto-linked or forced with --with-readline |
| [cURL](./curl.md) ([PHP](https://www.php.net/manual/en/book.curl.php)) | ✅ Supported | All 35 functions, 6 classes and 689 constants on a pinned static libcurl 8.21.0; declare the managed curl package (elephc native add curl). 261 of 271 CURLOPT_* implemented; uncarryable options warn and return false, while the accepted-but-uninvoked SSH host-key callback is documented. eval() covers the easy, multi and share interfaces. |
| OpenSSL ([PHP](https://www.php.net/manual/en/book.openssl.php)) | 🟡 Partial | Encrypt/decrypt subset |
| [OPcache](./opcache.md) ([PHP](https://www.php.net/manual/en/book.opcache.php)) | 🟡 Partial | Compiled-script manifest plus a runtime parsed-script cache for dynamic include/require through eval(), with optional persistent file caching; ordinary code remains AOT-compiled and there is no tracing JIT |
| [File information](./fileinfo.md) ([PHP](https://www.php.net/manual/en/book.fileinfo.php)) | ✅ Supported | Six functions, finfo and eleven constants, backed by pinned static libmagic 5.46 with an embedded database; native and eval use the same declarations. Declare the libmagic native package; --with-fileinfo enables opaque dynamic use. |
| [Zip](./zip.md) ([PHP](https://www.php.net/manual/en/book.zip.php)) | ✅ Supported | ZipArchive and the deprecated procedural zip_* API on libzip 1.11.4, built from the managed `libzip` catalog package (with bzip2, XZ/LZMA, zlib, and OpenSSL): stored/deflate/bzip2/LZMA/XZ reads, PPMd entry metadata, AES and ZipCrypto reads/writes, ZIP64, comments, mtimes, external attributes, glob/pattern adds, extraction, and callbacks. The project declares the package with `elephc native add libzip`; there is no system `-lzip` fallback. --with-zip forces the surface for opaque eval. The zip:// wrapper, PHP-shaped stream metadata, CRC-on-read, stream-context passwords, archive-close invalidation, AES and ZipCrypto writes are implemented. The module coverage table counts the ten procedural zip_* functions as shared `PreludeProvided` contracts (10/10 compiled) and ZipArchive as a prelude class (1/1 compiled); with the prelude injected (`--with-zip` or static zip use), both surfaces are also callable from `eval()`. All php-src ext/zip fixtures are ported; bug51353 is generated as an ignored test because upstream skips its 100,000-entry stress run. |

## Beyond PHP

elephc-specific builtins with no PHP equivalent (not counted in coverage above):

| Builtin | Area | Description |
|---|---|---|
| `buffer_free()` | Buffer | Frees a buffer<T> and nulls the local variable that held it. |
| `buffer_len()` | Buffer | Returns the logical element count of a buffer<T>. |
| `buffer_ptr()` | Buffer | Returns the payload address of a buffer<T>, valid until the buffer is freed. |
| `class_attribute_args()` | Class | Returns the constructor arguments of a named attribute applied to a class. |
| `class_attribute_names()` | Class | Returns the list of attribute names applied to a class. |
| `class_get_attributes()` | Class | Returns an array of ReflectionAttribute objects for all attributes of a class. |
| `read_exif_data()` | Image | Alias of exif_read_data(). |
| `log2()` | Math | Returns the base-2 logarithm of a number. *(No PHP equivalent (PHP has log(), log10(), log1p()))* |
| `memory_get_allocations()` | Misc | Returns the cumulative number of successful native heap allocations, including reused blocks. Direct native reads do not allocate; eval boxes the sampled count. |
| `memory_get_frees()` | Misc | Returns the cumulative number of native heap blocks released. Direct native reads do not allocate; eval boxes the sampled count. |
| `pcntl_daemon()` | Misc | Detaches the surviving child into a background daemon process. |
| `buffer_new()` | Pointer | Allocates a raw byte buffer. |
| `ptr()` | Pointer | Returns a raw pointer to the given variable. |
| `ptr_get()` | Pointer | Reads one machine word through a raw pointer and returns it as an integer. |
| `ptr_is_null()` | Pointer | Returns true if the pointer is null. |
| `ptr_null()` | Pointer | Returns a null raw pointer. |
| `ptr_offset()` | Pointer | Returns a new pointer offset from the given pointer by the given byte count. |
| `ptr_read16()` | Pointer | Reads one unsigned 16-bit word through a raw pointer and returns it as an integer. |
| `ptr_read32()` | Pointer | Reads one unsigned 32-bit word through a raw pointer and returns it as an integer. |
| `ptr_read8()` | Pointer | Reads one unsigned byte through a raw pointer and returns it as an integer. |
| `ptr_read_f32()` | Pointer | Reads one IEEE 754 single-precision value through a raw pointer and returns it as a float. |
| `ptr_read_f64()` | Pointer | Reads one IEEE 754 double-precision value through a raw pointer and returns it as a float. |
| `ptr_read_string()` | Pointer | Copies raw bytes from a pointer into a PHP string of the given length. |
| `ptr_set()` | Pointer | Writes one machine word through a raw pointer. |
| `ptr_sizeof()` | Pointer | Returns the byte size of the named pointer target type. |
| `ptr_write16()` | Pointer | Writes one 16-bit word through a raw pointer. |
| `ptr_write32()` | Pointer | Writes one 32-bit word through a raw pointer. |
| `ptr_write8()` | Pointer | Writes one byte through a raw pointer. |
| `ptr_write_f32()` | Pointer | Writes one IEEE 754 single-precision value through a raw pointer, rounding the float to 32 bits. |
| `ptr_write_f64()` | Pointer | Writes one IEEE 754 double-precision value through a raw pointer. |
| `ptr_write_string()` | Pointer | Copies PHP string bytes into raw memory at the given pointer. |
| `zval_free()` | Pointer | Frees a PHP zval pointer allocated by `zval_pack`. |
| `zval_pack()` | Pointer | Packs an elephc runtime value into a heap-allocated PHP zval pointer. |
| `zval_type()` | Pointer | Returns the PHP zval type byte for a zval pointer. |
| `zval_unpack()` | Pointer | Unpacks a PHP zval pointer into an owned elephc Mixed value. |
| `is_real()` | Type | Alias of is_float(). *(Removed in PHP 8.0; kept as a compatibility alias of is_float())* |

Classes: `DateUnknownException` (`date`), `Elephc\Testing\AssertionFailedError`, `Elephc\Testing\IncompleteTestError`, `Elephc\Testing\Runner`, `Elephc\Testing\SkippedTestError`, `Elephc\Testing\TestCase`, `Elephc\Web\Request`, `Elephc\Web\Worker`, `Elephc\Web\WorkerApplication`, `ImageException` (`gd`), `PHPUnit\Framework\TestCase`.

Constants: `ARRAY_FILTER_USE_VALUE` (`standard`), `MYSQLI_TYPE_VARCHAR` (`mysqli`).

## Known limitations

**eval() coverage of the prelude-implemented modules.** Generated eval() counts track explicit interpreter bindings and supported contract routes; a zero for a prelude module does not by itself mean its linked declarations are unavailable at runtime. In particular, eval() can call the PDO and mysqli surface linked into the compiled program. Use --with-pdo or --with-mysqli when only opaque eval source names that surface. OPcache also has native prelude and dedicated interpreter routes. Consult each module page for its runtime availability, required capabilities and remaining limitations.

**Native compilation and runtime evaluation.** Ordinary PHP source and eligible literal eval() fragments compile ahead of time. Magician handles runtime evaluation within the documented eval() subset.

**Coverage measured against a pinned baseline.** Builtin percentages are computed against the vendored PHP CLI snapshot (version and extension set recorded in the page header). PHP modules outside that snapshot are not counted.

**Five native compile targets.** Standalone binaries target macOS ARM64, Linux ARM64, and Linux x86_64; macOS also cross-compiles libraries for iOS ARM64 devices and the iOS ARM64 Simulator. PHP itself runs on many more platforms.

**A Mixed-sourced object usually needs explicit narrowing before a typed object parameter.** An object pulled out of an array, an array property, or other `mixed`-typed storage is rejected at a class-typed by-value parameter until an `instanceof` guard narrows it; PHP would defer that check to runtime. Once narrowed, elephc unboxes the object and passes it correctly. A variable passed by reference is the exception: when it already uses a shared boxed cell, elephc emits a runtime class guard and preserves the cell so callee writes remain visible to aliases. The curl multi wrappers accept `mixed` plus a runtime guard because `curl_multi_info_read()` returns its handle inside an array and canonical callers do not add a separate narrowing guard. Pinned by `test_mixed_sourced_object_through_typed_param_is_unboxed` and the object-reference entry-guard regressions.
