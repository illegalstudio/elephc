#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

# A throwaway key directory outside the checkout: the example never writes to
# ~/.config/elephc and never needs --allow-in-project.
key_dir="$(mktemp -d)"
trap 'rm -rf "$key_dir"' EXIT
export ELEPHC_KEY_DIR="$key_dir"

elephc attest keygen
# This example ships its own elephc.toml and .php-version. --source-root . keeps
# the record rooted here even inside a larger checkout with a parent
# composer.json, and the local .php-version keeps PHP-profile discovery from
# picking up an ancestor pin.
elephc build main.php --emit-record --source-root .
ELEPHC_SIGNING_KEY="$key_dir/release.key" elephc attest sign main
ELEPHC_TRUST="$key_dir/release.pub" elephc attest verify main --sources .

# The example key is disposable; never reuse it for a real release.
