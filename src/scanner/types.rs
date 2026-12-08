//! Purpose:
//! Scanner report payload types and the outcome consumed by the text, JSON and HTML renderers.
//!
//! Called from:
//! - The scanner terminal, findings reconciliation and renderer modules.
//!
//! Key details:
//! - Tiers and remediation determine the exit threshold and suggested commands.

use crate::span::Span;

/// Classifies a source failure diagnostic as a load or parse failure for report wording.
pub(super) fn failure_verb(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    if lower.contains("not found")
        || lower.contains("cannot read")
        || lower.starts_with("autoload:")
        || lower.contains("duplicate import")
        || lower.contains("import alias")
        || lower.contains("class_alias")
        || lower.contains("autoload=false")
        || lower.contains("circular include")
        || lower.contains("maximum include depth")
    {
        "failed to load"
    } else {
        "failed to parse"
    }
}

/// Severity tiers a scan finding can take, ordered by how much they gate a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    /// A full build is proven to fail: the PHP profile floor, the checker bundle and
    /// EIR-lowering refusals become blocking findings.
    Blocking,
    /// A file could not be analyzed because another file broke first.
    Unscannable,
    /// The construct compiles and throws at run time (runtime stub surfaces).
    Stub,
    /// A build prerequisite: a managed native package the project must declare.
    Package,
}

impl Tier {
    /// Diagnostic kind for the `kind[site]: message` report grammar.
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Tier::Blocking => "error",
            Tier::Unscannable => "blocked",
            Tier::Stub => "stub",
            Tier::Package => "package",
        }
    }
}

/// The lowest tier `--fail-on` treats as a failure exit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FailOn {
    /// Proven blockers and unscannable files fail the scan.
    #[default]
    Blocking,
    /// Blockers and runtime stubs fail the scan.
    Stub,
    /// Any finding fails the scan.
    Advisory,
}

impl FailOn {
    /// Parses the `--fail-on` value.
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "blocking" => Ok(Self::Blocking),
            "stub" => Ok(Self::Stub),
            "advisory" => Ok(Self::Advisory),
            other => Err(format!(
                "invalid --fail-on '{other}' (expected blocking|stub|advisory)"
            )),
        }
    }

    /// Whether one finding's tier meets or exceeds the threshold.
    pub(crate) fn fails(self, tier: Tier) -> bool {
        match self {
            FailOn::Blocking => matches!(tier, Tier::Blocking | Tier::Unscannable),
            FailOn::Stub => !matches!(tier, Tier::Package),
            FailOn::Advisory => true,
        }
    }
}

/// One remediation a finding names.
#[derive(Clone, Debug)]
pub(crate) enum Remediation {
    /// Declare the managed native package before building.
    Package {
        /// Managed package names, in the order `elephc native add` takes them.
        packages: Vec<&'static str>,
        /// The `--with-` flag that would force the same capability, when one exists.
        flag: Option<&'static str>,
    },
    /// Pass a capability flag; the surface is not statically detectable.
    Flag {
        /// The spelling the CLI accepts, e.g. `--with-regex`.
        flag: String,
    },
    /// No flag fixes it: the user code carries the refusal, so the report prints a
    /// manual hint instead.
    Manual {
        /// The hint text printed after `help:`.
        hint: String,
    },
}

impl Remediation {
    /// The capability flag the remediation names, when it carries one.
    pub(crate) fn flag(&self) -> Option<&str> {
        match self {
            Remediation::Package { flag, .. } => flag.as_deref(),
            Remediation::Flag { flag } => Some(flag.as_str()),
            Remediation::Manual { .. } => None,
        }
    }
}

/// One scan finding: what was used, where, and what to do about it.
#[derive(Clone, Debug)]
pub(crate) struct Finding {
    /// Severity tier.
    pub tier: Tier,
    /// Source position of the best-attributed use; `None` for needs the entry file
    /// does not itself spell (composer-autoloaded vendor source).
    pub site: Option<Span>,
    /// The symbol or surface that triggered the finding, spelled as PHP writes it.
    pub symbol: String,
    /// The requirement, phrased to complete a `kind[site]:` diagnostic sentence.
    pub message: String,
    /// What makes the build succeed.
    pub remediation: Remediation,
    /// Whether the use was reached only through composer-autoloaded source; the report
    /// labels such site-less findings `autoload` instead of naming the entry file.
    pub vendor_only: bool,
}

/// The full scan result handed to the renderers.
pub(crate) struct Outcome {
    /// The entry file scanned.
    pub entry: String,
    /// File closure count: the entry, every resolved include and every Composer-autoloaded
    /// file, healthy or not.
    pub files_total: usize,
    /// Subset of the closure loaded by the Composer autoload pass.
    pub files_autoloaded: usize,
    /// Unscannable files: broken includes and withheld include-chain ancestors,
    /// deduplicated by canonical path.
    pub files_withheld: usize,
    /// The PHP compatibility profile the sweep assumed.
    pub php: String,
    /// The compile target the advisories assume.
    pub target: String,
    /// Whether the analysis ran under `--strict-php`.
    pub strict_php: bool,
    /// The `--fail-on` threshold the reported exit reflects.
    pub fail_on: FailOn,
    /// Shell-formatted options the scan was invoked with, repeated by the build command.
    pub build_options: Vec<String>,
    /// Every finding, sorted deterministically.
    pub findings: Vec<Finding>,
}
