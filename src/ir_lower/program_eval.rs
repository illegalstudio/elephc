//! Purpose:
//! Publishes the program-wide facts that decide how EIR lowering reads an unresolved constant:
//! whether dynamic `eval()` can run, and which names a compiled `define()` declares.
//!
//! Called from:
//! - `crate::ir_lower::program::lower_on_compiler_stack()` installs the facts for one program
//!   lowering.
//! - `crate::ir_lower::expr::constants::lower_const_ref()` consults them before choosing the
//!   eval-aware runtime lookup or native global storage.
//!
//! Key details:
//! - A property default can reference a constant that only `eval()` defines. Native global
//!   storage is never written for such a constant, so reading it there silently yields its
//!   zero default instead of PHP's value or undefined-constant error.
//! - A name that any compiled `define()` declares keeps native global storage as one possible
//!   home, but finding the call is not proof it ran. Lowering therefore reads that storage
//!   only through the runtime `define()` flag and falls back to the eval registry otherwise.
//! - The facts are scoped to one lowering call; a nested lowering restores the outer facts on
//!   drop, exactly like the other per-program lowering registries.
//! - Programs without `eval()` keep the native fallback, so they never link the eval bridge.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::types::PhpType;

/// Program-wide facts consulted by unresolved constant lowering.
#[derive(Clone, Default)]
struct ProgramEvalFacts {
    /// Whether the checked source contains an `eval()` call, even one the optimizer removes.
    contains_eval: bool,
    /// Literal names passed to a compiled `define()`, including calls inside functions.
    native_defines: HashSet<String>,
    /// Types of constants whose compiled `define()` sits in a position that may not run,
    /// keyed by definition key. Every declaration of the name registers its value type
    /// (deduplicated); when they disagree, the runtime flag tag picks the load type. Reads
    /// of these names arbitrate at runtime through the `define()` flag instead of folding a
    /// compile-time value.
    conditional_types: HashMap<String, Vec<PhpType>>,
}

thread_local! {
    /// Facts for the program currently being lowered.
    static PROGRAM_EVAL_FACTS: RefCell<ProgramEvalFacts> = RefCell::new(ProgramEvalFacts::default());
}

/// Installs the program facts for the duration of the returned scope.
pub(crate) fn install(
    contains_eval: bool,
    native_defines: &HashSet<String>,
    conditional_types: &HashMap<String, Vec<PhpType>>,
) -> ProgramEvalScope {
    let facts = ProgramEvalFacts {
        contains_eval,
        // Registration identity folds the namespace and keeps literal separators, so a
        // fetch spelled with any namespace case still finds the compiled define.
        native_defines: native_defines
            .iter()
            .map(|name| elephc_builtin_contract::constant_definition_key(name))
            .collect(),
        conditional_types: conditional_types
            .iter()
            .map(|(name, types)| {
                (elephc_builtin_contract::constant_definition_key(name), types.clone())
            })
            .collect(),
    };
    let previous = PROGRAM_EVAL_FACTS.with(|slot| slot.replace(facts));
    ProgramEvalScope { previous }
}

/// Returns whether the program currently being lowered can define constants through `eval()`.
pub(crate) fn contains_eval() -> bool {
    PROGRAM_EVAL_FACTS.with(|slot| slot.borrow().contains_eval)
}

/// Returns whether a compiled `define()` declares `name` anywhere in the program.
///
/// A true answer means native global storage MAY hold the value once that call runs; it does
/// not establish that the call ran, so the read still needs the runtime flag check. The
/// leading `\` of a fully qualified constant name is not part of its identity.
pub(crate) fn has_native_define(name: &str) -> bool {
    // A fetch removes exactly one leading separator and folds the namespace; the set holds
    // definition keys, so compare under the lookup key.
    let key = elephc_builtin_contract::constant_lookup_key(name);
    PROGRAM_EVAL_FACTS.with(|slot| slot.borrow().native_defines.contains(&key))
}

/// Returns the recorded value types of a constant whose compiled `define()` declarations
/// sit in positions that may not run, or an empty vector when every compiled define of the
/// name always runs. Each declaration registers its type (deduplicated); when they
/// disagree, the runtime flag tag picks the load type.
///
/// The lookup accepts the raw spelling, the definition key and the lookup key so a fetch
/// written with any leading separator or namespace case still finds the conditional define.
pub(crate) fn conditional_constant_types(name: &str) -> Vec<PhpType> {
    // A catalogued constant (NAN, PHP_OS, PHP_SESSION_*, SID, ...) always resolves to its
    // catalog value or runtime materialization: a user define() of the name warns and keeps
    // the catalog answer, and the runtime define() flag is never set for it, so runtime
    // arbitration must never apply. Check both the raw spelling and the fetch key.
    if elephc_builtin_contract::lookup_constant(name).is_some()
        || elephc_builtin_contract::lookup_constant(&elephc_builtin_contract::constant_lookup_key(name)).is_some()
    {
        return Vec::new();
    }
    PROGRAM_EVAL_FACTS.with(|slot| {
        let facts = slot.borrow();
        facts
            .conditional_types
            .get(name)
            .or_else(|| facts.conditional_types.get(&elephc_builtin_contract::constant_definition_key(name)))
            .or_else(|| facts.conditional_types.get(&elephc_builtin_contract::constant_lookup_key(name)))
            .cloned()
            .unwrap_or_default()
    })
}

/// Returns whether reads of `name` must arbitrate at runtime through the `define()` flag.
pub(crate) fn is_conditional_constant(name: &str) -> bool {
    !conditional_constant_types(name).is_empty()
}

/// Returns every conditional constant name registered so far, under definition keys.
///
/// Codegen runs after the lowering scope that owns the thread-local facts, so the module
/// carries this set (`Module::conditional_constant_names`) for the define() lowering that
/// must know whether the native slot is read through the runtime tag dispatch.
pub(crate) fn conditional_constant_names() -> std::collections::HashSet<String> {
    PROGRAM_EVAL_FACTS.with(|slot| slot.borrow().conditional_types.keys().cloned().collect())
}

/// Records a constant discovered at lowering time whose `define()` sits in a position that
/// may not run (a branch body the prescan cannot see). Every declaration registers its type
/// (deduplicated) so a read can dispatch on the runtime flag tag when they disagree.
pub(crate) fn record_conditional_constant(name: &str, ty: PhpType) {
    PROGRAM_EVAL_FACTS.with(|slot| {
        let mut facts = slot.borrow_mut();
        let entry = facts
            .conditional_types
            .entry(elephc_builtin_contract::constant_definition_key(name))
            .or_default();
        if !entry.contains(&ty) {
            entry.push(ty);
        }
    });
}

/// Restores the previous program-eval facts when the enclosing lowering finishes.
pub(crate) struct ProgramEvalScope {
    previous: ProgramEvalFacts,
}

impl Drop for ProgramEvalScope {
    /// Restores the facts that were active before this lowering scope.
    fn drop(&mut self) {
        let previous = self.previous.clone();
        PROGRAM_EVAL_FACTS.with(|slot| slot.replace(previous));
    }
}
