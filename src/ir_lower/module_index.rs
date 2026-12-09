//! Purpose:
//! One lazily filled index over the module tables that lowering consults for every call or
//! assignment (class table, extern functions, loop-storage contracts), so a lookup that used to
//! scan a whole table per use becomes a hash probe against an answer computed once per module.
//!
//! Called from:
//! - `crate::ir_lower::expr::scalar_param_guards` (`related_classes`).
//! - `crate::ir_lower::expr::call_arg_coercion` (`is_extern_function`).
//! - `crate::ir_lower::stmt::instance_property_writes` (`classes_declaring_method`).
//! - `crate::ir_lower::stmt::local_assignments` (`has_loop_storage_contract`).
//! - `crate::ir_lower::expr::reset_method_declarer_index`, which calls `reset`.
//!
//! Key details:
//! - The index is tagged with the address and size of the tables it was built from, so a later
//!   program lowered on the same thread never sees a stale answer; `reset` also clears it at the
//!   start of every program lowering.
//! - Every answer equals what the scan it replaced returned; only the number of passes changes.
//! - Counted by `CLASS_SCAN_PROBES` (classes examined while answering) in tests.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use crate::fast_hash::{FastMap, FastSet};
use crate::ir_lower::context::LoweringContext;
use crate::names::php_symbol_key;
use crate::types::PhpType;

#[cfg(test)]
thread_local! {
    /// Classes examined while building class-table answers, so a test can pin the cost of the
    /// checks to classes times distinct questions instead of times calls.
    pub(crate) static CLASS_SCAN_PROBES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Extern-function names and loop-contract entries read while building those tables; they are
    /// read once per module, so this stays constant however many lookups follow.
    pub(crate) static TABLE_ENTRIES_SCANNED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The answers computed so far for one set of module tables.
struct ModuleIndex {
    /// Address and size of the class, extern-function and loop-storage tables this was built for.
    identity: [usize; 6],
    related: RefCell<FastMap<String, Rc<Vec<String>>>>,
    declarers: RefCell<FastMap<String, Rc<Vec<String>>>>,
    externs: OnceCell<FastSet<String>>,
    /// `(scope, local)` to the codegen representation of every contract recorded for it.
    loop_contracts: OnceCell<FastMap<(String, String), Vec<PhpType>>>,
}

thread_local! {
    static INDEX: RefCell<Option<Rc<ModuleIndex>>> = const { RefCell::new(None) };
}

/// Forgets the index; each program lowering starts fresh.
pub(crate) fn reset() {
    INDEX.with(|cell| *cell.borrow_mut() = None);
}

/// Returns the index for the tables `ctx` lowers against, building an empty one when the tables
/// changed since the last call.
fn index(ctx: &LoweringContext<'_, '_>) -> Rc<ModuleIndex> {
    let identity = [
        ctx.classes as *const _ as usize,
        ctx.classes.len(),
        ctx.extern_functions as *const _ as usize,
        ctx.extern_functions.len(),
        ctx.loop_storage_types as *const _ as usize,
        ctx.loop_storage_types.len(),
    ];
    INDEX.with(|cell| {
        let mut cell = cell.borrow_mut();
        if let Some(found) = cell.as_ref().filter(|found| found.identity == identity) {
            return found.clone();
        }
        let fresh = Rc::new(ModuleIndex {
            identity,
            related: RefCell::default(),
            declarers: RefCell::default(),
            externs: OnceCell::new(),
            loop_contracts: OnceCell::new(),
        });
        *cell = Some(fresh.clone());
        fresh
    })
}

/// Counts one class examined while answering a question (tests only).
fn probe() {
    #[cfg(test)]
    CLASS_SCAN_PROBES.with(|probes| probes.set(probes.get() + 1));
}

/// The classes `class_extends_class(class, declaring)` accepts or that list `declaring` as an
/// interface, sorted, from one scan of the class table per declaring class.
pub(crate) fn related_classes(ctx: &LoweringContext<'_, '_>, declaring: &str) -> Rc<Vec<String>> {
    let declaring_key = php_symbol_key(declaring);
    let index = index(ctx);
    if let Some(found) = index.related.borrow().get(&declaring_key) {
        return found.clone();
    }
    let is_declaring = |class: &str| php_symbol_key(class) == declaring_key;
    let mut names: Vec<String> = ctx
        .classes
        .iter()
        .filter(|(class_name, info)| {
            probe();
            crate::ir_lower::expr::class_extends_class(ctx, class_name, declaring)
                || info.interfaces.iter().any(|interface| is_declaring(interface))
        })
        .map(|(class_name, _)| class_name.clone())
        .collect();
    names.sort();
    let names = Rc::new(names);
    index.related.borrow_mut().insert(declaring_key, names.clone());
    names
}

/// The classes whose own method table holds `method_key` (already case-folded), sorted, from one
/// scan of the class table per method name.
pub(crate) fn classes_declaring_method(
    ctx: &LoweringContext<'_, '_>,
    method_key: &str,
) -> Rc<Vec<String>> {
    let index = index(ctx);
    if let Some(found) = index.declarers.borrow().get(method_key) {
        return found.clone();
    }
    let mut names: Vec<String> = ctx
        .classes
        .iter()
        .filter(|(_, info)| {
            probe();
            info.methods.contains_key(method_key)
        })
        .map(|(class_name, _)| class_name.clone())
        .collect();
    names.sort();
    let names = Rc::new(names);
    index.declarers.borrow_mut().insert(method_key.to_string(), names.clone());
    names
}

/// Whether an `extern` function named `name` (ASCII case-insensitive) is declared.
pub(crate) fn is_extern_function(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    let index = index(ctx);
    let externs = index.externs.get_or_init(|| {
        #[cfg(test)]
        TABLE_ENTRIES_SCANNED.with(|count| count.set(count.get() + ctx.extern_functions.len() as u64));
        ctx.extern_functions.keys().map(|key| key.to_ascii_lowercase()).collect()
    });
    externs.contains(&name.to_ascii_lowercase())
}

/// Whether some loop-storage contract recorded for the current function scope gives `name` the
/// codegen representation `target`.
pub(crate) fn has_loop_storage_contract(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    target: &PhpType,
) -> bool {
    let index = index(ctx);
    let contracts = index.loop_contracts.get_or_init(|| {
        let mut table: FastMap<(String, String), Vec<PhpType>> = FastMap::default();
        for ((scope, _), env) in ctx.loop_storage_types.iter() {
            for (local, contract) in env.iter() {
                #[cfg(test)]
                TABLE_ENTRIES_SCANNED.with(|count| count.set(count.get() + 1));
                table
                    .entry((scope.clone(), local.clone()))
                    .or_default()
                    .push(contract.codegen_repr());
            }
        }
        table
    });
    contracts
        .get(&(ctx.loop_storage_scope.clone(), name.to_string()))
        .is_some_and(|reprs| reprs.iter().any(|repr| *repr == target.codegen_repr()))
}
