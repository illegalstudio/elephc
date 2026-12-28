//! Purpose:
//! The catalog sweep: detects every optional capability a program needs, from the same
//! detectors and requirement tables the build consults at this stage, and turns each need
//! into a scan finding with a source site where attribution is possible.
//!
//! Called from:
//! - `crate::scanner::collect_sweep` from the pipeline, after include resolution and the
//!   autoload prelude probe.
//!
//! Key details:
//! - Need detection is never invented here: every detector is the exact function the
//!   pipeline (and the autoload prelude probe) calls before injecting its prelude, and
//!   every name-based need comes from the shared builtin-contract requirements
//!   ([`elephc_builtin_contract::lookup`]).
//! - A capability without a managed native package is linked automatically by `build`, so
//!   it is not a finding; a capability served by a managed package cannot build unless the
//!   project declares it, which is the "package" tier.
//! - Site attribution is best-effort: the shared reference engine
//!   ([`crate::opcache_prelude::detect`]) names the earliest call site for contract-driven
//!   needs, and the curl/pgsql/sodium surfaces use a function-name prefix because their
//!   names are prelude-provided rather than contract buckets. Class- or vendor-driven
//!   needs may carry no site; the report labels them instead of guessing a line.
//! - Names the program itself declares shadow the builtin of the same spelling, so a
//!   declared name is removed from need attribution instead of being reported as builtin
//!   usage.

use std::collections::{HashMap, HashSet};

use crate::autoload::prelude_probe::AutoloadedPreludes;
use elephc_builtin_contract::{self, BuiltinRequirement};
use crate::opcache_prelude::detect;
use crate::parser::ast::Stmt;
use crate::span::Span;

use super::{Finding, Remediation, Tier};

/// Detector table entry: the autoload group name, the flag spelling it takes, the
/// surface description, and the exact detector `build` runs for it.
struct Surface {
    autoload_group: &'static str,
    flag: &'static str,
    describe: &'static str,
    detect: fn(&[Stmt]) -> bool,
}

/// Detector-driven surfaces whose call names share a prefix. Used for site attribution when
/// no contract bucket carries the flag (curl, pgsql and sodium are prelude-provided
/// surfaces, not bridge-requirement buckets).
const SITE_PREFIXES: &[(&str, &str)] = &[
    ("curl", "curl_"),
    ("pgsql", "pg_"),
    ("sodium", "sodium_"),
    ("fileinfo", "finfo_"),
];

/// The entry-program surfaces whose detector decides prelude injection in `build`.
const SURFACES: &[Surface] = &[
    Surface {
        autoload_group: "pdo",
        flag: "pdo",
        describe: "PDO / Pdo\\ classes",
        detect: crate::pdo_prelude::program_uses_pdo,
    },
    Surface {
        autoload_group: "mysqli",
        flag: "mysqli",
        describe: "mysqli",
        detect: crate::mysqli_prelude::program_uses_mysqli,
    },
    Surface {
        autoload_group: "curl",
        flag: "curl",
        describe: "curl_*",
        detect: crate::curl_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "tz",
        flag: "tz",
        describe: "timezone surface",
        detect: crate::tz_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "image",
        flag: "image",
        describe: "images (GD / Imagick)",
        detect: crate::image_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "tokenizer",
        flag: "tokenizer",
        describe: "token / PhpToken",
        detect: crate::tokenizer_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "xml",
        flag: "xml",
        describe: "XML / DOM / SimpleXML",
        detect: crate::xml_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "tidy",
        flag: "tidy",
        describe: "tidy",
        detect: crate::tidy_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "fileinfo",
        flag: "fileinfo",
        describe: "fileinfo",
        detect: crate::fileinfo_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "pcre",
        flag: "regex",
        describe: "regex",
        detect: crate::pcre_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "pgsql",
        flag: "pgsql",
        describe: "pgsql",
        detect: crate::pgsql_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "zip",
        flag: "zip",
        describe: "ZipArchive / zip_*",
        detect: crate::zip_prelude::program_uses_surface,
    },
    Surface {
        autoload_group: "sodium",
        flag: "sodium",
        describe: "sodium_*",
        detect: crate::sodium_prelude::program_uses_sodium,
    },
    Surface {
        autoload_group: "gmp",
        flag: "gmp",
        describe: "GMP",
        detect: crate::gmp_prelude::program_uses_gmp,
    },
    Surface {
        autoload_group: "bcmath",
        flag: "bcmath",
        describe: "BCMath",
        detect: crate::bcmath_prelude::program_uses_bcmath,
    },
    Surface {
        autoload_group: "random",
        flag: "random",
        describe: "random",
        detect: crate::random_prelude::program_uses_random,
    },
    Surface {
        autoload_group: "uri",
        flag: "uri",
        describe: "Uri\\ / RFC 3986",
        detect: crate::uri_prelude::program_uses_uri,
    },
];

/// Runtime-capability name to flag spelling. Both regex engines ride on their bridge's
/// flag: PCRE2 on `regex`, Oniguruma on `mbstring`.
const CAPABILITY_FLAGS: &[(&str, &str)] = &[("pcre2", "regex"), ("oniguruma", "mbstring")];

/// One registry builtin name and the managed packages its own requirements need.
struct BucketEntry {
    name: &'static str,
    packages: Vec<&'static str>,
}

/// Names that carry a requirement, grouped by the flag they gate.
struct RequirementBucket {
    flag: Option<&'static str>,
    entries: Vec<BucketEntry>,
}

/// Managed packages one runtime capability needs.
fn capability_packages(capability: &str) -> Vec<&'static str> {
    match capability {
        "pcre2" => vec!["pcre2"],
        "oniguruma" => vec!["oniguruma"],
        _ => Vec::new(),
    }
}

/// Groups every registry builtin by its bridge/capability requirement, skipping
/// internal-only names a user program cannot call.
fn requirement_buckets() -> Vec<RequirementBucket> {
    let mut by_flag: HashMap<&'static str, HashMap<&'static str, Vec<&'static str>>> =
        HashMap::new();
    for name in crate::builtins::registry::names() {
        let Some(contract) = elephc_builtin_contract::lookup(name) else {
            continue;
        };
        if contract.internal {
            continue;
        }
        for requirement in contract.requirements {
            let (flag, packages) = match *requirement {
                BuiltinRequirement::Bridge(lib) => {
                    let Some(flag) = crate::linker::bridge_flag_for_lib(lib) else {
                        continue;
                    };
                    (flag, crate::linker::bridge_native_packages(lib))
                }
                BuiltinRequirement::RuntimeCapability(cap) => {
                    let Some(flag) = CAPABILITY_FLAGS
                        .iter()
                        .find(|(name, _)| *name == cap)
                        .map(|(_, flag)| *flag)
                    else {
                        continue;
                    };
                    (flag, capability_packages(cap))
                }
                // System and macOS libraries link automatically on every supported target.
                BuiltinRequirement::SystemLibrary(_) | BuiltinRequirement::MacOsLibrary(_) => {
                    continue
                }
            };
            let packages_by_name = by_flag.entry(flag).or_default();
            let package_list = packages_by_name.entry(name).or_default();
            for package in packages {
                if !package_list.contains(&package) {
                    package_list.push(package);
                }
            }
        }
    }
    let mut buckets: Vec<RequirementBucket> = by_flag
        .into_iter()
        .map(|(flag, packages_by_name)| {
            let mut entries: Vec<BucketEntry> = packages_by_name
                .into_iter()
                .map(|(name, packages)| BucketEntry { name, packages })
                .collect();
            entries.sort_by_key(|entry| entry.name);
            RequirementBucket {
                flag: Some(flag),
                entries,
            }
        })
        .collect();
    buckets.sort_by_key(|bucket| bucket.flag.unwrap_or_default());
    buckets
}

/// Managed native packages a need turns into, or none for an automatically-served
/// capability (then there is nothing to advise and the need is dropped).
fn packages_for_flag(flag: &'static str) -> Vec<&'static str> {
    let mut packages = Vec::new();
    if let Some(bridge) = crate::linker::bridge_lib_for_flag(flag) {
        packages.extend(crate::linker::bridge_native_packages(bridge));
    }
    for (capability, visible) in CAPABILITY_FLAGS {
        if *visible == flag {
            for package in capability_packages(capability) {
                if !packages.contains(&package) {
                    packages.push(package);
                }
            }
        }
    }
    packages
}

/// Runs the catalog sweep over the resolved program.
pub(crate) fn sweep(program: &[Stmt], autoloaded: &AutoloadedPreludes) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    let buckets = requirement_buckets();
    // One symbol walk serves contract provenance, detector sites and stub checks.
    let usage = crate::prelude_prune::usage::collect_with_receiver_metadata(program);

    // Contract-driven needs: one shared walk per bucket over the program's name positions.
    // A forced `--with-<flag>` links a bridge but never declares a managed package, so the
    // package need it implies is still a real prerequisite.
    for bucket in &buckets {
        let Some(flag) = bucket.flag else {
            continue;
        };
        let bucket_names: Vec<&str> = bucket.entries.iter().map(|entry| entry.name).collect();
        let referenced =
            detect::resolved_program_references(program, &bucket_names.into_boxed_slice());
        let referenced: HashSet<&str> = referenced
            .into_iter()
            .filter(|name| !detect::program_declares_global(program, name))
            .filter(|name| usage.is_executable_function(name))
            .collect();
        let mut packages: Vec<&'static str> = Vec::new();
        let mut contributing: Vec<&'static str> = Vec::new();
        for entry in &bucket.entries {
            if !referenced.contains(entry.name) || entry.packages.is_empty() {
                continue;
            }
            contributing.push(entry.name);
            for package in &entry.packages {
                if !packages.contains(package) {
                    packages.push(*package);
                }
            }
        }
        if contributing.is_empty() {
            continue;
        }
        if packages.is_empty() {
            // Automatically linked and needing nothing declared: not a finding.
            continue;
        }
        let (site, symbol) = best_site(program, &contributing)
            .unwrap_or((None, contributing[0].to_string()));
        findings.push(package_finding(flag, site, &symbol, &packages, false));
    }

    // Detector-driven needs, for surface shapes the name table cannot fully cover.
    let mut active_flags: HashSet<&'static str> = HashSet::new();
    for surface in SURFACES {
        if !(surface.detect)(program) {
            continue;
        }
        active_flags.insert(surface.flag);
        let packages = packages_for_flag(surface.flag);
        if packages.is_empty() {
            continue;
        }
        // Prefer a name-driven site when the shared walk finds one; class-driven
        // surfaces (PDO, DOM) have no call site and stay site-less.
        let site = buckets
            .iter()
            .find(|bucket| bucket.flag == Some(surface.flag))
            .and_then(|bucket| {
                let names: Vec<&str> =
                    bucket.entries.iter().map(|entry| entry.name).collect();
                best_site(program, &names)
            })
            .map(|(site, _)| site)
            .flatten()
            .or_else(|| {
                SITE_PREFIXES
                    .iter()
                    .find(|(flag, _)| *flag == surface.flag)
                    .and_then(|(_, prefix)| best_site_by_prefix(program, prefix, &usage))
            });
        findings.push(package_finding(
            surface.flag,
            site,
            surface.describe,
            &packages,
            false,
        ));
    }

    // Runtime stubs (E2): members the compiler ships that compile and throw when the
    // program reaches them. Attribution is per referenced member, gated on the surface
    // being active (its own detector matched), so a method name a user class happens
    // to share stays advisory-only. Site spans for method calls are a later-version
    // addition; today these findings carry the manifest message itself.
    for surface in SURFACES {
        if !active_flags.contains(surface.flag) {
            continue;
        }
        for stub in crate::scanner::stubs::stubs_for_surface(surface.flag) {
            let referenced = match stub.kind {
                // A method stub is only attributed when the program references the
                // manifest CLASS: an unrelated user class with the same method name must
                // not be reported as the unsupported builtin.
                "method" => {
                    crate::scanner::stubs::class_method_in(stub, &usage.method_receivers)
                }
                "class" => {
                    crate::scanner::stubs::identifier_in(stub, &usage.behavioral_classes)
                }
                "const" => usage.constants.contains(stub.identifier),
                _ => continue,
            };
            if !referenced {
                continue;
            }
            let site = stub
                .kind
                .eq("const")
                .then(|| detect::first_reference(program, detect::Symbol::constant(stub.identifier)))
                .flatten();
            let message = if stub.kind == "const" {
                // The manifest text already states the runtime answer (warning + false),
                // so a blanket "throws" suffix would contradict it.
                stub.message.to_string()
            } else {
                format!("{} (compiles but throws at run time)", stub.message)
            };
            findings.push(Finding {
                tier: Tier::Stub,
                site,
                symbol: stub.identifier.to_string(),
                message,
                remediation: Remediation::Manual {
                    hint: "this member throws at run time; use a supported alternative"
                        .to_string(),
                },
                vendor_only: false,
            });
        }
    }

    // Vendor coverage: a composer-autoloaded file reaching a probed group needs the same
    // capability even if the entry program does not spell it.
    for (group, flag) in AUTOLOAD_GROUP_FLAGS {
        if !autoloaded.groups.contains(group) {
            continue;
        }
        if findings
            .iter()
            .any(|finding| finding.remediation.flag() == Some(*flag))
        {
            continue;
        }
        // Only a managed package is a prerequisite; an auto-linked capability reached
        // from vendor source needs nothing declared and must not become a finding.
        let packages = packages_for_flag(flag);
        if packages.is_empty() {
            continue;
        }
        let surface = SURFACES
            .iter()
            .find(|surface| surface.autoload_group == *group)
            .map(|surface| surface.describe)
            .unwrap_or("unknown surface");
        findings.push(package_finding(flag, None, surface, &packages, true));
    }

    // One finding per capability: a bucket (contract requirement) and its surface
    // detector can both fire, and the first site-attributed entry wins. Findings
    // without remediation (core surfaces) are absent by construction.
    let mut seen_flags: Vec<String> = Vec::new();
    findings.retain(|finding| match finding.remediation.flag() {
        Some(flag) => {
            let flag = flag.to_string();
            if seen_flags.contains(&flag) {
                false
            } else {
                seen_flags.push(flag);
                true
            }
        }
        None => true,
    });
    findings
}

/// The autoload groups that map to a capability flag; `None`-flagged groups are core.
const AUTOLOAD_GROUP_FLAGS: &[(&str, &str)] = &[
    ("pdo", "pdo"),
    ("mysqli", "mysqli"),
    ("curl", "curl"),
    ("tz", "tz"),
    ("image", "image"),
    ("tokenizer", "tokenizer"),
    ("xml", "xml"),
    ("tidy", "tidy"),
    ("fileinfo", "fileinfo"),
    ("pcre", "regex"),
    ("pgsql", "pgsql"),
    ("zip", "zip"),
    ("sodium", "sodium"),
    ("gmp", "gmp"),
    ("bcmath", "bcmath"),
    ("random", "random"),
    ("uri", "uri"),
];

/// Finds the earliest call-site span across all candidate names. Returns `(site, name)`
/// for the first hit, or `None` when the program names none.
fn best_site(program: &[Stmt], names: &[&str]) -> Option<(Option<Span>, String)> {
    let mut best: Option<(Span, String)> = None;
    for name in names {
        if let Some(span) = detect::first_reference(program, detect::Symbol::call_site(name)) {
            if best.as_ref().is_none_or(|(best_span, _)| {
                (span.line, span.col) < (best_span.line, best_span.col)
            }) {
                best = Some((span, (*name).to_string()));
            }
        }
    }
    best.map(|(span, name)| (Some(span), name))
        .or_else(|| names.first().map(|name| (None, (*name).to_string())))
}

/// Finds the earliest call site whose function name starts with `prefix`, using the
/// builtin registry's exact spellings.
fn best_site_by_prefix(
    program: &[Stmt],
    prefix: &str,
    usage: &crate::prelude_prune::usage::Usage,
) -> Option<Span> {
    let names: Vec<&str> = usage
        .functions
        .iter()
        .filter(|name| name.starts_with(prefix))
        .map(String::as_str)
        .collect();
    best_site(program, &names).and_then(|(site, _)| site)
}

/// Builds a package-tier finding for one capability need. `vendor_only` marks a need
/// reached through composer-autoloaded source, which the report labels accordingly.
fn package_finding(
    flag: &'static str,
    site: Option<Span>,
    symbol: &str,
    packages: &[&'static str],
    vendor_only: bool,
) -> Finding {
    Finding {
        tier: Tier::Package,
        site,
        symbol: symbol.to_string(),
        message: build_message(symbol, packages),
        remediation: Remediation::Package {
            packages: packages.to_vec(),
            flag: Some(flag),
        },
        vendor_only,
    }
}

/// Phrases the requirement sentence for one finding.
fn build_message(symbol: &str, packages: &[&'static str]) -> String {
    if packages.is_empty() {
        return format!("{symbol} requires the capability");
    }
    format!("{symbol} requires the managed package(s): {}", packages.join(", "))
}
