//! Purpose:
//! Builds ordered typed final-link plans from compiler, runtime, user, and managed inputs.
//! Keeps provenance classification and archive ordering outside the compile orchestrator.
//!
//! Called from:
//! - `crate::pipeline::compile()` immediately before final assembly/linking.
//!
//! Key details:
//! - Managed archives retain catalog order and never become named-library fallbacks.
//! - Named inputs are deduplicated at first occurrence without losing their origin.

use crate::fast_hash::FastSet as HashSet;
use std::path::PathBuf;

use crate::codegen::LinkRequirement;
use crate::link_plan::{LinkItem, LinkOrigin, LinkPlan};
use crate::linker;
use crate::native_deps::ResolvedNativePackage;

/// Package name under which the hosted-extension engine (`libelephc_zend.a`) enters
/// the plan as a managed package, so it can follow the extension archives.
pub(crate) const HOSTED_ENGINE_PACKAGE: &str = "elephc-zend";
/// Bridge identity of the engine archive: it is a Rust staticlib like every other bridge.
const HOSTED_ENGINE_BRIDGE: &str = "elephc_zend";

/// Inputs collected by the compile pipeline for one final native link.
pub(crate) struct LinkPlanningInputs<'a> {
    /// Libraries supplied explicitly by `--link`/`-l`.
    pub(crate) user_libraries: &'a [String],
    /// Search paths supplied explicitly by `--link-path`/`-L`.
    pub(crate) user_search_paths: &'a [String],
    /// Frameworks supplied explicitly by `--framework`.
    pub(crate) user_frameworks: &'a [String],
    /// Libraries discovered by extern declarations or builtin checking.
    pub(crate) checker_libraries: &'a [String],
    /// Typed requirements emitted by optional runtime feature detection.
    pub(crate) runtime_requirements: &'a [LinkRequirement],
    /// Verified exact managed artifacts returned by read-only project resolution.
    pub(crate) managed_packages: &'a [ResolvedNativePackage],
    /// Bridge names whose full archive must survive dead stripping.
    pub(crate) forced_bridges: &'a [String],
    /// Bridge implementations already embedded by another planned archive.
    pub(crate) embedded_bridges: &'a [&'a str],
    /// Whether the full web bridge owns the program entrypoint.
    pub(crate) web: bool,
}

/// Builds the exact ordered final-link plan from all typed compiler inputs.
pub(crate) fn build(inputs: LinkPlanningInputs<'_>) -> LinkPlan {
    let mut plan = LinkPlan::new();
    let mut named = HashSet::default();

    // The fileinfo bridge defines the strong libmagic warning sink. A linker `-u` root
    // forces that archive member in before libmagic's weak default can satisfy the call,
    // independent of LTO/CGU layout.
    let fileinfo_planned = inputs
        .user_libraries
        .iter()
        .chain(inputs.forced_bridges)
        .chain(inputs.checker_libraries)
        .any(|library| library == "elephc_fileinfo")
        || inputs.runtime_requirements.iter().any(|requirement| {
            matches!(requirement, LinkRequirement::Bridge("elephc_fileinfo"))
        });
    if fileinfo_planned {
        plan.push(LinkItem::undefined("elephc_libmagic_warn"));
    }

    for library in inputs.user_libraries {
        if bridge_is_embedded(&inputs, library) {
            continue;
        }
        push_named_once(&mut plan, &mut named, library, LinkOrigin::User);
    }
    for path in inputs.user_search_paths {
        plan.push(LinkItem::SearchPath(PathBuf::from(path)));
    }
    for framework in inputs.user_frameworks {
        plan.push(LinkItem::Framework(framework.clone()));
    }
    if inputs.web {
        push_named_once(
            &mut plan,
            &mut named,
            "elephc_web",
            LinkOrigin::Bridge {
                name: "elephc_web".to_string(),
            },
        );
    }
    for bridge in inputs.forced_bridges {
        if bridge_is_embedded(&inputs, bridge) {
            continue;
        }
        push_named_once(
            &mut plan,
            &mut named,
            bridge,
            LinkOrigin::Bridge {
                name: bridge.clone(),
            },
        );
    }
    for library in inputs.checker_libraries {
        if bridge_is_embedded(&inputs, library) {
            continue;
        }
        let origin = if is_known_bridge(library) {
            LinkOrigin::Bridge {
                name: library.clone(),
            }
        } else {
            LinkOrigin::Extern
        };
        push_named_once(&mut plan, &mut named, library, origin);
    }
    if named.contains("elephc_pdo") {
        for library in linker::pdo_system_libraries() {
            push_named_once(&mut plan, &mut named, library, LinkOrigin::Runtime);
        }
    }
    for requirement in inputs.runtime_requirements {
        match requirement {
            LinkRequirement::NativePackage(_) => {}
            LinkRequirement::Bridge(bridge) => {
                if !bridge_is_embedded(&inputs, bridge) {
                    push_named_once(
                        &mut plan,
                        &mut named,
                        bridge,
                        LinkOrigin::Bridge {
                            name: (*bridge).to_string(),
                        },
                    );
                }
            }
            LinkRequirement::SystemLibrary(library) => {
                push_named_once(&mut plan, &mut named, library, LinkOrigin::Runtime)
            }
        }
    }
    for package in inputs.managed_packages {
        for archive in &package.archives {
            if package.package == HOSTED_ENGINE_PACKAGE {
                // The engine keeps its position after the extension archives but is
                // still a Rust bridge: it bundles std/allocator members that a second
                // bridge's archive duplicates, so GNU ld needs to count it.
                plan.push(LinkItem::bridge_archive(archive, HOSTED_ENGINE_BRIDGE, false));
            } else {
                plan.push(LinkItem::managed_archive(archive, &package.package));
            }
        }
        for path in &package.library_paths {
            plan.push(LinkItem::SearchPath(path.clone()));
        }
        for library in &package.system_libraries {
            push_named_once(&mut plan, &mut named, library, LinkOrigin::Runtime);
        }
        for framework in &package.frameworks {
            plan.push(LinkItem::Framework(framework.clone()));
        }
    }
    plan
}

/// Returns whether another planned archive already supplies this bridge implementation.
fn bridge_is_embedded(inputs: &LinkPlanningInputs<'_>, library: &str) -> bool {
    is_known_bridge(library)
        && inputs
            .embedded_bridges
            .iter()
            .any(|embedded| *embedded == library)
}

/// Appends one named input at its first semantic occurrence while retaining provenance.
fn push_named_once(
    plan: &mut LinkPlan,
    seen: &mut HashSet<String>,
    library: &str,
    origin: LinkOrigin,
) {
    if seen.insert(library.to_string()) {
        plan.push(LinkItem::NamedLibrary {
            name: library.to_string(),
            origin,
        });
    }
}

/// Returns whether a library name belongs to the authoritative Elephc bridge table.
fn is_known_bridge(library: &str) -> bool {
    linker::crate_flag_names()
        .into_iter()
        .filter_map(linker::bridge_lib_for_flag)
        .any(|known| known == library)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::link_plan::LinuxLinkMode;

    /// Returns empty inputs with only supplied managed/runtime requirements.
    fn managed_inputs<'a>(
        runtime_requirements: &'a [LinkRequirement],
        managed_packages: &'a [ResolvedNativePackage],
    ) -> LinkPlanningInputs<'a> {
        LinkPlanningInputs {
            user_libraries: &[],
            user_search_paths: &[],
            user_frameworks: &[],
            checker_libraries: &[],
            runtime_requirements,
            managed_packages,
            forced_bridges: &[],
            embedded_bridges: &[],
            web: false,
        }
    }

    /// A detected fileinfo bridge forces its strong warning symbol before the archives,
    /// so libmagic's weak stderr default can never satisfy the call first.
    #[test]
    fn fileinfo_bridge_forces_the_strong_warning_symbol() {
        let checker = ["elephc_fileinfo".to_string()];
        let inputs = LinkPlanningInputs {
            checker_libraries: &checker,
            ..managed_inputs(&[], &[])
        };
        let plan = build(inputs);
        assert!(matches!(
            plan.items().first(),
            Some(LinkItem::UndefinedSymbol { name, .. }) if name == "elephc_libmagic_warn"
        ));
    }

    /// The hosted engine archive keeps its place after the extension archives but
    /// keeps its bridge identity, so a second Rust bridge makes the Linux link
    /// allow the duplicate runtime members both archives carry.
    #[test]
    fn hosted_engine_archive_keeps_bridge_identity_after_extensions() {
        let package = |name: &str, archive: &str| ResolvedNativePackage {
            package: name.to_string(),
            artifact_root: PathBuf::from("/cache"),
            archives: vec![PathBuf::from(archive)],
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        let packages = [
            package("extension:demo", "/cache/libdemo.a"),
            package(HOSTED_ENGINE_PACKAGE, "/cache/libelephc_zend.a"),
        ];
        let plan = build(managed_inputs(&[], &packages));
        let items = plan.items();
        let extension = items
            .iter()
            .position(|item| matches!(item, LinkItem::StaticArchive { origin: LinkOrigin::ManagedNative { .. }, .. }))
            .expect("extension archive");
        let engine = items
            .iter()
            .position(|item| matches!(item, LinkItem::StaticArchive { origin: LinkOrigin::Bridge { name }, .. } if name == "elephc_zend"))
            .expect("engine keeps bridge origin");
        assert!(extension < engine);
    }

    /// Verifies managed PCRE2 archives retain exact shim/POSIX/8-bit order and static mode.
    #[test]
    fn managed_pcre2_plan_preserves_catalog_archive_order() {
        let package = ResolvedNativePackage {
            package: "pcre2".to_string(),
            artifact_root: PathBuf::from("/cache/pcre2"),
            archives: vec![
                PathBuf::from("/cache/pcre2/lib/libelephc_pcre2_shim.a"),
                PathBuf::from("/cache/pcre2/lib/libpcre2-posix.a"),
                PathBuf::from("/cache/pcre2/lib/libpcre2-8.a"),
            ],
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        let requirements = [LinkRequirement::NativePackage("pcre2")];
        let packages = [package];
        let plan = build(managed_inputs(&requirements, &packages));

        let archives: Vec<&Path> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive { path, origin, .. }
                    if matches!(origin, LinkOrigin::ManagedNative { package } if package == "pcre2") =>
                {
                    Some(path.as_path())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            archives,
            vec![
                Path::new("/cache/pcre2/lib/libelephc_pcre2_shim.a"),
                Path::new("/cache/pcre2/lib/libpcre2-posix.a"),
                Path::new("/cache/pcre2/lib/libpcre2-8.a"),
            ]
        );
        assert_eq!(plan.linux_mode(), &LinuxLinkMode::Static);
    }

    /// THE PRODUCTION PLANNER IS IMMUNE TO THE ORDERING BUG THAT BROKE THE CODEGEN HARNESS,
    /// and this pins that rather than leaving it as a happy accident.
    ///
    /// The harness used to emit managed packages as `-l` NAMES through the same dedupe set
    /// every other named input shares, so a `-lz` planned earlier for `fopen()` suppressed
    /// the managed zlib and left nothing after `libssh2.a` to resolve `deflateInit_` — a
    /// hard failure under GNU ld, invisible under Apple's re-scanning ld64. This planner
    /// never had that hole: managed packages become `LinkItem::managed_archive` with exact
    /// paths, which are pushed unconditionally and never consulted against `named`. The
    /// assertions below are what must stay true for that to remain the case.
    #[test]
    fn managed_archives_survive_an_earlier_system_library_of_the_same_name() {
        let managed = |name: &str, archives: &[&str]| ResolvedNativePackage {
            package: name.to_string(),
            artifact_root: PathBuf::from(format!("/cache/{name}")),
            archives: archives.iter().map(PathBuf::from).collect(),
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        // The order `native_deps::resolver` produces for a lone `curl` requirement.
        let packages = [
            managed("curl", &["/cache/curl/lib/libcurl.a"]),
            managed("libssh2", &["/cache/libssh2/lib/libssh2.a"]),
            managed("openssl", &["/cache/openssl/lib/libssl.a", "/cache/openssl/lib/libcrypto.a"]),
            managed("zlib", &["/cache/zlib/lib/libz.a"]),
            managed("nghttp2", &["/cache/nghttp2/lib/libnghttp2.a"]),
        ];
        // What `fopen($path, …)` and `gzinflate()` contribute, ahead of the managed chain.
        let requirements = [
            LinkRequirement::SystemLibrary("z".to_string()),
            LinkRequirement::SystemLibrary("bz2".to_string()),
        ];
        let plan = build(managed_inputs(&requirements, &packages));

        let archives: Vec<String> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive { path, .. } => {
                    Some(path.file_name()?.to_string_lossy().into_owned())
                }
                _ => None,
            })
            .collect();
        // The early `-lz` removed nothing: every managed archive is still present.
        assert_eq!(
            archives,
            vec![
                "libcurl.a",
                "libssh2.a",
                "libssl.a",
                "libcrypto.a",
                "libz.a",
                "libnghttp2.a",
            ]
        );
        let at = |needle: &str| archives.iter().position(|name| name == needle).unwrap();
        // GNU ld scans once, left to right: a dependency must follow its dependent.
        assert!(at("libssh2.a") < at("libz.a"));
        assert!(at("libssh2.a") < at("libssl.a"));
        assert!(at("libcurl.a") < at("libnghttp2.a"));
        // And the system `-lz` the fixture asked for is still there, exactly once.
        let named: Vec<&str> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::NamedLibrary { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(named, vec!["z", "bz2"]);
    }

    /// The xml bridge is planned exactly like curl: the `elephc_xml` bridge is a named
    /// input (forced by `--with-xml` or detected through the prelude's extern block), and
    /// the managed `libxml2` package `pipeline::backend` splices in for it lands AFTER the
    /// bridge as exact archives in the catalog's link order — the Elephc-owned shim first
    /// (it references `xml*` symbols `libxml2.a` must then satisfy), the library second.
    /// GNU ld scans once, left to right, so `bridge -> shim -> libxml2` is the only order
    /// that links on Linux; ld64 would accept any.
    #[test]
    fn managed_libxml2_follows_the_xml_bridge_in_shim_then_library_order() {
        let package = ResolvedNativePackage {
            package: "libxml2".to_string(),
            artifact_root: PathBuf::from("/cache/libxml2"),
            archives: vec![
                PathBuf::from("/cache/libxml2/lib/libelephc_libxml2_shim.a"),
                PathBuf::from("/cache/libxml2/lib/libxml2.a"),
            ],
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        let forced = ["elephc_xml".to_string()];
        let packages = [package];
        let plan = build(LinkPlanningInputs {
            user_libraries: &[],
            user_search_paths: &[],
            user_frameworks: &[],
            checker_libraries: &[],
            runtime_requirements: &[],
            managed_packages: &packages,
            forced_bridges: &forced,
            embedded_bridges: &[],
            web: false,
        });

        let items = plan.items();
        let bridge = items
            .iter()
            .position(|item| {
                matches!(item, LinkItem::NamedLibrary { name, origin: LinkOrigin::Bridge { .. } } if name == "elephc_xml")
            })
            .expect("--with-xml plans the elephc_xml bridge");
        let managed: Vec<(usize, &Path)> = items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                LinkItem::StaticArchive { path, origin, .. }
                    if matches!(origin, LinkOrigin::ManagedNative { package } if package == "libxml2") =>
                {
                    Some((index, path.as_path()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            managed.iter().map(|(_, path)| *path).collect::<Vec<_>>(),
            vec![
                Path::new("/cache/libxml2/lib/libelephc_libxml2_shim.a"),
                Path::new("/cache/libxml2/lib/libxml2.a"),
            ]
        );
        assert!(
            managed.iter().all(|(index, _)| *index > bridge),
            "managed libxml2 archives must follow the bridge: {items:?}"
        );
        // Nothing here names `xml2`/`iconv` as a `-l` lookup: the Apple-only `-liconv`
        // is added by bridge resolution (`linker::bridges`), never by planning, and a
        // system `-lxml2` fallback does not exist.
        assert!(
            !items.iter().any(|item| {
                matches!(item, LinkItem::NamedLibrary { name, .. } if name == "xml2" || name == "iconv")
            }),
            "{items:?}"
        );
    }

    /// Verifies user, extern, bridge, and runtime named inputs keep distinct provenance.
    #[test]
    fn link_plan_classifies_non_managed_origins() {
        let user_libraries = ["sqlite3".to_string()];
        let checker_libraries = ["curl".to_string(), "elephc_crypto".to_string()];
        let runtime_requirements = [
            LinkRequirement::Bridge("elephc_phar"),
            LinkRequirement::SystemLibrary("z".to_string()),
        ];
        let plan = build(LinkPlanningInputs {
            user_libraries: &user_libraries,
            user_search_paths: &[],
            user_frameworks: &[],
            checker_libraries: &checker_libraries,
            runtime_requirements: &runtime_requirements,
            managed_packages: &[],
            forced_bridges: &[],
            embedded_bridges: &[],
            web: false,
        });
        let origins: Vec<&LinkOrigin> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::NamedLibrary { origin, .. } => Some(origin),
                _ => None,
            })
            .collect();

        assert!(matches!(origins[0], LinkOrigin::User));
        assert!(matches!(origins[1], LinkOrigin::Extern));
        assert!(matches!(origins[2], LinkOrigin::Bridge { name } if name == "elephc_crypto"));
        assert!(matches!(origins[3], LinkOrigin::Bridge { name } if name == "elephc_phar"));
        assert!(matches!(origins[4], LinkOrigin::Runtime));
        assert!(matches!(plan.linux_mode(), LinuxLinkMode::Dynamic { .. }));
    }

    /// Verifies a composite bridge suppresses standalone copies of its embedded bridges.
    #[test]
    fn embedded_bridges_are_not_linked_twice() {
        let checker_libraries = ["elephc_crypto".to_string(), "elephc_phar".to_string()];
        let runtime_requirements = [
            LinkRequirement::Bridge("elephc_phar"),
            LinkRequirement::Bridge("elephc_magician"),
            LinkRequirement::SystemLibrary("z".to_string()),
        ];
        let plan = build(LinkPlanningInputs {
            user_libraries: &[],
            user_search_paths: &[],
            user_frameworks: &[],
            checker_libraries: &checker_libraries,
            runtime_requirements: &runtime_requirements,
            managed_packages: &[],
            forced_bridges: &[],
            embedded_bridges: &["elephc_crypto", "elephc_phar"],
            web: false,
        });
        let names = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::NamedLibrary { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["elephc_magician", "z"]);
    }
}
