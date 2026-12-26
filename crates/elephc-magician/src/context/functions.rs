//! Purpose:
//! Registers dynamic constants, functions, closures, and native function metadata.
//!
//! Called from:
//! - Declaration execution, closure creation, and dynamic function dispatch.
//!
//! Key details:
//! - Synthetic closure identities and native parameter metadata remain context-local.

use super::*;

/// One scalar AOT global constant registered with a persistent eval context.
#[derive(Debug, Clone, PartialEq)]
pub enum EvalNativeGlobalConstant {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    /// Binary PHP string constant with a payload that is not valid UTF-8.
    Bytes(Vec<u8>),
    Resource(i64),
}

/// One AOT *user-declared* global constant registered with a persistent eval context.
///
/// This is a separate registry from [`EvalNativeGlobalConstant`] on purpose: PHP reports
/// user constants under the `user` category, and the values are compiler metadata rather
/// than runtime cells, so nothing here may be merged into the dynamic `define()` map that
/// the native constant inventory exports back to AOT.
#[derive(Debug, Clone, PartialEq)]
pub enum EvalNativeUserConstant {
    /// A scalar constant, sharing the scalar shapes of the Core registry.
    Scalar(EvalNativeGlobalConstant),
    /// A recursively nested array constant, keyed exactly as AOT materialized it.
    Array(Vec<NativeCallableArrayDefaultElement>),
    /// A constant a compiled `define()` creates when it runs, read through its program storage.
    Define(EvalNativeDefine),
}

/// Addresses of the program storage one compiled `define()` fills.
///
/// Both symbols live as long as the program; the boxed cell is only valid while the flag is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvalNativeDefine {
    flag: *const u64,
    cell: *const *mut crate::value::RuntimeCell,
}

impl EvalNativeDefine {
    /// Records the storage of one compiled `define()`.
    ///
    /// # Safety
    /// Both addresses must stay readable for the life of the program, and `cell` must hold a
    /// live boxed value whenever `flag` is nonzero.
    pub unsafe fn new(flag: *const u64, cell: *const *mut crate::value::RuntimeCell) -> Self {
        Self { flag, cell }
    }

    /// Returns the constant's boxed value, or `None` while its `define()` has not run.
    pub fn value(&self) -> Option<RuntimeCellHandle> {
        // SAFETY: `new` requires both addresses to stay readable and the cell to be live here.
        unsafe {
            if *self.flag == 0 || (*self.cell).is_null() {
                return None;
            }
            Some(RuntimeCellHandle::borrowed(RuntimeCellHandle::from_raw(*self.cell)))
        }
    }
}

impl EvalNativeUserConstant {
    /// Returns whether PHP code can see the constant now.
    fn is_defined(&self) -> bool {
        match self {
            Self::Scalar(_) | Self::Array(_) => true,
            Self::Define(define) => define.value().is_some(),
        }
    }
}

impl ElephcEvalContext {
    /// Registers one AOT global constant for eval fetches and Core introspection.
    pub fn define_native_global_constant(
        &mut self,
        name: &str,
        value: EvalNativeGlobalConstant,
    ) -> bool {
        let key = normalize_constant_name(name);
        if key.is_empty() || self.native_global_constants.contains_key(&key) {
            return false;
        }
        self.native_global_constants.insert(key, value);
        true
    }

    /// Returns one registered AOT global constant by its case-sensitive PHP name.
    pub fn native_global_constant(&self, name: &str) -> Option<&EvalNativeGlobalConstant> {
        self.native_global_constants
            .get(&normalize_constant_name(name))
    }

    /// Returns whether an AOT global constant is registered under the requested name.
    pub fn has_native_global_constant(&self, name: &str) -> bool {
        self.native_global_constant(name).is_some()
    }

    /// Returns registered AOT global constants in stable PHP-visible name order.
    pub(crate) fn native_global_constant_entries(
        &self,
    ) -> Vec<(String, EvalNativeGlobalConstant)> {
        let mut entries = self
            .native_global_constants
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    /// Registers one AOT user-declared global constant for eval fetches and introspection.
    ///
    /// Fails when the name is empty or already registered in either native registry, so a
    /// seeded name can never be duplicated by a second registration call. A name already
    /// present in the dynamic `define()` map is rejected too, and left untouched, so a late
    /// seeding call can never shadow or replace a constant a fragment already defined.
    pub fn define_native_user_constant(
        &mut self,
        name: &str,
        value: EvalNativeUserConstant,
    ) -> bool {
        let key = normalize_constant_name(name);
        if key.is_empty()
            || self.native_user_constants.contains_key(&key)
            || self.native_global_constants.contains_key(&key)
            || self.constants.contains_key(&key)
        {
            return false;
        }
        self.native_user_constants.insert(key, value);
        true
    }

    /// Returns one registered AOT user constant by its case-sensitive PHP name.
    pub fn native_user_constant(&self, name: &str) -> Option<&EvalNativeUserConstant> {
        self.native_user_constants
            .get(&normalize_constant_name(name))
            .filter(|constant| constant.is_defined())
    }

    /// Returns whether an AOT user constant is registered under the requested name.
    pub fn has_native_user_constant(&self, name: &str) -> bool {
        self.native_user_constant(name).is_some()
    }

    /// Returns registered AOT user constants in stable PHP-visible name order.
    pub(crate) fn native_user_constant_entries(&self) -> Vec<(String, EvalNativeUserConstant)> {
        let mut entries = self
            .native_user_constants
            .iter()
            .filter(|(_, constant)| constant.is_defined())
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    /// Defines an eval dynamic constant value, failing if the name is invalid or already present.
    pub fn define_constant(&mut self, name: &str, value: RuntimeCellHandle) -> bool {
        let key = normalize_constant_name(name);
        if key.is_empty()
            || self.constants.contains_key(&key)
            || self.native_global_constants.contains_key(&key)
            || self.has_native_user_constant(&key)
        {
            return false;
        }
        self.constant_names
            .insert(key.clone(), name.trim_start_matches('\\').to_string());
        self.constants.insert(key, value);
        true
    }

    /// Returns true when this eval context has a dynamic constant with the requested name.
    pub fn has_constant(&self, name: &str) -> bool {
        self.constants.contains_key(&normalize_constant_name(name))
    }

    /// Returns an eval dynamic constant value by case-sensitive PHP constant name.
    pub fn constant(&self, name: &str) -> Option<RuntimeCellHandle> {
        self.constants.get(&normalize_constant_name(name)).copied().map(RuntimeCellHandle::borrowed)
    }

    /// Returns user-defined constants in stable name order for PHP introspection.
    pub(crate) fn defined_constant_entries(&self) -> Vec<(String, RuntimeCellHandle)> {
        let mut entries = self
            .constants
            .iter()
            .map(|(name, value)| {
                (
                    self.constant_names
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| name.clone()),
                    *value,
                )
            })
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    /// Borrows one dynamic constant in stable name order for a native inventory snapshot.
    pub(crate) fn constant_inventory_entry(&self, index: usize) -> Option<(&str, RuntimeCellHandle)> {
        let mut entries = self.constants.iter().collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(right.0));
        entries.get(index).map(|(name, cell)| {
            (
                self.constant_names
                    .get(*name)
                    .map(String::as_str)
                    .unwrap_or(name.as_str()),
                **cell,
            )
        })
    }

    /// Borrows one eval-only function name, excluding native registrations and closures.
    pub(crate) fn function_inventory_entry(&self, index: usize) -> Option<&str> {
        let mut names = self.functions.keys().collect::<Vec<_>>();
        names.sort();
        names.get(index).map(|name| name.as_str())
    }

    /// Returns eval and generated native user-function names in stable order.
    pub(crate) fn defined_user_function_names(&self) -> Vec<String> {
        let mut names = self.functions.keys().cloned().collect::<Vec<_>>();
        names.extend(self.native_functions.keys().cloned());
        names.sort();
        names.dedup();
        names
    }

    /// Defines a dynamic user function, failing if the name already exists.
    pub fn define_function(
        &mut self,
        name: impl Into<String>,
        mut function: EvalFunction,
    ) -> Result<(), EvalFunction> {
        let name = name.into();
        if self.functions.contains_key(&name) || self.native_functions.contains_key(&name) {
            return Err(function);
        }
        function.declared_in(crate::diagnostic_site::current_file());
        self.functions.insert(name, function);
        Ok(())
    }

    /// Stores one eval closure instance under a context-local synthetic callable name.
    pub fn define_closure(&mut self, closure: EvalClosure) -> String {
        let name = format!("{{closure:eval:{}}}", self.next_closure_id);
        self.next_closure_id += 1;
        self.closures.insert(name.clone(), closure);
        name
    }

    /// Associates a PHP `Closure` object identity with an eval closure callable name.
    pub fn register_closure_object(&mut self, identity: u64, closure_name: &str) {
        self.register_closure_object_target(
            identity,
            EvalClosureObjectTarget::Named(closure_name.to_string()),
        );
    }

    /// Associates a PHP `Closure` object identity with any eval callable target.
    pub fn register_closure_object_target(
        &mut self,
        identity: u64,
        target: EvalClosureObjectTarget,
    ) {
        self.may_have_foreign_pcntl_callables |= target.contains_foreign_context();
        self.closure_objects.insert(identity, target);
    }

    /// Returns the callable target bound to a PHP `Closure` object.
    pub fn closure_object_target(&self, identity: u64) -> Option<&EvalClosureObjectTarget> {
        self.closure_objects.get(&identity)
    }

    /// Returns the eval closure callable name bound to a literal PHP `Closure` object.
    pub fn closure_object_name(&self, identity: u64) -> Option<&str> {
        self.closure_objects
            .get(&identity)
            .and_then(|target| match target {
                EvalClosureObjectTarget::Named(name)
                | EvalClosureObjectTarget::BoundNamed { name, .. } => Some(name.as_str()),
                EvalClosureObjectTarget::NativeDescriptor { display_name, .. } => {
                    Some(display_name.as_str())
                }
                _ => None,
            })
    }

    /// Defines a generated native function callback, failing if the name already exists.
    pub fn define_native_function(
        &mut self,
        name: impl Into<String>,
        mut function: NativeFunction,
    ) -> Result<(), NativeFunction> {
        let name = name.into();
        if self.functions.contains_key(&name) || self.native_functions.contains_key(&name) {
            return Err(function);
        }
        function.name.clone_from(&name);
        self.native_functions.insert(name, function);
        Ok(())
    }

    /// Returns a dynamic user function by its lowercase PHP function name.
    pub fn function(&self, name: &str) -> Option<&EvalFunction> {
        self.functions.get(name)
    }

    /// Returns a dynamic eval closure by its synthetic callable name.
    pub fn closure(&self, name: &str) -> Option<&EvalClosure> {
        self.closures.get(name)
    }

    /// Returns a native AOT function callback by its lowercase PHP function name.
    pub fn native_function(&self, name: &str) -> Option<NativeFunction> {
        let function = self.native_functions.get(name).cloned()?;
        // A strict response entry point stands in for the builtin, which argument errors name.
        Some(match name {
            "__elephc_setcookie_strict" => function.with_public_name("setcookie"),
            "__elephc_setrawcookie_strict" => function.with_public_name("setrawcookie"),
            "__elephc_ob_gzhandler_strict" => function.with_public_name("ob_gzhandler"),
            _ => function,
        })
    }

    /// Records the explicit PHP signature shape for an already registered native AOT callback.
    ///
    /// Emitted from the AST-level signature, so it states the source arity even when a declared
    /// default has no representation in the eval default ABI and is therefore never registered.
    pub fn define_native_function_shape(
        &mut self,
        function_name: &str,
        shape: NativeCallableShape,
    ) -> bool {
        self.native_functions
            .get_mut(function_name)
            .map(|function| function.set_shape(shape))
            .is_some()
    }

    /// Records where the program declares a compiled function or `Class::method`.
    pub(crate) fn define_native_declaration_site(&mut self, name: &str, file: &str, line: i64, is_static: bool) {
        thread_local! {
            /// Declaring files and names seen so far; each is leaked once so frames can borrow it.
            static TEXTS: std::cell::RefCell<std::collections::HashSet<&'static str>> =
                std::cell::RefCell::new(std::collections::HashSet::new());
        }
        let intern = |text: &str| {
            TEXTS.with(|texts| {
                let mut texts = texts.borrow_mut();
                match texts.get(text) {
                    Some(known) => *known,
                    None => {
                        let interned: &'static str = Box::leak(text.to_string().into_boxed_str());
                        texts.insert(interned);
                        interned
                    }
                }
            })
        };
        let site = NativeDeclarationSite { name: intern(name), file: intern(file), line, is_static };
        self.native_declaration_sites.insert(name.to_ascii_lowercase(), site);
    }

    /// Returns where the program declares a compiled function or `Class::method`.
    pub(crate) fn native_declaration_site(&self, name: &str) -> Option<NativeDeclarationSite> {
        self.native_declaration_sites.get(&name.to_ascii_lowercase()).copied()
    }

    /// Records one parameter name for an already registered native AOT callback.
    pub fn define_native_function_param(
        &mut self,
        function_name: &str,
        index: usize,
        param_name: impl Into<String>,
    ) -> bool {
        self.native_functions
            .get_mut(function_name)
            .is_some_and(|function| function.set_param_name(index, param_name))
    }

    /// Records one parameter type for an already registered native AOT callback.
    pub fn define_native_function_param_type(
        &mut self,
        function_name: &str,
        index: usize,
        param_type: EvalParameterType,
    ) -> bool {
        self.native_functions
            .get_mut(function_name)
            .is_some_and(|function| function.set_param_type(index, param_type))
    }

    /// Records one parameter default for an already registered native AOT callback.
    pub fn define_native_function_param_default(
        &mut self,
        function_name: &str,
        index: usize,
        default: NativeCallableDefault,
    ) -> bool {
        self.native_functions
            .get_mut(function_name)
            .is_some_and(|function| function.set_param_default(index, default))
    }

    /// Retains source default names separately from native executable values and Error data.
    pub fn define_native_function_param_default_constant_name(
        &mut self, function_name: &str, index: usize, name: String,
    ) -> bool {
        self.native_functions.get_mut(function_name)
            .is_some_and(|function| function.set_param_default_constant_name(index, name))
    }

    /// Records whether one native AOT callback parameter is by-reference.
    pub fn define_native_function_param_by_ref(
        &mut self,
        function_name: &str,
        index: usize,
        by_ref: bool,
    ) -> bool {
        self.native_functions
            .get_mut(function_name)
            .is_some_and(|function| function.set_param_by_ref(index, by_ref))
    }

    /// Records a native reference parameter's compiled nullable-integer storage shape.
    pub fn define_native_function_param_tagged_scalar_ref(
        &mut self, function_name: &str, index: usize, tagged: bool,
    ) -> bool {
        self.native_functions.get_mut(function_name)
            .is_some_and(|function| function.set_param_tagged_scalar_ref(index, tagged))
    }

    /// Records a native reference parameter's physical boxed pointer-slot ABI.
    pub fn define_native_function_param_boxed_ref(
        &mut self, function_name: &str, index: usize, boxed: bool,
    ) -> bool {
        self.native_functions.get_mut(function_name)
            .is_some_and(|function| function.set_param_boxed_ref(index, boxed))
    }

    /// Records which native AOT callback parameter is variadic.
    pub fn define_native_function_variadic_param(
        &mut self,
        function_name: &str,
        index: usize,
    ) -> bool {
        self.native_functions
            .get_mut(function_name)
            .is_some_and(|function| function.set_variadic_index(index))
    }

    /// Retains one attribute on an already registered native AOT function.
    pub fn define_native_function_attribute(&mut self, function_name: &str, attribute: EvalAttribute) -> bool {
        let key = function_name.trim_start_matches('\\').to_ascii_lowercase();
        self.native_functions.get_mut(&key).is_some_and(|function| {
            function.add_attribute(attribute);
            true
        })
    }

    /// Records that one native AOT callback is declared `function &name()`.
    pub fn define_native_function_returns_reference(&mut self, function_name: &str) -> bool {
        self.native_functions
            .get_mut(function_name)
            .is_some_and(|function| {
                function.set_returns_reference(true);
                true
            })
    }

    /// Records one native AOT callback return type.
    pub fn define_native_function_return_type(
        &mut self,
        function_name: &str,
        return_type: EvalParameterType,
    ) -> bool {
        self.native_functions
            .get_mut(function_name)
            .is_some_and(|function| {
                function.set_return_type(return_type);
                true
            })
    }

    /// Records whether eval may dispatch a native AOT callback through its bridge.
    pub fn define_native_function_bridge_supported(
        &mut self,
        function_name: &str,
        supported: bool,
    ) -> bool {
        self.native_functions
            .get_mut(function_name)
            .is_some_and(|function| {
                function.set_bridge_supported(supported);
                true
            })
    }
}
