//! Purpose:
//! Defines the small set of compiler signature compatibility profiles that
//! intentionally differ from the canonical shared builtin contract.
//!
//! Called from:
//! - Documentation and parity consumers that describe the effective AOT surface.
//!
//! Key details:
//! - Entries here are neutral contract data, not compiler lowering hooks.
//! - Absence means AOT consumes the canonical signature exactly.

use crate::{BuiltinContract, BuiltinId, BuiltinSignature, DefaultSpec, ParamSpec, TypeSpec};

/// Why the compiler intentionally exposes a signature that differs from the canonical
/// shared contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AotSignatureOverrideReason {
    /// The native builtin keeps a leading subset of the parameters. A call that passes
    /// one of the remaining parameters is renamed by the compiler's name resolver to an
    /// injected prelude helper implementing the full signature, so compiled code still
    /// accepts the canonical contract.
    PreludeRoutedParameters,
    /// The injected prelude accepts PHP's full call shape and reports the argument count
    /// itself, because an internal function raises `ArgumentCountError` at call time.
    RuntimeArityValidation,
    /// Concrete parameter slots used to dispatch PHP internal overloads.
    InternalOverload,
}

/// Selected AOT signature plus an explicit compatibility reason.
#[derive(Clone, Copy, Debug)]
pub struct AotSignatureProfile {
    /// Complete signature accepted by compiled code.
    pub signature: BuiltinSignature,
    /// Reason for divergence, or `None` when the canonical contract is used.
    pub override_reason: Option<AotSignatureOverrideReason>,
}

/// Returns the signature compiled code accepts for one shared contract.
pub fn aot_signature(contract: &BuiltinContract) -> BuiltinSignature {
    aot_signature_profile(contract).signature
}

/// Returns the compiler signature and any deliberate divergence reason.
pub fn aot_signature_profile(contract: &BuiltinContract) -> AotSignatureProfile {
    if contract.module == crate::PhpModule::Pgsql {
        if let Some(params) = crate::catalog_pgsql::overload_params(contract.name) {
            return AotSignatureProfile {
                signature: BuiltinSignature { params, ..contract.signature() },
                override_reason: Some(AotSignatureOverrideReason::InternalOverload),
            };
        }
    }
    aot_signature_override(contract).unwrap_or_else(|| AotSignatureProfile {
        signature: contract.signature(),
        override_reason: None,
    })
}

/// Finds a deliberate compiler compatibility signature by stable builtin ID.
fn aot_signature_override(contract: &BuiltinContract) -> Option<AotSignatureProfile> {
    let id = contract.id;
    if id == BuiltinId::from_canonical_name("hash")
        || id == BuiltinId::from_canonical_name("hash_file")
    {
        return Some(AotSignatureProfile {
            signature: BuiltinSignature {
                params: &contract.params[..HASH_NATIVE_PARAM_COUNT],
                variadic: None,
                required_param_count: None,
            },
            override_reason: Some(AotSignatureOverrideReason::PreludeRoutedParameters),
        });
    }
    if id == BuiltinId::from_canonical_name("random_bytes") {
        return Some(AotSignatureProfile {
            signature: BuiltinSignature {
                params: RANDOM_BYTES_PARAMS,
                variadic: Some(RANDOM_BYTES_VARIADIC),
                required_param_count: None,
            },
            override_reason: Some(AotSignatureOverrideReason::RuntimeArityValidation),
        });
    }
    None
}

/// Parameters the native `hash()` and `hash_file()` builtins implement: `$algo`, the
/// data or filename, and `$binary`. The trailing `$options` goes through the hash
/// prelude helpers.
const HASH_NATIVE_PARAM_COUNT: usize = 3;

/// The random prelude's arity-tolerating shim: `$length` defaults so a zero-argument call
/// reaches the body (which raises `ArgumentCountError`), and the tail carries PHP's surplus
/// positional arguments and unknown named parameters.
const RANDOM_BYTES_PARAMS: &[ParamSpec] = &[ParamSpec {
    name: "length",
    ty: TypeSpec::Int,
    default: Some(DefaultSpec::Int(0)),
    by_ref: false,
    writes: None,
}];

/// Name of the random prelude shim's variadic tail.
const RANDOM_BYTES_VARIADIC: &str = "extra";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{contracts, lookup};

    /// Verifies ordinary registry builtins keep the canonical compiler signature.
    #[test]
    fn canonical_signature_is_the_default_aot_profile() {
        let contract = lookup("strlen").expect("strlen contract must exist");
        let signature = aot_signature(contract);
        assert_eq!(signature.params.len(), contract.params.len());
        assert_eq!(signature.variadic, contract.variadic);
    }

    /// Verifies the native hash builtins keep their three-parameter shape while the
    /// shared contract documents PHP's `$options`.
    #[test]
    fn hash_builtins_route_options_through_the_prelude() {
        for name in ["hash", "hash_file"] {
            let contract = lookup(name).expect("hash contract must exist");
            assert_eq!(contract.params.len(), 4, "{name}");
            assert_eq!(contract.params[3].name, "options", "{name}");
            let profile = aot_signature_profile(contract);
            assert_eq!(profile.signature.params.len(), 3, "{name}");
            assert_eq!(profile.signature.params[2].name, "binary", "{name}");
            assert_eq!(
                profile.override_reason,
                Some(AotSignatureOverrideReason::PreludeRoutedParameters),
                "{name}"
            );
        }
    }

    /// Verifies `hash_init` compiles with PHP's full signature.
    #[test]
    fn hash_init_uses_the_canonical_signature() {
        let contract = lookup("hash_init").expect("hash_init contract must exist");
        let profile = aot_signature_profile(contract);
        assert_eq!(profile.signature.params.len(), 4);
        assert_eq!(profile.override_reason, None);
    }

    /// Verifies every AOT signature divergence is enumerated and reasoned.
    #[test]
    fn every_aot_signature_override_has_a_reason() {
        let overridden = contracts()
            .iter()
            .filter_map(|contract| {
                aot_signature_profile(contract)
                    .override_reason
                    .map(|reason| (contract.name, reason))
            })
            .collect::<Vec<_>>();
        let overloads: Vec<_> = overridden.iter()
            .filter(|(_, reason)| *reason == AotSignatureOverrideReason::InternalOverload)
            .map(|(name, _)| *name).collect();
        let pgsql_overloads: Vec<_> = contracts().iter()
            .filter(|c| c.module == crate::PhpModule::Pgsql
                && c.params.iter().any(|p| p.default == Some(DefaultSpec::Expr("UNKNOWN"))))
            .map(|c| c.name).collect();
        assert_eq!(overloads, pgsql_overloads);
        assert_eq!(overridden.len(), 3 + overloads.len());
        for name in ["hash", "hash_file"] {
            assert!(overridden.contains(&(
                name,
                AotSignatureOverrideReason::PreludeRoutedParameters
            )));
        }
        assert!(overridden.contains(&(
            "random_bytes",
            AotSignatureOverrideReason::RuntimeArityValidation
        )));
    }

    /// Verifies the random prelude shim accepts PHP's full call shape.
    #[test]
    fn random_bytes_accepts_every_call_shape_for_runtime_validation() {
        let contract = lookup("random_bytes").expect("random_bytes contract must exist");
        let profile = aot_signature_profile(contract);
        assert_eq!(profile.signature.params.len(), 1);
        assert_eq!(profile.signature.params[0].name, "length");
        assert_eq!(
            profile.signature.params[0].default,
            Some(DefaultSpec::Int(0))
        );
        assert_eq!(profile.signature.variadic, Some("extra"));
        assert_eq!(profile.signature.required_param_count(), 0);
        assert_eq!(
            profile.override_reason,
            Some(AotSignatureOverrideReason::RuntimeArityValidation)
        );
    }
}
