//! Purpose:
//! Collects runtime data-section emitters and shared diagnostic string constants.
//! The module separates cacheable fixed data from user-program metadata emitted during compilation.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emit_runtime_data_fixed()` and `crate::codegen_support::runtime::emit_runtime_data_user()`.
//!
//! Key details:
//! - Symbol names and table layouts are link-time ABI shared with generated code and runtime helper labels.

mod fixed;
/// Also home of `escaped_bytes()`, the crate's single assembler-string escaper:
/// reachable outside this module so non-runtime emitters (`crate::debug_info`)
/// escape quoted directive operands the same way.
pub(crate) mod instanceof;
mod user;
mod throwable_previous;
mod serialization;

pub(crate) use serialization::SerializableReturnAbi;

pub(crate) use fixed::emit_runtime_data_fixed;
/// Emit fixed runtime data section (heap globals, fatal/assertion messages, lookup tables, builtin callable metadata).
pub(crate) use user::emit_runtime_data_user;
pub(crate) use user::is_uri_opaque_handle;
pub(crate) use user::{is_user_filter_contract_method, is_user_wrapper_contract_method};
pub(crate) use user::USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET;
pub(crate) use user::USER_WRAPPER_VTABLE_CAST_RESULT_OFFSET;

/// PHP's heap-exhaustion fatal prefix, before the limit in bytes.
pub(crate) const HEAP_FATAL_PREFIX: &str = "Fatal error: Allowed memory size of ";
/// Separates the limit from the requested allocation size.
pub(crate) const HEAP_FATAL_MIDDLE: &str = " bytes exhausted (tried to allocate ";
/// Closes the byte count of the full report (`__rt_memory_fatal_report`); the location follows.
pub(crate) const HEAP_FATAL_CLOSE: &str = " bytes)";
/// Closes the MINIMAL diagnostic written to stderr when the full report cannot run (the
/// allocator was re-entered while reporting): no location is known there.
pub(crate) const HEAP_FATAL_SUFFIX: &str = " bytes) in Unknown on line 0\n";

/// Optional native stream closer installed only by an application worker after its startup reset.
pub(crate) const WEB_STREAM_CLOSE_SLOT: &str = "_web_application_stream_close";
/// `elephc_proc_release`'s address, published by every `proc_open()` resource boxing so the
/// shared runtime's kind-11 destructor can reap a dropped process without naming the bridge.
pub(crate) const PROC_RELEASE_SLOT: &str = "_elephc_proc_release_fn";
/// Program-specific close body shared with explicit fclose lowering.
pub(crate) const WEB_STREAM_CLOSE_ENTRY: &str = "__rt_web_application_close_stream";

/// Fatal error message when `php_uname()` receives a `$mode` argument whose length is not exactly 1.
pub(crate) const PHP_UNAME_MODE_LEN_MSG: &str =
    "Fatal error: php_uname(): Argument #1 ($mode) must be a single character\n";
/// Fatal error message when `php_uname()` receives a `$mode` argument that is not one of the supported single-character values.
pub(crate) const PHP_UNAME_MODE_VALUE_MSG: &str =
    "Fatal error: php_uname(): Argument #1 ($mode) must be one of \"a\", \"m\", \"n\", \"r\", \"s\", or \"v\"\n";
/// Fatal error message when `dirname()` receives a `$levels` argument less than 1.
/// ob_* PHP-parity diagnostics shared by the fixed data section and the
/// output-buffering runtime emitters (which need the exact byte lengths).
pub(crate) const OB_NTC_NO_END_FLUSH: &str =
    "Notice: ob_end_flush(): Failed to delete and flush buffer. No buffer to delete or flush\n";
/// ob_get_flush() no-buffer notice line.
pub(crate) const OB_NTC_NO_GET_FLUSH: &str =
    "Notice: ob_get_flush(): Failed to delete and flush buffer. No buffer to delete or flush\n";
/// ob_end_clean() no-buffer notice line.
pub(crate) const OB_NTC_NO_END_CLEAN: &str =
    "Notice: ob_end_clean(): Failed to delete buffer. No buffer to delete\n";
/// ob_flush() no-buffer notice line.
pub(crate) const OB_NTC_NO_FLUSH: &str =
    "Notice: ob_flush(): Failed to flush buffer. No buffer to flush\n";
/// ob_clean() no-buffer notice line.
pub(crate) const OB_NTC_NO_CLEAN: &str =
    "Notice: ob_clean(): Failed to delete buffer. No buffer to delete\n";
/// ob_clean() flags-gated notice prefix (completed with "NAME (LEVEL)\n").
pub(crate) const OB_NTC_G_CLEAN: &str = "Notice: ob_clean(): Failed to delete buffer of ";
/// ob_flush() flags-gated notice prefix.
pub(crate) const OB_NTC_G_FLUSH: &str = "Notice: ob_flush(): Failed to flush buffer of ";
/// ob_end_clean() flags-gated notice prefix.
pub(crate) const OB_NTC_G_END_CLEAN: &str =
    "Notice: ob_end_clean(): Failed to discard buffer of ";
/// ob_get_clean() flags-gated notice prefix.
pub(crate) const OB_NTC_G_GET_CLEAN: &str =
    "Notice: ob_get_clean(): Failed to discard buffer of ";
/// ob_end_flush() flags-gated notice prefix.
pub(crate) const OB_NTC_G_END_FLUSH: &str =
    "Notice: ob_end_flush(): Failed to send buffer of ";
/// ob_get_flush() flags-gated notice prefix.
pub(crate) const OB_NTC_G_GET_FLUSH: &str =
    "Notice: ob_get_flush(): Failed to send buffer of ";
/// ob_start() invalid-callback warning prefix (completed with the name + suffix).
/// `curl_setopt()`'s unsupported-option warning, split around the decimal option number.
///
/// An unsupported option must answer
/// `false` AND say so, rather than returning an inert `true`. The wording follows PHP's
/// own `php_error_docref(..., E_WARNING, ...)` rendering (`Warning: <fn>(): <message>`),
/// and the split lets `__rt_curl_warn_unsupported_option` format the option number
/// between the two halves through the shared `__rt_itoa`.
pub(crate) const CURL_SETOPT_UNSUPPORTED_PREFIX: &str = "Warning: curl_setopt(): Option ";
/// The `curl_multi_setopt()` half of the same warning. A SEPARATE STRING because PHP names
/// the function that refused the option, and the multi interface is a different function.
pub(crate) const CURL_MULTI_SETOPT_UNSUPPORTED_PREFIX: &str =
    "Warning: curl_multi_setopt(): Option ";
/// The half after the option number. See [`CURL_SETOPT_UNSUPPORTED_PREFIX`].
pub(crate) const CURL_SETOPT_UNSUPPORTED_SUFFIX: &str =
    " is not supported by this build\n";

pub(crate) const OB_WARN_BAD_CALLBACK_PREFIX: &str = "Warning: ob_start(): function \"";
/// ob_start() invalid-callback warning suffix.
pub(crate) const OB_WARN_BAD_CALLBACK_SUFFIX: &str =
    "\" not found or invalid function name\n";
/// ob_start() invalid-callback warning for non-string, non-callable values.
pub(crate) const OB_WARN_BAD_CALLBACK_GENERIC: &str =
    "Warning: ob_start(): no array or string given\n";
/// ob_start() failed-create notice line.
pub(crate) const OB_NTC_CREATE_FAIL: &str = "Notice: ob_start(): Failed to create buffer\n";
/// The text after the builtin's name in php's fatal for an output buffer started inside a
/// running output handler (`ob_start()`, `highlight_string(..., true)` and the like).
pub(crate) const OB_FATAL_IN_HANDLER: &str =
    "(): Cannot use output buffering in output buffering display handlers";
/// The start of that fatal's first line, after the report's leading newline.
pub(crate) const OB_FATAL_PREFIX: &str = "Fatal error: ";
/// `ob_start()`'s name in that fatal.
pub(crate) const OB_START_NAME: &str = "ob_start";
/// PHP's default output-handler display name.
pub(crate) const OB_DEFAULT_HANDLER_NAME: &str = "default output handler";
/// PHP's closure / first-class-callable handler display name.
pub(crate) const OB_CLOSURE_INVOKE_NAME: &str = "Closure::__invoke";

pub(crate) const DIRNAME_LEVELS_MSG: &str =
    "Fatal error: dirname(): Argument #2 ($levels) must be greater than or equal to 1\n";
/// Fatal error message written by `__rt_stack_overflow` when a function prologue finds the
/// stack pointer below `_stack_limit`. PHP 8.3+ reports the same condition as
/// `Fatal error: Uncaught Error: Maximum call stack size of N bytes
/// (zend.max_allowed_stack_size - zend.reserved_stack_size) reached. Infinite recursion?`;
/// elephc has no per-call-site context in the fatal path (it is entered with almost no
/// stack left), so it reports the same condition without the byte count and location.
pub(crate) const STACK_OVERFLOW_MSG: &str =
    "Fatal error: Maximum call stack size reached. Infinite recursion?\n";
/// Fatal error message when an array allocation request cannot be sized safely,
/// i.e. `capacity * elem_size` does not fit in the machine word. PHP reports the
/// same class of failure as a `ValueError` naming the offending argument
/// (`array_fill(): Argument #2 ($count) is too large`); elephc's runtime has no
/// per-call-site context inside `__rt_array_new`, so it reports the shared cause.
pub(crate) const ARRAY_ALLOC_SIZE_MSG: &str =
    "Fatal error: requested array size exceeds the maximum allowed array size\n";
/// Catchable Error message when `==` or `===` nests deeper than the native stack allows.
pub(crate) const COMPARE_STACK_ERROR_MSG: &str =
    "Maximum call stack size reached during comparison";
/// Catchable Error message when `==` re-enters an object it is already comparing.
pub(crate) const COMPARE_CYCLE_ERROR_MSG: &str =
    "Nesting level too deep - recursive dependency?";
/// Catchable Error message when PHP_INT_MAX is already occupied during array append.
pub(crate) const HASH_APPEND_ERROR_MSG: &str =
    "Cannot add element to the array as the next element is already occupied";
/// Fatal error emitted when `sort()` or `rsort()` receives a runtime-typed array
/// containing values whose PHP ordering is not implemented by the Mixed sorter.
pub(crate) const MIXED_SORT_NON_SCALAR_MSG: &str =
    "Fatal error: sorting Mixed arrays containing non-scalar values is not supported\n";
/// Fatal error message when `range()` cannot represent the requested interval,
/// because `end - start + 1` overflows a signed 64-bit element count. Matches
/// PHP's `ValueError: The supplied range exceeds the maximum array size`.
pub(crate) const RANGE_SIZE_MSG: &str =
    "Fatal error: The supplied range exceeds the maximum array size\n";
/// `snprintf` format of php-src's integer oversized-range `ValueError`
/// (`RANGE_CHECK_LONG_INIT_ARRAY`): excess, start, end, step, calculated size.
pub(crate) const RANGE_SIZE_INT_FMT: &str = "The supplied range exceeds the maximum array size by %llu elements: start=%lld, end=%lld, step=%lld. Calculated size: %llu. Maximum size: 1073741824.";
/// `snprintf` format of php-src's float oversized-range `ValueError`
/// (`RANGE_CHECK_DOUBLE_INIT_ARRAY`): excess, start, end, step. php-src writes no final period.
pub(crate) const RANGE_SIZE_FLOAT_FMT: &str = "The supplied range exceeds the maximum array size by %.1f elements: start=%.1f, end=%.1f, step=%.1f. Max size: 1073741824";
/// `TypeError` raised when `abs()` receives a non-numeric string through a `mixed` or
/// string-typed operand. Matches PHP's `int|float` parameter wording.
pub(crate) const ABS_NON_NUMERIC_STRING_MSG: &str =
    "abs(): Argument #1 ($num) must be of type int|float, string given";
/// `ValueError` raised by `range()` for an infinite `$step` of either sign. Verbatim php-src wording.
pub(crate) const RANGE_INF_STEP_MSG: &str =
    "range(): Argument #3 ($step) must be a finite number, INF provided";
/// `ValueError` raised by `range()` for a `NAN` `$step`. Verbatim php-src wording.
pub(crate) const RANGE_NAN_STEP_MSG: &str =
    "range(): Argument #3 ($step) must be a finite number, NAN provided";
/// `ValueError` raised by `range()` for a zero `$step`. Verbatim php-src wording.
pub(crate) const RANGE_ZERO_STEP_MSG: &str = "range(): Argument #3 ($step) cannot be 0";
/// `ValueError` raised by `range()` for a negative `$step` on an increasing range.
/// Verbatim php-src wording.
pub(crate) const RANGE_NEGATIVE_STEP_MSG: &str =
    "range(): Argument #3 ($step) must be greater than 0 for increasing ranges";
/// `ValueError` raised by `range()` for a `$step` wider than the spanned interval.
/// Verbatim php-src wording.
pub(crate) const RANGE_STEP_TOO_WIDE_MSG: &str = "range(): Argument #3 ($step) must be less than the range spanned by argument #1 ($start) and argument #2 ($end)";
/// `TypeError` raised when `range()`'s `$step` is a non-numeric string. Matches PHP's
/// `int|float` parameter wording.
pub(crate) const RANGE_STEP_TYPE_STRING_MSG: &str =
    "range(): Argument #3 ($step) must be of type int|float, string given";
/// Fatal error message when `buffer_new<T>()` receives a negative length or a
/// length whose `len * stride` payload size does not fit in the machine word.
/// `buffer_new` is an elephc extension with no PHP equivalent, so the wording is
/// elephc's own rather than a PHP parity string.
pub(crate) const BUFFER_ALLOC_SIZE_MSG: &str =
    "Fatal error: buffer_new() length is negative or exceeds the maximum buffer size\n";
/// Fatal error message when a runtime string producer is asked for a result whose byte
/// count cannot be allocated: either the size computation itself wrapped (`str_repeat()`'s
/// `len * times`, an encoder's `2 * len` / `3 * len` expansion) or the requested size
/// exceeds the configured heap capacity. PHP reports the same class of failure as
/// `Fatal error: Possible integer overflow in memory allocation (...)`; elephc's runtime
/// has no per-call-site operand context, so it reports the shared cause.
pub(crate) const ALLOC_OVERFLOW_MSG: &str =
    "Fatal error: Possible integer overflow in memory allocation\n";
/// Fatal error message when a runtime writer would append past the shared `_concat_buf`
/// arena. A writer that calls `__rt_concat_headroom` before an append fails closed here rather
/// than overwriting `_concat_off` and the adjacent heap. `json_encode()` and `serialize()` do
/// not stop here: they write through the growable `__rt_strbuf_*` buffer, which moves to the
/// heap past the arena, as PHP grows its result buffer.
pub(crate) const CONCAT_OVERFLOW_MSG: &str =
    "Fatal error: string result exceeds the configured string buffer\n";
/// Fatal error message when `str_repeat()` receives a `$times` argument less than 0.
pub(crate) const STR_REPEAT_TIMES_MSG: &str =
    "Fatal error: str_repeat(): Argument #2 ($times) must be greater than or equal to 0\n";
/// Catchable TypeError for a magic serializer that returns a non-array value.
pub(crate) const SERIALIZE_RETURN_ARRAY_MSG: &str = "__serialize() must return an array";
/// Uncatchable fatal for a `__debugInfo()` that returns a non-array, non-null value.
///
/// The text stops before the ` in <file> on line <n>` suffix and the newline, which
/// `__rt_debuginfo_fatal_text` appends from the dump call site recorded in `_debuginfo_call_line`.
pub(crate) const DEBUGINFO_FATAL_MSG: &str = "\nFatal error: __debuginfo() must return an array";
/// Prefix of the report PHP prints for an exception escaping `__debugInfo()`, before the fatal.
pub(crate) const DEBUGINFO_WARNING_PREFIX: &str = "\nWarning: Uncaught ";
/// Deprecation prefix for a `__debugInfo()` that returns null; the class name follows.
pub(crate) const DEBUGINFO_NULL_PREFIX: &str = "Deprecated: Returning null from ";
/// Deprecation suffix for a `__debugInfo()` that returns null, following the class name.
pub(crate) const DEBUGINFO_NULL_SUFFIX: &str =
    "::__debugInfo() is deprecated, return an empty array instead\n";
/// Runtime warning prefix for legacy serializer return validation.
pub(crate) const SLEEP_WARNING_PREFIX: &str = "Warning: serialize(): ";
/// Class-qualified warning suffix for invalid legacy serializer property names.
pub(crate) const SLEEP_WARNING_SUFFIX: &str =
    "::__sleep() should return an array only containing the names of instance-variables to serialize\n";
/// Prefix for a catchable TypeError naming a non-array `unserialize()` options argument.
pub(crate) const UNSER_OPTIONS_TYPE_PREFIX: &str =
    "unserialize(): Argument #2 ($options) must be of type array, ";
/// Runtime warning fragments for malformed `unserialize()` wire data.
///
/// php-src reports the failing byte offset and the total source length before returning
/// `false`; the runtime composes the same line from these pieces plus `_script_source_file`
/// and the call-site line.
pub(crate) const UNSER_ERROR_PREFIX: &str = "Warning: unserialize(): Error at offset ";
pub(crate) const UNSER_ERROR_OF: &str = " of ";
pub(crate) const UNSER_ERROR_BYTES_IN: &str = " bytes";
pub(crate) const UNSER_ERROR_ON_LINE: &str = " on line ";
pub(crate) const UNSER_ERROR_NEWLINE: &str = "\n";

/// Prefix for a catchable TypeError naming an invalid `allowed_classes` policy value.
pub(crate) const UNSER_ALLOWED_CLASSES_POLICY_PREFIX: &str =
    "unserialize(): Option \"allowed_classes\" must be of type array|bool, ";
/// Prefix for a catchable TypeError naming an invalid `allowed_classes` list entry.
pub(crate) const UNSER_ALLOWED_CLASSES_ENTRY_PREFIX: &str =
    "unserialize(): Option \"allowed_classes\" must be an array of class names, ";
/// Prefix for PHP's catchable Error when an object is indexed like an array.
///
/// `$o["k"]` on anything that is not `ArrayAccess` stops the program in PHP — including a plain
/// `stdClass`, and including the quiet contexts `isset`, `??` and `empty`, all measured against
/// 8.5. The class is only known at run time when the value arrives boxed, so the message is
/// composed from these two fragments around the name.
pub(crate) const OBJECT_NOT_ARRAY_PREFIX: &str = "Cannot use object of type ";
/// Suffix for PHP's catchable Error when an object is indexed like an array.
pub(crate) const OBJECT_NOT_ARRAY_SUFFIX: &str = " as array";
/// Prefix for PHP's catchable TypeError when `+`, `-` or `*` meets an array it cannot combine.
///
/// Only `array + array` is defined (the union); an array beside any other operand, or two arrays
/// under `-` or `*`, raise `Unsupported operand types: <left> <op> <right>`, each operand named as
/// `get_debug_type()` names it, measured against 8.5 with both operands in variables.
pub(crate) const UNSUPPORTED_OPERANDS_PREFIX: &str = "Unsupported operand types: ";
/// The operator between the two operand names, three bytes each, indexed by the helper's opcode.
pub(crate) const UNSUPPORTED_OPERANDS_OPS: &str = " +  -  * ";
/// Prefix for PHP's catchable Exception when an object's class forbids serialization.
///
/// `serialize()` on a Reflection object throws `Serialization of 'ReflectionMethod' is not
/// allowed` (php-src's `ZEND_ACC_NOT_SERIALIZABLE`), wherever the object sits: nested in an array
/// or behind `mixed` too, so the class name is only known at run time.
pub(crate) const SERIALIZATION_DENIED_PREFIX: &str = "Serialization of '";
/// Suffix for PHP's catchable Exception when an object's class forbids serialization, shared by
/// the `unserialize()` direction.
pub(crate) const SERIALIZATION_DENIED_SUFFIX: &str = "' is not allowed";

/// PHP's runtime contract for legacy Serializable hook results.
pub(crate) const SERIALIZABLE_RESULT_SUFFIX: &str = "::serialize() must return a string or NULL";
/// Prefix for PHP's catchable Exception when `unserialize()` meets a class that forbids it.
///
/// php-src refuses a `ZEND_ACC_NOT_SERIALIZABLE` class right after looking it up, before it
/// creates the object or decodes its body, and names the class as declared rather than as the
/// wire spells it: `Unserialization of 'ReflectionClass' is not allowed`.
pub(crate) const UNSERIALIZATION_DENIED_PREFIX: &str = "Unserialization of '";
/// PHP spelling of the class a Closure value reports when `serialize()` refuses it.
pub(crate) const CLOSURE_CLASS_NAME: &str = "Closure";
/// The builtin classes elephc registers (natively or through a prelude) that PHP refuses to
/// serialize or unserialize, spelled as PHP declares them.
///
/// These are the classes php-src flags `ZEND_ACC_NOT_SERIALIZABLE`, directly or through a parent,
/// intersected with the builtin class catalog; measured on PHP 8.5.10 by unserializing every
/// declared class, plus the `PDO` driver subclasses of extensions that build did not load. A PHP
/// internal elephc does not register (`ReflectionReference`, `ReflectionType`, ...) is absent on purpose: a
/// user class may carry that name and must serialize like any other user class. A listed name
/// refuses a declared class only when elephc itself declares it (`ClassInfo::is_internal`), since
/// a program that does not load the curl or PDO prelude may declare a `CurlHandle` of its own.
/// Every entry is listed, subclasses included, because the `unserialize()` refusal must also
/// recognize a class the program never declares, and so cannot walk its ancestry.
pub(crate) const NOT_SERIALIZABLE_BUILTIN_CLASSES: &[&str] = &[
    "Directory",
    "WeakReference",
    "WeakMap",
    "SensitiveParameterValue",
    "SimpleXMLElement",
    "SimpleXMLIterator",
    "CURLFile",
    "Closure",
    "CurlHandle",
    "CurlMultiHandle",
    "CurlShareHandle",
    "CurlSharePersistentHandle",
    "DirectoryIterator",
    "Fiber",
    "FilesystemIterator",
    "FFI",
    "FFI\\CData",
    "FFI\\CType",
    "FTP\\Connection",
    "GdImage",
    "finfo",
    "Generator",
    "GlobIterator",
    "InternalIterator",
    "PDO",
    "PDORow",
    "PDOStatement",
    "Pdo\\Dblib",
    "Pdo\\Firebird",
    "Pdo\\Ibm",
    "Pdo\\Mysql",
    "Pdo\\Odbc",
    "Pdo\\Pgsql",
    "Pdo\\Sqlite",
    "Phar",
    "PharData",
    "PharFileInfo",
    "RecursiveDirectoryIterator",
    "ReflectionAttribute",
    "ReflectionClass",
    "ReflectionClassConstant",
    "ReflectionEnum",
    "ReflectionEnumBackedCase",
    "ReflectionEnumUnitCase",
    "ReflectionFunction",
    "ReflectionIntersectionType",
    "ReflectionMethod",
    "ReflectionNamedType",
    "ReflectionObject",
    "ReflectionParameter",
    "ReflectionProperty",
    "ReflectionUnionType",
    "SplFileInfo",
    "SplFileObject",
    "SplTempFileObject",
    "tidy",
    "tidyNode",
    "XMLParser",
];
/// The `ext/intl` classes PHP refuses to serialize or unserialize (all flagged
/// `ZEND_ACC_NOT_SERIALIZABLE`; measured on PHP 8.5 by unserializing every class of the
/// extension), spelled as PHP declares them.
///
/// They are not in [`NOT_SERIALIZABLE_BUILTIN_CLASSES`] because the builtin class catalogue does
/// not list the injected Intl classes, and that list is asserted to be catalogued. They follow the
/// same rules: refused only when elephc declares the class (`ClassInfo::is_internal`) or when no
/// class answers to the wire name, and every subclass is listed too. Each of them wraps a native
/// ICU handle held in a process-global bridge registry, so hydrating one from a payload would
/// bind an object to somebody else's formatter. `Normalizer`, `Locale`, `IntlChar` and
/// `IntlException` hold no handle and stay serializable, like PHP. A test in `src/intl/mod.rs`
/// pins that every synthetic Intl class owning a handle is listed here.
pub(crate) const NOT_SERIALIZABLE_INTL_CLASSES: &[&str] = &[
    "Collator",
    "IntlBreakIterator",
    "IntlCalendar",
    "IntlCodePointBreakIterator",
    "IntlDateFormatter",
    "IntlDatePatternGenerator",
    "IntlGregorianCalendar",
    "IntlIterator",
    "IntlListFormatter",
    "IntlPartsIterator",
    "IntlRuleBasedBreakIterator",
    "IntlTimeZone",
    "MessageFormatter",
    "NumberFormatter",
    "ResourceBundle",
    "Spoofchecker",
    "Transliterator",
    "UConverter",
];
/// Prefix for PHP's catchable Error when a name and its positional alias both arrive.
///
/// A descriptor argument container can carry BOTH the positional key `0` and the name of the
/// parameter that position binds. PHP rejects that combination outright rather than letting one
/// silently win, so the message names the parameter: `Named parameter $a overwrites previous
/// argument`.
pub(crate) const NAMED_PARAMETER_OVERWRITE_PREFIX: &str = "Named parameter $";
/// Suffix for PHP's catchable name/position collision Error.
pub(crate) const NAMED_PARAMETER_OVERWRITE_SUFFIX: &str = " overwrites previous argument";
/// Prefix for PHP's catchable Error naming an argument no parameter can accept.
///
/// Only a non-variadic callee raises it: a variadic one collects every unmatched name instead.
pub(crate) const UNKNOWN_NAMED_PARAMETER_PREFIX: &str = "Unknown named parameter $";
/// PHP's catchable Error when a positional entry follows a named one in a container.
///
/// Nothing runtime-dependent appears in it, so the Throwable points straight at these bytes.
pub(crate) const POSITIONAL_AFTER_NAMED_MSG: &str =
    "Cannot use positional argument after named argument";
/// Prefix for PHP's catchable object-to-string conversion Error in an allowed-class list.
pub(crate) const UNSER_OBJECT_STRING_ERROR_PREFIX: &str = "Object of class ";
/// Suffix for PHP's catchable object-to-string conversion Error in an allowed-class list.
pub(crate) const UNSER_OBJECT_STRING_ERROR_SUFFIX: &str =
    " could not be converted to string";
/// PHP warning emitted when a printf-family `%s` conversion stringifies an array.
pub(crate) const SPRINTF_ARRAY_TO_STRING_WARNING: &str =
    "Warning: Array to string conversion\n";
/// Prefix for printf-family object-to-number coercion warnings.
pub(crate) const SPRINTF_OBJECT_NUMERIC_WARNING_PREFIX: &str =
    "Warning: Object of class ";
/// Suffix for printf-family object-to-integer coercion warnings.
pub(crate) const SPRINTF_OBJECT_TO_INT_WARNING_SUFFIX: &str =
    " could not be converted to int\n";
/// Suffix for printf-family object-to-float coercion warnings.
pub(crate) const SPRINTF_OBJECT_TO_FLOAT_WARNING_SUFFIX: &str =
    " could not be converted to float\n";
/// Suffix shared by PHP's runtime unserialize TypeError diagnostics.
pub(crate) const UNSER_TYPE_GIVEN_SUFFIX: &str = " given";
/// Prefix of PHP's typed-property hydration TypeError
/// (`Cannot assign <value> to property C::$p of type <T>`), shared by every rejected slot.
pub(crate) const UNSER_PROPERTY_ASSIGN_PREFIX: &str = "Cannot assign ";
/// Fatal error message when a `printf`-family conversion requests a field width outside
/// PHP's accepted range. PHP raises `ValueError: Width must be between 0 and 2147483647`;
/// elephc has no catchable-error path inside `__rt_sprintf`, so it reports the same text
/// as a controlled fatal instead of writing past the conversion buffer.
pub(crate) const SPRINTF_WIDTH_MSG: &str =
    "Fatal error: Uncaught ValueError: Width must be between 0 and 2147483647\n";
/// Fatal error message when a `printf`-family conversion would write past the shared
/// `_concat_buf` result arena. The arena follows `--heap-size`, so this only reports a
/// result larger than the program's configured memory budget.
pub(crate) const SPRINTF_OVERFLOW_MSG: &str =
    "Fatal error: sprintf(): formatted result exceeds the configured string buffer\n";
/// Fatal error message when a `printf`-family format string consumes more arguments than
/// were supplied. PHP raises `ArgumentCountError`; elephc reports the same class of error
/// as a controlled fatal because the alternative is reading past the pushed argument records.
pub(crate) const SPRINTF_ARGCOUNT_MSG: &str =
    "Fatal error: Uncaught ArgumentCountError: sprintf(): too few arguments\n";
/// Fatal error message when a `printf`-family format string uses a conversion character
/// PHP does not define. The runtime never forwards an unrecognized conversion to libc
/// `snprintf` (that would expose `%n` and friends), so it reports PHP's `ValueError` instead.
pub(crate) const SPRINTF_UNKNOWN_SPEC_MSG: &str =
    "Fatal error: Uncaught ValueError: Unknown format specifier\n";
/// Notice emitted before retrying tempnam in the system temporary directory.
pub(crate) const TEMPNAM_FALLBACK_NOTICE: &str =
    "Notice: tempnam(): file created in the system's temporary directory\n";
/// ValueError message for an embedded null byte in tempnam's directory.
pub(crate) const TEMPNAM_DIRECTORY_ERROR: &str =
    "tempnam(): Argument #1 ($directory) must not contain any null bytes";
/// ValueError message for an embedded null byte in tempnam's prefix.
pub(crate) const TEMPNAM_PREFIX_ERROR: &str =
    "tempnam(): Argument #2 ($prefix) must not contain any null bytes";
/// Catchable `\ValueError` message when `iconv_strpos()` receives an out-of-range offset.
pub(crate) const ICONV_STRPOS_OFFSET_MSG: &str =
    "iconv_strpos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)";
/// Catchable `\ValueError` message when `hash()` receives an unknown algorithm name.
pub(crate) const HASH_UNKNOWN_ALGO_MSG: &str =
    "hash(): Argument #1 ($algo) must be a valid hashing algorithm";
/// Catchable `\ValueError` message when `hash_init()` receives an unknown algorithm name.
pub(crate) const HASH_INIT_UNKNOWN_ALGO_MSG: &str =
    "hash_init(): Argument #1 ($algo) must be a valid hashing algorithm";
/// Catchable `\ValueError` message when `hash_hmac()` receives an unknown algorithm
/// name or a non-cryptographic checksum (PHP rejects HMAC over crc32/adler/fnv/joaat).
pub(crate) const HASH_HMAC_UNKNOWN_ALGO_MSG: &str =
    "hash_hmac(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm";
/// Catchable `\TypeError` message when `hash_update()` is handed a HashContext that
/// `hash_final()` already consumed. Captured verbatim from PHP 8.5.6
/// (`php -d xdebug.mode=off`); PHP words all three as one sentence naming the callee.
pub(crate) const HASH_UPDATE_FINALIZED_CTX_MSG: &str =
    "hash_update(): Argument #1 ($context) must be a valid, non-finalized HashContext";
/// Catchable `\TypeError` message for a second `hash_final()` on the same context.
pub(crate) const HASH_FINAL_FINALIZED_CTX_MSG: &str =
    "hash_final(): Argument #1 ($context) must be a valid, non-finalized HashContext";
/// Catchable `\TypeError` message for `hash_copy()` of an already-finalized context.
pub(crate) const HASH_COPY_FINALIZED_CTX_MSG: &str =
    "hash_copy(): Argument #1 ($context) must be a valid, non-finalized HashContext";
