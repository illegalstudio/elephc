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

use std::collections::HashSet;
use std::path::PathBuf;

use elephc_core::runtime_features::LinkRequirement;
use crate::link_plan::{LinkItem, LinkOrigin, LinkPlan};
use crate::linker;
use elephc_core::native_deps::ResolvedNativePackage;

/// Package name under which the hosted-extension engine (`libelephc_zend.a`) enters
/// the plan as a managed package, so it can follow the extension archives.
pub const HOSTED_ENGINE_PACKAGE: &str = "elephc-zend";
/// Bridge identity of the engine archive: it is a Rust staticlib like every other bridge.
const HOSTED_ENGINE_BRIDGE: &str = "elephc_zend";

/// Inputs collected by the compile pipeline for one final native link.
pub struct LinkPlanningInputs<'a> {
    /// Libraries supplied explicitly by `--link`/`-l`.
    pub user_libraries: &'a [String],
    /// Search paths supplied explicitly by `--link-path`/`-L`.
    pub user_search_paths: &'a [String],
    /// Frameworks supplied explicitly by `--framework`.
    pub user_frameworks: &'a [String],
    /// Libraries discovered by extern declarations or builtin checking.
    pub checker_libraries: &'a [String],
    /// Typed requirements emitted by optional runtime feature detection.
    pub runtime_requirements: &'a [LinkRequirement],
    /// Verified exact managed artifacts returned by read-only project resolution.
    pub managed_packages: &'a [ResolvedNativePackage],
    /// Bridge names whose full archive must survive dead stripping.
    pub forced_bridges: &'a [String],
    /// Whether the full web bridge owns the program entrypoint.
    pub web: bool,
}

/// Builds the exact ordered final-link plan from all typed compiler inputs.
pub fn build(inputs: LinkPlanningInputs<'_>) -> LinkPlan {
    let mut plan = LinkPlan::new();
    let mut named = HashSet::new();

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
            LinkRequirement::Bridge(bridge) => push_named_once(
                &mut plan,
                &mut named,
                bridge,
                LinkOrigin::Bridge {
                    name: (*bridge).to_string(),
                },
            ),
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


