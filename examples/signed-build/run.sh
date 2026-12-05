#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

mkdir -p keys
if [[ ! -f keys/build.key || ! -f keys/build.pub ]]; then
  openssl genpkey -algorithm ED25519 -out keys/build.key
  chmod 0600 keys/build.key
  openssl pkey -in keys/build.key -pubout -out keys/build.pub
fi

elephc build main.php --emit-record
elephc attest main --record main.build.json --key keys/build.key
elephc verify main --attestation main.attest.json --key keys/build.pub --source-root .

# The example key is disposable; never reuse it for a real release.
