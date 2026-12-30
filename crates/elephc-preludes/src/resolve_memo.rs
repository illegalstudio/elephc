//! Purpose:
//! Runs the detector-only name-resolution pass ONCE per AST version instead of once per
//! extension prelude. The curl, zip, tidy, fileinfo, xml and dom-html detects each resolve the
//! whole program with their own seed lists just to ask "does any name bind to my surface?", and
//! the pipeline asks them all on the same AST between two injections.
//!
//! Key details:
//! - Seeding a name into the resolver only binds THAT name to the prelude-fallback namespace (see
//!   `resolve_with_additional_global_symbols`), so a detect's own surface resolves identically
//!   under its own seed list and under the union of all lists: the extra seeds can only rebind
//!   names the detect never matches. [`surface`] therefore resolves with the union and every
//!   caller scans the same shared program.
//! - The DOM-walker detect is the exception: it deliberately leaves `DOMException` unseeded, and
//!   its matcher fires on fallback-BOUND names, so seeding `DOMException` would change its answer.
//!   [`dom_walker`] keeps that exact list.
//! - The memo is keyed by the AST slice's address+length and enabled only for one pipeline run
//!   (see [`begin_program_scan`]); the pipeline only scans the `Vec` it currently holds and
//!   injections prepend into a fresh buffer, so the key is unambiguous among live allocations.
//!   Outside the pipeline (unit tests) every caller resolves with its own lists, exactly as before.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use elephc_chopper::syntax::parser::ast::{Program, Stmt};

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    /// (AST address, AST length, resolution) of the shared extension-surface resolution.
    static SURFACE: RefCell<Option<(usize, usize, Option<Rc<Program>>)>> = const { RefCell::new(None) };
    /// Same for the DOM-walker resolution.
    static WALKER: RefCell<Option<(usize, usize, Option<Rc<Program>>)>> = const { RefCell::new(None) };
}

/// Enables the shared resolutions for one pipeline run and forgets any earlier run's entries.
/// Called by the pipeline next to `prelude_prune::usage::begin_program_scan`.
pub fn begin_program_scan() {
    SURFACE.with(|cache| *cache.borrow_mut() = None);
    WALKER.with(|cache| *cache.borrow_mut() = None);
    ENABLED.with(|enabled| enabled.set(true));
}

/// The union of every function the extension-surface detects seed into the resolver.
fn union_functions() -> Vec<&'static str> {
    let mut functions: Vec<&'static str> = Vec::new();
    functions.extend(crate::curl_prelude::detect::CURL_FUNCTIONS);
    functions.extend(crate::zip_prelude::detect::zip_functions());
    functions.extend(crate::tidy_prelude::detect::tidy_functions());
    functions.extend(crate::fileinfo_prelude::detect::fileinfo_functions());
    functions.extend(crate::xml_prelude::detect::xml_functions());
    functions
}

/// The union of every class the extension-surface detects seed into the resolver.
fn union_classes() -> Vec<&'static str> {
    let mut classes: Vec<&'static str> = Vec::new();
    classes.extend(crate::dom_html_prelude::detect::DOM_HTML_CLASSES);
    classes.extend(crate::curl_prelude::detect::curl_classes());
    classes.extend(crate::zip_prelude::detect::zip_classes());
    classes.extend(crate::tidy_prelude::detect::tidy_classes());
    classes.extend(crate::fileinfo_prelude::detect::fileinfo_classes());
    classes.extend(crate::xml_prelude::detect::xml_classes());
    classes
}

fn resolve(program: &[Stmt], functions: &[&str], classes: &[&str]) -> Option<Rc<Program>> {
    elephc_core::hooks::resolve_with_additional_global_symbols::get()(
        program.to_vec(),
        functions,
        classes,
    )
    .ok()
    .map(Rc::new)
}

fn cached(
    cache: &'static std::thread::LocalKey<RefCell<Option<(usize, usize, Option<Rc<Program>>)>>>,
    program: &[Stmt],
    functions: &[&str],
    classes: &[&str],
) -> Option<Rc<Program>> {
    if !ENABLED.with(|enabled| enabled.get()) {
        return resolve(program, functions, classes);
    }
    let key = (program.as_ptr() as usize, program.len());
    let hit = cache.with(|c| {
        c.borrow()
            .as_ref()
            .and_then(|(p, len, result)| (*p == key.0 && *len == key.1).then(|| result.clone()))
    });
    if let Some(result) = hit {
        return result;
    }
    let result = resolve(program, functions, classes);
    cache.with(|c| *c.borrow_mut() = Some((key.0, key.1, result.clone())));
    result
}

/// The name-resolved program shared by the curl, zip, tidy, fileinfo, xml and dom-html detects.
///
/// With the pipeline memo enabled this resolves once per AST version with the union of all
/// surface seed lists (sound because seeding only binds the seeded names — see the module
/// preamble); with the memo off it resolves with the caller's own lists, as before.
pub fn surface(program: &[Stmt], own_functions: &[&str], own_classes: &[&str]) -> Option<Rc<Program>> {
    if ENABLED.with(|enabled| enabled.get()) {
        let functions = union_functions();
        let classes = union_classes();
        cached(&SURFACE, program, &functions, &classes)
    } else {
        cached(&SURFACE, program, own_functions, own_classes)
    }
}

/// The name-resolved program for the DOM-walker detect, whose seed list deliberately excludes
/// `DOMException` (its matcher fires on fallback-bound names, so seeding it would change the
/// answer). The list is the caller's exact list in both modes.
pub fn dom_walker(program: &[Stmt], own_classes: &[&str]) -> Option<Rc<Program>> {
    cached(&WALKER, program, &[], own_classes)
}
