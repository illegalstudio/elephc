# PostgreSQL compatibility tests

The baseline is the 102 upstream cases under `ext/pgsql/tests` in PHP 8.5.10. The inventory records each filename, upstream Git blob SHA and its disposition. The runner checks the 64 ordinary functional fixtures byte-for-byte; their exact text is embedded in `upstream_cases.json`, so no `.phpt` file is committed. The remaining entries identify separately tracked security or numbered regression cases. They contain no test bodies in this checkout. [Upstream directory](https://github.com/php/php-src/tree/php-8.5.10/ext/pgsql/tests) · [Inventory](inventory.tsv)

## Running the tests

The runner starts its own PostgreSQL 16 Docker container on a random local port and removes the container and volume on exit. It requires Docker and a local compiler binary or a PHP CLI with ext/pgsql loaded. The compiler uses the committed native lock from the example. Each fixture runs in a fresh process. The upstream suite uses its original order, skip predicates, expectations and cleanup sections. For Elephc it removes a terminal PHP closing tag, which emits no bytes in these sections. Elephc also supplies a numeric comparator for the suite's PostgreSQL version thresholds because its PHP standard library lacks `version_compare()`. The helper handles the comparisons used by the pinned PostgreSQL 16 server and libpq 18.7 client. Two asynchronous cases use a test-local assertion for the connection status. A false condition fails the test.

```sh
python3 -B scripts/ci/test_pgsql.py --check-inventory
python3 -B scripts/ci/test_pgsql.py --elephc target/debug/elephc
python3 -B scripts/ci/test_pgsql.py --elephc target/debug/elephc --upstream
python3 -B scripts/ci/test_pgsql.py --php "$(command -v php)" --upstream --case 03sync_query.phpt
```

The project fixtures compare exact results for synchronous parameters and SQL NULL, fetching a buffered result after closing its connection, asynchronous diagnostics, persistent connection limits, relational helpers, COPY and large objects. The handle fixtures check construction, cloning, dynamic properties and serialization of each internal PostgreSQL class. The reflection snapshot records all 123 functions, 76 constants and three handle classes against PHP 8.5.10. The eval case reads its entire PHP program from the environment at runtime. The monitoring fixture checks the saved SQL fingerprint, caller, operation count and measured database wait. In CI these fixtures also run over a certificate-verified TLS connection.

The package smoke test executes a libpq bytea decode on Linux and macOS. For iOS device and Simulator it links a dynamic library, then checks that the exported probe and the linked libpq implementation are present. [Native package smoke test](../../../scripts/ci/test_pgsql_link.sh)

The `connection_state` fixture compares cursor, default connection, persistent checkout and metadata behavior with PHP 8.5.10. The Elephc-only `invalid_operations` cases verify that a synchronous query cannot interrupt COPY and a closed large object handle cannot be reused. These checks run both compiled and through dynamic eval.

The upstream fixtures and their `inc/` helpers and `php.gif` are distributed under the upstream license. The four pre-9.0 server/client behavior tests have version-dependent skip conditions. The test for `pg_service` checks whether the client provides that feature. A skip with an unexpected reason fails the runner. [PHP license](LICENSE)
