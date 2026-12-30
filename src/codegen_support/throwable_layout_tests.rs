#![allow(unused_imports)]



    use crate::codegen_support::throwable_layout::*;

    /// Extra metadata follows the complete inherited layout without reusing a scalar high word.
    #[test]
    fn ordinary_throwable_metadata_follows_properties_and_dynamic_hash() {
        let tokens = elephc_chopper::syntax::lexer::tokenize("<?php class LocationChild extends Exception { public int $extra = 1; } class PlainLocation { public int $code = 1; }").unwrap();
        let program = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
        let mut checked = crate::types::check(&program).unwrap();
        let class = &checked.classes["LocationChild"];
        let property_end = 8 + class.properties.len() * 16;
        assert_eq!(ordinary_creation_line_offset("LocationChild", &checked.classes), Some(property_end));
        assert_eq!(ordinary_creation_line_offset_by_id(class.class_id, &checked.classes), Some(property_end));
        checked.classes.get_mut("LocationChild").unwrap().allow_dynamic_properties = true;
        assert_eq!(ordinary_creation_line_offset("LocationChild", &checked.classes), Some(property_end + 8));
        assert_eq!(ordinary_creation_line_offset("PlainLocation", &checked.classes), None);
    }
