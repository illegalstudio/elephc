---
title: "Bridge bundles"
description: "How bridge archives are packed per target, published with a release, verified and cached for the CLI and the Rust library."
sidebar:
  order: 23
---

A program that uses PDO, cURL, XML, hashing or another optional capability links a
**bridge**: a Rust static archive (`libelephc_<name>.a`) built for its target. The
release tarball carries the host's bridges next to the binary. A **bridge bundle**
carries the bridges of one target on their own, so a Rust program that embeds the
compiler, or a compiler building for another target, can get them without a source
checkout.

## What a bundle is

`elephc-bridges-v<version>-<target>.tar.gz` is a gzip tar with one top-level directory,
`elephc-bridges-v<version>-<target>/`, holding:

| Path | Content |
|---|---|
| `manifest.json` | Always the first entry. Format version, elephc version, compiler build id, target, the bridges and every file with its size and SHA-256. |
| `lib/*.a` | The bridge archives. |
| `notices/<name>/...` | License notices of data the archives embed (mbstring, fileinfo). |

The host targets (`macos-aarch64`, `linux-x86_64`, `linux-aarch64`) carry every bridge of
the table in `src/linker/bridges.rs`, plus the curl-aware magician build. The iOS
targets carry the bridges `ci-build-ios.yml` cross-builds, declared once as
`IOS_BRIDGE_LIBS` in `src/linker/bundle_contents.rs`; a gate test holds that workflow to
exactly that list, and another requires the release to build its iOS archives through it. A library build for iOS that needs another
bridge fails with a missing-bridge error saying the bridge is not built for the target.

The manifest (format 1, `src/bundles/manifest.rs`), where `<version>` stands for the
compiler release the bundle belongs to:

```json
{
  "format": 1,
  "elephc_version": "<version>",
  "compiler_build_id": "1f3c...",
  "target": "linux-x86_64",
  "bridges": [
    { "bridge": "crypto", "lib_name": "elephc_crypto",
      "archive": "lib/libelephc_crypto.a", "native_packages": [] }
  ],
  "files": [
    { "path": "lib/libelephc_crypto.a", "size": 12345678, "sha256": "..." }
  ]
}
```

`compiler_build_id` is `ELEPHC_RUNTIME_BUILD_ID`, the digest `build.rs` computes over every
Rust source under `src/`. Two compilers built from the same sources have the same id,
whatever the machine or the profile; any change to `src/` gives another one. A bundle is
accepted only by a compiler with the same version and build id, for the same target, and
only when it carries every archive that compiler expects for that target.

## Release

`release.yml` packs and publishes the bundles:

1. Each host build job runs the freshly built compiler: `elephc bridges pack --target
   <target> --archives target/release ...`. Packing fails when an archive the target
   needs is missing. The tar is deterministic: sorted entries, zero timestamps and owners,
   fixed modes.
2. `build-ios` runs `ci-build-ios.yml` in the release profile on the version-bump commit,
   cross-building the iOS set for `aarch64-apple-ios` and `aarch64-apple-ios-sim`; then
   `pack-ios-bundles` packs each with the released macOS compiler, so the manifest names the
   same build.
3. `index-bundles` runs `elephc bridges index` over the five bundles, writing
   `elephc-bridges-v<version>.json` (the release index) and
   `elephc-bridges-v<version>-SHA256SUMS`, and attests the bundles and the index with
   build provenance.
4. `verify-artifact` runs `scripts/verify-bridge-bundle.sh` on each host: the released
   compiler fetches its bundle from a `file://` mirror into an empty cache, every archive of
   the tarball must be byte-identical to the bundle's copy, and a `--with-crypto` probe
   must link with the compiler alone in an empty directory.

Pull request CI never runs these jobs, so run the same workflow as a dry run on the release
candidate before tagging it: `gh workflow run release.yml --ref main`. Its `source` job takes
the dispatched commit and the version its `Cargo.toml` declares; the host builds,
`build-ios`, `pack-ios-bundles`, `index-bundles` and `verify-artifact` then run as for a tag,
without signing the macOS binary or attesting the bundles. `verify-ci`, `prepare`, `release`
and `publish-crates` run only for a tag, so a dry run pushes and publishes nothing: its
tarballs, bundles and index stay artifacts of its own run. `tests/release_workflow_tests.rs`
holds the workflow to that split.

The release index:

```json
{
  "format": 1,
  "elephc_version": "<version>",
  "compiler_build_id": "1f3c...",
  "bundles": {
    "linux-x86_64": { "file": "elephc-bridges-v<version>-linux-x86_64.tar.gz",
                      "size": 98765432, "sha256": "..." }
  }
}
```

## Fetching and the cache

`src/bundles/fetch.rs` installs a bundle under `<cache>/v<version>/<target>/`. The cache
root is `ELEPHC_BRIDGE_CACHE`, else `$XDG_CACHE_HOME/elephc/bridges`
(`~/.cache/elephc/bridges`). The assets come from `ELEPHC_BRIDGE_BUNDLE_URL`, else the
version's GitHub release; `https://` and `file://` locations are accepted.

1. An installed bundle is used as is: `receipt.json` present, manifest valid for this
   compiler and target, every listed file present with its size. Digests were checked at
   installation and are not recomputed on every use.
2. Offline (`ELEPHC_BRIDGE_OFFLINE`, `Bridges::Offline`), a missing bundle is an error whose
   recovery is `elephc bridges fetch --target <target>`.
3. Otherwise, under an advisory lock (`<cache>/locks/v<version>-<target>.lock`), the
   compiler reads the release index: the one embedded in the build when the release
   provides `release/bridge-bundles.json` before publishing the crate (`build.rs`), else
   the index downloaded next to the bundles. An embedded index that does not parse is an
   error, not a reason to trust the downloaded one. An index naming another version or build id
   stops here, before the large download: the compiler was built from other sources than
   the release. So does an entry whose file is not the target's bundle name, since that
   name becomes a path in the cache and part of the download URL.
4. The bundle is downloaded into `<cache>/downloads/` with its size bounded by the index
   and its SHA-256 checked against it.
5. It is extracted into a staging directory beside the final one. Only regular files
   declared by the manifest are accepted, once each, with the declared size and SHA-256;
   links, devices, undeclared files and paths outside `lib/` and `notices/` are refused.
6. The receipt is written last and the staging directory renamed into place. An earlier,
   unusable installation is moved aside and removed.

`elephc bridges prune` removes other versions' directories (`v` and a version number),
`downloads/` and interrupted staging directories, and leaves every other entry of the cache
root alone, since that root may be a shared directory. Every installation holds `<cache>/locks/cache.lock` shared and prune
holds it exclusively, so prune waits (up to a minute) for installations in other processes
instead of removing their download or staging directory.

## Who uses a bundle

| Caller | When |
|---|---|
| `Bridges::Auto` (library) | A compiler without its source tree (a published crate), or any target other than the host: fetched on first need. |
| `Bridges::Release` / `Bridges::Offline` (library) | Always, with or without downloads. |
| `Compiler::fetch_bridges` (library) | Ahead of a build, for example in a `build.rs` that links a static library's bridges itself. |
| `elephc build` | Only an installed bundle: searched before the directories next to the binary for another target, after them for the host. |
| `elephc bridges fetch` | Installs one explicitly. |

The library resolves the bundle lazily: `BridgeLocator::Bundle` in `src/linker/locator.rs`
calls `bundles::ensure` the first time the compilation needs an archive and keeps the
result for the rest of that compilation, so a program that links no bridge never touches
the cache or the network.
