#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]
//! Oracle tests for the extracted `elephc-resolver::{opcache_prelude, autoload}`
//! modules: they run in the root crate so the root-installed hooks are available.

mod autoload_alias {
use elephc_chopper::syntax::parser::ast::{Stmt, StmtKind};
use std::collections::HashSet;
use crate::autoload::dev_packages::PHPUNIT;
use crate::autoload::index::glob_match;
use crate::autoload::alias::{validate_alias_autoload, UNSUPPORTED_AUTOLOAD_FALSE};

    use crate::autoload::*;

    /// Parses one direct alias call without changing its source positions.
    fn alias_statement() -> Stmt {
        let tokens = crate::lexer::tokenize("<?php class_alias('Original', 'Alias', false);").unwrap();
        crate::parser::parse(&tokens).unwrap().remove(0)
    }

    /// Included and synthetic wrappers preserve source eligibility before any constant folding.
    #[test]
    fn alias_autoload_diagnostics_preserve_top_level_wrappers() {
        let call = alias_statement();
        let span = call.span;
        let program = vec![
            call.clone(),
            Stmt::new(StmtKind::Synthetic(vec![call.clone()]), span),
            Stmt::new(StmtKind::IncludeOnceGuard { label: "review_include".into(), body: vec![call] }, span),
        ];
        for stmt in &program {
            let direct = match &stmt.kind {
                StmtKind::Synthetic(body) | StmtKind::IncludeOnceGuard { body, .. } => &body[0],
                _ => stmt,
            };
            assert_eq!(direct.span, span);
            assert_eq!(
                validate_alias_autoload(std::slice::from_ref(stmt)).unwrap_err().message,
                UNSUPPORTED_AUTOLOAD_FALSE,
            );
        }
        assert!(validate_alias_autoload(&program.clone()).is_err());
    }

}

mod autoload_dev_packages {

    //! Purpose:
    //! Unit tests for the PHPUnit dependency closure read from `installed.json`.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Each test writes its own `vendor/composer/installed.json` under a scratch directory.

use elephc_chopper::syntax::parser::ast::{Stmt, StmtKind};
use std::collections::HashSet;
use crate::autoload::dev_packages::PHPUNIT;
use crate::autoload::alias::{validate_alias_autoload, UNSUPPORTED_AUTOLOAD_FALSE};
    use crate::autoload::*;

    /// Writes `installed.json` with the given packages under a fresh scratch root.
    fn project_with(packages: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "elephc_dev_packages_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("vendor/composer")).unwrap();
        std::fs::write(root.join("vendor/composer/installed.json"), packages).unwrap();
        root
    }

    /// The closure follows `require` transitively, skips platform requirements, and leaves
    /// unrelated dev packages alone.
    #[test]
    fn walks_phpunit_requires_transitively() {
        let root = project_with(
            r#"{"packages": [
                {"name": "phpunit/phpunit", "require": {"php": ">=8.3", "ext-dom": "*", "sebastian/diff": "^6", "myclabs/deep-copy": "^1"}},
                {"name": "sebastian/diff", "require": {"sebastian/exporter": "^6"}},
                {"name": "sebastian/exporter", "require": {}},
                {"name": "myclabs/deep-copy", "require": {}},
                {"name": "fakerphp/faker", "require": {"php": ">=8.1"}}
            ], "dev-package-names": ["phpunit/phpunit", "sebastian/diff", "sebastian/exporter", "myclabs/deep-copy", "fakerphp/faker"]}"#,
        );
        let closure = phpunit_closure(&root);
        let mut sorted: Vec<&str> = closure.iter().map(String::as_str).collect();
        sorted.sort();
        assert_eq!(
            sorted,
            vec!["myclabs/deep-copy", "phpunit/phpunit", "sebastian/diff", "sebastian/exporter"]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A package PHPUnit shares with the project, or with another installed package, is
    /// kept; only what nothing else needs is excluded.
    #[test]
    fn keeps_packages_needed_outside_phpunit() {
        let root = project_with(
            r#"{"packages": [
                {"name": "phpunit/phpunit", "require": {"sebastian/diff": "^6", "myclabs/deep-copy": "^1", "sebastian/exporter": "^6"}},
                {"name": "sebastian/diff", "require": {}},
                {"name": "myclabs/deep-copy", "require": {}},
                {"name": "sebastian/exporter", "require": {}},
                {"name": "acme/differ", "require": {"sebastian/diff": "^6"}}
            ]}"#,
        );
        std::fs::write(
            root.join("composer.json"),
            r#"{"require": {"php": ">=8.3", "acme/differ": "^1"}, "require-dev": {"phpunit/phpunit": "^13", "myclabs/deep-copy": "^1"}}"#,
        )
        .unwrap();
        let closure = phpunit_closure(&root);
        let mut sorted: Vec<&str> = closure.iter().map(String::as_str).collect();
        sorted.sort();
        assert_eq!(sorted, vec!["phpunit/phpunit", "sebastian/exporter"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Without `installed.json` only PHPUnit itself is excluded.
    #[test]
    fn falls_back_to_phpunit_alone() {
        let root = std::env::temp_dir().join(format!("elephc_dev_packages_none_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(phpunit_closure(&root), HashSet::from([PHPUNIT.to_string()]));
        let _ = std::fs::remove_dir_all(&root);
    }

}

mod autoload_index {
use elephc_chopper::syntax::parser::ast::{Stmt, StmtKind};
use std::collections::HashSet;
use crate::autoload::dev_packages::PHPUNIT;
use crate::autoload::index::glob_match;
use crate::autoload::alias::{validate_alias_autoload, UNSUPPORTED_AUTOLOAD_FALSE};


    /// Implements the `glob_literal` operation for this module.
    #[test]
    fn glob_literal() {
        assert!(glob_match("/a/b/c.php", "/a/b/c.php"));
        assert!(!glob_match("/a/b/c.php", "/a/b/d.php"));
    }

    /// Implements the `glob_star_within_segment` operation for this module.
    #[test]
    fn glob_star_within_segment() {
        assert!(glob_match("/a/*.php", "/a/foo.php"));
        assert!(!glob_match("/a/*.php", "/a/sub/foo.php"));
    }

    /// Implements the `glob_double_star_crosses_segments` operation for this module.
    #[test]
    fn glob_double_star_crosses_segments() {
        assert!(glob_match("/a/**/foo.php", "/a/foo.php"));
        assert!(glob_match("/a/**/foo.php", "/a/sub/foo.php"));
        assert!(glob_match("/a/**/foo.php", "/a/x/y/foo.php"));
    }

    /// Implements the `glob_directory_shorthand` operation for this module.
    #[test]
    fn glob_directory_shorthand() {
        assert!(glob_match("/a/tests/**", "/a/tests/foo.php"));
        assert!(glob_match("/a/tests/**", "/a/tests/sub/foo.php"));
        assert!(!glob_match("/a/tests/**", "/a/lib/foo.php"));
    }

    /// Implements the `glob_question_single_char` operation for this module.
    #[test]
    fn glob_question_single_char() {
        assert!(glob_match("/a/?.php", "/a/x.php"));
        assert!(!glob_match("/a/?.php", "/a/xx.php"));
        assert!(!glob_match("/a/?.php", "/a//.php"));
    }

}
