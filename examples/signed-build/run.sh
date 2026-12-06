#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

mkdir -p keys
if [[ ! -f keys/build.key || ! -f keys/build.pub ]]; then
  elephc keygen --out keys/build.key --force
fi
chmod 0600 keys/build.key

elephc build main.php --emit-record
elephc attest main --record main.build.json --key keys/build.key
elephc verify main --attestation main.attest.json --key keys/build.pub --source-root .

# The example key is disposable; never reuse it for a real release.
