//! Purpose:
//! Mounts the canonical static PHP builtin contracts shared by compiler and Magician
//! bindings, one file per PHP extension under `catalog_data/`.
//!
//! Called from:
//! - `crate::registry` for name/ID lookup and backend joins.
//!
//! Key details:
//! - A contract lives in the file named after its `PhpModule` (`php_name()`, spaces as
//!   underscores). The two catch-all modules, `standard` and `elephc`, are split further
//!   by `Area`: `standard_string.rs`, `elephc_pointers.rs`, and so on.
//! - Adding a file takes one line in `catalog_groups!`; the tests below fail when a file
//!   is not mounted or a contract sits in the wrong file.
//! - Each file is sorted by canonical lowercase PHP name; the registry sorts the union.
//! - Backend execution hooks do not belong in this catalog.

use crate::BuiltinContract;

/// Declares every group module and collects their contract slices in one table.
macro_rules! catalog_groups {
    ($($group:ident),* $(,)?) => {
        $(mod $group;)*

        /// Every group's contracts, in declaration order.
        pub(crate) static GROUPS: &[&[BuiltinContract]] = &[$($group::CONTRACTS),*];

        /// File stem of each group, parallel to `GROUPS`.
        #[cfg(test)]
        const GROUP_NAMES: &[&str] = &[$(stringify!($group)),*];
    };
}

catalog_groups! {
    bcmath,
    cairo,
    calendar,
    core,
    ctype,
    date,
    elephc_callables,
    elephc_curl,
    elephc_image,
    elephc_io,
    elephc_math,
    elephc_pointers,
    elephc_spl,
    elephc_string,
    elephc_system,
    elephc_types,
    exif,
    gd,
    hash,
    iconv,
    json,
    mysqli,
    openssl,
    pcre,
    pdo,
    posix,
    random,
    session,
    spl,
    standard_array,
    standard_callables,
    standard_date,
    standard_image,
    standard_io,
    standard_math,
    standard_string,
    standard_system,
    standard_types,
    standard_web,
    tokenizer,
    zend_opcache,
    zlib,
}

/// Returns how many contracts the group files declare in total.
pub(crate) fn contract_count() -> usize {
    GROUPS.iter().map(|group| group.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PhpModule;

    /// Returns the file stem a contract belongs to under the placement rule.
    fn expected_group(contract: &BuiltinContract) -> String {
        let module = contract.module.php_name().replace(' ', "_");
        if matches!(contract.module, PhpModule::Standard | PhpModule::Elephc) {
            format!("{module}_{}", format!("{:?}", contract.area).to_ascii_lowercase())
        } else {
            module
        }
    }

    /// Verifies every file under `catalog_data/` is mounted, so its contracts cannot drop out
    /// of the registry without a compile error or a failing test.
    #[test]
    fn every_group_file_is_mounted() {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/catalog_data");
        let mut files: Vec<String> = std::fs::read_dir(&directory)
            .expect("catalog_data directory")
            .map(|entry| entry.expect("catalog_data entry").path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
            .map(|path| path.file_stem().expect("file stem").to_string_lossy().into_owned())
            .collect();
        files.sort();
        let mut mounted: Vec<String> = GROUP_NAMES.iter().map(|name| name.to_string()).collect();
        mounted.sort();
        assert_eq!(files, mounted, "catalog_data/*.rs and catalog_groups! disagree");
    }

    /// Verifies each contract sits in the file its module and area name, in sorted order,
    /// and that no group file is left empty.
    #[test]
    fn contracts_sit_in_their_group_file() {
        for (name, group) in GROUP_NAMES.iter().zip(GROUPS) {
            assert!(!group.is_empty(), "catalog_data/{name}.rs declares no contract");
            for contract in group.iter() {
                assert_eq!(
                    expected_group(contract),
                    *name,
                    "{} belongs in catalog_data/{}.rs",
                    contract.name,
                    expected_group(contract)
                );
            }
            assert!(
                group.windows(2).all(|pair| pair[0].name < pair[1].name),
                "catalog_data/{name}.rs is not sorted by name"
            );
        }
    }
}
