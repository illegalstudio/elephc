#!/usr/bin/env bash
# Link a disposable native test executable with the real generated runtime.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
here="$PWD/scripts/ci/memoir-audit/semantic/native"
compiler=${1:-"$PWD/target/debug/elephc"}
mkdir -p target
dir=$(mktemp -d "$PWD/target/memoir-native.XXXXXXXX")
trap 'rm -rf -- "$dir"' EXIT
export ELEPHC_RUNTIME_CACHE_DIR="$dir/cache"
cp "$here/cow.php" "$dir"
opts=(build "$dir/cow.php" --heap-size 8388608 --heap-debug)
"$compiler" "${opts[@]}" -o "$dir/original"
"$compiler" "${opts[@]}" --emit asm
cd "$dir"
case "$(uname -s)-$(uname -m)" in
Linux-x86_64)
    objcopy --weaken-symbol=__rt_heap_alloc --weaken-symbol=__rt_heap_free \
        --add-symbol original_alloc=.text.__rt_heap_alloc:0,global \
        --add-symbol original_free=.text.__rt_heap_free:0,global cache/*.o wrapped.o
    gcc -no-pie -static -Wl,--gc-sections cow.s "$here/guard.c" "$here/hooks.S" wrapped.o -lm -o guarded
    # Static glibc startup uses undefined padding. Keep all invalid-address diagnostics enabled.
    memcheck=(valgrind --quiet --tool=memcheck --undef-value-errors=no --error-exitcode=77)
    ;;
Linux-aarch64)
    gcc -static -Wl,--gc-sections cow.s "$here/guard.c" cache/*.o -lm -o guarded
    memcheck=(valgrind --quiet --tool=memcheck --undef-value-errors=no --error-exitcode=77)
    ;;
Darwin-arm64)
    clang -fsanitize=address -Wl,-dead_strip cow.s "$here/guard.c" cache/*.o -o guarded
    export ASAN_OPTIONS=allow_user_poisoning=1:abort_on_error=0:exitcode=77
    memcheck=()
    ;;
*) echo "Unsupported native host" >&2; exit 1 ;;
esac
for binary in original guarded; do
    "${memcheck[@]}" "./$binary" >output 2>log || { cat log >&2; exit 1; }
    cat log
    [[ $(cat output) == 15 ]]
    grep -q 'HEAP DEBUG: leak summary: clean' log
done
if [[ $(uname -m) != x86_64 ]]; then
    export MEMOIR_ARM_PROBE=1
    "${memcheck[@]}" ./guarded 2>log || { cat log >&2; exit 1; }
    grep -q 'attempts=3 quarantined=3' log
fi
grep -Eq 'quarantined=[1-9]' log
count=$(sed -n 's/^memoir-native attempts=\([0-9]*\) .*/\1/p' log | tail -1)
(( count > 0 && count <= 64 ))
# Require faults on both arena boundaries without generating a core file.
for side in L R; do
    status=0
    MEMOIR_TEST_GUARD=$side ./guarded >output 2>log || status=$?
    [[ $status == 82 ]] || { echo "guard page $side returned $status" >&2; exit 1; }
done
# Positive control for the Memcheck client annotations.
status=0
MEMOIR_TEST_STALE=1 "${memcheck[@]}" ./guarded >output 2>log || status=$?
if [[ $status != 77 ]] || ! grep -Eq 'Invalid read|AddressSanitizer: use-after-poison' log; then cat log >&2; exit 1; fi
for ((i=1;i<=count;i++)); do
    status=0
    MEMOIR_FAIL_AT=$i ./guarded >output 2>log || status=$?
    if [[ $status != 255 ]] || ! grep -qi 'exhausted' output log; then
        echo "Unexpected response at allocation $i, status $status" >&2
        cat output >&2
        cat log >&2
        exit 1
    fi
done
echo "Checked $count allocation failures"
