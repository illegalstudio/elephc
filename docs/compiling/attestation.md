---
title: "Signed build attestations"
description: "Create deterministic build records and sign final artifacts with DSSE/ML-DSA-87, then verify them offline with trusted keyrings and in-toto export."
sidebar:
  order: 12
---

`elephc` can emit a deterministic record of what a build consumed and sign the
final artifact with an ML-DSA-87 key (FIPS 204). Verification is offline and
never executes the artifact.

The signature is a **claim by the key holder**: "I built this artifact from this
record." It is not a proof that the binary is a deterministic function of the
source. Reproducible rebuilds are a separate project; `__FILE__` is baked as a
canonical absolute path, and the host assembler/linker are not recorded.

## Quick start

```bash
# Generate a key pair: build.key (0600) and build.pub.
elephc keygen

# Build with an input record. Normal builds write no record and hash no source.
elephc build app.php --emit-record

# Post-process the artifact if needed. On macOS this is the codesign/notarize
# step; attest AFTER it, never before.
codesign --force --sign - app

# Sign the final bytes.
elephc attest app --record app.build.json --key build.key

# Verify offline.
elephc verify app --attestation app.attest.json --key build.pub --source-root .
```

`app.build.json` is public and deterministic. `app.attest.json` contains the
signature and the exact record bytes needed to verify it. `attest` writes
`<binary>.attest.json` by default; `--out` selects another path. Distribute the
binary and the attestation; keep the private key out of both.

`keygen` writes the ML-DSA-87 PKCS#8/SPKI forms. Existing key files are not
overwritten without `--force`. Ed25519 attestations are not accepted in this
version.

## Build-time signing

`build --sign-key` creates the record and signs the linked artifact in one
command:

```bash
elephc build app.php --sign-key build.key
# optional: --sign-out app.attest.json
```

It implies `--emit-record` and is rejected with analysis-only output, `--emit
phpext`, and generated REPL/test entries. The key is validated before the
compile starts; it must be 0600 unless `--allow-insecure-key-permissions` is
also given (for a non-secret CI mount). The build signs **after** its own
strip. Any later `codesign`/notarization or installer rewrite invalidates the
attestation, so for a release that performs post-processing, use the normal
`build --emit-record` → post-process → `attest` flow instead. The build prints
this warning explicitly when `--sign-key` is used.

## Build record

```json
{
  "schema": "elephc.build-record/v3",
  "source_root": ".",
  "entry": "src/app.php",
  "sources": [
    {"path": "src/app.php", "sha256": "…", "sha384": "…", "size": 1234}
  ],
  "config": [
    {"path": "elephc.toml", "sha256": "…", "sha384": "…", "size": 456}
  ],
  "compiler": {
    "version": "0.27.10",
    "build_id": "5207e31894",
    "sha256": "…",
    "sha384": "…"
  },
  "target": "macos-aarch64",
  "emit": "executable",
  "php_version": "8.5",
  "options": [
    {"key": "heap_size", "value": "134217728"}
  ],
  "linked": [
    {
      "name": "pcre2",
      "kind": "native",
      "version": "10.45",
      "sha256": "…",
      "sha384": "…",
      "size": 123456
    },
    {
      "name": "elephc_crypto",
      "kind": "bridge",
      "version": null,
      "sha256": "…",
      "sha384": "…",
      "size": 789012
    }
  ],
  "runtime": {"sha256": "…", "sha384": "…", "size": 345678},
  "coverage": {
    "sources": "read-time",
    "config": "read-time",
    "digests": "sha256+sha384",
    "native_archives": "hashes",
    "user_archives": "not-covered",
    "host_toolchain": "not-covered",
    "compiler": "self-asserted",
    "runtime": "hash"
  }
}
```

- `sources` covers the entry file, every statically included file, every
  autoloaded file, and every PHP/LFC file read for the Composer classmap. SHA-256
  and SHA-384 are computed on the exact bytes read by the compiler, not on a
  later re-read.
- `config` covers the non-PHP inputs read by the build: `elephc.toml`,
  `composer.json`, `composer.lock`, `.php-version`, vendor `composer.json`
  files, and `vendor/composer/installed.json` when read.
- Every source in the internal OPcache manifest must have a read-time hash. A
  missing hash fails the record build instead of omitting the file silently.
- On the `--emit-record` path only, every input is re-read and re-hashed at
  record emission. Any divergence fails the build. Normal builds pay no hashing
  cost.
- Paths are relative to the source root. Absolute paths and `..` are rejected.
  The root is the higher of the nearest `elephc.toml` and `composer.json`
  ancestors above the entry, widened to cover ancestor config files the build
  actually read (for example a parent `.php-version` or `composer.json`);
  otherwise it is the entry directory. A normal Composer project with
  `src/app.php` therefore keeps its root files inside the record. A file
  outside the root fails with a hint to rerun with `--source-root <common root>`.
- `linked` contains the resolved native packages and bridge archives, sorted
  by kind and name. Native entries carry the catalog version and a digest of
  their ordered archives; bridge entries carry their archive digest. Bridge
  versions are identified by their archive digest rather than a separate
  version string. User `--link` archives are not enumerated; `coverage.user_archives`
  states that explicitly (`not-covered`, or `not-included` for a staticlib).
- `runtime` carries the SHA-256, SHA-384 and size of the linked runtime object.
  `compiler.sha256`/`sha384` are optional diagnostics when the running compiler
  executable can be read.
- A `staticlib` record covers the input sources and runtime only. Native and
  bridge archives are supplied by the final consumer and are not inside the
  archive, so `linked` is empty and `coverage.native_archives` says
  `not-included`.
- `--emit-record` is not supported with `--emit phpext` yet; the command is
  rejected before linking so it cannot silently omit a record.
- `coverage` states what is covered and what is not. It must not be omitted.
  A direct API build that needed to backfill an unread `elephc.toml` records
  `config: "read-time+backfill"`; normal CLI builds record `read-time`.
  `v1` and `v2` records remain accepted by `attest` and `verify`; new records
  are `v3` with dual SHA-256/SHA-384 digests.
- There is no artifact hash and no timestamp in the record, so it remains valid
  across `strip`, `codesign`, and recompilation.

The record bytes are compact canonical JSON produced by the typed struct, with
a fixed field order and no trailing newline. `attest` parses the file,
re-serializes it, and refuses it if the bytes differ; do not reformat it.

## Attestation

`app.attest.json` is a DSSE envelope:

```json
{
  "payloadType": "application/vnd.elephc.build-attestation.v3+json",
  "payload": "<base64 statement>",
  "signatures": [
    {"keyid": "ML-DSA-87:SHA256:…", "sig": "<base64 ML-DSA-87 signature>"}
  ]
}
```

The statement contains:

```json
{
  "schema": "elephc.attestation/v3",
  "algorithm": "ML-DSA-87",
  "subject": {"name": "app", "sha256": "…", "sha384": "…", "size": 123456},
  "record_b64": "<base64 exact record bytes>",
  "record_sha256": "…",
  "record_sha384": "…",
  "created_at_unix": 0
}
```

The signature covers `PAE(payloadType, payload)` from DSSE. `record_b64` is
opaque bytes, not a re-serialized object, so verification never needs a JSON
canonicalizer. `created_at_unix` comes from `SOURCE_DATE_EPOCH` when set;
otherwise it is the current time. It is declarative, not a freshness proof.

## Verification

```bash
elephc verify app \
  --attestation app.attest.json \
  --key build.pub \
  --require-key ML-DSA-87:SHA256:… \
  --require-algorithm ML-DSA-87 \
  --source-root . \
  --json
```

`verify` checks both subject digests, both record digests, the embedded record,
an optional external `--record` byte-for-byte, and, with `--source-root`, every
source and config input under a strict `<root>/<relpath>` join. It rejects
absolute paths and `..` before reading, and rejects a resolved path that
escapes the root through a symbolic link. It never executes the artifact and
never shells out to a hasher.

`--json` prints one object with `valid`, `artifact_sha256`, `artifact_sha384`,
`record_sha256`, `record_sha384`, `key_id`, `algorithm`, `sources_checked`,
`config_checked` and `mismatches`. A failure prints `valid: false`, the stable
`code`, an `error` and the mismatches.

Exit codes are stable:

| Code | Meaning |
|---|---|
| `0` | valid |
| `1` | signature invalid, key untrusted, `--require-key` mismatch, malformed attestation |
| `2` | artifact modified (hash or size mismatch) |
| `3` | record inconsistent (schema, digest, canonical bytes, external record mismatch) |
| `4` | source or config missing/modified |
| `5` | usage, I/O, missing file, unreadable key |

A public key stored next to the binary is trust-on-first-use: an attacker who
can replace the artifact can replace the key too. Publish the public key
out-of-band and pin it with `--require-key`.

## Keyring and rotation

`--keyring` loads multiple trusted keys from one TOML file. Paths are relative
to the keyring file.

```toml
[[key]]
path = "release-2026.pub"
# id = "ML-DSA-87:SHA256:…"  # optional pin; derived from the key when omitted
algorithm = "ML-DSA-87"
not_before = 1767225600 # inclusive, Unix seconds
not_after = 1798761600  # exclusive
revoked = false
```

- Rotation: add the new public key and keep the old one until its window ends.
- Expiry/revocation are verifier policy, not signed fields. The verifier checks
  them at `--at <unix>` when given, otherwise at the current time.
- A key outside its window or marked `revoked = true` fails with exit code 1.
- An explicit `id` must match the key; `algorithm`, when present, must be
  `ML-DSA-87`. A duplicate id, empty keyring, wrong algorithm, or malformed TOML
  is a usage error (exit 5).
- `--key` and `--keyring` may be combined. Candidates with the same recomputed
  key id are merged, and the strictest revocation or validity-window policy
  wins, so a direct key cannot bypass keyring policy.

## In-toto export

`verify --export-in-toto statement.json` writes an in-toto Statement v1 after the
verification succeeds:

```json
{
  "_type": "https://in-toto.io/Statement/v1",
  "subject": [{"name": "app", "digest": {"sha256": "…", "sha384": "…"}}],
  "predicateType": "https://elephc.dev/attestation/build/v3",
  "predicate": {
    "algorithm": "ML-DSA-87",
    "record_b64": "…",
    "record_sha256": "…",
    "record_sha384": "…",
    "created_at_unix": 0,
    "key_id": "ML-DSA-87:SHA256:…"
  }
}
```

The predicate is elephc-specific; this is not a SLSA provenance claim. It is a
standard statement shape for external tooling and can be signed separately. The
native DSSE/ML-DSA-87 attestation remains the default and the only format
`elephc verify` validates in this version. If the statement cannot be written,
`verify` exits `5` even though the attestation checks themselves succeeded.

## External detached signature

The exported statement can be signed with any FIPS 204 ML-DSA-87 tool. The
signature is the encoded ML-DSA-87 signature over the exact statement bytes:

```bash
elephc verify-statement statement.json \
  --signature statement.sig --key build.pub
```

With `--json`, `verify-statement` prints `valid`, `statement_sha256` and
`key_id`. This format is deliberately separate from DSSE: `cosign`, `minisign`
and `ssh-keygen` produce their own signature containers and are not accepted as
this raw format. Verifying the statement signature proves that the statement
was signed by the key; pair it with the DSSE `verify` when you also need to
check the artifact, record and sources.

## Keys

- `elephc keygen` writes an ML-DSA-87 PKCS#8 private PEM and an SPKI public PEM.
- `keyid` is `ML-DSA-87:SHA256:<hex>` over the encoded public key.
  `--require-key` uses the same form.
- Private keys more permissive than `0600` are refused by default.
  `--allow-insecure-key-permissions` explicitly permits a CI secret mounted
  `0644` and prints a warning.
- Passphrases are not supported in this version. Keep the key in a secret store
  or a `0600` file.

## Platform signing and post-processing

The attestation covers the bytes present when `attest` runs. Any later change
invalidates it:

1. `elephc build --emit-record`
2. `strip` (the compiler already does it)
3. `codesign` / `notarize` on macOS
4. `elephc attest`
5. distribute the binary and `app.attest.json`

If an installer modifies the binary (`install_name_tool`, `patchelf`, a package
manager rewriting it), re-run `attest`. An embedded trailer is not supported:
a signature over a binary that contains it is circular, and Apple's code
signature would invalidate it anyway.

## Limits

- Native packages are identified by catalog name/version plus a digest of
  their ordered archives; bridge archives by digest only. The record does not
  embed the archives themselves, so signature verification covers the artifact
  bytes, not a re-download of those dependencies. Archive digests are
  length-framed, so archive boundaries are part of the digest.
- `elephc.lock` is not itself hashed as a config input; its effect is captured
  by the resolved package versions and archive digests in `linked`.
- User `--link` archives are not hashed into `linked`; the artifact bytes still
  cover what was linked, but the archive identity is not separately recorded.
- The host assembler, linker, SDK and toolchain are not recorded.
- The compiler identity (version, executable hash) is self-asserted. A
  compromised compiler can sign anything. `compiler.build_id` is the build
  label (`ELEPHC_BUILD_ID`, otherwise the short git commit of the tree
  containing the entry), not necessarily the compiler's own repository commit.
- The record proves inputs, not that the compiler was honest or that the build
  is reproducible. Use a trusted release compiler and independent rebuilds for
  that stronger claim.
- ML-DSA-87 (FIPS 204) is the post-quantum signature algorithm. New v3 records
  and v3 attestations carry both SHA-256 and SHA-384 digests; v1/v2 records
  remain verifiable with the SHA-256 digest they used.
- No runtime self-check, no PoW, no secp256k1, and no blockchain anchoring.
  Verification is a host-side command.
