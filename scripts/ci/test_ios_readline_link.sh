#!/usr/bin/env bash
# Cross-builds the readline bridge and links a real iOS host on both Apple ABIs.
set -euo pipefail

if [ "$#" -ne 4 ]; then
  echo "usage: $0 <elephc-target> <rust-target> <sdk> <clang-target>" >&2
  exit 2
fi
ELEPHC_TARGET="$1"
RUST_TARGET="$2"
APPLE_SDK="$3"
CLANG_TARGET="$4"
case "$ELEPHC_TARGET:$RUST_TARGET:$APPLE_SDK:$CLANG_TARGET" in
  ios-arm64:aarch64-apple-ios:iphoneos:arm64-apple-ios13.0) ;;
  ios-sim-arm64:aarch64-apple-ios-sim:iphonesimulator:arm64-apple-ios13.0-simulator) ;;
  *) echo "unsupported readline iOS tuple" >&2; exit 2 ;;
esac
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"
SDK_PATH="$(xcrun --sdk "$APPLE_SDK" --show-sdk-path)"
WORK_DIR="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/elephc-ios-readline-link.XXXXXX")"
trap 'rm -rf "$WORK_DIR"' EXIT

if [[ ${ELEPHC_CI_PREBUILT_COMPILER:-0} == 1 ]]; then
    test -x "$PROJECT_DIR/target/debug/elephc"
else
    (cd "$PROJECT_DIR" && cargo build --locked --bin elephc)
fi
BRIDGE_ARCHIVE="$PROJECT_DIR/target/$RUST_TARGET/debug/libelephc_readline.a"
# The program can call builtins by a run-time name, so it carries the callable wrapper of
# crypt(), which references `elephc_crypto`; the compiler's own link plan names that bridge.
CRYPTO_ARCHIVE="$PROJECT_DIR/target/$RUST_TARGET/debug/libelephc_crypto.a"
if [[ ${ELEPHC_CI_PREBUILT_IOS_BRIDGES:-0} == 1 ]]; then
    for archive in "$BRIDGE_ARCHIVE" "$CRYPTO_ARCHIVE"; do
        test -s "$archive" || {
            echo "Missing prebuilt bridge $archive; restore the iOS producer artifact" >&2
            exit 1
        }
    done
else
    (cd "$PROJECT_DIR" && cargo build --locked -p elephc-readline -p elephc-crypto --target "$RUST_TARGET")
fi
cp "$SCRIPT_DIR/fixtures/ios-readline-link/main.php" "$SCRIPT_DIR/fixtures/ios-readline-link/host.c" "$WORK_DIR/"
"$PROJECT_DIR/target/debug/elephc" build --with-readline --target "$ELEPHC_TARGET" --emit staticlib "$WORK_DIR/main.php"
nm -u "$WORK_DIR/libmain.a" > "$WORK_DIR/undefined"
grep -F elephc_readline_add_history "$WORK_DIR/undefined"
grep -F elephc_readline_begin "$WORK_DIR/undefined"
xcrun --sdk "$APPLE_SDK" clang -target "$CLANG_TARGET" -isysroot "$SDK_PATH" \
  -I "$WORK_DIR" "$WORK_DIR/host.c" "$WORK_DIR/libmain.a" \
  "$BRIDGE_ARCHIVE" \
  "$CRYPTO_ARCHIVE" \
  -o "$WORK_DIR/ios-readline-host"
test -s "$WORK_DIR/ios-readline-host"
xcrun vtool -show-build "$WORK_DIR/ios-readline-host"
