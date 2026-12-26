//! Purpose:
//! Magician implementation bindings and assembled builtin specifications.
//! Shared contracts own PHP-visible metadata; each binding contributes only
//! eval-specific grouping and dispatch hooks.
//!
//! Called from:
//! - `crate::interpreter::builtins::registry` lookup and metadata helpers.
//! - `eval_builtin!` submissions in per-builtin home files.
//!
//! Key details:
//! - Bindings are collected with `inventory` and joined to neutral contracts
//!   once when the runtime registry initializes.
//! - Hook enums keep calls monomorphized over `RuntimeValueOps`.

use elephc_builtin_contract::{
    eval_execution, eval_signature, lookup_constant, lookup_id, BuiltinContract, BuiltinId,
    BuiltinKind, ConstValue, DefaultSpec, EvalExecution, ParamSpec, PathArgument, RuntimeBuiltinId,
};

pub(in crate::interpreter) use super::hooks::{EvalDirectHook, EvalValuesHook};
pub(in crate::interpreter) use super::registry::EvalBuiltinDefaultValue;
use super::registry::{EvalBuiltinArity, EvalBuiltinParamType};

/// Broad domain used to group eval builtin home files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::interpreter) enum EvalArea {
    /// Array and collection builtins.
    Array,
    /// Core callable, constant, process-control, and debug-output builtins.
    Core,
    /// `ext/curl` builtins (behind the `curl` Cargo feature; see
    /// `crate::interpreter::builtins::curl`'s module doc). Gated the same as that module:
    /// no home file constructs this variant without the feature, so an unconditional
    /// variant would be permanently dead code in the default build.
    #[cfg(feature = "curl")]
    Curl,
    /// Filesystem, path, and stream builtins.
    Filesystem,
    /// Formatting and display-oriented numeric builtins.
    Formatting,
    /// `ext/gmp` procedural builtins, forwarded to the compiled GMP prelude helpers.
    Gmp,
    /// `ext/sodium` procedural builtins, forwarded to the compiled sodium prelude helpers.
    Sodium,
    /// JSON encoding, decoding, validation, and error-state builtins.
    Json,
    /// Numeric and mathematical builtins.
    Math,
    /// Network, host, environment, and process builtins.
    NetworkEnv,
    /// Process control, child waiting, and POSIX signal builtins.
    Pcntl,
    /// PostgreSQL procedural functions.
    Pgsql,
    /// PCRE-style regex builtins.
    Regex,
    /// Raw pointer and buffer extension builtins.
    RawMemory,
    /// String-processing builtins.
    String,
    /// Symbol, class metadata, SPL, and language-construct probes.
    Symbols,
    /// Date, time, and sleep builtins.
    Time,
    /// `ext/tidy` builtins, forwarded to the compiled tidy prelude.
    Tidy,
    /// `ext/filter` builtins, forwarded to the compiled filter prelude.
    Filter,
    /// `ext/ftp` builtins, forwarded to the compiled ftp prelude.
    Ftp,
    /// `ext/readline` builtins, forwarded to the compiled readline prelude.
    Readline,
    /// Scalar conversion and type-related builtins.
    Types,
    /// `ext/xml` and `ext/xmlwriter` builtins, forwarded to the compiled xml prelude.
    Xml,
}

impl EvalArea {
    /// Returns the stable lowercase spelling used by documentation metadata.
    pub(in crate::interpreter) fn name(self) -> &'static str {
        match self {
            EvalArea::Array => "array",
            EvalArea::Core => "core",
            #[cfg(feature = "curl")]
            EvalArea::Curl => "curl",
            EvalArea::Filesystem => "filesystem",
            EvalArea::Formatting => "formatting",
            EvalArea::Gmp => "gmp",
            EvalArea::Sodium => "sodium",
            EvalArea::Json => "json",
            EvalArea::Math => "math",
            EvalArea::NetworkEnv => "network_env",
            EvalArea::Pgsql => "pgsql",
            EvalArea::Pcntl => "pcntl",
            EvalArea::Regex => "regex",
            EvalArea::RawMemory => "raw_memory",
            EvalArea::String => "string",
            EvalArea::Symbols => "symbols",
            EvalArea::Time => "time",
            EvalArea::Types => "types",
            EvalArea::Xml => "xml",
            EvalArea::Tidy => "tidy",
            EvalArea::Filter => "filter",
            EvalArea::Ftp => "ftp",
            EvalArea::Readline => "readline",
        }
    }
}

/// Parameter metadata materialized for one eval builtin argument.
#[derive(Clone, Copy)]
pub(in crate::interpreter) struct EvalParamSpec {
    /// PHP-visible parameter name.
    pub(in crate::interpreter) name: &'static str,
    /// Optional PHP default value in Magician's runtime representation.
    pub(in crate::interpreter) default: Option<EvalBuiltinDefaultValue>,
    /// Whether this parameter must bind to caller storage.
    pub(in crate::interpreter) by_ref: bool,
}

/// Magician-specific implementation binding submitted by one builtin home file.
pub(in crate::interpreter) struct EvalBuiltinBinding {
    /// Stable shared-contract identity.
    pub(in crate::interpreter) id: BuiltinId,
    /// Builtin family used by the file layout.
    pub(in crate::interpreter) area: EvalArea,
    /// Whether direct syntax must preserve the original source expressions.
    pub(in crate::interpreter) source_arguments: bool,
    /// Direct expression-level dispatch hook.
    pub(in crate::interpreter) direct: Option<EvalDirectHook>,
    /// Evaluated-argument dispatch hook.
    pub(in crate::interpreter) values: Option<EvalValuesHook>,
    /// Workspace-relative path of the home file that declared this builtin.
    pub(in crate::interpreter) home_file: &'static str,
}

/// Runtime-ready join of one shared contract and one Magician binding.
pub(in crate::interpreter) struct EvalBuiltinSpec {
    /// Canonical lowercase PHP builtin name.
    pub(in crate::interpreter) name: &'static str,
    /// Builtin family used by the file layout.
    pub(in crate::interpreter) area: EvalArea,
    /// Parameter names in PHP call order, including a variadic tail.
    pub(in crate::interpreter) param_names: Box<[&'static str]>,
    /// Fixed parameter metadata in PHP call order.
    pub(in crate::interpreter) params: Box<[EvalParamSpec]>,
    /// Variadic parameter name, when supported.
    pub(in crate::interpreter) variadic: Option<&'static str>,
    /// Parameter names that must bind by reference.
    pub(in crate::interpreter) by_ref_params: Box<[&'static str]>,
    /// Explicit required parameter count for non-trailing default shapes.
    pub(in crate::interpreter) required_param_count: Option<usize>,
    /// Whether direct syntax must preserve the original source expressions.
    pub(in crate::interpreter) source_arguments: bool,
    /// Direct expression-level dispatch hook.
    pub(in crate::interpreter) direct: Option<EvalDirectHook>,
    /// Evaluated-argument dispatch hook.
    pub(in crate::interpreter) values: Option<EvalValuesHook>,
    /// Workspace-relative path of the home file that declared this builtin.
    pub(in crate::interpreter) home_file: &'static str,
    /// Typed generated-runtime implementation, when boxed-cell semantics agree.
    pub(in crate::interpreter) runtime_builtin: Option<RuntimeBuiltinId>,
    /// Machine-audited shared-runtime or documented adapter route.
    pub(in crate::interpreter) execution: EvalExecution,
    /// Whether strict-PHP hides this elephc-only surface.
    extension: bool,
    /// Whether the contract is a language construct (`isset`, `exit`) rather than a function.
    language_construct: bool,
    /// Argument counts PHP accepts, which may be wider than this signature's parameter list.
    php_arity: EvalBuiltinArity,
    /// Checkable PHP types of the fixed parameters; `None` leaves the check to the handler.
    ///
    /// Empty for surfaces that convert their own arguments (`mbstring`, elephc extensions).
    pub(in crate::interpreter) param_types: Box<[Option<EvalBuiltinParamType>]>,
    /// The shared contract this binding implements (names the `ValueError` for a NUL byte).
    pub(in crate::interpreter) contract: &'static BuiltinContract,
    /// String arguments php hands to libc as C strings, resolved once from the contract.
    ///
    /// The eval dispatcher applies each entry's NUL-byte policy before any builtin
    /// implementation runs, so no implementation repeats the check.
    pub(in crate::interpreter) path_arguments: &'static [PathArgument],
}

impl EvalBuiltinSpec {
    /// Joins one Magician implementation binding to its validated shared contract.
    pub(in crate::interpreter) fn from_binding(binding: &'static EvalBuiltinBinding) -> Self {
        let contract = lookup_id(binding.id).unwrap_or_else(|| {
            panic!(
                "eval builtin binding references unknown shared contract ID {} from {}",
                binding.id.as_u64(),
                binding.home_file
            )
        });
        let signature = eval_signature(contract);
        let params = signature
            .params
            .iter()
            .copied()
            .map(eval_param_spec)
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let converts_own_arguments = contract.extension
            || contract.internal
            || contract.kind == BuiltinKind::LanguageConstruct
            || eval_execution(contract)
                .and_then(|execution| execution.runtime_builtin())
                .is_some_and(RuntimeBuiltinId::is_mbstring);
        let param_types = signature
            .params
            .iter()
            .enumerate()
            .filter(|_| !converts_own_arguments)
            .map(|(position, param)| {
                EvalBuiltinParamType::for_param(contract.name, position, param)
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let mut param_names = signature
            .params
            .iter()
            .map(|param| param.name)
            .collect::<Vec<_>>();
        if let Some(variadic) = signature.variadic {
            param_names.push(variadic);
        }
        let mut by_ref_params = signature
            .params
            .iter()
            .filter(|param| param.by_ref)
            .map(|param| param.name)
            .collect::<Vec<_>>();
        if contract.variadic_by_ref {
            by_ref_params.extend(signature.variadic);
        }
        let by_ref_params = by_ref_params.into_boxed_slice();
        let php_arity = EvalBuiltinArity::for_signature(
            contract.name,
            signature.required_param_count(),
            signature.params.len(),
            signature.variadic.is_some(),
        );
        let execution = eval_execution(contract).unwrap_or_else(|| {
            panic!(
                "eval builtin binding for {} from {} must reference an eval-supported shared contract",
                contract.name, binding.home_file
            )
        });

        Self {
            name: contract.name,
            area: binding.area,
            param_names: param_names.into_boxed_slice(),
            params,
            variadic: signature.variadic,
            by_ref_params,
            required_param_count: signature.required_param_count,
            source_arguments: binding.source_arguments,
            direct: binding.direct,
            values: binding.values,
            home_file: binding.home_file,
            runtime_builtin: execution.runtime_builtin(),
            execution,
            extension: contract.extension,
            language_construct: contract.kind == BuiltinKind::LanguageConstruct,
            php_arity,
            param_types,
            contract,
            path_arguments: contract.path_arguments(),
        }
    }

    /// Returns whether this contract is a language construct rather than a PHP function.
    pub(in crate::interpreter) fn is_language_construct(&self) -> bool {
        self.language_construct
    }

    /// Returns whether a direct call must run on evaluated arguments, where the shared
    /// argument checks live. Direct hooks evaluate their own operands, so they cannot repeat
    /// the check. By-reference and source-argument builtins keep their direct hooks.
    pub(in crate::interpreter) fn checks_evaluated_arguments(&self) -> bool {
        self.values.is_some()
            && self.by_ref_params.is_empty()
            && !self.source_arguments
            && (!self.path_arguments.is_empty() || self.param_types.iter().any(Option::is_some))
    }

    /// Returns the argument counts PHP accepts for this builtin.
    pub(in crate::interpreter) fn php_arity(&self) -> EvalBuiltinArity {
        self.php_arity
    }

    /// Returns whether the argument at `position` binds caller storage by reference.
    pub(in crate::interpreter) fn param_is_by_ref(&self, position: usize) -> bool {
        match self.params.get(position) {
            Some(param) => param.by_ref,
            None => self
                .variadic
                .is_some_and(|variadic| self.by_ref_params.contains(&variadic)),
        }
    }

    /// Returns this builtin's file-layout area.
    pub(in crate::interpreter) fn area(&self) -> EvalArea {
        self.area
    }

    /// Returns whether strict-PHP hides this elephc-only builtin.
    pub(in crate::interpreter) fn is_extension(&self) -> bool {
        self.extension
    }

    /// Returns the number of required leading parameters.
    pub(in crate::interpreter) fn required_param_count(&self) -> usize {
        self.required_param_count.unwrap_or_else(|| {
            self.params
                .iter()
                .take_while(|param| param.default.is_none())
                .count()
        })
    }

    /// Returns the number of parameters that define defaults.
    pub(in crate::interpreter) fn default_param_count(&self) -> usize {
        let fixed_defaults = self
            .params
            .iter()
            .filter(|param| param.default.is_some())
            .count();
        fixed_defaults + usize::from(self.variadic.is_some())
    }

    /// Returns by-reference parameter names from the shared signature profile.
    pub(in crate::interpreter) fn by_ref_param_names(&self) -> &[&'static str] {
        self.by_ref_params.as_ref()
    }

    /// Returns the default value for one PHP parameter slot.
    pub(in crate::interpreter) fn default_value(
        &self,
        param_index: usize,
    ) -> Option<EvalBuiltinDefaultValue> {
        self.params.get(param_index).and_then(|param| param.default)
    }
}

/// Converts one neutral parameter contract into Magician's runtime default representation.
fn eval_param_spec(param: ParamSpec) -> EvalParamSpec {
    EvalParamSpec {
        name: param.name,
        default: param.default.map(eval_default_value),
        by_ref: param.by_ref,
    }
}

/// Converts one neutral PHP default into the runtime materialization enum.
fn eval_default_value(default: DefaultSpec) -> EvalBuiltinDefaultValue {
    match default {
        DefaultSpec::Null => EvalBuiltinDefaultValue::Null,
        DefaultSpec::Int(value) => EvalBuiltinDefaultValue::Int(value),
        DefaultSpec::Bool(value) => EvalBuiltinDefaultValue::Bool(value),
        DefaultSpec::Float(value) => EvalBuiltinDefaultValue::Float(value),
        DefaultSpec::Str(value) => EvalBuiltinDefaultValue::String(value),
        DefaultSpec::IntMax => EvalBuiltinDefaultValue::Int(i64::MAX),
        DefaultSpec::ErrorAll => {
            EvalBuiltinDefaultValue::Int(crate::eval_php_profile::eval_all_error_mask())
        }
        DefaultSpec::EmptyArray => EvalBuiltinDefaultValue::EmptyArray,
        DefaultSpec::Constant(name) => match lookup_constant(name).map(|constant| constant.value) {
            Some(ConstValue::Null) => EvalBuiltinDefaultValue::Null,
            Some(ConstValue::Bool(value)) => EvalBuiltinDefaultValue::Bool(value),
            Some(ConstValue::Int(value)) => EvalBuiltinDefaultValue::Int(value),
            Some(ConstValue::Float(value)) => EvalBuiltinDefaultValue::Float(value),
            Some(ConstValue::Str(value)) => EvalBuiltinDefaultValue::String(value),
            Some(ConstValue::StreamResource(_) | ConstValue::TargetDependent(_)) | None => panic!(
                "DefaultSpec::Constant({name:?}) reached an eval registry binding without a fixed scalar constant"
            ),
        },
        // PHP's overloaded internal functions allow omission without exposing a default.
        // Host forwarding passes the supplied argument count through to the native wrapper.
        DefaultSpec::Expr("UNKNOWN") => EvalBuiltinDefaultValue::Unknown,
        DefaultSpec::Expr(source) => panic!(
            "DefaultSpec::Expr({source:?}) reached an eval registry binding; only \
             prelude-provided contracts may declare a non-literal default"
        ),
        DefaultSpec::ClassConstant { class, name } => {
            EvalBuiltinDefaultValue::ClassConstant { class, name }
        }
    }
}

inventory::collect!(EvalBuiltinBinding);
