#!/usr/bin/env bash
#
# Verifies the bridge bundle released beside one compiler tarball, through the released
# compiler itself:
#
#   1. index the bundle and serve it from a file:// mirror, as the release index would;
#   2. `elephc bridges fetch` it into an empty cache, which checks the index, the bundle's
#      SHA-256, every file against the manifest, and the compiler build it was packed by;
#   3. compare every archive of the tarball with the installed bundle's copy, byte for byte,
#      and check that every archive `--print-capabilities` names is in the bundle;
#   4. link a probe with the compiler alone in an empty directory, so the only place it can
#      find a bridge is the bundle cache.
#
# The tarball probe (scripts/verify-release-artifact.sh) already link-tests every archive;
# this script proves the bundle carries the same bytes and that the fetch path accepts it.
#
# Usage: scripts/verify-bridge-bundle.sh <compiler-tarball> <directory-with-bundle>
set -euo pipefail

if [ $# -ne 2 ]; then
    echo "usage: $0 <compiler-tarball> <directory-with-bundle>" >&2
    exit 2
fi

TARBALL="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
BUNDLE_DIR="$(cd "$2" && pwd)"

WORKDIR="$(mktemp -d)"
trap 'rm -rf "$WORKDIR"' EXIT
cd "$WORKDIR"

# An inherited override would point the compiler at archives that are not the bundle's.
while IFS='=' read -r name _; do
    case "$name" in
        ELEPHC_*_LIB_DIR|ELEPHC_BRIDGE_*) unset "$name" ;;
    esac
done < <(env)

mkdir -p extract bin mirror cache
tar xzf "$TARBALL" -C extract
mv extract/elephc bin/elephc
chmod +x bin/elephc
ELEPHC="$WORKDIR/bin/elephc"
VERSION="$("$ELEPHC" --version | awk '{print $2}')"

shopt -s nullglob
bundles=("$BUNDLE_DIR"/elephc-bridges-v"$VERSION"-*.tar.gz)
shopt -u nullglob
if [ "${#bundles[@]}" -ne 1 ]; then
    echo "error: expected exactly one elephc $VERSION bundle in $BUNDLE_DIR, found ${#bundles[@]}" >&2
    exit 1
fi
BUNDLE="${bundles[0]}"
echo "Verifying $(basename "$BUNDLE") with elephc $VERSION"

cp "$BUNDLE" mirror/
"$ELEPHC" bridges index --out mirror "mirror/$(basename "$BUNDLE")" >/dev/null

export ELEPHC_BRIDGE_CACHE="$WORKDIR/cache"
export ELEPHC_BRIDGE_BUNDLE_URL="file://$WORKDIR/mirror"
LIB="$("$ELEPHC" bridges fetch)"
echo "  ok    fetched into $LIB"

FAILURES=0
for archive in extract/*.a; do
    base="$(basename "$archive")"
    if [ ! -f "$LIB/$base" ]; then
        echo "  FAIL  $base is in the tarball but not in the bundle"
        FAILURES=$((FAILURES + 1))
    elif ! cmp -s "$archive" "$LIB/$base"; then
        echo "  FAIL  $base differs between the tarball and the bundle"
        FAILURES=$((FAILURES + 1))
    fi
done

while IFS=$'\t' read -r kind name fields; do
    for field in $fields; do
        case "$field" in
            native:*) ;;
            *.a)
                if [ ! -f "$LIB/$field" ]; then
                    echo "  FAIL  $kind $name needs $field, which the bundle lacks"
                    FAILURES=$((FAILURES + 1))
                fi
                ;;
        esac
    done
done < <("$ELEPHC" --print-capabilities)

# The compiler sits alone in bin/, outside any checkout: the bundle cache is the only place
# it can find the crypto bridge.
printf '<?php echo hash("crc32b", "elephc");' > probe.php
if "$ELEPHC" build --with-crypto probe.php >compile.log 2>&1 && [ -x probe ]; then
    echo "  ok    --with-crypto linked from the bundle cache"
else
    echo "  FAIL  --with-crypto did not link from the bundle cache"
    sed 's/^/          /' compile.log
    FAILURES=$((FAILURES + 1))
fi

if [ "$FAILURES" -ne 0 ]; then
    echo "$FAILURES bundle check(s) failed for $(basename "$BUNDLE")"
    exit 1
fi
echo "Bundle $(basename "$BUNDLE") verified"
