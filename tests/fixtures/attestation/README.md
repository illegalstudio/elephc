# Attestation test keys

These Ed25519 keys are test fixtures only. They are committed on purpose so the
suite exercises PEM parsing, key ids, wrong-key rejection and PKCS#8 v1/v2
without shelling out to OpenSSL. Never use them for a real release or deploy
them anywhere.

- `ed25519-v1-a.pem` / `.pub.pem`: OpenSSL 4.1.0 `genpkey` output, PKCS#8 v1
  (RFC 5958 version 0, no public key).
- `ed25519-v1-b.pem` / `.pub.pem`: second v1 key for wrong-key tests.
- `ed25519-v2-a.pem`: the same key material in PKCS#8 v2 (RFC 8410 version 1,
  public key present); its public key is `ed25519-v1-a.pub.pem`.
- `statement.json` / `statement.sig`: a fixed in-toto-shaped statement and the
  raw 64-byte Ed25519 signature produced by OpenSSL with `ed25519-v1-a.pem`.
  They exercise `verify-statement` without shelling out to OpenSSL in tests.
