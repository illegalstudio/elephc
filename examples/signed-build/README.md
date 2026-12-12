# Signed build

This example emits a deterministic build record, signs the final binary with a
throwaway ML-DSA-87 key, and verifies the attestation offline.

```bash
./run.sh
```

The script generates a throwaway ML-DSA-87 pair in a temporary
`ELEPHC_KEY_DIR` (never `~/.config`), builds `main.php` with `--emit-record`
and an explicit `--source-root .`, signs the result with `attest sign` reading
`ELEPHC_SIGNING_KEY`, and verifies it with `attest verify` reading
`ELEPHC_TRUST`. It does not execute the binary during verification. In a real
release, keep the private key in a secret store, put `key`/`trust` under
`[attestation]` in `elephc.toml` (or use the environment variables), run
`codesign`/notarize before `attest sign` on macOS, and publish the public key
out-of-band.

## Why the explicit source root

The build record stores paths relative to a source root. Without `--source-root
.`, that root defaults to the higher of the nearest `elephc.toml` and
`composer.json` ancestors above the entry, widened to cover ancestor config
files the build actually reads. Inside a larger checkout, a `composer.json` in a
parent directory therefore moves the root above `examples/signed-build`, and the
recorded paths become `signed-build/main.php` and friends; `attest verify
--sources .` then resolves those paths under the example directory again,
failing with exit `4`. `--source-root .` pins the record to this directory, so
the example verifies from here regardless of what a parent directory contains.
It must contain every source and config input the build reads; this example
reads only its own `main.php`, `lib.php`, `elephc.toml` and `.php-version`.

The example also ships its own `.php-version`, so PHP-profile discovery stops
here and an ancestor pin does not change the profile the example is built with.
The bare `main.php` entry currently makes discovery inspect only this directory,
so the local pin is what keeps the example correct once discovery ascends again.

Verified by placing a temporary `composer.json` (`{}`) and a temporary
`examples/.php-version` (`8.3`) in `examples/`, running `./run.sh` from the
repository root, and confirming the record still lists only `main.php`,
`lib.php`, `elephc.toml` and `.php-version`, its `php_version` is the example's
`8.5` pin, and verification succeeds.
