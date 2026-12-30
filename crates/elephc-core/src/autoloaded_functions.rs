//! Autoload closure analysis result shared by the autoload probe and the preludes.

use std::collections::HashSet;

/// What the autoload closure says about the functions the OPcache/INI and version preludes
/// inject one by one: those preludes are decided before Composer class files are loaded.
///
/// The default value describes a program without an autoload closure, which is what every
/// caller outside the CLI pipeline passes.
#[derive(Debug, Default, Clone)]
pub struct AutoloadedFunctions {
    pub referenced: HashSet<&'static str>,
    pub declared: HashSet<&'static str>,
    pub bridge_eval: bool,
}

impl AutoloadedFunctions {
    /// Whether a file of the closure references the global function `name`.
    pub fn references(&self, name: &str) -> bool {
        self.referenced.contains(name)
    }

    /// Whether a file of the closure (a Composer `autoload.files` entry, say) declares the
    /// global function `name` itself, so the prelude must not inject its own.
    pub fn declares(&self, name: &str) -> bool {
        self.declared.contains(name)
    }

    /// Whether a file of the closure has an `eval` the interpreter may have to run, which can
    /// select any OPcache callable at runtime.
    pub fn has_bridge_eval(&self) -> bool {
        self.bridge_eval
    }

    /// Builds the facts directly, for the preludes' own unit tests.
    pub fn for_test(
        referenced: &[&'static str],
        declared: &[&'static str],
        bridge_eval: bool,
    ) -> Self {
        Self {
            referenced: referenced.iter().copied().collect(),
            declared: declared.iter().copied().collect(),
            bridge_eval,
        }
    }

}
