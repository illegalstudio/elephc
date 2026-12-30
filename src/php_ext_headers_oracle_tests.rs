#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]

use elephc_codegen_support::php_ext::headers::{abi_header, files, identity, macros_header};
#[cfg(test)]

    

    /// Verifies the generated include tree provides the headers extensions include (`main/php.h`,
    /// `Zend/zend_API.h`, `ext/standard/info.h`, `ext/spl/spl_exceptions.h`), that the generated
    /// ABI and macro headers carry the expected declarations, and that no php-src text is embedded.
    #[test]
    fn every_included_name_forwards_to_the_abi() {
        let files = files();
        let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        for expected in ["main/php.h", "Zend/zend_API.h", "ext/standard/info.h", "ext/spl/spl_exceptions.h"] {
            assert!(names.contains(&expected), "{expected} missing from the include tree");
        }
        assert!(abi_header().contains("struct _zval_struct {"), "the generated header declares zval");
        assert!(abi_header().contains("zend_result zend_parse_parameters(uint32_t num_args"));
        assert!(macros_header().contains("#define ZEND_PARSE_PARAMETERS_START("));
        assert!(!abi_header().contains("php-src") && !macros_header().contains("Copyright (c) The PHP Group"));
    }

    /// Verifies the include tree identity (a 64-character digest) is deterministic across calls.
    #[test]
    fn the_identity_is_stable() {
        assert_eq!(identity(), identity());
        assert_eq!(identity().len(), 64);
    }

