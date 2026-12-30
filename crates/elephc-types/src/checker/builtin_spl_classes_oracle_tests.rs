//! Root-side tests for `builtin_spl_classes::registry` (moved to elephc-resolver in
//! split step 56): they exercise the `fold_constant_expression` hook, which only the
//! root crate installs.

#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]

mod registry_tests {
    use super::*;

    use crate::checker::builtin_spl_classes::registry::*;

    /// Parses user-facing PHP the way the checker driver receives it.
    fn parse(source: &str) -> Vec<elephc_chopper::syntax::parser::ast::Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// A program that names no SPL class pays for none of them. This is the case the gate
    /// exists for: it is the overwhelming majority of programs, and it was costing 27 ms of
    /// type-check each.
    #[test]
    fn a_program_naming_no_spl_class_does_not_register_them() {
        assert!(!program_may_reference_spl(&parse("<?php echo 1;")));
        assert!(!program_may_reference_spl(&parse(
            "<?php function f(array $a): int { return count($a); } echo f([1, 2]);"
        )));
    }

    /// A `new $c` reaches these classes with NOTHING spelled, so the gate widens on the DISPATCH.
    ///
    /// Eleven SPL classes sit in `dynamic_new::supported_dynamic_new_builtin_class_names`, so
    /// `new $c` can construct `ArrayObject`. The gate used to ask only whether some NAME in the
    /// program referenced one of them. A dynamic new spells nothing, so nothing registered, and
    /// the program compiled and then died at run time with `Class "ArrayObject" not found` where
    /// php builds the object — the gate's "the failure mode is LOUD, the checker reports
    /// `Unknown type` at the reference site" reasoning does not hold when there IS no reference
    /// site.
    ///
    /// THE SECOND ASSERTION IS WHAT KEEPS THIS HONEST. The same fragments without a dynamic new
    /// must still register nothing, so a passing first assertion cannot be explained by a literal
    /// the walk happened to see.
    #[test]
    fn a_dynamic_new_registers_the_spl_surface_with_no_name_spelled() {
        assert!(program_may_reference_spl(&parse(
            "<?php $parts = ['Array', 'Object']; $c = $parts[0] . $parts[1]; new $c();"
        )));
        assert!(!program_may_reference_spl(&parse(
            "<?php $parts = ['Array', 'Object']; echo $parts[0] . $parts[1];"
        )));
    }

    /// Every way a program can NAME an SPL class has to count, because each of them makes the
    /// checker need its metadata.
    #[test]
    fn every_form_of_reference_registers() {
        for source in [
            "<?php $s = new SplStack();",
            "<?php class Mine extends ArrayObject {}",
            "<?php function f(SplFileInfo $i) { return $i; }",
            "<?php function f($x): ArrayIterator { return $x; }",
            "<?php $ok = $x instanceof SplObjectStorage;",
            "<?php echo SplFileObject::READ_AHEAD;",
            "<?php try { g(); } catch (SplStack $e) {}",
            "<?php $p = new Phar('x.phar');",
        ] {
            assert!(
                program_may_reference_spl(&parse(source)),
                "must register for: {source}"
            );
        }
    }

    /// A LITERAL name is a reference too. `class_exists('ArrayObject')` has to keep answering
    /// truthfully, and `new $c` after `$c = 'SplQueue'` has to keep working.
    #[test]
    fn a_literal_name_registers() {
        assert!(program_may_reference_spl(&parse(
            "<?php if (class_exists('ArrayObject')) { echo 1; }"
        )));
        assert!(program_may_reference_spl(&parse(
            "<?php $c = 'SplQueue'; $q = new $c();"
        )));
    }

    /// Enumerating the symbol table names nothing, so nothing can be inferred and everything is
    /// registered; so does an eval whose source is only known at runtime.
    #[test]
    fn introspection_registers_everything() {
        assert!(program_may_reference_spl(&parse(
            "<?php print_r(get_declared_classes());"
        )));
        assert!(program_may_reference_spl(&parse("<?php eval($argv[1]);")));
    }

    /// A literal eval is read as inline code: it registers the SPL surface only when its source
    /// names it.
    #[test]
    fn a_literal_eval_registers_only_what_it_names() {
        assert!(!program_may_reference_spl(&parse("<?php eval('$x = 1;');")));
        assert!(program_may_reference_spl(&parse("<?php eval('$s = new SplStack();');")));
    }

    /// Case-insensitivity, because PHP class names are.
    #[test]
    fn the_match_is_case_insensitive() {
        assert!(program_may_reference_spl(&parse("<?php $s = new splstack();")));
        assert!(program_may_reference_spl(&parse(
            "<?php $s = new ARRAYOBJECT();"
        )));
    }

}
