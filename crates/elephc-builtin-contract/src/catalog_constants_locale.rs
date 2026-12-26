//! Purpose:
//! Canonical contracts for the locale constants: the `LC_*` categories of `setlocale()` and
//! the `nl_langinfo()` items.
//!
//! Called from:
//! - `crate::symbol_registry` when assembling the complete shared constant catalog.
//!
//! Key details:
//! - Every value is `TargetDependent`: Apple's BSD libc and glibc number the `LC_*`
//!   categories and the items differently, and `crate::core_environment_constant()` computes
//!   the selected target's numbers.
//! - The items come from `crate::LANGINFO_ITEMS`; those Apple's libc lacks are limited to the
//!   glibc targets, as PHP built on macOS does not define them.
//! - The `Predefined` route makes them available like PHP's standard constants, without
//!   adding them to the user-constant inventory.

use crate::{BuiltinId, ConstType, ConstValue, ConstantContract, ConstantRoute, PhpModule, GLIBC_TARGETS};

/// Builds one locale constant contract, available on `targets` (`None`: every target).
const fn constant(name: &'static str, targets: Option<&'static [&'static str]>) -> ConstantContract {
    ConstantContract {
        id: BuiltinId::from_canonical_name(name),
        name,
        module: PhpModule::Standard,
        since: None,
        value: ConstValue::TargetDependent(ConstType::Int),
        route: ConstantRoute::Predefined,
        extension: false,
        internal: false,
        deprecation: None,
        target_support: targets,
    }
}

/// Builds the contract of item `index` of `crate::LANGINFO_ITEMS`.
const fn item(index: usize) -> ConstantContract {
    let (name, _, apple) = crate::LANGINFO_ITEMS[index];
    constant(name, if apple.is_some() { None } else { Some(GLIBC_TARGETS) })
}

/// Builds the contracts of every `nl_langinfo()` item, in stub order.
const fn items() -> [ConstantContract; 76] {
    let mut contracts = [constant("", None); 76];
    let mut index = 0;
    while index < 76 {
        contracts[index] = item(index);
        index += 1;
    }
    contracts
}

/// The `nl_langinfo()` items.
const ITEMS: [ConstantContract; 76] = items();

/// The locale categories, then the items.
pub(crate) static CONSTANTS: &[ConstantContract] = &{
    let categories = [
        constant("LC_ALL", None),
        constant("LC_COLLATE", None),
        constant("LC_CTYPE", None),
        constant("LC_MESSAGES", None),
        constant("LC_MONETARY", None),
        constant("LC_NUMERIC", None),
        constant("LC_TIME", None),
    ];
    let mut all = [constant("", None); 83];
    let mut index = 0;
    while index < 7 {
        all[index] = categories[index];
        index += 1;
    }
    while index < 83 {
        all[index] = ITEMS[index - 7];
        index += 1;
    }
    all
};
