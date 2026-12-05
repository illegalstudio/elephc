//! Purpose:
//! End-to-end tests for deterministic build records and DSSE/Ed25519
//! attestation/verification.
//!
//! Called from:
//! - `cargo test --test integration attestation_tests::` through the shared
//!   integration test binary.
//!
//! Key details:
//! - Each scenario owns a scratch project and a private cache root; the runtime
//!   object cache is shared through `crate::shared_runtime_cache_dir`.
//! - Private-key fixtures are copied to the scratch project and chmodded 0600
//!   because git does not preserve private-key permissions.
//! - The suite never executes the attested binary except when a test is about
//!   the artifact's own behavior.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const KEY_A: &str = include_str!("fixtures/attestation/ed25519-v1-a.pem");
const PUB_A: &str = include_str!("fixtures/attestation/ed25519-v1-a.pub.pem");
const PUB_B: &str = include_str!("fixtures/attestation/ed25519-v1-b.pub.pem");

/// Returns the cargo-built `elephc` binary.
fn elephc_bin() -> String {
    std::env::var("CARGO_BIN_EXE_elephc").unwrap_or_else(|_| {
        let mut path = std::env::current_exe().expect("resolve current test binary");
        path.pop();
        if path.ends_with("deps") {
            path.pop();
        }
        path.join("elephc").to_string_lossy().into_owned()
    })
}

/// Returns a process-unique scratch project.
fn scratch(label: &str) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "elephc_attestation_e2e_{}_{}_{}_{}",
        label,
        std::process::id(),
        id,
        stamp
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch project");
    dir
}

/// Base command with an isolated cache root and the shared runtime cache.
fn command(dir: &Path) -> Command {
    let mut command = Command::new(elephc_bin());
    command
        .current_dir(dir)
        .env("XDG_CACHE_HOME", dir.join("cache-root"))
        .env("ELEPHC_RUNTIME_CACHE_DIR", crate::shared_runtime_cache_dir());
    command
}

/// Writes the default PHP fixture.
fn write_main(dir: &Path, source: &str) {
    fs::write(dir.join("main.php"), source).expect("write main.php");
}

/// Copies the test private key with the required 0600 mode.
fn write_private_key(dir: &Path) -> PathBuf {
    let path = dir.join("build.key");
    fs::write(&path, KEY_A).expect("write private key");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .expect("chmod private key");
    }
    path
}

/// Writes the matching public key.
fn write_public_key(dir: &Path, name: &str, pem: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, pem).expect("write public key");
    path
}

/// Builds `main.php` with `--emit-record`.
fn build_record(dir: &Path) -> Output {
    command(dir)
        .args(["build", "--quiet", "--emit-record", "main.php"])
        .env("ELEPHC_BUILD_ID", "attestation-test")
        .output()
        .expect("run elephc build")
}

/// Signs the final artifact and its record.
fn attest(dir: &Path, key: &Path) -> Output {
    command(dir)
        .args(["attest", "main", "--record", "main.build.json", "--key"])
        .arg(key)
        .output()
        .expect("run elephc attest")
}

/// Verifies the default attestation against the default public key.
fn verify(dir: &Path, pub_key: &Path, source_root: bool) -> Output {
    let mut command = command(dir);
    command
        .args(["verify", "main", "--attestation", "main.attest.json", "--key"])
        .arg(pub_key);
    if source_root {
        command.args(["--source-root", "."]);
    }
    command.output().expect("run elephc verify")
}

/// Asserts a command succeeded with a useful failure message.
fn assert_success(output: &Output, label: &str) {
    assert!(
        output.status.success(),
        "{label} failed: status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Asserts a command failed with the exact stable exit code.
fn assert_code(output: &Output, code: i32, label: &str) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{label}: expected exit {code}, got {:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Builds, attests and verifies one tiny program.
#[test]
fn record_attest_verify_roundtrip() {
    let dir = scratch("roundtrip");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let key = write_private_key(&dir);
    let public = write_public_key(&dir, "build.pub", PUB_A);

    let build = build_record(&dir);
    assert_success(&build, "build --emit-record");
    let record_text = fs::read_to_string(dir.join("main.build.json")).expect("read record");
    let record: serde_json::Value = serde_json::from_str(&record_text).expect("parse record");
    assert_eq!(record["schema"], "elephc.build-record/v2");
    assert_eq!(record["source_root"], ".");
    assert_eq!(record["entry"], "main.php");
    assert_eq!(
        record["runtime"]["sha256"].as_str().expect("runtime hash").len(),
        64
    );
    assert!(record["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .any(|source| source["path"] == "main.php"));

    let attest = attest(&dir, &key);
    assert_success(&attest, "attest");
    assert!(dir.join("main.attest.json").is_file());

    let verify = verify(&dir, &public, true);
    assert_success(&verify, "verify");
    assert!(
        String::from_utf8_lossy(&verify.stdout).contains("Verified 'main'"),
        "{}",
        String::from_utf8_lossy(&verify.stdout)
    );

    let json = command(&dir)
        .args([
            "verify",
            "main",
            "--attestation",
            "main.attest.json",
            "--key",
        ])
        .arg(&public)
        .args(["--source-root", ".", "--json"])
        .output()
        .expect("run elephc verify --json");
    assert_success(&json, "verify --json");
    let report: serde_json::Value =
        serde_json::from_slice(&json.stdout).expect("parse verify JSON");
    assert_eq!(report["valid"], true);
    assert_eq!(report["sources_checked"], 1);
    let key_id = report["key_id"]
        .as_str()
        .expect("verified key id")
        .to_string();
    let pinned = command(&dir)
        .args([
            "verify",
            "main",
            "--attestation",
            "main.attest.json",
            "--key",
        ])
        .arg(&public)
        .args(["--require-key"])
        .arg(&key_id)
        .output()
        .expect("verify with required key");
    assert_success(&pinned, "required key");
    let wrong_pin = command(&dir)
        .args([
            "verify",
            "main",
            "--attestation",
            "main.attest.json",
            "--key",
        ])
        .arg(&public)
        .args(["--require-key", "SHA256:0000000000000000000000000000000000000000000000000000000000000000"])
        .output()
        .expect("verify with wrong required key");
    assert_code(&wrong_pin, 1, "wrong required key");

    fs::write(dir.join("other.pub"), PUB_B).expect("write rotation key");
    fs::write(
        dir.join("keys.toml"),
        "[[key]]\npath = \"build.pub\"\n[[key]]\npath = \"other.pub\"\n",
    )
    .expect("write keyring");
    let keyring = command(&dir)
        .args(["verify", "main", "--keyring", "keys.toml"])
        .output()
        .expect("verify with keyring");
    assert_success(&keyring, "keyring verify");

    fs::write(
        dir.join("expired.toml"),
        "[[key]]\npath = \"build.pub\"\nnot_before = 0\nnot_after = 1\n",
    )
    .expect("write expired keyring");
    let expired = command(&dir)
        .args(["verify", "main", "--keyring", "expired.toml"])
        .output()
        .expect("verify with expired keyring");
    assert_code(&expired, 1, "expired keyring");
    let historical = command(&dir)
        .args([
            "verify",
            "main",
            "--keyring",
            "expired.toml",
            "--at",
            "0",
        ])
        .output()
        .expect("verify at historical time");
    assert_success(&historical, "historical keyring window");

    fs::write(
        dir.join("revoked.toml"),
        "[[key]]\npath = \"build.pub\"\nrevoked = true\n",
    )
    .expect("write revoked keyring");
    let revoked = command(&dir)
        .args(["verify", "main", "--keyring", "revoked.toml"])
        .output()
        .expect("verify with revoked keyring");
    assert_code(&revoked, 1, "revoked keyring");

    let exported = command(&dir)
        .args(["verify", "main", "--key"])
        .arg(&public)
        .args(["--export-in-toto", "statement.json"])
        .output()
        .expect("verify with in-toto export");
    assert_success(&exported, "in-toto export");
    let statement: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("statement.json")).expect("read statement"),
    )
    .expect("parse statement");
    assert_eq!(statement["_type"], "https://in-toto.io/Statement/v1");
    assert_eq!(
        statement["predicateType"],
        "https://elephc.dev/attestation/build/v1"
    );
    assert_eq!(
        statement["subject"][0]["digest"]["sha256"]
            .as_str()
            .expect("subject digest")
            .len(),
        64
    );

    fs::write(
        dir.join("statement.json"),
        include_bytes!("fixtures/attestation/statement.json"),
    )
    .expect("write detached statement");
    fs::write(
        dir.join("statement.sig"),
        include_bytes!("fixtures/attestation/statement.sig"),
    )
    .expect("write detached signature");
    let detached = command(&dir)
        .args(["verify-statement", "statement.json", "--signature"])
        .arg("statement.sig")
        .arg("--key")
        .arg(&public)
        .output()
        .expect("verify detached statement");
    assert_success(&detached, "detached statement signature");

    let record: serde_json::Value = serde_json::from_str(&record_text).expect("parse record");
    fs::write(
        dir.join("pretty.build.json"),
        serde_json::to_vec_pretty(&record).expect("pretty record"),
    )
    .expect("write pretty record");
    let non_canonical = command(&dir)
        .args([
            "attest",
            "main",
            "--record",
            "pretty.build.json",
            "--key",
        ])
        .arg(&key)
        .output()
        .expect("attest non-canonical record");
    assert_code(&non_canonical, 3, "non-canonical record");

    let _ = fs::remove_dir_all(&dir);
}

/// `elephc keygen` creates a pair that the attestation flow accepts.
#[test]
fn keygen_creates_a_usable_pair() {
    let dir = scratch("keygen");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let generated = command(&dir)
        .args(["keygen", "--out", "build.key"])
        .output()
        .expect("run keygen");
    assert_success(&generated, "keygen");
    let private = dir.join("build.key");
    let public = dir.join("build.pub");
    assert!(private.is_file());
    assert!(public.is_file());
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
    assert_success(&build_record(&dir), "build");
    assert_success(&attest(&dir, &private), "attest with generated key");
    let verify = verify(&dir, &public, true);
    assert_success(&verify, "verify with generated key");

    let refused = command(&dir)
        .args(["keygen", "--out", "build.key"])
        .output()
        .expect("keygen without force");
    assert_code(&refused, 5, "keygen existing files");
    let forced = command(&dir)
        .args(["keygen", "--out", "build.key", "--force"])
        .output()
        .expect("keygen with force");
    assert_success(&forced, "keygen --force");
    let _ = fs::remove_dir_all(&dir);
}

/// `--sign-key` implies a record and signs the final build artifact.
#[test]
fn build_sign_key_signs_the_final_artifact() {
    let dir = scratch("build-sign");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let key = write_private_key(&dir);
    let public = write_public_key(&dir, "build.pub", PUB_A);
    let build = command(&dir)
        .args([
            "build",
            "--quiet",
            "--sign-key",
        ])
        .arg(&key)
        .arg("main.php")
        .output()
        .expect("build with --sign-key");
    assert_success(&build, "build --sign-key");
    assert!(dir.join("main.build.json").is_file());
    assert!(dir.join("main.attest.json").is_file());
    assert!(
        String::from_utf8_lossy(&build.stderr).contains("--sign-key signed the artifact"),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let verify = verify(&dir, &public, true);
    assert_success(&verify, "verify build-time attestation");
    let _ = fs::remove_dir_all(&dir);
}

/// Command-line parse failures use the documented usage exit code.
#[test]
fn parse_errors_exit_5() {
    let dir = scratch("usage");
    let missing_binary = command(&dir)
        .args(["verify"])
        .output()
        .expect("verify without arguments");
    assert_code(&missing_binary, 5, "verify without arguments");
    let unknown_option = command(&dir)
        .args(["verify", "main", "--unknown"])
        .output()
        .expect("verify with an unknown option");
    assert_code(&unknown_option, 5, "verify with an unknown option");
    let missing_key = command(&dir)
        .args(["attest", "main"])
        .output()
        .expect("attest without a record");
    assert_code(&missing_key, 5, "attest without required flags");
    let _ = fs::remove_dir_all(&dir);
}

/// Records are deterministic when the compiler and build label are pinned.
#[test]
fn records_are_deterministic_across_two_builds() {
    let dir = scratch("deterministic");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let first = build_record(&dir);
    assert_success(&first, "first build");
    let first_bytes = fs::read(dir.join("main.build.json")).expect("first record");
    let second = build_record(&dir);
    assert_success(&second, "second build");
    let second_bytes = fs::read(dir.join("main.build.json")).expect("second record");
    assert_eq!(
        first_bytes, second_bytes,
        "the same inputs must produce byte-identical records"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A linked bridge appears in the record with its archive digest.
#[test]
fn bridge_provenance_is_recorded() {
    let dir = scratch("bridge");
    write_main(
        &dir,
        "<?php $value = $argv[1] ?? 'x'; echo hash('sha256', $value), \"\\n\";",
    );
    let build = build_record(&dir);
    assert_success(&build, "bridge build with record");
    let record: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("main.build.json")).expect("read record"),
    )
    .expect("parse record");
    let bridges = record["linked"]
        .as_array()
        .expect("linked")
        .iter()
        .filter(|entry| entry["kind"] == "bridge")
        .collect::<Vec<_>>();
    assert!(
        !bridges.is_empty(),
        "expected at least one bridge entry: {}",
        record["linked"]
    );
    for bridge in bridges {
        assert_eq!(bridge["sha256"].as_str().expect("bridge hash").len(), 64);
        assert!(bridge["size"].as_u64().expect("bridge size") > 0);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A modified artifact is rejected with the artifact exit code.
#[test]
fn tampered_binary_exits_2() {
    let dir = scratch("artifact");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let key = write_private_key(&dir);
    let public = write_public_key(&dir, "build.pub", PUB_A);
    assert_success(&build_record(&dir), "build");
    assert_success(&attest(&dir, &key), "attest");

    let binary = dir.join("main");
    let mut bytes = fs::read(&binary).expect("read binary");
    bytes.push(0);
    fs::write(&binary, bytes).expect("tamper binary");

    let verify = verify(&dir, &public, false);
    assert_code(&verify, 2, "tampered binary");
    let _ = fs::remove_dir_all(&dir);
}

/// A different public key is rejected with the signature/key exit code.
#[test]
fn wrong_key_exits_1() {
    let dir = scratch("wrong-key");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let key = write_private_key(&dir);
    let public = write_public_key(&dir, "other.pub", PUB_B);
    assert_success(&build_record(&dir), "build");
    assert_success(&attest(&dir, &key), "attest");

    let verify = verify(&dir, &public, false);
    assert_code(&verify, 1, "wrong key");
    let _ = fs::remove_dir_all(&dir);
}

/// A modified source is rejected with the source exit code.
#[test]
fn source_mismatch_exits_4() {
    let dir = scratch("source");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let key = write_private_key(&dir);
    let public = write_public_key(&dir, "build.pub", PUB_A);
    assert_success(&build_record(&dir), "build");
    assert_success(&attest(&dir, &key), "attest");

    write_main(&dir, "<?php echo \"changed\\n\";");
    let verify = verify(&dir, &public, true);
    assert_code(&verify, 4, "modified source");
    let _ = fs::remove_dir_all(&dir);
}

/// A modified config input is rejected with the source exit code.
#[test]
fn config_mismatch_exits_4() {
    let dir = scratch("config");
    write_main(&dir, "<?php echo \"ok\\n\";");
    fs::write(dir.join("elephc.toml"), "[ini]\nmemory_limit = \"64M\"\n")
        .expect("write manifest");
    let key = write_private_key(&dir);
    let public = write_public_key(&dir, "build.pub", PUB_A);
    assert_success(&build_record(&dir), "build");
    assert_success(&attest(&dir, &key), "attest");

    fs::write(dir.join("elephc.toml"), "[ini]\nmemory_limit = \"96M\"\n")
        .expect("modify manifest");
    let verify = verify(&dir, &public, true);
    assert_code(&verify, 4, "modified config");
    let _ = fs::remove_dir_all(&dir);
}

/// A missing attestation is a usage/I/O failure, never a silent success.
#[test]
fn missing_attestation_exits_5() {
    let dir = scratch("unsigned");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let public = write_public_key(&dir, "build.pub", PUB_A);
    assert_success(&build_record(&dir), "build");

    let verify = verify(&dir, &public, false);
    assert_code(&verify, 5, "missing attestation");
    let _ = fs::remove_dir_all(&dir);
}

/// An external record that differs from the embedded bytes is a record failure.
#[test]
fn mismatched_external_record_exits_3() {
    let dir = scratch("record");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let key = write_private_key(&dir);
    let public = write_public_key(&dir, "build.pub", PUB_A);
    assert_success(&build_record(&dir), "build");
    assert_success(&attest(&dir, &key), "attest");

    let changed = fs::read_to_string(dir.join("main.build.json"))
        .expect("record")
        .replace("elephc.build-record/v2", "elephc.build-record/v2 ");
    fs::write(dir.join("changed.build.json"), changed).expect("write changed record");

    let verify = command(&dir)
        .args([
            "verify",
            "main",
            "--attestation",
            "main.attest.json",
            "--key",
        ])
        .arg(&public)
        .args(["--record", "changed.build.json"])
        .output()
        .expect("verify");
    assert_code(&verify, 3, "external record mismatch");
    let _ = fs::remove_dir_all(&dir);
}

/// Over-permissive private keys are refused unless explicitly allowed.
#[test]
fn private_key_permissions_are_enforced() {
    let dir = scratch("permissions");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let key = write_private_key(&dir);
    assert_success(&build_record(&dir), "build");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).expect("chmod 0644");
    }
    let refused = attest(&dir, &key);
    assert_code(&refused, 1, "insecure key");
    let allowed = command(&dir)
        .args(["attest", "main", "--record", "main.build.json", "--key"])
        .arg(&key)
        .arg("--allow-insecure-key-permissions")
        .output()
        .expect("attest with override");
    assert_success(&allowed, "insecure key override");
    let missing = command(&dir)
        .args([
            "attest",
            "main",
            "--record",
            "main.build.json",
            "--key",
            "missing.key",
        ])
        .output()
        .expect("attest with a missing key");
    assert_code(&missing, 5, "missing private key");
    let _ = fs::remove_dir_all(&dir);
}

/// Verification must not execute the artifact.
#[test]
fn verify_does_not_execute_the_artifact() {
    let dir = scratch("no-exec");
    write_main(
        &dir,
        "<?php file_put_contents(__DIR__ . '/ran.txt', 'x'); echo \"ok\\n\";",
    );
    let key = write_private_key(&dir);
    let public = write_public_key(&dir, "build.pub", PUB_A);
    assert_success(&build_record(&dir), "build");
    assert_success(&attest(&dir, &key), "attest");
    let verify = verify(&dir, &public, true);
    assert_success(&verify, "verify");
    assert!(!dir.join("ran.txt").exists(), "verify executed the artifact");
    let _ = fs::remove_dir_all(&dir);
}

/// `--emit-record` is rejected on analysis-only and phpext output paths.
#[test]
fn emit_record_rejects_non_linked_outputs() {
    let dir = scratch("emit-unsupported");
    write_main(&dir, "<?php echo \"ok\\n\";");
    for flag in ["--emit-asm", "--emit-ir", "--check", "--emit"] {
        let mut args = vec!["build", "--emit-record"];
        if flag == "--emit" {
            args.extend(["--emit", "phpext", "main.php"]);
        } else {
            args.extend([flag, "main.php"]);
        }
        let output = command(&dir).args(&args).output().expect("run build");
        assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("--emit-record"),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let sign_check = command(&dir)
        .args([
            "build",
            "--sign-key",
            "build.key",
            "--check",
            "main.php",
        ])
        .output()
        .expect("run --sign-key --check");
    assert!(!sign_check.status.success());
    assert!(
        String::from_utf8_lossy(&sign_check.stderr).contains("--emit-record"),
        "{}",
        String::from_utf8_lossy(&sign_check.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A static library record carries its runtime but no consumer-side archives.
#[test]
fn staticlib_record_omits_consumer_archives() {
    let dir = scratch("staticlib");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let build = command(&dir)
        .args([
            "build",
            "--quiet",
            "--emit-record",
            "--emit",
            "staticlib",
            "main.php",
        ])
        .env("ELEPHC_BUILD_ID", "attestation-test")
        .output()
        .expect("build static library");
    assert_success(&build, "staticlib build");
    let record: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("libmain.a.build.json")).expect("read staticlib record"),
    )
    .expect("parse staticlib record");
    assert_eq!(record["emit"], "staticlib");
    assert_eq!(record["linked"].as_array().expect("linked").len(), 0);
    assert_eq!(record["coverage"]["native_archives"], "not-included");
    assert_eq!(
        record["runtime"]["sha256"]
            .as_str()
            .expect("runtime hash")
            .len(),
        64
    );
    let _ = fs::remove_dir_all(&dir);
}

/// An ancestor config keeps the default record root over the whole project.
#[test]
fn source_root_covers_ancestor_config() {
    let dir = scratch("source-root");
    let project = dir.join("project");
    let sub = project.join("sub");
    fs::create_dir_all(sub.join("src")).expect("create project");
    fs::write(project.join(".php-version"), "8.4\n").expect("write .php-version");
    fs::write(sub.join("composer.json"), "{}").expect("write composer.json");
    fs::write(sub.join("src").join("app.php"), "<?php echo 1;\n").expect("write entry");

    let build = command(&sub)
        .args(["build", "--quiet", "--emit-record", "src/app.php"])
        .env("ELEPHC_BUILD_ID", "attestation-test")
        .output()
        .expect("build with ancestor config");
    assert_success(&build, "ancestor config build");
    let record: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(sub.join("src/app.build.json")).expect("read record"),
    )
    .expect("parse record");
    assert_eq!(record["entry"], "sub/src/app.php");
    let config_paths = record["config"]
        .as_array()
        .expect("config")
        .iter()
        .map(|input| input["path"].as_str().expect("config path"))
        .collect::<Vec<_>>();
    assert!(config_paths.contains(&".php-version"), "{config_paths:?}");
    assert!(config_paths.contains(&"sub/composer.json"), "{config_paths:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// The record options report the effective heap size after INI normalization.
#[test]
fn record_options_report_the_effective_heap_size() {
    let dir = scratch("options");
    write_main(&dir, "<?php echo \"ok\\n\";");
    let build = command(&dir)
        .args([
            "build",
            "--quiet",
            "--emit-record",
            "--ini",
            "memory_limit=256M",
            "main.php",
        ])
        .env("ELEPHC_BUILD_ID", "attestation-test")
        .output()
        .expect("build with memory_limit");
    assert_success(&build, "memory_limit build");
    let record: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("main.build.json")).expect("read record"),
    )
    .expect("parse record");
    let heap_size = record["options"]
        .as_array()
        .expect("options")
        .iter()
        .find(|option| option["key"] == "heap_size")
        .and_then(|option| option["value"].as_str())
        .expect("heap_size option");
    assert_eq!(heap_size, "268435456");
    let _ = fs::remove_dir_all(&dir);
}
