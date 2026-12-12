---
title: "Post-quantum attestation migration"
description: "ML-DSA-87 signatures, dual SHA-256/SHA-384 digests, algorithm policy and keyring metadata are shipped; optional agility remains."
---

# Post-quantum attestation migration

Status: **ML-DSA-87 signatures, dual SHA-256/SHA-384 digests, explicit
`--require-algorithm` policy and keyring algorithm metadata shipped** in PR
#2651. Ed25519 attestation compatibility was removed. Records and statements
are v3; v1/v2 records remain verifiable with SHA-256. Focused evidence: 58/58
attestation unit tests, 4/4 build-record tests, 19/19 end-to-end tests and the
example.

Bitcoin's secp256k1 is unrelated: elephc does not use Bitcoin. It previously
used Ed25519 for detached build attestations, which Shor's algorithm would
break. The replacement uses ML-DSA-87 (FIPS 204), the NIST category-5 parameter
set aligned with the NSA CNSA 2.0 direction.

The runtime of compiled programs never depends on post-quantum crypto. Only the
`elephc` compiler and the `attest keygen`/`attest sign`/`attest verify` surfaces
use it.

## Shipped

- `elephc attest keygen` generates an ML-DSA-87 PKCS#8/SPKI pair.
- `attest sign` and `build --sign=KEY` sign the DSSE PAE with ML-DSA-87.
- DSSE payload type is `application/vnd.elephc.build-attestation.v3+json`;
  statement schema is `elephc.attestation/v3` with
  `"algorithms": ["ML-DSA-87"]` and dual SHA-256/SHA-384 digests.
- Key ids are `ML-DSA-87:SHA384:<96 lowercase hex>` over the encoded FIPS 204
  verifying key; SHA-384 is the authoritative digest, SHA-256 is retained for
  in-toto/SLSA interoperability. Retired `ML-DSA-87:SHA256:` pins are refused.
- DSSE signing and verification bind the FIPS 204 context string
  `elephc-attestation-dsse-v3` and use hedged (randomized) signing;
  `attest verify-statement` uses the empty context for external-tool interop.
- `attest verify` and `--trust` accept only ML-DSA-87 public keys; `--require-key`
  uses the same algorithm-qualified id.
- `attest verify-statement` checks a raw detached ML-DSA-87 signature.
- In-toto export uses predicate `https://elephc.dev/attestation/build/v3`,
  carries the algorithms, dual subject digests and ML-DSA key id.
- Ed25519 attestations and OpenSSL Ed25519 examples are rejected/removed.
- NIST ACVP ML-DSA-87 keyGen/sigVer known-answer vectors and an OpenSSL >= 3.5
  interop test (both key directions, raw empty-context `attest verify-statement`)
  back the FIPS 204 claim; see
  `tests/fixtures/attestation/ml_dsa_87_acvp.json`.
- No PQC dependency enters the generated-program link graph.

## Follow-ups

- **Future algorithms**: the statement already carries a sorted `algorithms`
  list, every declared algorithm must have a valid signature, and
  `--require-algorithm` is all-of, so a second primitive can be added without
  a schema bump; no second algorithm is accepted today.
- **External tooling**: document FIPS 204 statement signing; cosign/minisign/
  ssh-keygen containers remain out of scope for raw `attest verify-statement`.
- **Optional hybrid**: Ed25519 + ML-DSA later is only a defense-in-depth option,
  not a compatibility requirement. The current default is PQC-only.

## Acceptance criteria

- A generated ML-DSA-87 key can build, attest and verify a real binary.
- Tampered artifacts, records and statements fail closed.
- No Ed25519 private/public key or OpenSSL key-generation path remains in the
  attestation flow.
- No post-quantum type appears in the link graph of a generated program.
- v3 records/statements carry both SHA-256 and SHA-384; v1/v2 remain canonical.
- Focused unit/integration tests and all supported-target compile checks pass.

## References

- NSA CNSA 2.0 guidance and the advisory urging early PQC migration.
- NIST FIPS 204 (ML-DSA); SLH-DSA/FIPS 205 remains an optional alternative.
- DSSE envelopes and in-toto Statement v1 digest maps.
