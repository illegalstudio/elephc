#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]
//! Oracle tests for the extracted `elephc_resolver::generics` module: they run in
//! the root crate so the type checker and optimizer are reachable.

mod constructors_tests {
    use elephc_resolver::generics;
#[cfg(test)]
mod inner {
    /// A constructor parameter never replaces a same-named class in a sibling signature.
    #[test]
    fn constructor_parameters_do_not_capture_sibling_class_names() {
        let source = "<?php class T { public int $value = 8; } class Box { public function __construct<T>(T $value) {} public function read(T $value): int { return $value->value; } } $box = new Box(7); echo $box->read(new T());";
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("tokens");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("program");
        let program = crate::name_resolver::resolve(program).expect("resolved names");
        crate::prelude_hooks::install_prelude_hooks();
        let result = elephc_resolver::generics::monomorphize(program, |program, context| {
            crate::types::check_with_options_and_bounds(program, Default::default(), context)
        });
        assert!(result.is_ok(), "{}", result.unwrap_err().message);
    }

    /// Constructor templates must be instantiated before their declarations are stripped.
    #[test]
    fn constructor_templates_are_not_erased() {
        let source = "<?php class Box { public function __construct<T>(T $value) {} } new Box(7);";
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("tokens");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("program");
        let program = crate::name_resolver::resolve(program).expect("resolved names");
        crate::prelude_hooks::install_prelude_hooks();
        let result = elephc_resolver::generics::monomorphize(program, |program, context| {
            crate::types::check_with_options_and_bounds(program, Default::default(), context)
        });
        assert!(result.is_ok(), "{}", result.unwrap_err().message);
    }
}

}

mod php_names_tests {
    use elephc_resolver::generics;
#[cfg(test)]
mod inner {
    /// Monomorphizes `source` and returns `(compiled name, php_name, owns_php_name)` for every
    /// class whose name carries type arguments, sorted by compiled name.
    fn instantiated_classes(source: &str) -> Vec<(String, Option<String>, bool)> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("tokenize failed");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("parse failed");
        let program = elephc_core::docblock::apply(program, source);
        let program = crate::name_resolver::resolve(program).expect("name resolution failed");
        crate::prelude_hooks::install_prelude_hooks();
        let (_, result) = elephc_resolver::generics::monomorphize(program, |program, context| {
            crate::types::check_with_options_and_bounds(program, Default::default(), context)
        })
        .unwrap_or_else(|error| panic!("{}", error.message));
        let mut classes: Vec<_> = result
            .classes
            .iter()
            .filter(|(name, _)| name.contains('<'))
            .map(|(name, info)| (name.clone(), info.php_name.clone(), info.owns_php_name))
            .collect();
        classes.sort();
        classes
    }

    /// Every instantiation of a PHPDoc class template reports the template's written name, and
    /// the bare reading answers name lookups.
    #[test]
    fn docblock_class_instantiations_report_the_template_name() {
        let classes = instantiated_classes(
            "<?php /** @template T */ class Box { /** @param T $v */ \
             public function __construct(public $v) {} } \
             function take(Box $b): int { return 1; } \
             new Box(5); new Box('x');",
        );
        let box_name = Some("Box".to_string());
        assert_eq!(
            classes,
            vec![
                ("Box<int>".to_string(), box_name.clone(), false),
                ("Box<mixed>".to_string(), box_name.clone(), true),
                ("Box<string>".to_string(), box_name, false),
            ]
        );
    }

    /// A sole instantiation answers name lookups when the bare reading was never built.
    #[test]
    fn sole_docblock_instantiation_owns_the_template_name() {
        let classes = instantiated_classes(
            "<?php /** @template T */ class Box { /** @param T $v */ \
             public function __construct(public $v) {} } new Box(5);",
        );
        assert_eq!(classes, vec![("Box<int>".to_string(), Some("Box".to_string()), true)]);
    }

    /// Native generic classes keep their instantiated names.
    #[test]
    fn native_class_instantiations_keep_their_names() {
        let classes = instantiated_classes(
            "<?php class Box<T> { public function __construct(public T $v) {} } new Box<int>(5);",
        );
        assert_eq!(classes, vec![("Box<int>".to_string(), None, false)]);
    }

    /// A PHPDoc constructor template names the class it lifts onto, through every level.
    #[test]
    fn constructor_templates_report_the_class_name() {
        let classes = instantiated_classes(
            "<?php class Value {\n/**\n * @template T\n * @param T $v\n */\n\
             public function __construct(public $v) {} } new Value(7);",
        );
        assert_eq!(classes, vec![("Value<int>".to_string(), Some("Value".to_string()), true)]);
    }
}

}

mod splice_tests {
    use std::collections::HashSet;
    use elephc_chopper::syntax::parser::ast::{Program, StmtKind, TypeExpr};
    use elephc_resolver::generics::{splice_instantiations, strip_templates};

    fn template_program() -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize("<?php function identity<T>(T $x): T { return $x; }")
            .expect("tokens");
        elephc_chopper::syntax::parser::parse(&tokens).expect("program")
    }

    fn function_names(program: &Program) -> Vec<&str> {
        program
            .iter()
            .filter_map(|stmt| match &stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect()
    }

    fn param_type(program: &Program, target: &str) -> Option<TypeExpr> {
        program.iter().find_map(|stmt| match &stmt.kind {
            StmtKind::FunctionDecl { name, params, .. } if name == target => {
                params.first().and_then(|(_, ty, _, _)| ty.clone())
            }
            _ => None,
        })
    }

    /// A concrete declaration retains its substituted signature and survives a top-level exit.
    #[test]
    fn splices_one_declaration_per_instantiation() {
        let requested = vec![(
            "identity".to_string(),
            vec![("T".to_string(), TypeExpr::Int)],
        )];
        let mut program = template_program();
        let tokens = elephc_chopper::syntax::lexer::tokenize("<?php exit(0);").expect("exit tokens");
        program.extend(elephc_chopper::syntax::parser::parse(&tokens).expect("exit program"));
        let (program, added) = splice_instantiations(program, &requested);
        assert_eq!(added, 1);
        assert_eq!(function_names(&program), vec!["identity<int>", "identity"]);
        assert_eq!(param_type(&program, "identity<int>"), Some(TypeExpr::Int));
        let pruned = crate::optimize::prune_constant_control_flow(
            strip_templates(program), HashSet::new(),
        );
        assert_eq!(function_names(&pruned), vec!["identity<int>"]);
    }

}
