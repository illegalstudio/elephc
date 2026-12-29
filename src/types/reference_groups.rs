//! Purpose:
//! Finds the ordinary locals that share a PHP reference whose value can change storage type.
//!
//! Called from:
//! - `types::checker::mixed_storage_scan`, before a body is checked, to widen their types.
//! - `ir_lower::numeric_storage::lower_body`, before a body is lowered, to box their storage.
//!
//! Key details:
//! - The checker and lowering type each local by name. A write through one name of a reference
//!   (`$r = &$a; $r[] = "s";`) retypes that name only, so every other name would read the shared
//!   cell in its old representation. Locals joined by a reference therefore form a group, and a
//!   group whose writes do not all keep one storage type is boxed from its first store.
//! - A group is joined by `$a = &$b`, by a `use (&$a)` capture, whose closure body is scanned as
//!   part of the group, and by a reference element (`[&$a]`, `$list[0] = &$a`), whose later
//!   writes are not visible here.
//! - The scan is syntactic and over-approximates: a write it cannot type counts as a change. A
//!   boxed group only costs an indirection; a missed one would print wrong values.
//! - `$b = &$x` and `unset($b)` outside any nested statement start a new version of `$b`, because
//!   no earlier write can reach the cell it holds afterwards. Inside one, the name keeps its cells.
//! - By-reference parameters and captures, `global`, `static` and declared locals do not own
//!   storage this body may choose. They never join a group; lowering checks the cells they lend.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{
    is_compound_assignment_self_read, ArrayEntry, BinOp, CastType, Expr, ExprKind, Stmt, StmtKind,
    TypeExpr,
};
use crate::types::checker::loop_storage::visit_child_expressions;
use crate::types::{ClassInfo, FunctionSig, PhpType};

/// Call-shaped language constructs that read their operands without taking a reference.
const READING_CONSTRUCTS: &[&str] = &["isset", "empty", "exit", "die"];

/// Builtins whose by-reference array keeps its elements, or loses one. The checker already
/// applies their layout changes to every name that shares the array.
const TYPE_PRESERVING_BUILTINS: &[&str] = &[
    "sort", "rsort", "usort", "asort", "arsort", "uasort", "ksort", "krsort", "uksort", "natsort",
    "natcasesort", "shuffle", "array_pop", "array_shift", "current", "key", "next", "prev",
    "reset", "end",
];

/// Builtins that add values to an array. On an element (`array_push($rows[0], 1)`) the checker
/// refuses a value the element cannot hold, whatever shares the outer array.
const INSERTING_BUILTINS: &[&str] = &["array_push", "array_unshift", "array_splice"];

/// The by-reference flags and declared types of a callee's parameters, in order.
///
/// A by-reference variadic parameter is the last flag; a missing type is an undeclared one.
pub(crate) type CalleeParams<'a> = (&'a [bool], &'a [Option<TypeExpr>]);

/// The callables a scanned body can name, as far as its caller has resolved them.
#[derive(Clone, Copy)]
pub(crate) struct KnownCallees<'a> {
    /// The parameters of a user function, or `None` when it is not known.
    pub function: &'a dyn Fn(&str) -> Option<CalleeParams<'a>>,
    pub classes: &'a HashMap<String, ClassInfo>,
}

/// What a body's frame holds under a name before the first statement runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Incoming {
    /// Nothing: the body creates the local.
    Unbound,
    /// A by-value parameter or capture, which the frame owns.
    Owned,
    /// Storage the frame does not own, such as a by-reference parameter or a superglobal.
    Borrowed,
}

/// One local of a boxed group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BoxedReferenceLocal {
    /// Identifies the group: names with equal values share a reference at some point.
    pub group: usize,
    /// Whether a visible write stores something other than an array or `null`.
    pub holds_other_values: bool,
}

/// Returns the locals of `body` that need boxed storage because a reference shares them.
pub(crate) fn boxed_reference_locals<'a>(
    callees: KnownCallees<'a>,
    incoming: &dyn Fn(&str) -> Incoming,
    body: &'a [Stmt],
) -> HashMap<String, BoxedReferenceLocal> {
    let mut scan = Scan {
        callees,
        incoming,
        borrowed: HashSet::new(),
        ids: HashMap::new(),
        names: Vec::new(),
        parents: Vec::new(),
        bindings: Vec::new(),
        copies: Vec::new(),
        uses: Vec::new(),
        scopes: 1,
        depth: 0,
        method_arguments: Vec::new(),
    };
    collect_borrowed(body, 0, &mut scan.borrowed);
    scan.block(0, body);
    if !scan.uses.iter().any(|uses| uses.shared) {
        return HashMap::new();
    }
    // Resolved last: a method name is looked up in every class, which few bodies need.
    for (scope, method, args) in std::mem::take(&mut scan.method_arguments) {
        scan.method_call(scope, method, args);
    }
    scan.follow_reference_elements();
    scan.resolve_copies();
    scan.boxed_locals()
}

/// The writes and reference uses recorded for one name.
#[derive(Clone, Default)]
struct Uses {
    /// Whether another name, a closure or an array element can share the local's reference.
    shared: bool,
    /// Whether the statements so far leave the name bound to another name's cell.
    bound: bool,
    /// Whether a write can reach a cell this name created, rather than one it was bound to.
    owns_cell: bool,
    /// Whether the frame starts with a value under this name, of a type the scan does not know.
    incoming: bool,
    /// Whether a nested statement binds the name, so which cell it holds depends on the path.
    bound_conditionally: bool,
    /// The storage types of whole-value writes whose type the scan can tell.
    types: HashSet<PhpType>,
    /// The locals whose value a whole-value write copies.
    copied_from: Vec<usize>,
    /// The number of whole-value writes of unknown type.
    unknown_writes: usize,
    /// The element types of appends (`$a[] = $value`); `None` when unknown.
    appends: HashSet<Option<PhpType>>,
    /// The types written under literal string keys (`$a["k"] = $value`); `None` when unknown.
    keyed_writes: HashSet<Option<PhpType>>,
    /// Whether an element write can change the array's layout or element storage.
    changes_layout: bool,
    /// Whether a callee or an array element can store any value.
    escapes: bool,
    /// Whether a callee that is only a value (`$f($a)`) can store any value.
    ///
    /// The checker and lowering follow such a write for the argument itself, so it matters only
    /// to the other locals of a group.
    opaque_call: bool,
    /// Whether a `?int` by-reference parameter receives the local. The checker accepts only a
    /// nullable integer there, so the one unknown value of the reference is such an integer.
    nullable_int: bool,
    /// The types written to existing elements; `None` when unknown.
    element_writes: HashSet<Option<PhpType>>,
    /// The locals whose reference an element of this array holds (`$a[0] = &$x`).
    reference_elements: Vec<usize>,
    /// How often the name appears as a value, and how many of those uses only read it.
    mentions: usize,
    reads: usize,
}

impl Uses {
    /// Adds the writes another name makes to the same storage.
    fn absorb(&mut self, other: &Self) {
        self.types.extend(other.types.iter().cloned());
        self.unknown_writes += other.unknown_writes;
        self.appends.extend(other.appends.iter().cloned());
        self.keyed_writes.extend(other.keyed_writes.iter().cloned());
        self.changes_layout |= other.changes_layout;
        self.escapes |= other.escapes;
        self.opaque_call |= other.opaque_call;
        self.nullable_int |= other.nullable_int;
    }

    /// Returns whether every write leaves the value in the storage type it already has.
    fn keeps_one_storage_type(&self) -> bool {
        if self.escapes || self.changes_layout {
            return false;
        }
        let unknown = self.unknown_writes + usize::from(self.incoming);
        if self.nullable_int && unknown == 1 && self.appends.is_empty() && self.keyed_writes.is_empty() {
            return self.types.iter().all(|ty| matches!(ty, PhpType::Int | PhpType::Void));
        }
        let mut types = self.types.iter();
        let only = match (types.next(), types.next(), unknown) {
            (Some(only), None, 0) => Some(only),
            (None, None, 0 | 1) => None,
            _ => return false,
        };
        self.appends.iter().all(|appended| {
            matches!((only, appended), (Some(PhpType::Array(element)), Some(ty)) if **element == *ty)
        }) && self.keyed_writes.iter().all(|written| {
            matches!((only, written), (Some(PhpType::AssocArray { value, .. }), Some(ty)) if **value == *ty)
        })
    }
}

/// Walk state. Scope 0 is the body itself; each closure that captures by reference is another
/// scope, because its names are its own.
struct Scan<'a, 'b> {
    callees: KnownCallees<'a>,
    incoming: &'b dyn Fn(&str) -> Incoming,
    /// Names whose storage the scope does not own.
    borrowed: HashSet<(usize, &'a str)>,
    /// The current version of each name.
    ids: HashMap<(usize, &'a str), usize>,
    /// The name each version belongs to.
    names: Vec<(usize, &'a str)>,
    /// Union-find parents of the groups, indexed like `names`.
    parents: Vec<usize>,
    /// Each `$target = &$source`, as (target, source): the target can hold the source's cell.
    bindings: Vec<(usize, usize)>,
    /// Each `$target = $source`, as (source, target): a copied array keeps its reference elements.
    copies: Vec<(usize, usize)>,
    uses: Vec<Uses>,
    scopes: usize,
    /// How many statement lists enclose the current statement.
    depth: usize,
    /// Calls to a method known only by name, with the scope and arguments.
    method_arguments: Vec<(usize, &'a str, &'a [Expr])>,
}

impl<'a> Scan<'a, '_> {
    /// Returns the index of a name in its scope, or `None` when the scope does not own it.
    fn local(&mut self, scope: usize, name: &'a str) -> Option<usize> {
        let key = (scope, name);
        if let Some(id) = self.ids.get(&key) {
            return Some(*id);
        }
        if name == "this" || self.borrowed.contains(&key) || crate::superglobals::is_superglobal(name) {
            return None;
        }
        let incoming = if scope == 0 { (self.incoming)(name) } else { Incoming::Unbound };
        if incoming == Incoming::Borrowed {
            return None;
        }
        Some(self.version(scope, name, incoming == Incoming::Owned))
    }

    /// Starts a version of a name: the writes from here on reach another cell than earlier ones.
    fn version(&mut self, scope: usize, name: &'a str, incoming: bool) -> usize {
        let id = self.names.len();
        self.ids.insert((scope, name), id);
        self.names.push((scope, name));
        self.parents.push(id);
        self.uses.push(Uses { incoming, owns_cell: incoming, ..Uses::default() });
        id
    }

    /// Returns the index of a name about to be written, which gives an unbound name its own cell.
    fn written(&mut self, scope: usize, name: &'a str) -> Option<usize> {
        let id = self.local(scope, name)?;
        self.uses[id].owns_cell |= !self.uses[id].bound;
        Some(id)
    }

    /// Returns the index of a name whose reference is about to be shared.
    ///
    /// Taking a reference to a variable that does not exist yet creates it as `null`.
    fn referenced(&mut self, scope: usize, name: &'a str) -> Option<usize> {
        let id = self.local(scope, name)?;
        let uses = &mut self.uses[id];
        if !uses.bound && !uses.owns_cell {
            uses.types.insert(PhpType::Void);
            uses.owns_cell = true;
        }
        uses.shared = true;
        Some(id)
    }

    /// Records `unset($name)`: a later write creates a new cell.
    fn detach(&mut self, scope: usize, name: &'a str) {
        if let Some(id) = self.local(scope, name) {
            if self.depth == 1 {
                self.version(scope, name, false);
                return;
            }
            self.uses[id].bound = false;
            // A loop can run a write that precedes the `unset` after it.
            self.uses[id].owns_cell |= self.depth > 1;
        }
    }

    /// Returns the representative of a name's group.
    fn root(&self, mut id: usize) -> usize {
        while self.parents[id] != id {
            id = self.parents[id];
        }
        id
    }

    /// Records that `target` is bound to the reference `source` holds.
    fn share(&mut self, target: (usize, &'a str), source: (usize, &'a str)) {
        if target == source {
            return;
        }
        // A target of a borrowed source reads a cell whose type its owner decided.
        let Some(source) = self.referenced(source.0, source.1) else { return };
        match self.local(target.0, target.1) {
            Some(target) => {
                let target = if self.depth > 1 {
                    self.uses[target].bound_conditionally = true;
                    target
                } else {
                    // No statement before this one runs again, so it wrote the name's old cell.
                    let version = self.version(self.names[target].0, self.names[target].1, false);
                    self.uses[version].bound = true;
                    version
                };
                self.bindings.push((target, source));
                let (target, source) = (self.root(target), self.root(source));
                self.parents[target] = source;
            }
            // The other name's writes follow its own declaration, so they are not known here.
            None => self.uses[source].escapes = true,
        }
    }

    /// Records a whole-value write.
    fn write(&mut self, scope: usize, name: &'a str, ty: Option<PhpType>) {
        if let Some(id) = self.written(scope, name) {
            match ty {
                Some(ty) => {
                    self.uses[id].types.insert(ty);
                }
                None => self.uses[id].unknown_writes += 1,
            }
        }
    }

    /// Records a write to an element of the array or object a place is rooted at.
    ///
    /// A write through a property (`$o->p[0]`) leaves the local that holds the object alone.
    fn write_element(&mut self, scope: usize, place: &'a Expr) {
        if let Some(name) = element_root(place) {
            if let Some(id) = self.written(scope, name) {
                self.uses[id].changes_layout = true;
                self.uses[id].element_writes.insert(None);
            }
        }
    }

    /// Records that `value` holds or copies the array of a local without letting others write it.
    fn read(&mut self, scope: usize, value: &'a Expr) {
        if let ExprKind::Variable(name) = &value.kind {
            if let Some(id) = self.local(scope, name) {
                self.uses[id].reads += 1;
            }
        }
    }

    /// Records a reference to `place` stored in an element of `array`.
    fn reference_element(&mut self, scope: usize, array: &'a str, place: &'a Expr) {
        let ExprKind::Variable(name) = &place.kind else {
            self.escape(scope, place);
            return;
        };
        let Some(id) = self.referenced(scope, name) else { return };
        match self.local(scope, array) {
            Some(array) => self.uses[array].reference_elements.push(id),
            None => self.uses[id].escapes = true,
        }
    }

    /// Records an assignment of `value`; `compound` marks the self-read of `$name op= rhs`.
    fn assign(&mut self, scope: usize, name: &'a str, value: &'a Expr, compound: bool) {
        let ty = match &value.kind {
            ExprKind::Reference(place) => {
                self.bind(scope, name, place);
                return;
            }
            ExprKind::Variable(source) => {
                if let (Some(source), Some(target)) = (self.local(scope, source), self.local(scope, name)) {
                    self.copies.push((source, target));
                    self.uses[source].reads += 1;
                    if let Some(target) = self.written(scope, name) {
                        self.uses[target].copied_from.push(source);
                    }
                    return;
                }
                None
            }
            ExprKind::BinaryOp { op, right, .. } if compound => match op {
                // The stored type is the target's own unless the operand is of another one.
                BinOp::Add | BinOp::Sub | BinOp::Mul => {
                    known_type(right).filter(|ty| matches!(ty, PhpType::Int | PhpType::Float))
                }
                _ => known_type(value),
            },
            _ => known_type(value),
        };
        self.write(scope, name, ty);
    }

    /// Records `$name = &place`.
    fn bind(&mut self, scope: usize, name: &'a str, place: &'a Expr) {
        if let ExprKind::Variable(source) = &place.kind {
            self.share((scope, name), (scope, source));
            return;
        }
        self.local(scope, name);
        self.write_element(scope, place);
        // `$node = &$node["key"]` makes the name stand for an element, of any type.
        if element_root(place).is_some() {
            self.write(scope, name, None);
        } else if let Some(id) = self.local(scope, name) {
            // A property's storage follows its own declaration.
            self.uses[id].bound = true;
        }
    }

    /// Records a reference stored where this scan cannot follow it.
    fn escape(&mut self, scope: usize, place: &'a Expr) {
        if let ExprKind::Variable(name) = &place.kind {
            if let Some(id) = self.referenced(scope, name) {
                self.uses[id].escapes = true;
            }
        } else {
            self.write_element(scope, place);
        }
    }

    /// Walks a statement list.
    fn block(&mut self, scope: usize, body: &'a [Stmt]) {
        self.depth += 1;
        for stmt in body {
            self.stmt(scope, stmt);
        }
        self.depth -= 1;
    }

    /// Walks one statement. The match lists every kind so a new one cannot hide a write.
    fn stmt(&mut self, scope: usize, stmt: &'a Stmt) {
        match &stmt.kind {
            StmtKind::Echo(expr) | StmtKind::Throw(expr) | StmtKind::ExprStmt(expr) => self.expr(scope, expr),
            StmtKind::Return(expr) => {
                if let Some(expr) = expr {
                    self.read(scope, expr);
                    self.expr(scope, expr);
                }
            }
            StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
                let compound = is_compound_assignment_self_read(value, name, stmt.span);
                self.assign(scope, name, value, compound);
                match &value.kind {
                    ExprKind::ArrayLiteralAssoc(pairs) => {
                        for (key, value) in pairs {
                            self.expr(scope, key);
                            self.element_value(scope, name, value);
                        }
                    }
                    ExprKind::ArrayLiteralMixed(entries) => {
                        for entry in entries {
                            match entry {
                                ArrayEntry::Reference(place) => self.reference_element(scope, name, place),
                                ArrayEntry::KeyReference(key, place) => {
                                    self.reference_element(scope, name, place);
                                    self.expr(scope, key);
                                }
                                _ => entry.exprs().for_each(|expr| self.element_value(scope, name, expr)),
                            }
                        }
                    }
                    _ => self.expr(scope, value),
                }
            }
            StmtKind::ListUnpack { vars, value } => {
                for name in vars {
                    self.write(scope, name, None);
                }
                self.read(scope, value);
                self.expr(scope, value);
            }
            StmtKind::ArrayPush { array, value } => {
                if let Some(id) = self.written(scope, array) {
                    self.uses[id].appends.insert(known_type(value));
                }
                self.element_value(scope, array, value);
            }
            StmtKind::ArrayAssign { array, index, value } => {
                if let Some(id) = self.written(scope, array) {
                    let reference = matches!(value.kind, ExprKind::Reference(_));
                    if is_string_key(index) && !reference {
                        self.uses[id].keyed_writes.insert(known_type(value));
                    } else {
                        self.uses[id].changes_layout = true;
                    }
                    if !reference {
                        self.uses[id].element_writes.insert(known_type(value));
                    }
                }
                self.expr(scope, index);
                self.element_value(scope, array, value);
            }
            StmtKind::NestedArrayAssign { target, value } => {
                self.write_element(scope, target);
                self.expr(scope, target);
                self.expr(scope, value);
            }
            StmtKind::ConstDecl { value, .. }
            | StmtKind::StaticPropertyAssign { value, .. }
            | StmtKind::StaticPropertyArrayPush { value, .. } => self.expr(scope, value),
            StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
                self.expr(scope, index);
                self.expr(scope, value);
            }
            StmtKind::PropertyAssign { object, value, .. }
            | StmtKind::PropertyArrayPush { object, value, .. } => {
                self.expr(scope, object);
                self.expr(scope, value);
            }
            StmtKind::PropertyArrayAssign { object, index, value, .. } => {
                self.expr(scope, object);
                self.expr(scope, index);
                self.expr(scope, value);
            }
            StmtKind::RefAssign { target, source } => {
                self.bind(scope, target, source);
                self.expr(scope, source);
            }
            StmtKind::StaticVar { init, .. } => self.expr(scope, init),
            StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
                self.expr(scope, condition);
                self.block(scope, then_body);
                for (condition, body) in elseif_clauses {
                    self.expr(scope, condition);
                    self.block(scope, body);
                }
                if let Some(body) = else_body {
                    self.block(scope, body);
                }
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                self.block(scope, then_body);
                if let Some(body) = else_body {
                    self.block(scope, body);
                }
            }
            StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
                self.expr(scope, condition);
                self.block(scope, body);
            }
            StmtKind::For { init, condition, update, body } => {
                if let Some(init) = init {
                    self.stmt(scope, init);
                }
                if let Some(condition) = condition {
                    self.expr(scope, condition);
                }
                if let Some(update) = update {
                    self.stmt(scope, update);
                }
                self.block(scope, body);
            }
            StmtKind::Foreach { array, key_var, value_var, value_by_ref, body } => {
                let element = match known_type(array) {
                    Some(PhpType::Array(element)) if !value_by_ref => Some(*element),
                    _ => None,
                };
                if let Some(key_var) = key_var {
                    self.write(scope, key_var, element.as_ref().map(|_| PhpType::Int));
                }
                self.write(scope, value_var, element);
                if *value_by_ref {
                    self.write_element(scope, array);
                }
                self.read(scope, array);
                self.expr(scope, array);
                self.block(scope, body);
            }
            StmtKind::Switch { subject, cases, default } => {
                self.expr(scope, subject);
                for (labels, body) in cases {
                    self.exprs(scope, labels);
                    self.block(scope, body);
                }
                if let Some(body) = default {
                    self.block(scope, body);
                }
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                self.block(scope, try_body);
                for catch in catches {
                    if let Some(name) = &catch.variable {
                        self.write(scope, name, None);
                    }
                    self.block(scope, &catch.body);
                }
                if let Some(body) = finally_body {
                    self.block(scope, body);
                }
            }
            StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body) => self.block(scope, body),
            StmtKind::Include { path, .. } => self.expr(scope, path),
            StmtKind::Global { .. }
            | StmtKind::Break(_)
            | StmtKind::Continue(_)
            | StmtKind::Goto(_)
            | StmtKind::GotoLabel(_)
            | StmtKind::IncludeOnceMark { .. }
            | StmtKind::NamespaceDecl { .. }
            | StmtKind::UseDecl { .. }
            | StmtKind::FunctionDecl { .. }
            | StmtKind::FunctionVariantGroup { .. }
            | StmtKind::FunctionVariantMark { .. }
            | StmtKind::ClassDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::PackedClassDecl { .. }
            | StmtKind::InterfaceDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::ExternFunctionDecl { .. }
            | StmtKind::ExternClassDecl { .. }
            | StmtKind::ExternGlobalDecl { .. } => {}
        }
    }

    /// Walks a value stored in an element of `array`.
    fn element_value(&mut self, scope: usize, array: &'a str, value: &'a Expr) {
        match &value.kind {
            ExprKind::Reference(place) => self.reference_element(scope, array, place),
            _ => self.expr(scope, value),
        }
    }

    /// Walks a list of expressions.
    fn exprs(&mut self, scope: usize, exprs: &'a [Expr]) {
        for expr in exprs {
            self.expr(scope, expr);
        }
    }

    /// Walks one expression, recording the writes and references in it.
    fn expr(&mut self, scope: usize, expr: &'a Expr) {
        match &expr.kind {
            ExprKind::FunctionCall { name, args } => {
                let key = php_symbol_key(name.trim_start_matches('\\'));
                if key == "unset" {
                    // Unsetting the name only detaches it; an element can leave a gap.
                    for arg in args {
                        self.read(scope, arg);
                        match &arg.kind {
                            ExprKind::Variable(name) => self.detach(scope, name),
                            _ => self.write_element(scope, arg),
                        }
                    }
                } else if READING_CONSTRUCTS.contains(&key.as_str()) {
                    args.iter().for_each(|arg| self.read(scope, arg));
                } else if key == "call_user_func_array" && self.forwarded_call(scope, args) {
                    return;
                } else {
                    match crate::builtins::registry::lookup(&key) {
                        Some(def) => {
                            // A builtin that returns no array cannot hand a reference element on.
                            if matches!(
                                def.return_type,
                                PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::Void
                            ) {
                                args.iter().for_each(|arg| self.read(scope, arg));
                            }
                            self.builtin_arguments(scope, &key, args, &def.ref_params);
                        }
                        None => match (self.callees.function)(name.as_str()) {
                            Some(params) => self.arguments(scope, args, params),
                            None => self.unknown_arguments(scope, args),
                        },
                    }
                }
            }
            ExprKind::MethodCall { method, args, .. }
            | ExprKind::NullsafeMethodCall { method, args, .. }
            | ExprKind::StaticMethodCall { method, args, .. } => {
                self.method_arguments.push((scope, method, args));
            }
            ExprKind::NewObject { args, .. }
            | ExprKind::NewGeneric { args, .. }
            | ExprKind::NewScopedObject { args, .. }
            | ExprKind::NewDynamic { args, .. }
            | ExprKind::NewDynamicObject { args, .. } => {
                self.method_arguments.push((scope, "__construct", args));
            }
            ExprKind::NullsafeDynamicMethodCall { args, .. }
            | ExprKind::ClosureCall { args, .. }
            | ExprKind::ExprCall { args, .. } => {
                for (_, arg) in by_reference(args, &[true]) {
                    match &arg.kind {
                        ExprKind::Variable(name) => {
                            if let Some(id) = self.written(scope, name) {
                                self.uses[id].opaque_call = true;
                            }
                        }
                        _ => self.write_element(scope, arg),
                    }
                }
            }
            ExprKind::Closure { params, body, captures, capture_refs, .. } => {
                for name in captures {
                    if let Some(id) = self.local(scope, name) {
                        self.uses[id].mentions += 1;
                    }
                }
                self.closure(scope, params.iter().map(|param| (param.0.as_str(), param.3)), body, capture_refs);
            }
            ExprKind::Reference(place) => {
                self.escape(scope, place);
                self.expr(scope, place);
            }
            ExprKind::ArrayLiteralMixed(entries) => {
                for entry in entries {
                    if let ArrayEntry::Reference(place) | ArrayEntry::KeyReference(_, place) = entry {
                        self.escape(scope, place);
                    }
                }
            }
            ExprKind::Assignment { target, value, prelude, .. } => {
                self.block(scope, prelude);
                match &target.kind {
                    ExprKind::Variable(name) => {
                        let compound = is_compound_assignment_self_read(value, name, expr.span);
                        self.assign(scope, name, value, compound);
                    }
                    _ => self.write_element(scope, target),
                }
            }
            ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) => {
                // A number stays one of its kind (an overflowing `int` cell is a runtime error);
                // counting on anything else, such as `null` or "9", stores another type.
                if let Some(id) = self.written(scope, name) {
                    self.uses[id].types.insert(PhpType::Int);
                }
            }
            ExprKind::Variable(name) => {
                if let Some(id) = self.local(scope, name) {
                    self.uses[id].mentions += 1;
                }
            }
            // Unpacking copies the values out of an array; indexing reads one of them.
            ExprKind::Spread(array) | ExprKind::ArrayAccess { array, .. } => self.read(scope, array),
            _ => {}
        }
        let mut children = Vec::new();
        visit_child_expressions(expr, &mut |child| children.push(child));
        for child in children {
            self.expr(scope, child);
        }
    }

    /// Walks a closure body as a scope of its own that shares its by-reference captures.
    ///
    /// Without one the body cannot write a local of this scope.
    fn closure(
        &mut self,
        scope: usize,
        params: impl Iterator<Item = (&'a str, bool)>,
        body: &'a [Stmt],
        capture_refs: &'a [String],
    ) {
        if capture_refs.is_empty() {
            return;
        }
        let inner = self.scopes;
        self.scopes += 1;
        self.borrowed.extend(params.filter(|(_, by_ref)| *by_ref).map(|(name, _)| (inner, name)));
        collect_borrowed(body, inner, &mut self.borrowed);
        for name in capture_refs {
            self.share((inner, name), (scope, name));
            if let Some(id) = self.local(inner, name) {
                self.uses[id].bound = true;
            }
        }
        self.block(inner, body);
    }

    /// Records the arguments a builtin receives by reference.
    fn builtin_arguments(&mut self, scope: usize, key: &str, args: &'a [Expr], ref_params: &[bool]) {
        for arg in by_reference(args, ref_params).map(|(_, arg)| arg) {
            let ExprKind::Variable(name) = &arg.kind else {
                match element_root(arg) {
                    Some(root)
                        if TYPE_PRESERVING_BUILTINS.contains(&key) || INSERTING_BUILTINS.contains(&key) =>
                    {
                        if let Some(id) = self.local(scope, root) {
                            self.uses[id].element_writes.insert(None);
                        }
                    }
                    _ => self.write_element(scope, arg),
                }
                continue;
            };
            let Some(id) = self.written(scope, name) else { continue };
            let plain = !args.iter().any(|arg| {
                matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))
            });
            match key {
                "array_push" | "array_unshift" if plain => {
                    self.uses[id].appends.extend(args[1..].iter().map(known_type));
                }
                // An array inserts its values and anything else is one element.
                "array_splice" if plain => {
                    if let Some(replacement) = args.get(3) {
                        let element = match known_type(replacement) {
                            Some(PhpType::Array(element)) => Some(*element),
                            other => other,
                        };
                        self.uses[id].appends.insert(element);
                    }
                }
                _ if TYPE_PRESERVING_BUILTINS.contains(&key) => {}
                _ => self.uses[id].escapes = true,
            }
        }
    }

    /// Records the arguments passed by reference to a user callee with known parameters.
    fn arguments(&mut self, scope: usize, args: &'a [Expr], (ref_params, types): CalleeParams<'_>) {
        for (index, arg) in by_reference(args, ref_params) {
            let declared = index.and_then(|index| types.get(index)).and_then(Option::as_ref);
            self.argument(scope, arg, declared);
        }
    }

    /// Records one argument bound to a by-reference parameter of the `declared` type.
    fn argument(&mut self, scope: usize, arg: &'a Expr, declared: Option<&TypeExpr>) {
        let ExprKind::Variable(name) = &arg.kind else {
            self.write_element(scope, arg);
            return;
        };
        let Some(id) = self.written(scope, name) else { return };
        let uses = &mut self.uses[id];
        match declared {
            // Only pointer storage, which holds `null` as well, is accepted for this parameter.
            Some(TypeExpr::Nullable(inner)) if matches!(**inner, TypeExpr::Ptr(_)) => {}
            Some(TypeExpr::Nullable(inner)) if matches!(**inner, TypeExpr::Int) => {
                uses.types.insert(PhpType::Int);
                uses.nullable_int = true;
            }
            _ => match declared.and_then(declared_scalar) {
                Some(ty) => {
                    uses.types.insert(ty);
                }
                None => uses.escapes = true,
            },
        }
    }

    /// Records `call_user_func_array("name", [&$a, ...])` as the call it makes.
    ///
    /// Returns `false`, having recorded nothing, when the callee or an argument is not literal.
    fn forwarded_call(&mut self, scope: usize, args: &'a [Expr]) -> bool {
        let [Expr { kind: ExprKind::StringLiteral(name), .. }, Expr { kind: list, .. }] = args else {
            return false;
        };
        let forwarded: Vec<&Expr> = match list {
            ExprKind::ArrayLiteral(items) => items.iter().collect(),
            // A list with a reference element is parsed with the integer keys it implies.
            ExprKind::ArrayLiteralAssoc(pairs)
                if pairs.iter().enumerate().all(|(index, (key, _))| {
                    matches!(key.kind, ExprKind::IntLiteral(key) if key == index as i64)
                }) =>
            {
                pairs.iter().map(|(_, value)| value).collect()
            }
            ExprKind::ArrayLiteralMixed(entries)
                if entries.iter().all(|entry| {
                    matches!(entry, ArrayEntry::Reference(_) | ArrayEntry::Value(_))
                }) =>
            {
                entries.iter().flat_map(ArrayEntry::exprs).collect()
            }
            _ => return false,
        };
        let Some((ref_params, types)) = (self.callees.function)(name.trim_start_matches('\\')) else {
            return false;
        };
        let tail = ref_params.last().copied().unwrap_or(false);
        for (index, arg) in forwarded.into_iter().enumerate() {
            let place = argument_place(arg);
            if ref_params.get(index).copied().unwrap_or(tail) {
                self.argument(scope, place, types.get(index).and_then(Option::as_ref));
            }
            self.expr(scope, place);
        }
        true
    }

    /// Records every argument of a call whose callee is not known here.
    fn unknown_arguments(&mut self, scope: usize, args: &'a [Expr]) {
        self.arguments(scope, args, (&[true], &[]));
    }

    /// Records the arguments of a call to a method known by name, for every method it can reach.
    fn method_call(&mut self, scope: usize, method: &str, args: &'a [Expr]) {
        let key = php_symbol_key(method);
        let classes = self.callees.classes;
        let mut declared = false;
        for class in classes.values() {
            for sig in [class.methods.get(&key), class.static_methods.get(&key)].into_iter().flatten() {
                let FunctionSig { ref_params, param_type_exprs, .. } = sig;
                self.arguments(scope, args, (ref_params, param_type_exprs));
                declared = true;
            }
        }
        if !declared && key != "__construct" {
            self.unknown_arguments(scope, args);
        }
    }

    /// Adds to each local the writes made through the array elements that hold its reference.
    fn follow_reference_elements(&mut self) {
        for array in 0..self.uses.len() {
            if self.uses[array].reference_elements.is_empty() {
                continue;
            }
            // Every copy of the array keeps the reference.
            let holders = reachable(array, &self.copies);
            let leaks = holders.iter().map(|id| &self.uses[*id]).any(|uses| {
                uses.shared || uses.escapes || uses.mentions > uses.reads
            });
            let writes: HashSet<_> =
                holders.iter().flat_map(|id| self.uses[*id].element_writes.clone()).collect();
            for id in self.uses[array].reference_elements.clone() {
                let uses = &mut self.uses[id];
                uses.escapes |= leaks;
                for ty in &writes {
                    match ty {
                        Some(ty) => {
                            uses.types.insert(ty.clone());
                        }
                        None => uses.escapes = true,
                    }
                }
            }
        }
    }

    /// Types each `$target = $source` write by the one type its source can hold, if any.
    fn resolve_copies(&mut self) {
        for id in 0..self.uses.len() {
            for source in std::mem::take(&mut self.uses[id].copied_from) {
                let held = &self.uses[source];
                let known = held.keeps_one_storage_type()
                    && !(held.shared || held.incoming || held.opaque_call || held.nullable_int)
                    && held.copied_from.is_empty()
                    && held.unknown_writes == 0;
                match held.types.iter().next().filter(|_| known).cloned() {
                    Some(ty) => {
                        self.uses[id].types.insert(ty);
                    }
                    None => self.uses[id].unknown_writes += 1,
                }
            }
        }
    }

    /// Returns this body's names in the groups that need boxed storage.
    ///
    /// A cell is created by one name and written through every name that can be bound to it, so
    /// the writes are compared cell by cell. A name bound on some paths only is read without knowing
    /// its cell, so all of its cells must hold the same type. One cell that changes type boxes its
    /// whole group, because the names of a group must agree on the representation they bind.
    fn boxed_locals(mut self) -> HashMap<String, BoxedReferenceLocal> {
        let mut boxed = HashSet::new();
        let mut members = vec![0; self.uses.len()];
        for id in 0..self.uses.len() {
            members[self.root(id)] += 1;
        }
        let mut shared = HashSet::new();
        for (id, uses) in self.uses.iter().enumerate() {
            if uses.shared {
                shared.insert(self.root(id));
            }
        }
        // The writers of a cell are found from its owner, against the direction of the bindings.
        let writers: Vec<_> = self.bindings.iter().map(|(target, source)| (*source, *target)).collect();
        for (id, uses) in self.uses.iter().enumerate() {
            let mut cell = uses.clone();
            for writer in reachable(id, &writers) {
                if writer != id {
                    cell.absorb(&self.uses[writer]);
                }
            }
            cell.escapes |= cell.opaque_call && members[self.root(id)] > 1;
            let mut keeps = !uses.owns_cell || cell.keeps_one_storage_type();
            if keeps && uses.bound_conditionally {
                let mut held = Uses::default();
                for source in reachable(id, &self.bindings) {
                    if source == id && !uses.owns_cell {
                        // The name holds nothing until a binding runs.
                        held.types.extend(uses.types.iter().cloned());
                        continue;
                    }
                    held.absorb(&self.uses[source]);
                    held.unknown_writes += usize::from(self.uses[source].incoming);
                    held.escapes |= self.uses[source].opaque_call;
                }
                keeps = held.keeps_one_storage_type();
            }
            if !keeps && shared.contains(&self.root(id)) {
                boxed.insert(self.root(id));
            }
        }
        // A name has one representation, so a boxed version of it boxes the groups of the others.
        let mut versions: HashMap<_, Vec<usize>> = HashMap::new();
        for (id, name) in self.names.iter().enumerate() {
            versions.entry(*name).or_default().push(id);
        }
        versions.retain(|_, ids| ids.len() > 1);
        // Lowering binds a name to one kind of cell, so it must not go from one shared cell to
        // another that holds a different type.
        for ids in versions.values() {
            let cells: Vec<_> = ids.iter().copied().filter(|id| shared.contains(&self.root(*id))).collect();
            let mut held = Uses::default();
            for source in cells.iter().flat_map(|id| reachable(*id, &self.bindings)).collect::<HashSet<_>>() {
                held.absorb(&self.uses[source]);
                held.unknown_writes += usize::from(self.uses[source].incoming);
            }
            if cells.len() > 1 && !held.keeps_one_storage_type() {
                boxed.insert(self.root(cells[0]));
            }
        }
        let mut merged = true;
        while merged {
            merged = false;
            for ids in versions.values() {
                let Some(group) = ids.iter().map(|id| self.root(*id)).find(|root| boxed.contains(root)) else {
                    continue;
                };
                for id in ids {
                    let root = self.root(*id);
                    if root != group {
                        self.parents[root] = group;
                        merged = true;
                    }
                }
            }
        }
        let mut other_values = HashSet::new();
        for (id, uses) in self.uses.iter().enumerate() {
            if uses.types.iter().any(|ty| !matches!(ty, PhpType::Void | PhpType::Array(_) | PhpType::AssocArray { .. })) {
                other_values.insert(self.root(id));
            }
        }
        self.names
            .iter()
            .enumerate()
            .filter(|(id, (scope, _))| {
                *scope == 0 && boxed.contains(&self.root(*id))
            })
            .map(|(id, (_, name))| {
                let group = self.root(id);
                let holds_other_values = other_values.contains(&group);
                (name.to_string(), BoxedReferenceLocal { group, holds_other_values })
            })
            .collect()
    }
}

/// Returns `start` and every index the (from, to) edges reach from it.
fn reachable(start: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut found = vec![start];
    let mut next = 0;
    while next < found.len() {
        for (from, to) in edges {
            if *from == found[next] && !found.contains(to) {
                found.push(*to);
            }
        }
        next += 1;
    }
    found
}

/// Collects the names a body declares `global`, `static` or with a type, whose storage is fixed
/// by that declaration wherever it appears in the body.
fn collect_borrowed<'a>(body: &'a [Stmt], scope: usize, out: &mut HashSet<(usize, &'a str)>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Global { vars } => out.extend(vars.iter().map(|name| (scope, name.as_str()))),
            StmtKind::StaticVar { name, .. } | StmtKind::TypedAssign { name, .. } => {
                out.insert((scope, name));
            }
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                collect_borrowed(then_body, scope, out);
                for (_, body) in elseif_clauses {
                    collect_borrowed(body, scope, out);
                }
                collect_borrowed(else_body.as_deref().unwrap_or_default(), scope, out);
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                collect_borrowed(then_body, scope, out);
                collect_borrowed(else_body.as_deref().unwrap_or_default(), scope, out);
            }
            StmtKind::For { init, body, .. } => {
                if let Some(init) = init {
                    collect_borrowed(std::slice::from_ref(init), scope, out);
                }
                collect_borrowed(body, scope, out);
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::Foreach { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body) => collect_borrowed(body, scope, out),
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    collect_borrowed(body, scope, out);
                }
                collect_borrowed(default.as_deref().unwrap_or_default(), scope, out);
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                collect_borrowed(try_body, scope, out);
                for catch in catches {
                    collect_borrowed(&catch.body, scope, out);
                }
                collect_borrowed(finally_body.as_deref().unwrap_or_default(), scope, out);
            }
            _ => {}
        }
    }
}

/// Returns the arguments a callee takes by reference, with the parameter index each one binds.
///
/// Positions are only matched for plain positional calls; otherwise one by-reference parameter
/// makes every argument count. A position past the flags belongs to a variadic tail, which the
/// last flag describes.
fn by_reference<'a, 'r>(
    args: &'a [Expr],
    ref_params: &'r [bool],
) -> impl Iterator<Item = (Option<usize>, &'a Expr)> + use<'a, 'r> {
    let tail = ref_params.last().copied().unwrap_or(false);
    let any = ref_params.contains(&true);
    let positional = args
        .iter()
        .all(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)));
    args.iter().enumerate().filter_map(move |(index, arg)| {
        let by_ref = if positional { ref_params.get(index).copied().unwrap_or(tail) } else { any };
        by_ref.then(|| (positional.then_some(index), argument_place(arg)))
    })
}

/// Returns the place an argument names, past the wrappers a call can put around it.
fn argument_place(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. }
        | ExprKind::Spread(value)
        | ExprKind::Reference(value)
        | ExprKind::ErrorSuppress(value) => argument_place(value),
        _ => arg,
    }
}

/// Returns the local at the root of an element place (`$a`, `$a[0][1]`), or `None` for a place
/// inside an object or another expression.
fn element_root(place: &Expr) -> Option<&str> {
    match &place.kind {
        ExprKind::Variable(name) => Some(name),
        ExprKind::ArrayAccess { array: inner, .. } | ExprKind::ErrorSuppress(inner) => element_root(inner),
        _ => None,
    }
}

/// Returns the storage type a by-reference parameter declared as a plain scalar keeps.
fn declared_scalar(ty: &TypeExpr) -> Option<PhpType> {
    Some(match ty {
        TypeExpr::Int => PhpType::Int,
        TypeExpr::Float => PhpType::Float,
        TypeExpr::Bool | TypeExpr::False => PhpType::Bool,
        TypeExpr::Str => PhpType::Str,
        _ => return None,
    })
}

/// Returns whether an array key is a literal that stays a string (`"7"` becomes an integer key).
fn is_string_key(key: &Expr) -> bool {
    matches!(&key.kind, ExprKind::StringLiteral(text)
        if !text.starts_with(|first: char| first == '-' || first.is_ascii_digit()))
}

/// Returns the storage type of an expression when its shape alone decides it.
fn known_type(expr: &Expr) -> Option<PhpType> {
    Some(match &expr.kind {
        ExprKind::StringLiteral(_) => PhpType::Str,
        ExprKind::IntLiteral(_) => PhpType::Int,
        ExprKind::FloatLiteral(_) => PhpType::Float,
        ExprKind::BoolLiteral(_) | ExprKind::Not(_) | ExprKind::InstanceOf { .. } => PhpType::Bool,
        ExprKind::Null => PhpType::Void,
        ExprKind::Negate(inner) => {
            known_type(inner).filter(|ty| matches!(ty, PhpType::Int | PhpType::Float))?
        }
        ExprKind::Cast { target, .. } => match target {
            CastType::Int => PhpType::Int,
            CastType::Float => PhpType::Float,
            CastType::String => PhpType::Str,
            CastType::Bool => PhpType::Bool,
            CastType::Array | CastType::Object => return None,
        },
        ExprKind::BinaryOp { op, .. } => match op {
            BinOp::Concat => PhpType::Str,
            BinOp::Eq
            | BinOp::NotEq
            | BinOp::StrictEq
            | BinOp::StrictNotEq
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::LtEq
            | BinOp::GtEq
            | BinOp::And
            | BinOp::Or
            | BinOp::Xor => PhpType::Bool,
            _ => return None,
        },
        // Only a list of one known element type; anything else needs the checker's own rules.
        ExprKind::ArrayLiteral(items) => {
            let mut elements = items.iter().map(known_type);
            let first = elements.next().unwrap_or(Some(PhpType::Never))?;
            if !elements.all(|element| element.as_ref() == Some(&first)) {
                return None;
            }
            PhpType::Array(Box::new(first))
        }
        ExprKind::ArrayLiteralAssoc(pairs) => {
            let mut values = pairs.iter().map(|(_, value)| known_type(value));
            let first = values.next()??;
            if !pairs.iter().all(|(key, _)| is_string_key(key))
                || !values.all(|value| value.as_ref() == Some(&first))
            {
                return None;
            }
            PhpType::AssocArray { key: Box::new(PhpType::Str), value: Box::new(first) }
        }
        // Two objects share one representation whatever their classes.
        ExprKind::NewObject { .. } | ExprKind::NewGeneric { .. } => PhpType::Object(String::new()),
        ExprKind::FunctionCall { name, args } => {
            if php_symbol_key(name.trim_start_matches('\\')) == "range"
                && args.iter().all(|arg| known_type(arg) == Some(PhpType::Int))
            {
                return Some(PhpType::Array(Box::new(PhpType::Int)));
            }
            let def = crate::builtins::registry::lookup(&php_symbol_key(name.trim_start_matches('\\')))?;
            match &def.return_type {
                scalar @ (PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool) => scalar.clone(),
                _ => return None,
            }
        }
        _ => return None,
    })
}
