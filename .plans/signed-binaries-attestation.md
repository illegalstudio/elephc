---
title: "Signed build attestation"
description: "Implementation plan for deterministic build records and DSSE/ML-DSA-87 artifact attestations."
---

# Signed build attestation

Baseline: `5207e31894484fc371f036faa4e2d71417476073` (2026-12-04).
Status: P0, the P1 provenance/keyring/interop epic, `keygen`, `build --sign-key` and the ML-DSA-87 migration are implemented. Ed25519 attestation compatibility was removed after the second review. External container formats (cosign/minisign/ssh-keygen) remain outside the raw `verify-statement` format by design.

Historical note: the review and verification entries below that mention Ed25519 describe the earlier classical version of this branch, before the ML-DSA-87 migration.
Beads: `elephc-pqo5` and children `elephc-pqo5.1` … `elephc-pqo5.8`.

## Goal

Let a developer verify, offline and later, that a binary was signed by the
holder of a given key together with a precise build record. The record covers
the exact source bytes compiled, the non-PHP inputs read by the build, the
compiler identity, the target, the effective options and the linked component
names.

The signature is a claim by the key holder, not a proof that the binary is a
deterministic function of the source. Reproducible rebuild remains a separate
project (`elephc-gp01.11`; `__FILE__` is baked as a canonical absolute path)
and is planned in [`reproducible-builds.md`](reproducible-builds.md).

## Architecture

```bash
# 1. Build with an opt-in record. Normal builds stay unchanged.
elephc build app.php --emit-record [--source-root DIR]

# 2. Optional post-processing (strip is already done by the compiler).
codesign --force --sign - app        # macOS example

# 3. Attest the FINAL artifact. Never sign a pre-codesign binary.
elephc attest app --record app.build.json --key build.key

# 4. Offline verification.
elephc verify app --attestation app.attest.json --key build.pub \
  --source-root .
```

- `app.build.json` is a deterministic, unsigned record of **inputs only**. It
  contains no artifact hash and no timestamp, so it remains valid after
  `strip`, `codesign` or a rebuild.
- `app.attest.json` is a DSSE envelope. Its `subject` is the SHA-256 of the
  final artifact at attestation time. The canonical record bytes are embedded
  as `record_b64`.
- `build --sign-key` is a convenience path that implies `--emit-record` and
  signs after the compiler's own strip. It prints an explicit warning: a
  following `codesign`/notarization invalidates the attestation.
- `elephc keygen` generates the ML-DSA-87 PKCS#8/SPKI pair; existing files are
  not replaced without `--force`.
- No embedded trailer, no runtime self-check, no PoW, no secp256k1.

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
    {"key": "heap_size", "value": "134217728"},
    {"key": "with_crates", "value": "pcre2"}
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
    "digests": "sha256+sha384",
    "sources": "read-time",
    "config": "read-time",
    "native_archives": "hashes",
    "user_archives": "not-covered",
    "host_toolchain": "not-covered",
    "compiler": "self-asserted",
    "runtime": "hash"
  }
}
```

### Canonical bytes

The canonical record bytes are `serde_json::to_vec(&BuildRecord)` on the typed
struct:

- fixed field order from the struct declaration;
- `#[serde(deny_unknown_fields)]` on every record struct;
- no `HashMap`, no floating-point fields;
- compact JSON, no trailing newline.

`attest` parses the record into `BuildRecord`, re-serializes it, and refuses the
record if the bytes differ. `verify` decodes `record_b64`, hashes those exact
bytes, compares `record_sha256` and `record_sha384`, and parses the same bytes. It never
re-canonicalizes the record.

### Sources

- The hash is computed on the exact bytes read by the compiler at read time,
  through a single loader (`input_hash::read_source_to_string`).
- Read sites (four, not three): entry (`pipeline/frontend.rs`), statically
  included files (`resolver/files.rs`), autoloaded files (`autoload/mod.rs`),
  and PHP/LFC files scanned for the Composer classmap
  (`autoload/index.rs::scan_classmap_file`). Each site gets its own read-time
  hash test.
- A canonical path read twice with different bytes is a hard error.
- `--emit-record` is refused when the entry is a generated source
  (`EntryKind::generated_source`, REPL/test host): the record would claim an
  entry file that was never read.
- Every entry returned by `opcache_prelude::collect_manifest` (entry + includes
  + autoloads) MUST have a read-time hash in `sources`; otherwise
  `build --emit-record` fails. The converse is tolerated.
- On the `--emit-record` path only, every source is re-read and re-hashed at
  record emission; any divergence fails the build. Normal builds pay no
  hashing cost. This full re-hash is intentionally opt-in and must be measured
  on a Symfony-sized tree.

### Config inputs

`config` covers every non-PHP file read by the build that can influence it:

- `elephc.toml` (the manifest discovered by `project_ini`);
- project and ancestor `composer.json` / `composer.lock` read by
  `php_profile::resolve`;
- `.php-version` when read;
- `vendor/<vendor>/<pkg>/composer.json` read by the autoload index;
- `vendor/composer/installed.json` when read by the dev-package exclusion pass.

These reads go through `input_hash::read_config_to_string`. They are
deduplicated by canonical path. A config file outside `source_root` fails the
record build with the same `--source-root` guidance as a source file. The
native `elephc.lock` is not itself a config input: its effect is represented by
the resolved package versions and archive digests in `linked`.

### Source root and paths

- `source_root` is the higher of the nearest `elephc.toml` and `composer.json`
  ancestors above the entry file, widened to cover ancestor config inputs the
  build actually read (for example a parent `.php-version` or `composer.json`),
  otherwise the entry file's directory. `--source-root DIR` overrides it and is
  authoritative. The Composer ancestor keeps a typical project's root config
  inside the record when the entry lives under `src/`.
- `source_root` is canonicalized before relative paths are computed, on both
  the build and verify sides. On macOS `/tmp` resolves to `/private/tmp`; an
  uncanonicalized override would reject every source for no reason.
- Every `sources[].path` and `config[].path` is relative to that root and uses
  `/` separators.
- No absolute path and no `..` component is allowed in the record. A file
  outside the root fails the build; the error suggests
  `--source-root <common root>`.
- `verify` rejects absolute paths and `..` before joining
  `<source-root>/<relpath>`.

### Compiler identity and options

- `compiler.version` = `CARGO_PKG_VERSION`.
- `compiler.build_id` = `ELEPHC_BUILD_ID` when set, otherwise the short git
  commit label of the tree containing the entry. It is a build label, not
  necessarily the compiler's own repository commit, and it does not reuse
  `project_monitoring::build_identity`, which includes a timestamp.
- `compiler.sha256`/`compiler.sha384` = dual digests of
  `std::env::current_exe()`. They are diagnostics of the exact compiler binary,
  not trust anchors; a compromised compiler can sign anything.
- `options` is a sorted, informative key/value list. INI values are represented
  by a digest, never copied verbatim; no cross-version semantic normalization
  is promised.
- `linked` contains the resolved managed native packages (`kind: native` or
  `extension`) with catalog versions and length-framed archive digests, plus
  bridge archives (`kind: bridge`) with their archive digest. User `--link`
  archives are not enumerated unless they resolve through a managed package or
  bridge.
- `coverage` states what is covered and what is not. It must not be omitted.
  `native_archives: "hashes"` covers managed native and bridge archives;
  `user_archives` is `"not-covered"` for user `--link` inputs (or
  `"not-included"` for a staticlib).

## Attestation

DSSE envelope:

```json
{
  "payloadType": "application/vnd.elephc.build-attestation.v3+json",
  "payload": "<base64 of the canonical statement JSON>",
  "signatures": [
    {"keyid": "ML-DSA-87:SHA256:…", "sig": "<base64 ML-DSA-87 signature>"}
  ]
}
```

Statement:

```json
{
  "schema": "elephc.attestation/v3",
  "algorithm": "ML-DSA-87",
  "subject": {
    "name": "app",
    "sha256": "…",
    "sha384": "…",
    "size": 123456
  },
  "record_b64": "<base64 of the exact canonical record bytes>",
  "record_sha256": "…",
  "record_sha384": "…",
  "created_at_unix": 0
}
```

- Signature over `PAE(payloadType, payload)` per DSSE.
- The key id and statement name the signature algorithm.
- `created_at_unix` comes from `SOURCE_DATE_EPOCH` when set, otherwise the
  current time. It is declarative, not a freshness proof.
- `record_b64` is opaque bytes, not a re-serialized JSON object.

## Crypto and keys

- ML-DSA-87 (FIPS 204, NIST category 5) via RustCrypto `ml-dsa` with
  `zeroize`; `pkcs8` enables PEM; `base64` 0.22. Pure Rust, no new C
  toolchain. This replaces Ed25519 entirely; no Ed25519 attestation
  compatibility remains.
- Private key: PKCS#8 PEM, decoded by `SigningKey::<MlDsa87>::from_pkcs8_pem`.
- Public key: SPKI PEM, decoded by `VerifyingKey::<MlDsa87>::from_public_key_pem`.
- `keyid` = `ML-DSA-87:SHA256:<hex>` over the encoded public key.
  `--require-key` uses the same form.
- `--require-key` is compared to the key id **recomputed from the key that
  actually verified**, never to the envelope's `keyid` field.
- Private keys more permissive than `0600` are refused by default;
  `--allow-insecure-key-permissions` explicitly allows a bypass with a warning
  (CI secrets mounted `0644`).
- ML-DSA key material is zeroized by the provider; PEM buffers are
  `Zeroizing`. No passphrase support.
- `ml-dsa` lives only in the compiler crate; it is never linked into a
  generated program and adds no PHP-visible surface.

Key generation:

```bash
elephc keygen
# build.key (0600) and build.pub
```

`keygen` uses the ML-DSA provider's OS-backed generation. OpenSSL Ed25519 keys
are not part of the flow anymore.

## Verification

`elephc verify` is offline, never executes the artifact, and never shells out
to a hasher. It:

1. parses the DSSE envelope and verifies the signature;
2. enforces `--require-key` against the verified key;
3. compares `subject.sha256`, `subject.sha384` and `subject.size` to the file;
4. decodes `record_b64`, compares `record_sha256` and `record_sha384`, parses
   the record;
5. optionally compares an external `--record` byte-for-byte with `record_b64`;
6. with `--source-root`, re-hashes each source at the strict
   `<root>/<relpath>` path after rejecting absolute paths and `..` and
   symlinks that resolve outside the root;
7. prints a human summary or a stable `--json` object.

Exit codes (stable):

| Code | Meaning |
|---|---|
| 0 | valid |
| 1 | signature invalid, key untrusted, `--require-key` mismatch, malformed attestation |
| 2 | artifact modified (hash or size mismatch) |
| 3 | record inconsistent (schema, `record_sha256`/`record_sha384`, canonical bytes, external record mismatch) |
| 4 | source missing or modified |
| 5 | usage, I/O, missing file or unreadable key |

## CLI

```bash
elephc build <source> --emit-record [--source-root DIR]
elephc attest <bin> --record <path> --key <private.pem>
  [--out <path>] [--allow-insecure-key-permissions]
elephc verify <bin> [--attestation <path>] --key <public.pem>...
  [--require-key ID] [--record <path>] [--source-root DIR] [--json]
```

Defaults: `<bin>.build.json` and `<bin>.attest.json`, next to the binary.
`--emit-record` is rejected with `--check`, `--emit-ir` and `--emit-asm`.
`attest` and `verify` follow the existing subcommand style (`-h`/`--help`,
usage line, single trailing newline).

## Modules

- `src/attestation/mod.rs` — module preamble and shared constants.
- `src/attestation/record.rs` — typed record, canonical bytes, paths, options.
- `src/attestation/input_hash.rs` — single loader, read-time collector, config
  hashes, emission re-hash.
- `src/attestation/dsse.rs` — PAE, envelope, statement.
- `src/attestation/crypto.rs` — ML-DSA-87, PKCS#8/SPKI, key id, permissions.
- `src/attestation/attest.rs` — record validation and signing.
- `src/attestation/verify.rs` — verification and source checks.
- `src/attestation/cli.rs` — command parsing and dispatch.
- `src/cli.rs` / `src/entry.rs` — command registration.
- `src/pipeline.rs` / `src/pipeline/backend.rs` — collector lifecycle, record
  draft, write before the success line.
- `src/pipeline/output.rs` / `src/pipeline/artifact_io.rs` — sidecar path and
  `ArtifactPlan` symlink validation.
- `tests/attestation_tests.rs` — integration suite, mounted in
  `tests/integration.rs`; keys are generated per scratch project by `keygen`.

Files use the mandatory Rustdoc module preamble and function docblocks, and
stay cohesive and under the 500-LOC warning threshold.

## TDD order

1. **Core**: DSSE PAE spec vector; ML-DSA-87 PEM round-trip and sign/verify;
   canonical record bytes and determinism; algorithm-qualified key id.
2. **Input hashing**: one test per source read site; config coverage; manifest
   subset guard; read-time conflict; emission re-hash; absolute/`..` refusal.
3. **Build integration**: `--emit-record`, `--source-root`, deterministic record
   across two builds with pinned `ELEPHC_BUILD_ID`, `ArtifactPlan` symlink
   refusal, post-link write.
4. **Attest**: record canonicality, `record_b64`, DSSE envelope, key
   permissions (0600 OK, 0644 refused, flag allowed with warning), safe output.
5. **Verify**: subject tamper (2), signature/wrong key (1), record mismatch (3),
   source mismatch (4), usage/I/O (5), `--json`, no execution.
6. **E2E**: full build → attest → verify; tampered binary/record/attestation;
   wrong key; source changed; unsigned; symlink; deterministic record.
7. **Docs/example/roadmap**.
8. **Focused verification**: `cargo build`, targeted tests, `git diff --check`,
   `trail check`; no full local suite unless requested.

## Beads map

| Bead | Task |
|---|---|
| `elephc-pqo5` | Epic |
| `elephc-pqo5.1` | Attestation core |
| `elephc-pqo5.2` | Input hashing |
| `elephc-pqo5.3` | Build integration |
| `elephc-pqo5.4` | CLI attest |
| `elephc-pqo5.5` | CLI verify |
| `elephc-pqo5.6` | E2E integration tests |
| `elephc-pqo5.7` | Docs, example, roadmap |
| `elephc-pqo5.8` | Focused verification and handoff |

## Non-goals and P1

Not in P0:

- `build --sign-key`, `elephc keygen`;
- embedded trailer or link-time section;
- runtime self-verification;
- PoW, secp256k1, blockchain anchoring;
- reproducible rebuild verification;
- in-toto/SLSA export as the primary format;
- keyring, rotation, expiration, passphrases.

P1 (explicit; epic `elephc-zdpb`):

- runtime object hash and native archive/bridge hashes — **done**
  (`elephc-zdpb.1`, record schema v2);
- `linked[].version` — native catalog versions in v2; bridge versions are
  identified by archive digest;
- keyring/rotation/expiration — **done** (`elephc-zdpb.2`): `--keyring`
  TOML, key-id pins, validity windows, revocation and `--at`;
- in-toto/SLSA export and external signature format separate from DSSE —
  **done** (`elephc-zdpb.3`): `verify --export-in-toto` writes an in-toto
  Statement v1 with the elephc predicate, and `verify-statement` checks a raw
  detached ML-DSA-87 signature over that statement; cosign/minisign/ssh-keygen
  containers are explicitly out of this raw format;
- `keygen` — **done**: `elephc keygen [--out PATH] [--public-out PATH] [--force]`;
- `build --sign-key` — **done**: implies `--emit-record`, writes the record,
  signs the final build bytes and prints the post-processing warning.

## Risks and documentation requirements

- The attestation proves **"the key holder claims this artifact matches this
  record"**, not source→binary derivation. Reproducibility is a separate
  project; `__FILE__` bakes a canonical absolute path.
- `compiler.sha256` is self-asserted and diagnostic, not a trust anchor.
- A public key stored next to the binary is circular (TOFU). Document
  out-of-band key distribution and `--require-key`.
- A long build during which a developer edits a source can fail the emission
  re-hash; this is intentional on the `--emit-record` path.
- Native archives are identified by catalog version and a length-framed digest
  of their ordered archive bytes; the record does not embed the archives
  themselves.
- ML-DSA-87 protects signatures; v3 records/statements carry SHA-256 and
  SHA-384 for inputs, artifact subjects and in-toto subjects. v1/v2 records
  remain verifiable with SHA-256.
- macOS/iOS post-processing ordering: build → strip → codesign/notarize →
  `attest` → distribute. Any modification after `attest` requires re-attesting.

## Acceptance criteria

- `build --emit-record` writes a canonical `<bin>.build.json`; normal builds
  are unchanged and write no extra file.
- Two builds with pinned `ELEPHC_BUILD_ID` produce byte-identical records.
- `attest` writes a DSSE envelope with `record_b64` and signs the final
  artifact; a non-canonical record is refused.
- `verify` returns 0 for a genuine artifact and 1/2/3/4/5 for the documented
  failures; it never executes the artifact.
- The integration suite is mounted in `tests/integration.rs` and passes with
  `cargo test --test integration attestation_tests::`.
- Docs, CLI reference, roadmap and example are updated; `CHANGELOG.md` is
  untouched.

## Consensus record (2026-12-04, via Ollama)

- **GLM 5.3 Flash**: approved after the permission wording fix and the
  emission re-hash; requires committed PKCS#8 fixtures and `--source-root` on
  the build side.
- **MiniMax M3.1 Flash**: approved with A1–A5 and P1–P6 recorded here
  (`record_b64`, config coverage, no absolute/`..`, explicit PKCS#8 v1 seed
  extraction, test registration, canonical definition, manifest subset guard,
  artifact-plan write, no timestamp in `build_id`, key id format, source-root
  discovery). Approved the final PKCS#8 resolution with the fallback
  constraints: always compiled, only on library-parser failure, only for a
  structurally valid PKCS#8 v1 Ed25519 document, pattern checked at the end of
  the DER, original library error otherwise.
- **Mistral Large 4**: approved; confirmed the config read sites and the
  record-path-only emission re-hash.
- **GLM 5.4**: approved in the second round with the single-loader, canonical,
  `--require-key`, permission, exit-code and test-registration clarifications.
  Its final review added four verified corrections, all recorded here: library
  PKCS#8 parsing (with a test-gated v1 fallback), the fourth source read site
  (`scan_classmap_file`), refusal of `--emit-record` for generated entries, and
  canonicalization of `source_root` on both build and verify. Final sign-off
  after the PKCS#8 resolution, with the OID/length validation reserve above.

**Consensus final: 4/4 approved on 2026-12-04.**

## Full review (2026-12-05, via Ollama)

The complete P0/P1 diff was reviewed independently by **GLM 5.3 Flash**,
**MiniMax M3.1 Flash**, **Mistral Large 4** and **GLM 5.4**. The core
DSSE/Ed25519, subject binding, canonical record handling, keyring policy and
offline verification were accepted by all four; no bypass was found.

Confirmed corrections implemented after that review:

- CLI parse errors now exit `5` (usage), and an unreadable private key at
  `attest` is distinguished from a malformed key.
- `sources` now includes every read-time source, including Composer
  classmap-scanned files outside the OPcache manifest.
- The default source root widens to cover ancestor config files the build read
  (for example a parent `.php-version` or `composer.json`).
- Sidecar names append `.build.json`/`.attest.json` instead of replacing a
  dotted binary extension, so `app` and `app.bin` cannot collide.
- Archive digests are length-framed; options are captured after INI
  normalization; the backfilled `elephc.toml` joins the emission re-hash.
- The PKCS#8 v1 fallback zeroizes its DER, base64 body and seed.
- Verification rejects a source symlink that resolves outside the requested
  root.
- `help` is documented; the manifest snapshot lookup is canonicalized; the
  `elephc.lock` and `compiler.build_id` wording is now precise.

Two review findings were false positives: the executable/cdylib bridge-input
capture is present (the `bridge_provenance_is_recorded` test passes), and P0
v1 records already emitted `"version": null`, so no `version` default is
needed (`v1_records_remain_canonical` passes).

## Second full review (2026-12-05, via Ollama)

The final diff, including `keygen` and `build --sign-key`, was reviewed again
by the same four models. All four returned **APPROVE WITH COMMENTS**; no
verification bypass was found. Corrections implemented after this round:

- `attest --out` and `build --sign-out` refuse to overwrite the artifact, the
  record or the private key through normalized destination comparison.
- `keygen` uses the same normalized comparison, so `x` and `./x` are rejected
  instead of replacing the private key with the public key.
- `coverage.user_archives` now states that user `--link` archives are not
  hashed (`not-covered`, or `not-included` for a staticlib).
- A widened source root no longer backfills an unrelated root `elephc.toml`;
  a genuine direct-caller backfill is marked `config: "read-time+backfill"`.
- `build --sign-key` preflights the key before compiling and accepts
  `--allow-insecure-key-permissions` for a non-secret CI mount.
- A malformed extra DSSE signature no longer rejects an envelope whose valid
  signature verifies; Unix backslash filenames are preserved; the `brand`
  module doc comment is no longer attached to `attestation`; `--source-root`
  rejects a `-`-prefixed value; help wording is scoped correctly.
- Tests added for output collisions, keygen path collisions, key preflight,
  malformed extra signatures, user-archive coverage, manifest backfill and
  Unix backslashes.

The review's Cargo.lock finding was an artifact of the review prompt excluding
`Cargo.lock`; the branch itself updates it. The `link_inputs` and v1
`version` questions were re-checked against the code and remain false
positives.

## Third full review (2026-12-05, via Ollama)

The final post-quantum diff, including dual SHA-256/SHA-384 digests,
`--require-algorithm` and keyring algorithm metadata, was reviewed by **GLM 5.3
Flash**, **MiniMax M3.1 Flash**, **Mistral Large 4**, **GLM 5.4** and **Kimi
K3.1 Pro**. All five returned **APPROVE WITH COMMENTS**; no verification bypass
or P0/P1 issue was found. Corrections implemented after that round:

- `verify --source-root` now recomputes and checks each v3 input's SHA-384 as
  well as SHA-256 and size; v1/v2 records remain SHA-256-only.
- Direct `--key` and keyring candidates are merged by recomputed key id with
  the strictest policy, so a revoked or expired keyring entry cannot be
  bypassed by also passing the same key directly.
- v3 record validation now requires complete linked provenance (kind, size,
  SHA-256 and SHA-384), runtime provenance, a matched compiler digest pair, and
  lowercase hexadecimal digest lengths.
- Compiler SHA-256/SHA-384 are computed from one executable read.
- `--export-in-toto` refuses to overwrite the default record sidecar, direct
  keys, the keyring, or keyring-resolved public keys; `attest --out` refuses the
  default record sidecar too.
- `--require-algorithm` uses any-of matching against the signed statement's
  algorithm instead of the verifier constant.
- Non-UTF-8 input paths are rejected instead of lossily re-encoded.
- `--sign-key=-…` and `--sign-out=-…` are rejected consistently with their
  split forms; `keygen` help and the runtime digest docs are corrected.

The `--define` "verbatim secret" finding was a false positive: `--define` takes
a bare symbol name, not `NAME=VALUE`. The Cargo.lock finding was again an
artifact of excluding the lock file from the review prompt.

## Verification ledger

Filled by `elephc-pqo5.8` after implementation. No full local suite by default.

- 2026-12-04: TDD scaffolding and P0 modules written; `cargo check --lib`
  passed.
- 2026-12-05: `cargo test --lib attestation::` passed 31/31 unit tests
  (DSSE PAE vector, v1/v2 Ed25519 fixtures, canonical record, path safety,
  read-time hashing, emission rehash, CLI parsing, key permissions, and the
  Composer-root discovery test).
- 2026-12-05: `cargo test --test integration attestation_tests::` passed
  10/10 end-to-end tests: round-trip, deterministic records, tampered binary
  (exit 2), wrong key (1), modified source (4), missing attestation (5),
  external record mismatch (3), key permissions, no execution during verify,
  and rejection of `--emit-record` with `--emit-asm`.
- 2026-12-05: `cargo build` passed; the only warnings are the pre-existing
  workspace-manifest `unused_workspace_dependencies` and `redundant_homepage`
  warnings, not attestation code.
- 2026-12-05: `trail check` reports no conflicts. It notes expected branch
  overlap on `Cargo.toml`/`Cargo.lock` with Vincenzo's
  `refactor/memoir-extraction` and `feat/strict-mode` branches; the dependency
  additions are isolated to the compiler CLI.
- 2026-12-05: `git diff --check` is clean.
- 2026-12-05: `examples/signed-build/run.sh` passed with the built
  `target/debug/elephc`: build → attest → verify, two sources checked. The
  disposable keys and artifacts were removed afterwards.
- 2026-12-05: TDD found one real project-discovery gap: a Composer project with
  an entry under `src/` and no `elephc.toml` would have placed the root
  `composer.json` outside the record. `source_root` now takes the higher of the
  nearest `elephc.toml` and `composer.json` ancestors, with a unit test. A
  `verify --json` assertion was also added to the round-trip test.
- 2026-12-05: final integration rerun passed 10/10 with both refinements
  (`--json` included). The final focused unit suite passed 31/31 after the
  Composer-root test addition. `elephc-pqo5.8` is verified and closed.
- 2026-12-05: P1 dependency provenance implemented (`elephc-zdpb.1`): record
  schema v2 adds `runtime` and native/bridge dependency hashes, preserves v1
  parsing, and rejects `--emit-record` with `--emit phpext`. Verification is
  green: 32/32 attestation unit tests, 1/1 `build_record` native/runtime test,
  and 11/11 end-to-end integration tests (runtime hash and a real bridge entry
  included).
- 2026-12-05: P1 keyring implemented and verified (`elephc-zdpb.2`): TOML
  trusted-key file, multiple keys/rotation, key-id pins, validity windows,
  revocation and `--at`. Verification is green: 37/37 attestation unit tests
  and 11/11 end-to-end tests (keyring rotation, expiry, historical `--at` and
  revocation included).
- 2026-12-05: P1 in-toto export implemented (`elephc-zdpb.3`, partial):
  `verify --export-in-toto` writes an in-toto Statement v1 after a successful
  check; docs and an integration assertion are added. Integration is green at
  11/11.
- 2026-12-05: P1 external signature implemented and verified:
  `verify-statement` verifies a raw 64-byte Ed25519 signature over the exact
  statement bytes; OpenSSL fixture, tamper/wrong-key unit tests and a CLI
  integration case are added. Final verification: 43/43 attestation unit tests
  and 11/11 end-to-end tests. cosign/minisign/ssh-keygen containers remain
  explicitly unsupported as this raw format.
- 2026-12-05: documentation audit completed for P0/P1: the docs index,
  compiling map, output/record section, CLI reference, internal module map and
  attestation limits now match the shipped v2/keyring/in-toto/verify-statement
  behavior.
- 2026-12-05: full-review corrections verified: 46/46 attestation unit tests,
  3/3 `build_record` tests, 16/16 end-to-end tests, and
  `examples/signed-build/run.sh` passed. The manual ancestor-config repro that
  previously failed now emits `entry=sub/src/app.php` with `.php-version` and
  `sub/composer.json` in `config`. `cargo build --bin elephc` is warning-free
  apart from pre-existing workspace manifest warnings.
- 2026-12-05: `keygen` and `build --sign-key` implemented and verified:
  51/51 attestation unit tests, 3/3 `build_record` tests, 18/18 end-to-end
  tests (generated key used for build → attest → verify; one-shot build
  signature verified; existing-key refusal covered). The example now uses
  `elephc keygen`.
- 2026-12-05: second-review corrections verified: 53/53 attestation unit
  tests, 4/4 `build_record` tests, 19/19 end-to-end tests, and the example
  passed again. `cargo build --bin elephc` remains free of code warnings.
- 2026-12-05: ML-DSA-87 migration implemented and verified: Ed25519
  compatibility removed, DSSE/statement v3, `ML-DSA-87:SHA256:` key ids,
  ML-DSA-only keygen/attest/verify/verify-statement.
- 2026-12-05: dual digest and policy hardening implemented: v3 records carry
  SHA-256+SHA-384 for inputs, linked archives, runtime and compiler; statements
  carry both subject and record digests; `--require-algorithm` and keyring
  `algorithm = "ML-DSA-87"` are enforced. Focused evidence: 53/53 attestation
  unit tests, 4/4 `build_record` tests, 19/19 end-to-end tests and the example.
- 2026-12-05: third-review corrections verified: 58/58 attestation unit tests,
  4/4 `build_record` tests, 19/19 end-to-end tests and the example. The full
  `cargo test --lib` run reported 5025 passed and 11 failed; all 11 failures are
  in `runtime_cache`, `monitor` and `linker::bridges` and come from another
  session rebuilding the shared Cargo target while the suite ran (the test
  executable disappears under `current_exe()`). Each group passed when rerun
  alone: 27/27 runtime-cache, 3/3 monitor and 1/1 bridge-metadata tests.
- 2026-12-05: third full review by five Ollama models (GLM 5.3 Flash, MiniMax
  M3.1 Flash, Mistral Large 4, GLM 5.4, Kimi K3.1 Pro): all five returned
  APPROVE WITH COMMENTS, no P0/P1 bypass. The corrections above (source SHA-384
  re-hash, key policy merge, strict v3 provenance, single compiler read, output
  guards, statement-algorithm policy) were applied.
- 2026-12-05: post-quantum migration selected as `elephc-djdy` and implemented
  with ML-DSA-87 as the only attestation signature. Ed25519 attestation
  compatibility was removed; SHA-384/dual digests remain a follow-up in
  `.plans/post-quantum-attestations.md`.
- 2026-12-05: `trail check` currently reports 20 **lexical false positives**
  from generic "write"/"byte"/"runtime" phrases in the P0/P1 docs and comments
  (for example the "write files explicitly" runtime learning). None of the
  cited rules applies to this feature; the reason will be included in the P1
  commit message and PR description rather than reworded away.
