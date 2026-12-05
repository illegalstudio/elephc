//! Purpose:
//! Generates the Ed25519 key pair used by build attestations and writes it in
//! the PKCS#8/SPKI PEM forms the `attest` and `verify` commands already load.
//!
//! Called from:
//! - `crate::attestation::cli::run_keygen`.
//!
//! Key details:
//! - The private key is staged with 0600 permissions; the public key is normal
//!   output and is safe to publish.
//! - Existing destinations are refused unless `--force` is explicit.
//! - Key material is zeroized; no passphrases or OpenSSL shell-outs are used.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ed25519_dalek::pkcs8::spki::der::pem::LineEnding;
use ed25519_dalek::pkcs8::{EncodePrivateKey, EncodePublicKey};
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

use super::crypto;
use super::{EXIT_OK, EXIT_USAGE};

/// Generates one key pair and returns its process exit code.
pub(crate) fn run(out: Option<&str>, public_out: Option<&str>, force: bool) -> i32 {
    let private_path = out.map(PathBuf::from).unwrap_or_else(|| PathBuf::from("build.key"));
    let public_path = public_out
        .map(PathBuf::from)
        .unwrap_or_else(|| public_path_for(&private_path));
    if private_path == public_path {
        eprintln!("error: the private and public key paths must differ");
        return EXIT_USAGE;
    }
    if let Err(error) = ensure_absent(&private_path, force) {
        eprintln!("error: {error}");
        return EXIT_USAGE;
    }
    if let Err(error) = ensure_absent(&public_path, force) {
        eprintln!("error: {error}");
        return EXIT_USAGE;
    }
    if let Err(error) = write_pair(&private_path, &public_path) {
        eprintln!("error: {error}");
        return EXIT_USAGE;
    }
    println!(
        "Generated Ed25519 key pair (private {}, public {})",
        private_path.display(),
        public_path.display()
    );
    EXIT_OK
}

/// Writes the generated pair to the two destinations.
fn write_pair(private_path: &Path, public_path: &Path) -> Result<(), String> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(&mut seed[..])
        .map_err(|error| format!("cannot obtain random bytes for the key: {error}"))?;
    let key = SigningKey::from_bytes(&*seed);
    let private_pem = key
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|error| format!("cannot encode the private key: {error}"))?;
    let public_pem = key
        .verifying_key()
        .to_public_key_pem(LineEnding::LF)
        .map_err(|error| format!("cannot encode the public key: {error}"))?;
    ensure_parent(private_path)?;
    ensure_parent(public_path)?;
    crate::pipeline::write_private_artifact(private_path, private_pem.as_bytes())
        .map_err(|error| format!("cannot write private key '{}': {error}", private_path.display()))?;
    if let Err(error) = crate::pipeline::write_artifact(public_path, public_pem.as_bytes()) {
        return Err(format!(
            "cannot write public key '{}': {error}; the private key remains at '{}'",
            public_path.display(),
            private_path.display()
        ));
    }
    println!("  private: {} (0600)", private_path.display());
    println!("  public:  {}", public_path.display());
    println!("  key id:  {}", crypto::key_id(&key.verifying_key()));
    Ok(())
}

/// Returns the default public path for a private key path.
fn public_path_for(private: &Path) -> PathBuf {
    if private.extension().and_then(|extension| extension.to_str()) == Some("key") {
        return private.with_extension("pub");
    }
    let mut name = private.as_os_str().to_os_string();
    name.push(".pub");
    PathBuf::from(name)
}

/// Creates the destination directory when it does not exist.
fn ensure_parent(path: &Path) -> Result<(), String> {
    let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) else {
        return Ok(());
    };
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create '{}': {error}", parent.display()))
}

/// Refuses an existing destination unless replacement was explicitly requested.
fn ensure_absent(path: &Path, force: bool) -> Result<(), String> {
    if force {
        return Ok(());
    }
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!(
            "'{}' already exists; use --force to replace it",
            path.display()
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "cannot inspect '{}': {error}",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins keygen path derivation and replacement refusal.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Returns a process-unique scratch directory.
    fn scratch(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "elephc_keygen_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Derives `build.pub` from `build.key` and appends otherwise.
    #[test]
    fn public_path_derivation_is_stable() {
        assert_eq!(
            public_path_for(Path::new("keys/build.key")),
            PathBuf::from("keys/build.pub")
        );
        assert_eq!(
            public_path_for(Path::new("keys/custom")),
            PathBuf::from("keys/custom.pub")
        );
    }

    /// Refuses an existing destination without `--force`.
    #[test]
    fn existing_destinations_are_refused() {
        let dir = scratch("exists");
        let path = dir.join("build.key");
        fs::write(&path, "occupied").expect("write existing file");
        assert!(ensure_absent(&path, false).is_err());
        assert!(ensure_absent(&path, true).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Generates a pair that the existing key loader accepts.
    #[test]
    fn generated_pair_round_trips_through_the_loader() {
        let dir = scratch("roundtrip");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        write_pair(&private, &public).expect("generate pair");
        let private_pem = fs::read_to_string(&private).expect("read private");
        let public_pem = fs::read_to_string(&public).expect("read public");
        let private_key = crypto::parse_private_key(&private_pem).expect("parse private");
        let public_key = crypto::parse_public_key(&public_pem).expect("parse public");
        assert_eq!(private_key.key_id(), public_key.key_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&private)
                .expect("private metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
