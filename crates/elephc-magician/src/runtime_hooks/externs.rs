//! Purpose:
//! Declares generated C-ABI runtime wrapper symbols consumed by eval hooks.
//! These declarations are grouped separately so operation code can stay focused
//! on RuntimeValueOps behavior rather than linkage inventory.
//!
//! Called from:
//! - `crate::runtime_hooks::ops` runtime adapter methods.
//! - `crate::runtime_hooks::ElephcRuntimeOps` shared argument packing helpers.
//!
//! Key details:
//! - Symbols are provided by the main elephc runtime object when eval is enabled.
//! - Null return pointers are translated to `EvalStatus::RuntimeFatal` by callers.

use std::ffi::c_void;

use crate::value::RuntimeCell;

#[cfg(not(test))]
unsafe extern "C" {
    /// Casts one borrowed Mixed value to a fresh boxed PHP array.
    pub(super) fn __elephc_eval_value_cast_array(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Shares find (0), push (1), and saved-depth restore (2) with the native debug walk.
    pub(super) fn __elephc_eval_debug_guard(value: *mut RuntimeCell, operation: u64, depth: u64) -> u64;

    /// Boxes a borrowed persistent native descriptor for a lazy Reflection default factory.
    pub(super) fn __elephc_eval_value_callable_from_raw(descriptor: usize) -> *mut RuntimeCell;
    /// Moves the realpath cache epoch after an interpreted builtin changed a path.
    pub(super) fn __rt_realpath_cache_invalidate();
    /// Contains a three-argument descriptor invocation and transfers only a successful owned result.
    pub(super) fn __elephc_eval_invoke_native_callable_v2(
        callback: *mut RuntimeCell,
        arguments: *mut RuntimeCell,
        invocation_scope: i64,
        output: *mut *mut RuntimeCell,
    ) -> u64;
    /// Wraps a PHP value in an independently owned runtime reference cell.
    pub(super) fn __elephc_eval_value_reference_new(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Reports whether a boxed value is a runtime reference cell.
    pub(super) fn __elephc_eval_value_is_reference(value: *mut RuntimeCell) -> u64;
    /// Reports whether a persistent reference has another physical owner.
    pub(super) fn __elephc_eval_value_reference_is_shared(value: *mut RuntimeCell) -> u64;
    /// Replaces a reference payload and transfers its previous value to the caller.
    pub(super) fn __elephc_eval_value_reference_replace(reference: *mut RuntimeCell, value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Makes an ordinary value copy detached from a reference cell.
    pub(super) fn __elephc_eval_value_copy(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Updates the canonical resource subtype, or marks it closed when subtype is negative.
    pub(super) fn __elephc_eval_resource_state(resource: *mut RuntimeCell, subtype: i64);
    /// Writes an already-dispatched diagnostic without invoking the user handler again.
    pub(super) fn __elephc_eval_warning_raw(message: *const u8, length: u64);
    /// Records a diagnostic no user handler took as `error_get_last()`'s answer; the host
    /// copies both strings.
    pub(super) fn __elephc_eval_record_last_error(
        level: i64,
        message: *const u8,
        message_length: u64,
        file: *const u8,
        file_length: u64,
        line: i64,
    );
    /// Returns one owned boxed native backtrace frame or null after the final visible frame.
    pub(super) fn __elephc_eval_backtrace_entry(index: u64, options: i64) -> *mut RuntimeCell;
    /// Publishes the interpreter's current file descriptor (`{ptr, len}`) and line as the call
    /// site the next compiled callee records for its own frame.
    pub(super) fn __elephc_eval_publish_native_call_site(descriptor: *const usize, line: i64);
    /// Publishes the interpreter's current file descriptor (`{ptr, len}`) and line as the
    /// location the next runtime warning names.
    pub(super) fn __elephc_eval_publish_diagnostic_site(descriptor: *const usize, line: i64);
    /// Returns an owned boxed snapshot of the shared native resource inventory.
    pub(super) fn __elephc_eval_resource_inventory(selector: i64) -> *mut RuntimeCell;
    /// Returns the host's stream-context options of a host payload as an owned boxed array, or null.
    pub(super) fn __elephc_eval_context_options(payload: i64) -> *mut RuntimeCell;
    /// Installs boxed options (a non-associative value clears them) on the host's default context.
    pub(super) fn __elephc_eval_context_set_options(payload: i64, options: *mut RuntimeCell) -> i64;
    /// Gets or replaces the native PHP error-reporting mask.
    pub(super) fn __elephc_eval_error_reporting(replacement: i64, replace: u64) -> i64;
    /// Installs an eval callback into the native user-error-handler stack.
    pub(super) fn __elephc_eval_error_handler_set(
        context: *const c_void,
        callback: *mut RuntimeCell,
        levels: i64,
        previous_out: *mut *mut RuntimeCell,
    ) -> i32;
    /// Restores the prior native user-error-handler stack entry.
    pub(super) fn __elephc_eval_error_handler_restore() -> i32;
    /// Returns the retained active native user error handler callback, or null.
    pub(super) fn __elephc_eval_error_handler_get() -> *mut RuntimeCell;
    /// Invokes the native user error handler with a boxed argument array.
    pub(super) fn __elephc_eval_error_handler_dispatch(
        level: i64,
        args: *mut RuntimeCell,
        result_out: *mut *mut RuntimeCell,
        invoked_out: *mut u64,
    ) -> i32;
    /// Installs an eval callback into the native exception-handler stack.
    pub(super) fn __elephc_eval_exception_handler_set(
        context: *const c_void,
        callback: *mut RuntimeCell,
        previous_out: *mut *mut RuntimeCell,
    ) -> i32;
    /// Restores the prior native exception-handler stack entry.
    pub(super) fn __elephc_eval_exception_handler_restore() -> i32;
    /// Returns the retained active native exception handler callback, or null.
    pub(super) fn __elephc_eval_exception_handler_get() -> *mut RuntimeCell;
    /// Calls one typed generated-runtime builtin over borrowed boxed arguments.
    pub(super) fn __elephc_runtime_builtin_call_v1(
        runtime_builtin_id: u32,
        args: *const *mut RuntimeCell,
        arg_count: u64,
        context: *const c_void,
        result_out: *mut *mut RuntimeCell,
    ) -> i32;
    /// Collects native cycles and transfers an escaping Throwable as an owned boxed output.
    #[link_name = "__elephc_eval_gc_collect_cycles_v2"]
    pub(super) fn __elephc_eval_gc_collect_cycles(throwable_out: *mut *mut RuntimeCell) -> i64;
    /// Disables native automatic cycle collection and returns the internal void-result placeholder.
    pub(super) fn __elephc_eval_gc_disable() -> i64;
    /// Enables native automatic cycle collection and returns the internal void-result placeholder.
    pub(super) fn __elephc_eval_gc_enable() -> i64;
    /// Reports whether native cycle collection is enabled.
    pub(super) fn __elephc_eval_gc_enabled() -> i64;
    /// Returns the native allocator-cache reclamation result.
    pub(super) fn __elephc_eval_gc_mem_caches() -> i64;
    /// Reads one native cycle-collector status metric selected by its ABI identifier.
    pub(super) fn __elephc_eval_gc_status_metric(metric: u64) -> i64;
    /// Allocates an owned boxed indexed array with the requested initial capacity.
    pub(super) fn __elephc_eval_value_array_new(capacity: u64) -> *mut RuntimeCell;
    /// Allocates boxed array storage specialized for string elements.
    pub(super) fn __elephc_eval_value_string_array_new(capacity: u64) -> *mut RuntimeCell;
    /// Appends the supplied byte string to a boxed string array.
    pub(super) fn __elephc_eval_value_string_array_push(
        array: *mut RuntimeCell,
        value_ptr: *const u8,
        value_len: u64,
    ) -> *mut RuntimeCell;
    /// Allocates boxed array storage specialized for direct object elements.
    pub(super) fn __elephc_eval_value_object_array_new(capacity: u64) -> *mut RuntimeCell;
    /// Appends a boxed object to a boxed direct-object array, retaining it for the array.
    pub(super) fn __elephc_eval_value_object_array_push(
        array: *mut RuntimeCell,
        object: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Allocates a boxed associative array with the requested initial capacity.
    pub(super) fn __elephc_eval_value_assoc_new(capacity: u64) -> *mut RuntimeCell;
    /// Reads a boxed array element after normalizing the supplied PHP key.
    pub(super) fn __elephc_eval_value_array_get(
        array: *mut RuntimeCell,
        index: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Boxes whether the supplied key exists in the array.
    pub(super) fn __elephc_eval_value_array_key_exists(
        key: *mut RuntimeCell,
        array: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the boxed key at the requested insertion-order position.
    pub(super) fn __elephc_eval_value_array_iter_key(
        array: *mut RuntimeCell,
        position: u64,
    ) -> *mut RuntimeCell;
    /// Copies one element by exact insertion-order position without normalizing keys.
    pub(super) fn __elephc_eval_value_array_iter_value(array: *mut RuntimeCell, position: u64) -> *mut RuntimeCell;
    /// Stores a copied element under the normalized key and returns the mutated array box.
    pub(super) fn __elephc_eval_value_array_set(
        array: *mut RuntimeCell,
        index: *mut RuntimeCell,
        value: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Fetches or mutates attached SPL storage behind one protected versioned boundary.
    pub(super) fn __elephc_eval_spl_storage_write_v1(
        operation: u64,
        array: *mut RuntimeCell,
        index: *mut RuntimeCell,
        payload: *mut RuntimeCell,
    ) -> u64;
    /// Reads an instance property using the supplied visibility scope.
    pub(super) fn __elephc_eval_value_property_get(
        object: *mut RuntimeCell,
        name_ptr: *const u8,
        name_len: u64,
        scope_ptr: *const u8,
        scope_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns an owned alias of eligible native property storage, or null when unsupported.
    pub(super) fn __elephc_eval_value_property_reference(
        object: *mut RuntimeCell,
        name_ptr: *const u8,
        name_len: u64,
        scope_ptr: *const u8,
        scope_len: u64,
    ) -> *mut RuntimeCell;
    /// Tests whether an instance property is initialized and visible in the supplied scope.
    pub(super) fn __elephc_eval_value_property_is_initialized(
        object: *mut RuntimeCell,
        name_ptr: *const u8,
        name_len: u64,
        scope_ptr: *const u8,
        scope_len: u64,
    ) -> u64;
    /// Writes an instance property using the supplied visibility scope.
    pub(super) fn __elephc_eval_value_property_set(
        object: *mut RuntimeCell,
        name_ptr: *const u8,
        name_len: u64,
        value: *mut RuntimeCell,
        scope_ptr: *const u8,
        scope_len: u64,
        // A `\Closure`-typed property slot holds a descriptor, and converting a boxed eval
        // callback into one needs the active eval context for the dynamic fallback.
        context: *const c_void,
    ) -> u64;
    /// Registers a receiver/property guard and reports whether the magic setter may be entered.
    pub(super) fn __elephc_eval_magic_set_guard_push(
        object_identity: u64,
        name_ptr: *const u8,
        name_len: u64,
        node: *mut u64,
    ) -> u64;
    /// Removes the supplied magic-setter guard from the native guard chain.
    pub(super) fn __elephc_eval_magic_set_guard_pop(node: *mut u64);
    /// Stores one serialized property on the class-like's DECLARED slot, ignoring visibility.
    pub(super) fn __elephc_eval_value_hydrate_property(
        object: *mut RuntimeCell,
        key_ptr: *const u8,
        key_len: u64,
        value: *mut RuntimeCell,
    );

    /// Clears a native typed slot and returns any escaping exception through the owned output box.
    #[link_name = "__elephc_eval_value_typed_property_unset_v2"]
    pub(super) fn __elephc_eval_value_typed_property_unset(
        object: *mut RuntimeCell,
        name_ptr: *const u8,
        name_len: u64,
        scope_ptr: *const u8,
        scope_len: u64,
        throwable_out: *mut *mut RuntimeCell,
    ) -> u64;
    /// Returns an owned boxed native static-property value using the supplied access scope.
    pub(super) fn __elephc_eval_value_static_property_get(
        class_ptr: *const u8,
        class_len: u64,
        name_ptr: *const u8,
        name_len: u64,
        scope_ptr: *const u8,
        scope_len: u64,
    ) -> *mut RuntimeCell;
    /// Retains an eligible native static property reference under the supplied access scope.
    pub(super) fn __elephc_eval_value_static_property_reference(
        class_ptr: *const u8,
        class_len: u64,
        name_ptr: *const u8,
        name_len: u64,
        scope_ptr: *const u8,
        scope_len: u64,
    ) -> *mut RuntimeCell;
    /// Tests initialization of a scoped static property.
    pub(super) fn __elephc_eval_value_static_property_is_initialized(
        class_ptr: *const u8,
        class_len: u64,
        name_ptr: *const u8,
        name_len: u64,
        scope_ptr: *const u8,
        scope_len: u64,
    ) -> u64;
    /// Writes a static property using the named class and visibility scope.
    pub(super) fn __elephc_eval_value_static_property_set(
        class_ptr: *const u8,
        class_len: u64,
        name_ptr: *const u8,
        name_len: u64,
        value: *mut RuntimeCell,
        scope_ptr: *const u8,
        scope_len: u64,
    ) -> u64;
    /// Returns a class constant through the supplied visibility scope.
    pub(super) fn __elephc_eval_value_class_constant_get(
        class_ptr: *const u8,
        class_len: u64,
        name_ptr: *const u8,
        name_len: u64,
        scope_ptr: *const u8,
        scope_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns a boxed shallow clone for stdClass/eval object storage.
    pub(super) fn __elephc_eval_value_object_clone_shallow(
        object: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns a boxed Mixed object cell for a borrowed raw object payload.
    pub(super) fn __elephc_eval_value_object_from_raw(
        object: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the number of enumerable properties in the boxed object.
    pub(super) fn __elephc_eval_value_object_property_len(object: *mut RuntimeCell) -> u64;
    /// Returns the compiled `(array)` cast of a boxed object, or null for a non-object.
    pub(super) fn __elephc_eval_value_object_to_array(object: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Returns the boxed property name at an enumeration position.
    pub(super) fn __elephc_eval_value_object_property_iter_key(
        object: *mut RuntimeCell,
        position: u64,
    ) -> *mut RuntimeCell;

    /// Reports whether the native object stores the named dynamic property.
    pub(super) fn __elephc_eval_value_dynamic_property_exists(
        object: *mut RuntimeCell,
        property_ptr: *const u8,
        property_len: u64,
    ) -> u64;
    /// Invokes a scoped native instance method over the boxed argument array.
    pub(super) fn __elephc_eval_value_method_call(
        object: *mut RuntimeCell,
        name_ptr: *const u8,
        name_len: u64,
        args: *mut RuntimeCell,
        scope_ptr: *const u8,
        scope_len: u64,
        context: *const c_void,
    ) -> *mut RuntimeCell;
    /// Invokes a scoped native static method over a borrowed argument array.
    pub(super) fn __elephc_eval_value_static_method_call(
        class_ptr: *const u8,
        class_len: u64,
        name_ptr: *const u8,
        name_len: u64,
        args: *mut RuntimeCell,
        scope_ptr: *const u8,
        scope_len: u64,
        context: *const c_void,
    ) -> *mut RuntimeCell;
    /// Constructs a boxed ReflectionAttribute from its name, arguments, and target flags.
    pub(super) fn __elephc_eval_reflection_attribute_new(
        name_ptr: *const u8,
        name_len: u64,
        args: *mut RuntimeCell,
        target: u64,
        repeated: u64,
        // PHP's `ReflectionAttribute::__toString()` rendering: only the interpreter knows the
        // literal arguments a runtime-declared class carries, so it renders and hands it over.
        string_ptr: *const u8,
        string_len: u64,
    ) -> *mut RuntimeCell;
    /// Constructs a boxed reflection owner from prepared member and hierarchy metadata.
    pub(super) fn __elephc_eval_reflection_owner_new(
        owner_kind: u64,
        name_ptr: *const u8,
        name_len: u64,
        attrs: *mut RuntimeCell,
        interface_names: *mut RuntimeCell,
        trait_names: *mut RuntimeCell,
        method_names: *mut RuntimeCell,
        property_names: *mut RuntimeCell,
        method_objects: *mut RuntimeCell,
        property_objects: *mut RuntimeCell,
        parent_class: *mut RuntimeCell,
        flags: u64,
        modifiers: u64,
        method_modifiers: u64,
        constant_value: *mut RuntimeCell,
        backing_value: *mut RuntimeCell,
        constructor: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns generated flags for the named native method.
    pub(super) fn __elephc_eval_reflection_method_flags(
        class_ptr: *const u8,
        class_len: u64,
        method_ptr: *const u8,
        method_len: u64,
    ) -> u64;
    /// Returns the boxed declaring-class name for a native method.
    pub(super) fn __elephc_eval_reflection_method_declaring_class(
        class_ptr: *const u8,
        class_len: u64,
        method_ptr: *const u8,
        method_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns boxed method names from the generated class metadata.
    pub(super) fn __elephc_eval_reflection_method_names(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns the boxed source-file path recorded by generated reflection metadata.
    pub(super) fn __elephc_eval_reflection_source_file() -> *mut RuntimeCell;
    pub(super) fn __elephc_eval_reflection_class_source_file(
        class_name_ptr: *const u8,
        class_name_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns flags from the generated metadata for a named native class.
    pub(super) fn __elephc_eval_reflection_class_flags(
        class_ptr: *const u8,
        class_len: u64,
    ) -> u64;
    pub(super) fn __elephc_eval_reflection_class_name(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    pub(super) fn __elephc_eval_reflection_class_doc_comment(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns generated flags for the named native property.
    pub(super) fn __elephc_eval_reflection_property_flags(
        class_ptr: *const u8,
        class_len: u64,
        property_ptr: *const u8,
        property_len: u64,
    ) -> u64;
    /// Returns the boxed declaring-class name for a native property.
    pub(super) fn __elephc_eval_reflection_property_declaring_class(
        class_ptr: *const u8,
        class_len: u64,
        property_ptr: *const u8,
        property_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns boxed property names from the generated class metadata.
    pub(super) fn __elephc_eval_reflection_property_names(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns the boxed value of a reflected native class constant.
    pub(super) fn __elephc_eval_reflection_constant_value(
        class_ptr: *const u8,
        class_len: u64,
        constant_ptr: *const u8,
        constant_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns generated flags for the named native constant.
    pub(super) fn __elephc_eval_reflection_constant_flags(
        class_ptr: *const u8,
        class_len: u64,
        constant_ptr: *const u8,
        constant_len: u64,
    ) -> u64;
    /// Returns the boxed declaring-class name for a native constant.
    pub(super) fn __elephc_eval_reflection_constant_declaring_class(
        class_ptr: *const u8,
        class_len: u64,
        constant_ptr: *const u8,
        constant_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns boxed constant names from the generated class metadata.
    pub(super) fn __elephc_eval_reflection_constant_names(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns boxed interface names from native class metadata.
    pub(super) fn __elephc_eval_reflection_class_interface_names(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns boxed trait names from native class metadata.
    pub(super) fn __elephc_eval_reflection_class_trait_names(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns boxed names of aliases introduced by native trait composition.
    pub(super) fn __elephc_eval_reflection_class_trait_alias_names(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    /// Returns boxed source methods corresponding to native trait aliases.
    pub(super) fn __elephc_eval_reflection_class_trait_alias_sources(
        class_ptr: *const u8,
        class_len: u64,
    ) -> *mut RuntimeCell;
    /// Allocates a boxed instance of the named native class before constructor dispatch.
    pub(super) fn __elephc_eval_value_new_object(
        name_ptr: *const u8,
        name_len: u64,
    ) -> *mut RuntimeCell;
    /// Runs the native constructor with prepared arguments and an explicit calling scope.
    pub(super) fn __elephc_eval_value_construct_object(
        object: *mut RuntimeCell,
        args: *mut RuntimeCell,
        scope_ptr: *const u8,
        scope_len: u64,
        context: *const c_void,
        target_class_ptr: *const u8,
        target_class_len: u64,
    ) -> u64;
    #[link_name = "__elephc_eval_value_take_pending_throwable_v2"]
    /// Transfers the pending native Throwable box to the caller, clearing its pending slot.
    pub(super) fn __elephc_eval_value_take_pending_throwable() -> *mut RuntimeCell;
    /// Consumes an owned Mixed value and returns a contained native exception status.
    pub(super) fn __elephc_eval_value_release_protected(value: *mut RuntimeCell) -> u64;
    /// Completes a native cycle scan and returns a contained exception status.
    pub(super) fn __elephc_eval_collect_cycles() -> u64;
    /// Tests whether generated native class metadata contains the given name.
    pub(super) fn __elephc_eval_class_exists(name_ptr: *const u8, name_len: u64) -> u64;
    /// Tests whether generated native interface metadata contains the given name.
    pub(super) fn __elephc_eval_interface_exists(name_ptr: *const u8, name_len: u64) -> u64;
    /// Tests the object or class hierarchy, optionally excluding the class itself.
    pub(super) fn __elephc_eval_value_is_a(
        object_or_class: *mut RuntimeCell,
        target_ptr: *const u8,
        target_len: u64,
        exclude_self: u64,
    ) -> u64;
    /// Returns the class name associated with a boxed object.
    pub(super) fn __elephc_eval_value_object_class_name(
        object: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the parent class name for a boxed object or class-name value.
    pub(super) fn __elephc_eval_value_parent_class_name(
        object_or_class: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns whether generated trait metadata contains the requested PHP name.
    pub(super) fn __elephc_eval_trait_exists(name_ptr: *const u8, name_len: u64) -> u64;
    /// Returns whether generated enum metadata contains the requested PHP name.
    pub(super) fn __elephc_eval_enum_exists(name_ptr: *const u8, name_len: u64) -> u64;
    /// Returns the request-scoped load flag of a class the build without the interpreter carries only so an
    /// existence probe can be answered, or null when the name is not one of those.
    ///
    /// The name must be LOWERCASE: php class names are case-insensitive and the generated table
    /// stores them folded.
    pub(super) fn __elephc_eval_class_deferred_lookup(
        name_ptr: *const u8,
        name_len: u64,
    ) -> *mut u64;
    /// Raises the load state of every class-like one compiler-included source declares: its
    /// interfaces' activation cells and its probe-only classes' load flags. The path must be the
    /// canonical spelling the generated source table stores.
    pub(super) fn __elephc_eval_source_activate(path_ptr: *const u8, path_len: u64) -> u64;
    /// Returns the element count of a boxed array.
    pub(super) fn __elephc_eval_value_array_len(array: *mut RuntimeCell) -> u64;
    /// Tests whether the boxed value uses a supported array representation.
    pub(super) fn __elephc_eval_value_is_array_like(value: *mut RuntimeCell) -> u64;
    /// Tests whether the current dereferenced PHP value is null.
    pub(super) fn __elephc_eval_value_is_null(value: *mut RuntimeCell) -> u64;
    /// Returns the runtime tag of the current dereferenced PHP value.
    pub(super) fn __elephc_eval_value_type_tag(value: *mut RuntimeCell) -> u64;
    /// Rebinds a compiled closure descriptor to a new `$this` (null keeps the captures) and
    /// returns the boxed copy.
    pub(super) fn __elephc_eval_value_closure_bind(
        closure: *mut RuntimeCell,
        new_this: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Wraps a caller-owned boxed pointer slot for native callable reference binding.
    pub(super) fn __elephc_eval_value_invoker_ref_cell(
        slot: *mut *mut crate::value::RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Wraps a pinned managed cell in a marker that owns no share of it.
    pub(super) fn __elephc_eval_value_invoker_borrowed_ref_cell(
        slot: *mut *mut crate::value::RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Allocates a managed native Mixed slot that owns the existing PHP reference.
    pub(super) fn __elephc_eval_value_native_mixed_reference_cell(
        reference: *mut RuntimeCell,
        pin: *mut c_void,
    ) -> u64;
    /// Retains an existing reference in a caller-owned invisible argument record.
    pub(super) fn __elephc_eval_value_native_reference_owner_pin_v1(
        reference: *mut RuntimeCell, pin: *mut c_void, cell: u64, staging: *mut c_void,
    ) -> u64;
    /// Unlinks an argument root and transfers its owner without running native or eval destructors.
    pub(super) fn __elephc_eval_value_native_reference_owner_take_v1(pin: *mut c_void) -> *mut RuntimeCell;
    /// Unlinks a staging root before consuming its owner and updating the boxed Throwable chain.
    pub(super) fn __elephc_eval_value_native_reference_pin_release_v1(
        pin: *mut c_void,
        thrown: *mut *mut RuntimeCell,
    ) -> u64;
    /// Wraps a typed raw slot for native callable reference binding.
    pub(super) fn __elephc_eval_value_invoker_raw_ref_cell(
        slot: *mut c_void,
        source_tag: u64,
    ) -> *mut RuntimeCell;
    /// Extracts the low raw payload word from a boxed runtime value.
    pub(super) fn __elephc_eval_value_raw_word(value: *mut RuntimeCell) -> u64;
    /// Extracts the high raw payload word from a boxed runtime value.
    pub(super) fn __elephc_eval_value_raw_high_word(value: *mut RuntimeCell) -> u64;
    /// Duplicates raw string storage for a staged native by-reference slot.
    pub(super) fn __elephc_eval_value_retain_raw_string(
        ptr: u64,
        len: u64,
        out_len: *mut u64,
    ) -> u64;
    /// Boxes raw string storage back into a runtime value for eval writeback.
    pub(super) fn __elephc_eval_value_from_raw_string(ptr: u64, len: u64) -> *mut RuntimeCell;
    /// Releases raw string storage owned by a staged native by-reference slot.
    pub(super) fn __elephc_eval_value_release_raw_string(ptr: u64, len: u64);
    /// Retains one raw heap payload word for a staged native by-reference slot.
    pub(super) fn __elephc_eval_value_retain_raw_heap_word(word: u64) -> u64;
    /// Boxes one one-word raw payload back into a runtime value using a known tag.
    pub(super) fn __elephc_eval_value_from_raw_word(
        source_tag: u64,
        word: u64,
    ) -> *mut RuntimeCell;
    /// Boxes one raw heap payload word back into a runtime value.
    pub(super) fn __elephc_eval_value_from_raw_heap_word(word: u64) -> *mut RuntimeCell;
    /// Releases one raw heap payload word owned by a staged by-reference slot.
    pub(super) fn __elephc_eval_value_release_raw_heap_word(word: u64);
    /// Returns the unboxed object payload pointer for object-tagged eval values.
    pub(super) fn __elephc_eval_value_object_identity(value: *mut RuntimeCell) -> u64;
    /// Returns the PHP object handle (`spl_object_id`) for object-tagged eval values.
    pub(super) fn __elephc_eval_value_object_handle(value: *mut RuntimeCell) -> u64;
    /// Emits the supplied warning bytes through the native diagnostic path.
    pub(super) fn __elephc_eval_warning(message_ptr: *const u8, message_len: u64);
    /// Emits warning bytes through the native diagnostic path at the supplied source line.
    pub(super) fn __elephc_eval_warning_at(message_ptr: *const u8, message_len: u64, line: u64);
    /// Emits a fatal diagnostic and terminates through the native runtime path.
    pub(super) fn __elephc_eval_fatal(message_ptr: *const u8, message_len: u64);
    /// Mirrors Magician's signal-dispatch region into the generated runtime Fiber guard.
    pub(super) fn __elephc_eval_set_pcntl_dispatching(active: u64);
    /// Asks the next descriptor invoker to catch native throws for this interpreter call.
    pub(super) fn __elephc_eval_request_invoker_boundary();
    /// Enters (non-zero) or leaves (zero) one runtime `@` diagnostic-suppression scope.
    pub(super) fn __elephc_eval_diag_suppression(enter: u64);
    /// Returns the compiled runtime's userspace stream-wrapper table: 64 entries of
    /// `(protocol_ptr, protocol_len, class_ptr, class_len)`, free when `protocol_ptr` is null.
    pub(super) fn __elephc_eval_user_wrapper_table() -> *const u64;
    /// Allocates a boxed PHP null value.
    pub(super) fn __elephc_eval_value_null() -> *mut RuntimeCell;
    /// Boxes the running `Fiber` object, or null on the main thread.
    pub(super) fn __elephc_eval_value_fiber_current() -> *mut RuntimeCell;
    /// Allocates a boxed PHP boolean from the supplied truth value.
    pub(super) fn __elephc_eval_value_bool(value: u64) -> *mut RuntimeCell;
    /// Allocates a boxed PHP signed integer.
    pub(super) fn __elephc_eval_value_int(value: i64) -> *mut RuntimeCell;
    /// Boxes a native resource payload for eval operations. `binds_default_context` is nonzero
    /// for everything but a stream-context: php numbers the default context at the first stream
    /// a run opens, but a context created first takes the id before it.
    pub(super) fn __elephc_eval_value_resource(value: i64, binds_default_context: i64) -> *mut RuntimeCell;
    /// Boxes an eval hash-context table key as an inert (id-less, destructor-less) resource.
    pub(super) fn __elephc_eval_value_hash_context(value: i64) -> *mut RuntimeCell;
    /// Allocates a boxed PHP floating-point value.
    pub(super) fn __elephc_eval_value_float(value: f64) -> *mut RuntimeCell;
    /// Copies and boxes a newly produced string using ordinary native ownership.
    pub(super) fn __elephc_eval_value_string(ptr: *const u8, len: u64) -> *mut RuntimeCell;
    /// Copies a PHP literal and gives the boxed native payload an interned logical origin.
    pub(super) fn __elephc_eval_value_string_literal(ptr: *const u8, len: u64) -> *mut RuntimeCell;
    /// Converts the input into a boxed PHP integer value.
    pub(super) fn __elephc_eval_value_cast_int(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Converts the input into a boxed PHP floating-point value.
    pub(super) fn __elephc_eval_value_cast_float(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Converts the input into a boxed PHP string value.
    pub(super) fn __elephc_eval_value_cast_string(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Converts the input into a boxed PHP boolean value.
    pub(super) fn __elephc_eval_value_cast_bool(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Returns the boxed absolute value of a numeric input.
    pub(super) fn __elephc_eval_value_abs(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Returns the boxed floating-point value rounded toward positive infinity.
    pub(super) fn __elephc_eval_value_ceil(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Returns the boxed floating-point value rounded toward negative infinity.
    pub(super) fn __elephc_eval_value_floor(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Returns the boxed square root of a numeric input.
    pub(super) fn __elephc_eval_value_sqrt(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Returns the boxed bytewise reversal of the input string.
    pub(super) fn __elephc_eval_value_strrev(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Returns a boxed floating-point quotient with PHP fdiv semantics.
    pub(super) fn __elephc_eval_value_fdiv(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the boxed floating-point remainder of the supplied operands.
    pub(super) fn __elephc_eval_value_fmod(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the boxed result of PHP addition for the supplied operands.
    pub(super) fn __elephc_eval_value_add(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the boxed result of PHP subtraction for the supplied operands.
    pub(super) fn __elephc_eval_value_sub(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the boxed result of PHP multiplication for the supplied operands.
    pub(super) fn __elephc_eval_value_mul(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the boxed result of PHP division for the supplied operands.
    pub(super) fn __elephc_eval_value_div(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the boxed integer remainder of the supplied operands.
    pub(super) fn __elephc_eval_value_mod(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Returns the boxed result of raising the left operand to the right operand.
    pub(super) fn __elephc_eval_value_pow(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Rounds a numeric value using the optional boxed precision argument.
    pub(super) fn __elephc_eval_value_round(
        value: *mut RuntimeCell,
        precision: *mut RuntimeCell,
        has_precision: u64,
    ) -> *mut RuntimeCell;
    /// Applies the selected binary bitwise operation to boxed operands.
    pub(super) fn __elephc_eval_value_bitwise(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
        op: u64,
    ) -> *mut RuntimeCell;
    /// Borrows a value and publishes an owned complement, returning protected native status.
    pub(super) fn __elephc_eval_value_bit_not_v1(
        value: *mut RuntimeCell, result: *mut *mut RuntimeCell,
    ) -> u64;
    /// Returns the boxed concatenation of the supplied PHP values.
    pub(super) fn __elephc_eval_value_concat(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Boxes the result of the selected PHP comparison operation.
    pub(super) fn __elephc_eval_value_compare(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
        op: u64,
    ) -> *mut RuntimeCell;
    /// Boxes the three-way PHP comparison result for the supplied operands.
    pub(super) fn __elephc_eval_value_spaceship(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> *mut RuntimeCell;
    /// Compares normalized array keys with the compiled runtime's regular ordering.
    pub(super) fn __elephc_eval_value_regular_key_compare(
        left: *mut RuntimeCell,
        right: *mut RuntimeCell,
    ) -> i64;
    /// Runs a borrowed output request without unwinding through the Rust caller.
    pub(super) fn __elephc_eval_output_v1(
        request: *mut elephc_builtin_contract::output_abi::OutputRequestV1,
    ) -> u64;
    /// Exposes a boxed string through caller-provided pointer and length outputs.
    pub(super) fn __elephc_eval_value_string_bytes(
        value: *mut RuntimeCell,
        out_ptr: *mut *const u8,
        out_len: *mut u64,
    ) -> u64;
    /// Returns the PHP truth value of a boxed runtime value.
    pub(super) fn __elephc_eval_value_truthy(value: *mut RuntimeCell) -> u64;
    /// Starts a default output buffer through the legacy native adapter.
    pub(super) fn __elephc_eval_ob_start() -> i64;
    /// Returns the number of active native output buffers.
    pub(super) fn __elephc_eval_ob_level() -> i64;
    /// Returns the top buffer length or the no-buffer sentinel.
    pub(super) fn __elephc_eval_ob_length() -> i64;
    /// Copies the top buffer contents into an owned string returned through output slots.
    pub(super) fn __elephc_eval_ob_contents(out_ptr: *mut *const u8, out_len: *mut i64) -> i64;
    /// Returns used bytes and allocated capacity for the requested buffer level.
    pub(super) fn __elephc_eval_ob_stats(index: i64, out_used: *mut i64, out_size: *mut i64)
        -> i64;
    /// Updates native implicit-flush behavior from the supplied boolean flag.
    pub(super) fn __elephc_eval_ob_implicit_flush(enable: i64);
    /// Releases a string returned by an output-buffer contents adapter.
    pub(super) fn __elephc_eval_ob_release_string(ptr: *const u8);
    /// Returns chunk size, operation flags, and started state for a buffer slot.
    pub(super) fn __elephc_eval_ob_slot_meta(
        index: i64,
        out_chunk: *mut i64,
        out_flags: *mut i64,
        out_user_started: *mut i64,
    ) -> i64;
    /// Returns the display-name byte view for the requested active buffer slot.
    pub(super) fn __elephc_eval_ob_slot_name(
        index: i64,
        out_ptr: *mut *const u8,
        out_len: *mut i64,
    ) -> i64;
    /// Installs the invocation and per-buffer retirement callbacks together.
    pub(super) fn __elephc_eval_install_ob_handler_hook(callback: usize, release: usize);
    /// Returns object identity when releasing this boxed owner would retire the object.
    pub(super) fn __elephc_eval_value_final_object_identity(value: *mut RuntimeCell) -> u64;
    /// Consumes a boxed owner, preserving or chaining the owned Throwable already held by the slot.
    /// Returns nonzero only if this release caught a new exception.
    pub(super) fn __elephc_eval_value_release_v3(value: *mut RuntimeCell, throwable: *mut *mut RuntimeCell) -> i32;
    /// Retains a boxed native value and returns the same pointer.
    pub(super) fn __elephc_eval_value_retain(value: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Reads the generated runtime's live-heap byte counter (`$real_usage` selects the arena
    /// bump offset instead). The counters live in generated-runtime storage, so eval has to ask
    /// the compiled side rather than describe a heap of its own.
    pub(super) fn __elephc_eval_memory_get_usage(real_usage: i64) -> i64;
    /// Reads the generated runtime's peak live-heap byte counter, with the same flag.
    pub(super) fn __elephc_eval_memory_get_peak_usage(real_usage: i64) -> i64;
    /// Retains the original boxed handler value installed by compiled AOT code.
    pub(super) fn __elephc_eval_pcntl_aot_signal_handler(signal: i64) -> *mut RuntimeCell;
    /// Installs the eval destructor callback (v2 owned-Throwable protocol) and the owner filter.
    ///
    /// The filter is ours: generated code reads it before calling into the registry. The callback
    /// protocol and the symbol name are main's `_v2`.
    #[link_name = "__elephc_eval_install_dynamic_object_destructor_hook_v2"]
    pub(super) fn __elephc_eval_install_dynamic_object_destructor_hook(
        callback: usize,
        owner_filter: usize,
    );
    /// Installs the optional eval `Generator` protocol callback.
    pub(super) fn __elephc_eval_install_generator_protocol_hook(callback: usize);
    /// Installs the optional eval class-autoload callback.
    pub(super) fn __elephc_eval_install_class_autoload_hook(callback: usize);
    /// Installs the optional eval unserialize-object callback.
    pub(super) fn __elephc_eval_install_unserialize_object_hook(callback: usize);
    /// Installs the optional compiled-clone adoption callback.
    pub(super) fn __elephc_eval_install_object_clone_hook(callback: usize);
    /// Installs the optional eval `ArrayAccess` read callback.
    pub(super) fn __elephc_eval_install_array_access_hook(callback: usize);
    /// Installs the optional eval object class-relation callback.
    pub(super) fn __elephc_eval_install_object_relation_hook(callback: usize);
    /// Installs the optional eval serialize-object callback.
    pub(super) fn __elephc_eval_install_serialize_object_hook(callback: usize);
    /// Installs the optional eval Throwable-trace callback.
    pub(super) fn __elephc_eval_install_throwable_trace_hook(callback: usize);
    /// Records the live interpreter frames into the trace slot of a Throwable eval created.
    pub(super) fn __elephc_eval_value_capture_throwable_trace(object: *mut RuntimeCell);
    /// Reports whether one COMPILED generator can still produce a value.
    ///
    /// These four are the other half of `__elephc_eval_install_generator_protocol_hook`: that one
    /// lets compiled code drive an interpreted generator, and these let the interpreter drive a
    /// compiled one. Both directions are needed the moment a compiled class and an eval-declared
    /// subclass each own one end of a `yield from`. `generators::emit_generator_runtime` is
    /// emitted unconditionally, so the symbols are always there to link against. Each probes for
    /// an eval owner first, so calling one on an interpreter-owned generator is still correct.
    pub(super) fn __elephc_eval_gen_valid(generator: *mut RuntimeCell) -> i64;
    /// Returns an owned copy of one COMPILED generator's current value.
    pub(super) fn __elephc_eval_gen_current(generator: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Returns an owned copy of one COMPILED generator's current key.
    pub(super) fn __elephc_eval_gen_key(generator: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Advances one COMPILED generator to its next yield.
    pub(super) fn __elephc_eval_gen_next(generator: *mut RuntimeCell);
    /// Returns an owned copy of one COMPILED generator's `getReturn()` value.
    pub(super) fn __elephc_eval_gen_get_return(generator: *mut RuntimeCell) -> *mut RuntimeCell;
    /// Installs eval object-edge, final-release, and boxed array-reference retirement callbacks.
    /// Installs child traversal, boxed-Throwable final release, and array reference retirement callbacks.
    #[link_name = "__elephc_eval_install_object_owner_hooks_v2"]
    pub(super) fn __elephc_eval_install_object_owner_hooks(child: usize, release: usize, retire: usize);

    /// Installs the eval dynamic-object clone callback the generated `clone` lowering consults.
    #[link_name = "__elephc_eval_install_object_clone_hook_v1"]
    pub(super) fn __elephc_eval_install_dynamic_object_clone_hook(callback: usize);

    /// Installs the callback `__rt_closure_bind` uses to rebind an eval closure's `$this`.
    #[link_name = "__elephc_eval_install_closure_bind_hook_v1"]
    pub(super) fn __elephc_eval_install_closure_bind_hook(callback: usize);

    /// Reports whether one natively built array entry still belongs to a live PHP reference set.
    /// Every argument is borrowed; the query allocates nothing and cannot throw.
    #[link_name = "__elephc_eval_array_entry_is_shared_reference_v1"]
    pub(super) fn __elephc_eval_array_entry_is_shared_reference(
        array: *mut RuntimeCell,
        key_ptr: *const u8,
        key_len: u64,
        value: *mut RuntimeCell,
    ) -> u64;
}

/// Forwards one installed eval ob-handler callback address to the generated runtime.
///
/// # Safety
/// `callback` must follow the eval ob-handler ABI; see
/// `crate::runtime_hooks::install_ob_handler_hook`.
pub(super) unsafe fn install_ob_handler_hook_raw(callback: usize, release: usize) {
    unsafe {
        __elephc_eval_install_ob_handler_hook(callback, release);
    }
}
