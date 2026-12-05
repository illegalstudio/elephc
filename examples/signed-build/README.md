# Signed build

This example emits a deterministic build record, signs the final binary with a
throwaway ML-DSA-87 key, and verifies the attestation offline.

```bash
./run.sh
```

The script creates `keys/` with `elephc keygen` (ML-DSA-87), builds `main.php`
with `--emit-record`, attests the result, and verifies it with the public key.
It does not execute the binary during verification. In a real release, keep the private key in a secret store,
run `codesign`/notarize before `attest` on macOS, and publish the public key
out-of-band.
