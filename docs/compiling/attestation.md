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
# Generate a key pair in the per-user key directory (~/.config/elephc/keys by
# default): release.key (0600) and release.pub. It prints a ready-to-paste
# [attestation] snippet for elephc.toml.
elephc attest keygen

# Build with an input record. Normal builds write no record and hash no source.
elephc build app.php --emit-record

# Post-process the artifact if needed. On macOS this is the codesign/notarize
# step; attest AFTER it, never before.
codesign --force --sign - app

# Sign the final bytes. The key comes from --key, else ELEPHC_SIGNING_KEY,
# else [attestation] key. The record defaults to app.build.json.
elephc attest sign app

# Verify offline. Trust comes from --trust, else ELEPHC_TRUST, else
# [attestation] trust.
elephc attest verify app --attestation app.attest.json --sources .
```

`app.build.json` is public and deterministic. `app.attest.json` contains the
signature and the exact record bytes needed to verify it. `attest sign` writes
`<binary>.attest.json` by default; `--attestation` selects another path.
Distribute the binary and the attestation; keep the private key out of both.

`attest keygen` writes the ML-DSA-87 PKCS#8/SPKI forms. Existing key files are
not overwritten without `--force`. Ed25519 attestations are not accepted in this
version.

## Renamed commands and flags

Attestation commands are grouped under `elephc attest`. The previous top-level
`keygen`, `attest`, `verify` and `verify-statement` commands were renamed to
`attest keygen`, `attest sign`, `attest verify` and `attest verify-statement`.
The old `attest --out` flag is now `attest sign --attestation`; on verify,
`--key` and `--keyring` became the repeatable `--trust`, `--source-root` became
`--sources`, and `--export-in-toto` became `--in-toto`. On build, `--sign-key`
became `--sign=KEY` (and `--sign-out` became `--attestation`). There are no
backward-compatible aliases in this release.

## Build-time signing

`build --sign[=KEY]` creates the record and signs the linked artifact in one
command:

```bash
elephc build app.php --sign=build.key
# or, with [attestation] key / ELEPHC_SIGNING_KEY configured:
elephc build app.php --sign
# optional: --attestation app.attest.json
```

`--sign` implies `--emit-record` and is rejected with analysis-only output,
`--emit phpext`, and generated REPL/test entries. `--sign` never consumes a
space-separated value, so `elephc build --sign app.php` keeps `app.php` as the
source; a key given with `--sign=KEY` always wins over the environment and the
project table. The key is validated before the compile starts; it must be 0600
unless `--allow-insecure-key-permissions` is also given (for a non-secret CI
mount). The build signs **after** its own strip. Any later
`codesign`/notarization or installer rewrite invalidates the attestation, so
for a release that performs post-processing, use the normal
`build --emit-record` → post-process → `attest sign` flow instead. The build
prints this warning explicitly when `--sign` is used.

`--attestation PATH` is a generated output like any other: the build preflight
refuses it when it names the source file, the assembly, object, binary, header,
probe key or build record, or when it is a symbolic link. It may replace an
existing **elephc DSSE attestation** (re-signing is normal), but any other
existing file — a public key, a record, an arbitrary file — is refused with exit
`5` before it is touched. `attest sign --attestation` applies the same rule.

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
- The runtime object, resolved native package archives and bridge archives are
  hashed **before** the link. After it, every archive the linker reports using
  must still match that snapshot; a changed archive, or one that was never
  snapshotted, fails the record build (exit `1`) instead of recording digests
  for bytes that were not linked. The record carries the pre-link digests.
- Paths are relative to the source root. Absolute paths and `..` are rejected.
  The root is the higher of the nearest `elephc.toml` and `composer.json`
  ancestors above the entry, widened to cover ancestor config files the build
  actually read (for example a parent `.php-version` or `composer.json`);
  otherwise it is the entry directory. A normal Composer project with
  `src/app.php` therefore keeps its root files inside the record. An explicit
  `--source-root` must contain **every** source and config input the build
  reads; it is never widened automatically, and a file outside it fails with a
  hint to pass a root that contains them.
- `options` values are informational: symbols, framework names and APM patterns
  are recorded verbatim; only `entry`, `sources[].path` and `config[].path` go
  through path validation.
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
  `v1` and `v2` records remain accepted by `attest sign` and `attest verify`;
  new records are `v3` with dual SHA-256/SHA-384 digests.
- There is no artifact hash and no timestamp in the record, so it stays valid
  across `strip` and `codesign`. Recompilation is different: every linked build
  removes an existing default `<binary>.build.json` before it replaces the
  binary, whether or not that build emits a record. A plain rebuild therefore
  never leaves an old record beside a new artifact for `attest sign` to pair
  with it; run `--emit-record` again to recreate the record. A symbolic link at
  that path is removed too (the link only, never its target), and `attest sign`
  refuses a record path that is a symlink or not a regular file with exit `5`.
  A directory, FIFO, socket or device node at the record path is left alone: it
  was not written by the compiler, and a plain rebuild must not destroy it.
  A build that writes the record itself (`--emit-record`, or `--sign`, which
  implies it) is different: the record path is one of its destinations, so the
  build preflight refuses a symbolic link or any non-regular entry there with
  exit `1` before any work runs, and leaves the entry untouched.
- `attest sign` inspects the record with `symlink_metadata`, refuses a symbolic
  link or any non-regular file, and on Unix opens it with `O_NOFOLLOW`, so a link
  swapped in between the check and the read cannot be followed. Other platforms
  have no `O_NOFOLLOW`: there the non-following guarantee rests on the
  `symlink_metadata` check alone, and a replacement link planted inside that
  window is a residual race.

The record bytes are compact canonical JSON produced by the typed struct, with
a fixed field order and no trailing newline. `attest sign` parses the file,
re-serializes it, and refuses it if the bytes differ; do not reformat it.

## Attestation

`app.attest.json` is a DSSE envelope:

```json
{
  "payloadType": "application/vnd.elephc.build-attestation.v3+json",
  "payload": "<base64 statement>",
  "signatures": [
    {"keyid": "ML-DSA-87:SHA384:…", "sig": "<base64 ML-DSA-87 signature>"}
  ]
}
```

The statement contains:

```json
{
  "schema": "elephc.attestation/v3",
  "algorithms": ["ML-DSA-87"],
  "subject": {"name": "app", "sha256": "…", "sha384": "…", "size": 123456},
  "record_b64": "<base64 exact record bytes>",
  "record_sha256": "…",
  "record_sha384": "…",
  "created_at_unix": 0
}
```

`algorithms` is a sorted, duplicate-free, non-empty list. Today it is always
`["ML-DSA-87"]`, but the field is already a list so a later hybrid attestation
can add a second primitive without a schema bump. Every declared algorithm must
be covered by a valid signature before verification succeeds.

The signature covers `PAE(payloadType, payload)` from DSSE under the FIPS 204
context string `elephc-attestation-dsse-v3` (`dsse::SIGNATURE_CONTEXT`). Signing
uses the hedged (randomized) ML-DSA-87 variant with operating-system
randomness. `record_b64` is opaque bytes, not a re-serialized object, so
verification never needs a JSON canonicalizer. `created_at_unix` comes from
`SOURCE_DATE_EPOCH` when set;
otherwise it is the current time. It is declarative, not a freshness proof.

## Verification

```bash
elephc attest verify app \
  --attestation app.attest.json \
  --trust build.pub \
  --require-key ML-DSA-87:SHA384:… \
  --require-algorithm ML-DSA-87 \
  --sources . \
  --json
```

`--trust` is repeatable. Each value is detected by content rather than by file
extension: a file whose first non-whitespace text is
`-----BEGIN PUBLIC KEY-----` is an SPKI public key; anything else is parsed as a
TOML keyring; a file that is neither is a usage error naming it. Candidates with
the same recomputed key id are merged and the strictest revocation/window policy
wins. Without `--trust`, the list comes from `ELEPHC_TRUST` and then from
`[attestation] trust` (see [Signing configuration](#signing-configuration)).

`attest verify` checks both subject digests, both record digests, the embedded
record, an optional external `--record` byte-for-byte, and, with `--sources`,
every source and config input under a strict `<root>/<relpath>` join. It rejects
absolute paths and `..` before reading, and rejects a resolved path that escapes
the root through a symbolic link. A recorded path that is not a regular file — a
FIFO, device or directory — is refused as an unreadable input, naming it, with
exit `4` instead of being read, so verification can never block waiting for a
writer. It never executes the artifact and never shells out to a hasher.

Every algorithm declared by the statement must be covered by at least one
signature that verifies under a trusted key whose keyring window/revocation
policy allows it at `--at`; otherwise verification exits `1` naming the missing
algorithm(s). `--at` accepts Unix seconds, `YYYY-MM-DD` (UTC midnight), or
`YYYY-MM-DDTHH:MM:SSZ`. `--require-key VALUE` is any-of: the first verified
signer with a matching recomputed key id is reported and the search keeps going
until one matches. When `VALUE` starts with `ML-DSA-87:` it is a key id;
otherwise it is a path to a public key PEM whose id is computed. Retired
`ML-DSA-87:SHA256:` ids are refused. `--require-algorithm NAME` is all-of: every
requested algorithm must both be declared by the statement and be covered by a
verified signer, so it can pin the full set for a future hybrid ML-DSA-87 plus
hash-based signature.

Human output is a short multi-line summary. Digests and key ids are abbreviated
to their first 8 and last 7 hex characters; the trust file the verifying key
came from is shown when known:

```
✓ Verified main
  signature  ML-DSA-87, key ML-DSA-87:SHA384:31b7d4e7…5158f27 (from release.pub)
  artifact   sha384 9f2c1a3b…ab12cd7, 123456 bytes
  record     elephc 0.27.11, macos-aarch64, executable
  sources    2 files and 1 config re-hashed under .
```

Without `--sources` the last line reads `not checked (pass --sources DIR)`.
Glyphs are used only when the output stream is a terminal and `NO_COLOR` is
unset or empty; otherwise the summary starts with `OK`/`FAIL`/`WARN`. Every
failure prints the error line, any per-file mismatch list, then exactly one
next-action hint on stderr:

```
FAIL artifact does not match the attested subject (expected 123456 bytes, sha384 9f2c1a3b…ab12cd7; found 123457 bytes, sha384 6174bc7e…08576bd)
hint: the binary changed after signing (strip, codesign, notarization?); re-run `elephc attest sign <bin>` on the final bytes
```

Other hint classes cover a missing signing key (`elephc attest keygen` plus
`[attestation] key` / `ELEPHC_SIGNING_KEY`), over-permissive key permissions
(`chmod 600 <path>`, or `--allow-insecure-key-permissions` for a read-only CI
mount), a missing attestation (`elephc attest sign <bin>` / `elephc build
--sign`), record mismatches (`--emit-record`, never reformat the bytes), source
mismatches (re-run from the built tree or rebuild and re-sign), untrusted or
wrong keys (`--trust` / `[attestation] trust` / `ELEPHC_TRUST`, then
`attest key-id` to compare ids), a `--require-key` pin mismatch (`attest key-id`
to compare the verified ids, reported in preference to an unrelated revoked or
expired candidate), retired SHA-256 ids (`attest key-id`), and revoked or
expired keyring windows (`--at`). A malformed statement JSON, an unsupported
statement schema or an undecodable signature base64 is classified as a re-sign
(`elephc attest sign <bin>`), and a refused `--in-toto` destination gets its own
hint (`choose a different --in-toto path`) instead of a misleading re-sign.

`--json` prints one object with `valid`, `artifact_sha256`, `artifact_sha384`,
`record_sha256`, `record_sha384`, `key_id`, `algorithms`, `sources_checked`,
`config_checked` and `mismatches`. This field set and every exit code are stable;
`--json` never uses the human summary or hints. A failure prints `valid: false`,
the stable `code`, an `error` and the mismatches.

Exit codes are stable:

| Code | Meaning |
|---|---|
| `0` | valid |
| `1` | signature invalid, key untrusted, `--require-key` mismatch, malformed attestation |
| `2` | artifact modified (hash or size mismatch) |
| `3` | record inconsistent (schema, digest, canonical bytes, external record mismatch) |
| `4` | source or config missing, modified or not a regular file |
| `5` | usage, I/O, missing file, unreadable key |

A public key stored next to the binary is trust-on-first-use: an attacker who
can replace the artifact can replace the key too. Publish the public key
out-of-band and pin it with `--require-key`.

## Keyring and rotation

`--trust` also accepts a TOML keyring holding multiple trusted keys. Paths are
relative to the keyring file.

```toml
[[key]]
path = "release-2026.pub"
# id = "ML-DSA-87:SHA384:…"  # optional pin; derived from the key when omitted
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
- `--trust` values may mix public keys and keyrings. Candidates with the same
  recomputed key id are merged, and the strictest revocation or validity-window
  policy wins, so a direct key cannot bypass keyring policy.

## In-toto export

`attest verify --in-toto statement.json` writes an in-toto Statement v1 after
the verification succeeds:

```json
{
  "_type": "https://in-toto.io/Statement/v1",
  "subject": [{"name": "app", "digest": {"sha256": "…", "sha384": "…"}}],
  "predicateType": "https://elephc.dev/attestation/build/v3",
  "predicate": {
    "algorithms": ["ML-DSA-87"],
    "record_b64": "…",
    "record_sha256": "…",
    "record_sha384": "…",
    "created_at_unix": 0,
    "key_id": "ML-DSA-87:SHA384:…"
  }
}
```

The predicate is elephc-specific; this is not a SLSA provenance claim. It is a
standard statement shape for external tooling and can be signed separately. The
native DSSE/ML-DSA-87 attestation remains the default and the only format
`elephc attest verify` validates in this version.

The destination is validated **before any verification work**, so a successful
check can never end by destroying the thing it just checked. `--in-toto` refuses
with exit `5`, naming the path, when it:

- is a symbolic link or an existing non-regular entry;
- names the artifact, the attestation, the `--record`/default build record, any
  loaded trust file or keyring key, or the resolved signing key;
- names a recorded source or config input when `--sources` provides the root
  they are relative to;
- is an existing regular file that is not a previous elephc in-toto export
  (judged by `_type` `https://in-toto.io/Statement/v1` and predicateType
  `https://elephc.dev/attestation/build/v3`).

A previous export at that path is replaced normally, and the write itself still
happens only after verification succeeds. The preflight verdict is bound to that
write rather than re-derived from the path name.

A destination that did not exist is installed without replacing anything, so a
file that appears during the verification work fails the export with exit `5`
instead of being clobbered. On a filesystem without hard links, that install uses
the same `create_new` copy fallback described under [Keys](#keys): on Unix it
applies the staged mode to the empty destination and reads it back before one
byte is copied, so a filesystem that grants group or other read/write access the
staged mode did not grant is refused while the file is still empty. That copy is
not crash-atomic, so an interrupted export can leave a truncated statement at the
destination. Mode enforcement and identity-checked cleanup are Unix-only; off
Unix the file inherits the directory ACL and a failed install removes the path
best effort.

A destination that was a previous export is replaced in three steps, in this
order: the new statement is staged in a private temporary file in the
destination's own directory, the destination is inspected again, and only then
is the staged file renamed over it. The recheck therefore runs after staging, as
the last thing before the rename, and the destination must still be the same
regular file (same device and inode on Unix) and still shaped like an elephc
export. Off Unix there is no device/inode pair to compare, so the identity
binding there is content-only — the export-shape check the preflight already
ran — and a file swapped for another valid export inside the recheck window is a
residual race, like the `attest sign` record check described above.

A residual window between the recheck and the `rename(2)` itself is inherent to
path-based POSIX calls. It is bounded rather than closable: `rename` never
follows a destination symbolic link, so the worst case is replacing a regular
file swapped in at the last instant, never writing through a link to somewhere
else.

Both inspections open the destination on Unix with `O_NOFOLLOW | O_NONBLOCK`, so
a symbolic link planted at the path is refused instead of followed, and a FIFO
cannot block the check waiting for a writer; a regular file is required before
anything is read. A destination larger than the attestation limit (see
[Input size limits](#input-size-limits)) is never read, and is refused rather
than replaced. If the statement cannot be written, `attest verify` exits `5`
even though the attestation checks themselves succeeded.

## Input size limits

Every input that is metadata rather than project content goes through the same
bounded, regular-file-only read path:

| Input | Limit |
| --- | --- |
| Build record, embedded or `--record` | 64 MiB |
| `--trust` file, keyring file, keyring key, public key PEM | 64 MiB |
| Private key PEM | 64 MiB |
| Attestation sidecar | the double base64 encoding of a 64 MiB record plus JSON overhead (about 114 MiB) |
| Detached statement at `--in-toto` or for `verify-statement` | the same sidecar limit, which is above the single base64 encoding a detached statement needs |
| Detached ML-DSA-87 signature | 16 KiB |
| Artifact being signed or verified | none |
| Recorded source and config files under `--sources` | none |

The 64 MiB metadata limit is deliberately generous: it only needs to refuse an
unrelated file that was named by mistake or planted at an input path, not bound
a project. The attestation sidecar gets its own larger cap because the record is
encoded twice there: the DSSE payload is the base64 statement, and the statement
carries the canonical record as base64 in `record_b64`. A record at the 64 MiB
record limit therefore needs about `(4/3)² × 64 MiB`, and the sidecar cap is
derived from the record cap at compile time as
`base64(base64(record) + statement overhead) + envelope overhead`. The sign and
`build --sign` paths refuse a record above the record limit, and the envelope
write refuses a sidecar above the sidecar cap, so elephc always writes an
attestation it can read back. A detached statement embeds the record only once,
so it fits well inside the sidecar cap and shares that one boundary. A detached
signature is a fixed-size blob — a raw ML-DSA-87 signature is 4627 bytes — so it
gets a small 16 KiB limit instead of a metadata-sized one. An artifact is read
in full because a native binary can legitimately be any size, and recorded
sources are read in full so verification hashes exactly the bytes the build
hashed. A file above its limit is refused with exit `5`, naming the path and the
limit.

## External detached signature

The exported statement can be signed with any FIPS 204 ML-DSA-87 tool. The
signature is the encoded ML-DSA-87 signature over the exact statement bytes
under the EMPTY FIPS 204 context string (`dsse::EXTERNAL_STATEMENT_CONTEXT`),
because external tools sign raw statements and do not know the DSSE context.
The signature file is read as the raw FIPS 204 signature bytes, and a file above
the [signature limit](#input-size-limits) is refused with exit `5` naming the
signature path before any verification runs.
A DSSE attestation signature made with `elephc-attestation-dsse-v3` is not a
valid `attest verify-statement` signature, and the reverse is also true:

```bash
elephc attest verify-statement statement.json \
  --signature statement.sig --trust build.pub
```

`--trust` accepts public key PEMs and TOML keyrings, like `attest verify`, and
applies the same key policy: only a key whose keyring window and revocation flag
allow it at `--at` (default: now) can validate the statement. `--require-key` is
any-of over those policy-valid keys, and `[attestation] require_key` supplies the
list when the flag is absent; the CLI list replaces the config list rather than
extending it. A policy or pin failure exits `1` with the same
message and hint as `attest verify`. An empty trust set exits `5` with the same
`--trust` hint as `attest verify`, and a signature that verifies against no
trusted, policy-valid key exits `1` with
`the detached signature does not verify this statement under any trusted, policy-valid key`
instead of the DSSE envelope wording. With `--json`,
`attest verify-statement` prints `valid`, `statement_sha256` and `key_id`. This format is deliberately separate from DSSE: `cosign`, `minisign`
and `ssh-keygen` produce their own signature containers and are not accepted as
this raw format. Verifying the statement signature proves that the statement
was signed by the key; pair it with the DSSE `attest verify` when you also need
to check the artifact, record and sources.

## Interoperability and test vectors

OpenSSL 3.5 and newer expose ML-DSA-87, and its raw signing default is the
empty FIPS 204 context that `attest verify-statement` expects, so an external detached
signature can be produced without any elephc-specific container:

```bash
# Check support first: this lists ML-DSA-87 on a capable build.
openssl list -signature-algorithms

openssl genpkey -algorithm ML-DSA-87 -out build.key
openssl pkey -in build.key -pubout -out build.pub
openssl pkeyutl -sign -rawin -inkey build.key \
  -in statement.json -out statement.sig
elephc attest verify-statement statement.json --signature statement.sig --trust build.pub
```

The key files cross over in both directions: OpenSSL loads the PKCS#8 private
and SPKI public PEMs written by `elephc attest keygen`, and elephc loads the PEMs
written by `openssl genpkey`/`openssl pkey -pubout`. macOS's `/usr/bin/openssl`
is LibreSSL and cannot do this; set `ELEPHC_TEST_OPENSSL` to a capable binary
when running the interop test. DSSE attestation signatures bind the non-empty
`elephc-attestation-dsse-v3` context, so `pkeyutl` cannot produce them.

The FIPS 204 claim is also pinned to a small committed subset of the NIST ACVP
vectors at `tests/fixtures/attestation/ml_dsa_87_acvp.json` (ACVP-Server commit
`c719d09ba78c58c8a2083f0967c23fafb2e088bc`). The `ML-DSA-keyGen-FIPS204` cases
reproduce the expected encoded public and expanded private keys from their
seeds, and the `ML-DSA-sigVer-FIPS204` external/pure cases cover accepted and
rejected signatures with empty and non-empty contexts. The OpenSSL interop test
runs wherever a capable OpenSSL is found and otherwise prints a `skipped:` line
with the reason.

## Keys

`elephc attest keygen [NAME]` writes an ML-DSA-87 PKCS#8 private PEM and an SPKI
public PEM. NAME is a plain file stem (default `release`): `release.key` and
`release.pub`.

- Without `--out`/`--public-out`, the pair goes to the **key directory**:
  `$ELEPHC_KEY_DIR` when set, else `$XDG_CONFIG_HOME/elephc/keys` when
  `XDG_CONFIG_HOME` is absolute, else `$HOME/.config/elephc/keys` on every
  platform, macOS included.
- The key directory is created with mode `0700`. An existing directory that
  group or others can write to (`mode & 0o022 != 0`) is refused with a
  `chmod 700` hint, and a symlinked directory is refused.
- A private key inside a project — its parent directory or any ancestor holds
  `elephc.toml`, `composer.json` or `.git` — is refused unless
  `--allow-in-project` is given. This covers an explicit `--out` and an
  `ELEPHC_KEY_DIR` that points into a repository. A refused keygen leaves no
  empty directory behind: destinations are validated before anything is
  created.
- On success, keygen prints the key id and a ready-to-paste snippet:

  ```toml
  [attestation]
  key = "/home/me/.config/elephc/keys/release.key"
  trust = ["/home/me/.config/elephc/keys/release.pub"]
  ```

  Publish the public key out-of-band and never commit the private key.
- Key files are installed without replacing an existing file: a hard link is the
  no-clobber step. A filesystem without hard links (FAT/exFAT, some network
  mounts) falls back to a `create_new` copy. On Unix that copy applies the staged
  mode to the destination while it is still **empty**, reads the effective mode
  back from the handle, and removes its own file and refuses before copying a
  byte when the filesystem grants group or other read or write access the staged
  mode did not. Extra execute bits alone are tolerated: vfat reports every file
  as executable, which cannot make a public `.pub` key readable to anyone who
  could not already read it. The mode is verified once more after the copy as
  defense in depth, so a private key never lands on a filesystem that cannot
  enforce group/other privacy. Mode enforcement and the identity-checked removal
  of a refused file are Unix-only: off Unix the installed file inherits the
  directory ACL and cleanup removes the path best effort. Unlike the link, that
  copy is not crash-atomic: an interrupted install can leave a truncated file at
  the destination, which the next attempt refuses as existing — remove it and run
  `attest keygen` again.
- `elephc attest key-id <public.pem>` prints the `ML-DSA-87:SHA384:` id on stdout.
- `keyid` is `ML-DSA-87:SHA384:<96 lowercase hex>` over the encoded FIPS 204
  verifying key. `--require-key` and keyring `id` pins use the same form.
  SHA-384 is the authoritative digest: its collision margin is aligned with
  ML-DSA-87 and it follows CNSA 2.0. SHA-256 remains in the record,
  attestation and in-toto statement only for in-toto/SLSA interoperability.
- A retired `ML-DSA-87:SHA256:` key id is refused instead of being treated as a
  mismatched pin. A value supplied through `--require-key` or a keyring `id`
  pin is a usage error (exit `5`); a legacy DSSE `keyid` inside an attestation
  is a signature failure (exit `1`). The envelope refusal applies only when
  **every** signature id is retired: a mixed envelope is judged by its valid
  signatures, so a legacy id sitting beside a valid current signature does not by
  itself refuse it.
- Private keys more permissive than `0600` are refused by default.
  `--allow-insecure-key-permissions` explicitly permits a CI secret mounted
  `0644` and prints a warning. An inline `ELEPHC_SIGNING_KEY` PEM has no file to
  inspect, so it skips this check.
- Passphrases are not supported in this version. Keep the key in a secret store
  or a `0600` file.

## Signing configuration

A project can state its signing key and verification policy once, in the
`[attestation]` table of its `elephc.toml`:

```toml
[attestation]
key = "keys/release.key"
trust = ["keys/release.pub"]
require_key = ["ML-DSA-87:SHA384:…"]
require_algorithm = ["ML-DSA-87"]
```

- `key` is the private key for `attest sign` and `build --sign`.
- `trust` is the trusted-key list for `attest verify` and
  `attest verify-statement`; each entry is an SPKI public key PEM or a TOML
  keyring, detected by content.
- `require_key` mirrors `--require-key` (a key id or a public key path), and
  `require_algorithm` mirrors `--require-algorithm` (all-of).
- `trust` and `require_key` accept one string or an array of strings. Unknown
  keys are refused.
- Relative paths resolve against the directory holding that `elephc.toml`; a
  leading `~/` expands to `$HOME`.
- `build` and `run` find the manifest from the entry file's directory, the same
  project root they already resolve.
- `attest sign`, `attest verify` and `attest verify-statement` read the
  `[attestation]` table only from the project of the **invoking** directory:
  they walk up from the current directory and never from the artifact's or
  statement's directory. A directory that ships a binary, its attestation and
  its own `elephc.toml` therefore cannot supply the trust that approves it.
  Verify a third-party artifact with explicit `--trust` (or `ELEPHC_TRUST`),
  not by running from inside its own directory. Relative key/trust paths always
  resolve against the directory of the `elephc.toml` that supplied them.

Environment variables provide the same values without a file:

- `ELEPHC_SIGNING_KEY` is a private key path, or an inline PEM when the value
  (after trimming leading whitespace) starts with `-----BEGIN`. The inline value
  is held in zeroizing memory, never printed, and skips the file-permission
  check.
- `ELEPHC_TRUST` is a trusted-key path list separated by the platform path-list
  separator (`:` on Unix, `;` on Windows).

**Precedence is command-line flag, then environment, then `elephc.toml`.** For
the lists (`trust`, `require_key`, `require_algorithm`) the first non-empty
source wins entirely; sources are never merged. With no key configured
anywhere, `attest sign` and `build --sign` stop with a usage error (exit `5`)
that names `elephc attest keygen`, `ELEPHC_SIGNING_KEY` and the `[attestation]`
snippet. With no trust configured anywhere, `attest verify` and
`attest verify-statement` stop with the same kind of hint.

When a private key file lives inside a project directory, signing prints a
warning prefixed by `!` in a terminal (or `WARN` when captured):

```
! the signing key 'keys/release.key' is inside the project directory; keep private keys out of the repository
```

This is a warning, not an error: a CI secret can live inside the checkout on
purpose.

## Platform signing and post-processing

The attestation covers the bytes present when `attest sign` runs. Any later
change invalidates it:

1. `elephc build --emit-record`
2. `strip` (the compiler already does it)
3. `codesign` / `notarize` on macOS
4. `elephc attest sign`
5. distribute the binary and `app.attest.json`

If an installer modifies the binary (`install_name_tool`, `patchelf`, a package
manager rewriting it), re-run `attest sign`. An embedded trailer is not supported:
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
