//! Purpose:
//! Resolves macOS SDK paths, deployment versions, and optional library search paths.
//! Keeps host-tool probing out of the pure linker command renderer.
//!
//! Called from:
//! - `crate::linker` while preparing a macOS link invocation.
//!
//! Key details:
//! - Missing SDK tooling produces an actionable diagnostic before `ld` is invoked.
//! - Homebrew paths are supplied only when the typed plan contains named libraries.

use std::path::Path;
use std::process::{self, Command};

/// Returns the path of the named Apple SDK, or exits with an actionable
/// diagnostic. `sdk` is an `xcrun --sdk` name: `macosx`, `iphoneos`,
/// `iphonesimulator`.
///
/// The name is always passed explicitly. Letting `xcrun` pick its default would
/// resolve whatever the selected developer directory offers, which silently
/// yields the macOS SDK when an iOS one was asked for and is missing.
pub(super) fn macos_sdk_path(sdk: &str) -> String {
    let resolved = Command::new("xcrun")
        .args(["--sdk", sdk, "--show-sdk-path"])
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default();
    match validate_macos_sdk_path(sdk, &resolved) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("{message}");
            process::exit(1);
        }
    }
}

/// Validates a resolved Apple SDK path without performing I/O or exiting.
///
/// The iOS SDKs get their own hint: the Command Line Tools ship the macOS SDK
/// only, so `xcode-select --install` is the wrong advice there and would send
/// the reader in circles.
fn validate_macos_sdk_path(sdk: &str, resolved: &str) -> Result<String, String> {
    let trimmed = resolved.trim();
    if !trimmed.is_empty() {
        return Ok(trimmed.to_string());
    }
    if sdk == "macosx" {
        return Err(
            "Could not locate the macOS SDK. Install the Xcode Command Line Tools \
             (run: xcode-select --install) and make sure `xcrun --show-sdk-path` prints a valid path."
                .to_string(),
        );
    }
    Err(format!(
        "Could not locate the '{sdk}' SDK. The Command Line Tools do not ship iOS SDKs: \
         install full Xcode, select it (sudo xcode-select -s /Applications/Xcode.app), \
         then fetch the platform with `xcodebuild -downloadPlatform iOS`."
    ))
}

/// Returns common existing Homebrew library directories in stable preference order.
pub(super) fn default_macos_library_paths() -> Vec<&'static str> {
    [
        "/opt/homebrew/lib",
        "/usr/local/lib",
        "/opt/homebrew/opt/libpq/lib",
        "/usr/local/opt/libpq/lib",
        "/opt/homebrew/opt/freetds/lib",
        "/usr/local/opt/freetds/lib",
        "/opt/homebrew/opt/unixodbc/lib",
        "/usr/local/opt/unixodbc/lib",
    ]
        .into_iter()
        .filter(|path| Path::new(path).exists())
        .collect()
}

/// Reads the `Version` key of `<sdk_path>/SDKSettings.json`, the value `xcrun --show-sdk-version`
/// reports, without spawning a process. Returns `None` for a missing or unreadable file.
fn sdk_settings_version(sdk_path: &str) -> Option<String> {
    let text = std::fs::read_to_string(Path::new(sdk_path).join("SDKSettings.json")).ok()?;
    parse_sdk_settings_version(&text)
}

/// Extracts the non-empty `Version` string from SDKSettings.json text.
fn parse_sdk_settings_version(text: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(text).ok()?;
    let version = json.get("Version")?.as_str()?.trim();
    (!version.is_empty()).then(|| version.to_string())
}

/// Returns the version of the named Apple SDK, with the existing `15.0` fallback.
///
/// The version is read from the resolved SDK's `SDKSettings.json`: a `xcrun` spawn costs about as
/// much as a fifth of the link itself. `xcrun` stays the fallback for an SDK without that file.
pub(super) fn macos_sdk_version(sdk: &str, sdk_path: &str) -> String {
    if let Some(version) = sdk_settings_version(sdk_path) {
        return version;
    }
    match Command::new("xcrun")
        .args(["--sdk", sdk, "--show-sdk-version"])
        .output()
    {
        Ok(output) => {
            let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if version.is_empty() {
                "15.0".to_string()
            } else {
                version
            }
        }
        Err(_) => "15.0".to_string(),
    }
}

/// Returns the developer directory that contains `sdk_path` (`<dir>/SDKs/...` for the Command
/// Line Tools, `<dir>/Platforms/<name>.platform/Developer/SDKs/...` for Xcode), if recognisable.
fn developer_dir_of_sdk(sdk_path: &str) -> Option<&str> {
    if let Some(index) = sdk_path.find("/Platforms/") {
        return Some(&sdk_path[..index]);
    }
    let index = sdk_path.find("/SDKs/")?;
    Some(&sdk_path[..index])
}

/// Returns the candidate toolchain `ld` paths for an SDK, most specific first.
fn direct_linker_candidates(sdk_path: &str) -> Vec<std::path::PathBuf> {
    let Some(dir) = developer_dir_of_sdk(sdk_path) else {
        return Vec::new();
    };
    let dir = Path::new(dir);
    vec![
        dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld"),
        dir.join("usr/bin/ld"),
    ]
}

/// Returns the real toolchain linker belonging to the resolved SDK, bypassing `/usr/bin/ld`.
///
/// `/usr/bin/ld` is a selector stub that resolves the developer directory and then execs the real
/// linker; calling the real one directly saves that hop on every link (measured 6-12 ms wall and
/// 10-14 ms CPU of roughly 60). `DEVELOPER_DIR` and `TOOLCHAINS` are honoured by the stub only, so
/// when either is set the stub is kept. `None` keeps the plain `ld` lookup.
pub(super) fn direct_linker(sdk_path: &str) -> Option<std::path::PathBuf> {
    if std::env::var_os("DEVELOPER_DIR").is_some() || std::env::var_os("TOOLCHAINS").is_some() {
        return None;
    }
    direct_linker_candidates(sdk_path)
        .into_iter()
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The version comes from the SDK settings file's `Version` key.
    #[test]
    fn sdk_settings_version_is_read_from_the_version_key() {
        let text = r#"{"DisplayName":"macOS 27.2","Version":"27.2","CanonicalName":"macosx27.2"}"#;
        assert_eq!(parse_sdk_settings_version(text).as_deref(), Some("27.2"));
        assert_eq!(parse_sdk_settings_version(r#"{"Version":""}"#), None);
        assert_eq!(parse_sdk_settings_version(r#"{"DisplayName":"x"}"#), None);
        assert_eq!(parse_sdk_settings_version("not json"), None);
    }

    /// A missing settings file yields `None` so the caller falls back to `xcrun`.
    #[test]
    fn missing_sdk_settings_file_has_no_version() {
        assert_eq!(sdk_settings_version("/nonexistent/elephc/MacOSX.sdk"), None);
    }

    /// The Command Line Tools and Xcode SDK layouts map to their toolchain linkers.
    #[test]
    fn direct_linker_candidates_cover_clt_and_xcode_layouts() {
        let clt = direct_linker_candidates("/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk");
        assert_eq!(
            clt.last().unwrap().to_str().unwrap(),
            "/Library/Developer/CommandLineTools/usr/bin/ld"
        );
        let xcode = direct_linker_candidates(
            "/Applications/Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk",
        );
        assert_eq!(
            xcode.first().unwrap().to_str().unwrap(),
            "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/ld"
        );
        assert!(direct_linker_candidates("/somewhere/else").is_empty());
    }

    /// Verifies an empty SDK result yields an actionable Xcode tools hint.
    #[test]
    fn empty_sdk_path_produces_actionable_error() {
        let error = validate_macos_sdk_path("macosx", "   ").expect_err("empty path must fail");
        assert!(error.contains("xcode-select --install"), "got: {error}");
    }

    /// Verifies a valid SDK path is trimmed but otherwise unchanged.
    #[test]
    fn valid_sdk_path_is_returned_trimmed() {
        let path = validate_macos_sdk_path("macosx", "  /Library/Dev/MacOSX.sdk\n")
            .expect("valid SDK path");
        assert_eq!(path, "/Library/Dev/MacOSX.sdk");
    }

    /// A missing iOS SDK must not recommend `xcode-select --install`: the
    /// Command Line Tools it installs ship no iOS SDK, so that advice loops.
    #[test]
    fn missing_ios_sdk_points_at_full_xcode_not_the_command_line_tools() {
        let error = validate_macos_sdk_path("iphonesimulator", "").expect_err("empty path fails");
        assert!(error.contains("iphonesimulator"), "must name the SDK: {error}");
        assert!(error.contains("full Xcode"), "must point at Xcode: {error}");
        assert!(
            !error.contains("xcode-select --install"),
            "the CLT hint is wrong for iOS SDKs: {error}"
        );
    }
}
