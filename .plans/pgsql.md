# PostgreSQL procedural extension

The reference is php-8.5.10 ext/pgsql built against the packaged libpq 18.7 client. Its effective public surface comprises 123 functions, 76 constants and three classes. The PDO driver retains its separate connection and result semantics.

- [x] Register the managed libpq package and static bridge, including the OpenSSL dependency and target recipes.
- [x] Declare the effective procedural API in the shared catalog and provide AOT and eval bindings.
- [x] Implement synchronous and asynchronous queries, result access, sockets, COPY, large objects and relational helpers.
- [x] Compare direct libpq bridge operations and compiled adapter fixtures with a local PostgreSQL server.
- [x] Install the locked client on Linux x86_64 and link a compiled program against the managed libpq and OpenSSL archives.
- [x] Verify the public PHP round trip through the production CLI, including dynamic eval.
- [x] Qualify historical PHP profiles, connection pooling, request cleanup, reflection and monitoring.
- [x] Run applicable upstream functional PHPTs against the compiled implementation, check supported targets and regenerate documentation.

The inventory covers all 102 PHP 8.5.10 upstream cases. On PostgreSQL 16, the compiled implementation matched the PHP reference for the selected 64 functional PHPTs, with 59 passes and five skips requested by the upstream tests. All 20 project integration fixtures passed, including opaque eval, PHP 8.0 resource lifetime, persistent connection checkout, active COPY rejection and closed large object handles. Separate live checks covered TLS certificate and hostname verification, query monitoring and transaction cleanup between web requests.

All seven PHP profile probes (8.0 through 8.6) linked and ran on Linux x86_64. Five project fixtures each compiled and assembled for all five supported targets, producing 25 ELF and Mach-O objects. The Linux executable linked the managed libpq and OpenSSL archives statically. Final Apple SDK links run in target CI.
