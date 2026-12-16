#!/usr/bin/env bash
# Check the production resolver, static client linkage, and binary decoding.
set -euo pipefail
repo="$(cd "$(dirname "$0")/../.." && pwd)"
target="${1:?usage: test_pgsql_link.sh TARGET}"
compiler="${ELEPHC_BIN:-$repo/target/debug/elephc}"
work="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/elephc-pgsql-link.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
cp "$repo/examples/pgsql/elephc.toml" "$repo/examples/pgsql/elephc.lock" "$work"
build_flags=(--target "$target")
case "$target" in
    ios-arm64|ios-sim-arm64)
        source "$repo/scripts/ci/configure_ios_native_toolchain.sh" "$target"
        cp "$repo/tests/php_src/pgsql/fixtures/client_library.php" "$work/client.php"
        build_flags+=(--with-pgsql)
        emit=cdylib
        product="$work/libclient.dylib"
        ;;
    linux-aarch64|linux-x86_64|macos-aarch64)
        cp "$repo/tests/php_src/pgsql/fixtures/client.php" "$work/client.php"
        emit=executable
        product="$work/client"
        ;;
    *) echo "Unknown target $target" >&2; exit 2 ;;
esac
"$compiler" native install --locked --target "$target" --manifest-path "$work/elephc.toml"
"$compiler" build --emit "$emit" "${build_flags[@]}" "$work/client.php"
test -s "$product"
if [[ "$target" == linux-* ]]; then
    readelf -d "$product" > "$work/dependencies"
else
    otool -L "$product" > "$work/dependencies"
fi
if grep -E 'lib(pq|ssl|crypto)[.][0-9a-z.]+' "$work/dependencies"; then
    echo "Expected static managed libpq and OpenSSL in $product" >&2
    exit 1
fi
if [[ "$emit" == executable ]]; then
    result="$("$product")"
    [[ "$result" == '18.7 1' ]] || { echo "Unexpected client result: $result" >&2; exit 1; }
    cp "$repo/tests/php_src/pgsql/fixtures/profiles.php" "$work"
    while read -r minor expected; do
        "$compiler" build --target "$target" --php-version "$minor" --with-pgsql "$work/profiles.php"
        actual="$("$work/profiles")"
        [[ "$actual" == "$expected" ]] || { echo "PHP $minor: expected $expected, got $actual" >&2; exit 1; }
    done <<'PROFILES'
8.0 114 69 resource - - - - untyped 3 3 array
8.1 114 69 class - - - - PgSql\Connection|false 3 3 array
8.2 114 69 class - - - - PgSql\Connection|false 3 3 array
8.3 115 74 class context0 - - - PgSql\Connection|false 4 3 array
8.4 122 76 class context3 chunks - - PgSql\Connection|false 4 2 array
8.5 123 76 class context3 chunks close-stmt - PgSql\Connection|false 4 2 Traversable|array
8.6 123 77 class context3 chunks close-stmt ssl7 PgSql\Connection|false 4 2 Traversable|array
PROFILES
else
    nm -gU "$product" > "$work/symbols"
    grep -Eq '[[:space:]]T[[:space:]]+_pgsql_client_probe$' "$work/symbols"
    nm -U "$product" > "$work/definitions"
    grep -Eq '[[:space:]][Tt][[:space:]]+_PQlibVersion$' "$work/definitions"
    xcrun vtool -show-build "$product"
fi
