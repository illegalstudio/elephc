#![allow(unused_imports, dead_code)]



    use crate::codegen_support::prescan::*;
use elephc_chopper::syntax::parser::ast::{ExprKind, Stmt, StmtKind};
use elephc_core::value_model::PhpType;
use std::collections::HashMap;
use elephc_core::platform::{Arch, Platform, Target};
use elephc_core::predefined_constants::{php_type_of, registered_constants};
use crate::codegen_support::runtime_features::runtime_features_for_program_and_classes_opt;

    /// Implements the `int_constant` operation for this module.
    fn int_constant(constants: &HashMap<String, (ExprKind, PhpType)>, name: &str) -> i64 {
        match &constants[name].0 {
            ExprKind::IntLiteral(value) => *value,
            _ => panic!("{name} is not an integer constant"),
        }
    }

    /// Verifies fnmatch constants follow target platform.
    #[test]
    fn test_fnmatch_constants_follow_target_platform() {
        use crate::codegen_support::platform::Arch;

        let mac = collect_constants(&vec![], Target::new(Platform::MacOS, Arch::AArch64));
        assert_eq!(int_constant(&mac, "FNM_NOESCAPE"), 1);
        assert_eq!(int_constant(&mac, "FNM_PATHNAME"), 2);
        assert_eq!(int_constant(&mac, "FNM_PERIOD"), 4);
        assert_eq!(int_constant(&mac, "FNM_CASEFOLD"), 16);

        let linux = collect_constants(&vec![], Target::new(Platform::Linux, Arch::AArch64));
        assert_eq!(int_constant(&linux, "FNM_NOESCAPE"), 2);
        assert_eq!(int_constant(&linux, "FNM_PATHNAME"), 1);
        assert_eq!(int_constant(&linux, "FNM_PERIOD"), 4);
        assert_eq!(int_constant(&linux, "FNM_CASEFOLD"), 16);
    }

    /// Verifies `CHAR_MAX` and `STREAM_PF_INET6` follow the target's C ABI and socket headers.
    #[test]
    fn test_char_max_and_inet6_family_follow_target() {
        use crate::codegen_support::platform::Arch;

        let mac = collect_constants(&vec![], Target::new(Platform::MacOS, Arch::AArch64));
        assert_eq!(int_constant(&mac, "CHAR_MAX"), 127);
        assert_eq!(int_constant(&mac, "STREAM_PF_INET6"), 30);

        let linux_arm = collect_constants(&vec![], Target::new(Platform::Linux, Arch::AArch64));
        assert_eq!(int_constant(&linux_arm, "CHAR_MAX"), 255);
        assert_eq!(int_constant(&linux_arm, "STREAM_PF_INET6"), 10);

        let linux_x86 = collect_constants(&vec![], Target::new(Platform::Linux, Arch::X86_64));
        assert_eq!(int_constant(&linux_x86, "CHAR_MAX"), 127);
        assert_eq!(int_constant(&linux_x86, "STREAM_PF_INET6"), 10);
    }

    /// Verifies the prescanned `E_ALL` literal follows the selected PHP profile.
    #[test]
    fn test_error_all_follows_php_profile() {
        let default_profile = collect_constants(
            &vec![],
            Target::new(Platform::Linux, crate::codegen_support::platform::Arch::X86_64),
        );
        assert_eq!(int_constant(&default_profile, "E_ALL"), 30_719);
    }

    /// Verifies every catalogued constant the compiler registers gets a value here, on every
    /// target, with the type the catalog declares — including each `TargetDependent` one.
    #[test]
    fn every_target_dependent_constant_is_computed() {
        for platform in [Platform::MacOS, Platform::Linux] {
            let constants = collect_constants(
                &vec![],
                Target::new(platform, crate::codegen_support::platform::Arch::AArch64),
            );
            for constant in registered_constants() {
                let (_, ty) = constants
                    .get(constant.name)
                    .unwrap_or_else(|| panic!("{} has no value on {platform:?}", constant.name));
                assert_eq!(*ty, php_type_of(constant.value), "{} type", constant.name);
            }
        }
    }

    /// Verifies PCNTL constants are seeded with target-specific values and availability.
    #[test]
    fn test_pcntl_constants_follow_target_platform() {
        use crate::codegen_support::platform::{AppleVariant, Arch};

        let mac = collect_constants(&vec![], Target::new(Platform::MacOS, Arch::AArch64));
        assert_eq!(int_constant(&mac, "SIGCHLD"), 20);
        assert_eq!(int_constant(&mac, "PCNTL_EAGAIN"), 35);
        assert!(mac.contains_key("PRIO_DARWIN_BG"));
        assert!(!mac.contains_key("CLONE_NEWNS"));

        let linux = collect_constants(&vec![], Target::new(Platform::Linux, Arch::AArch64));
        assert_eq!(int_constant(&linux, "SIGCHLD"), 17);
        assert_eq!(int_constant(&linux, "PCNTL_EAGAIN"), 11);
        assert!(linux.contains_key("CLONE_NEWNS"));
        assert!(!linux.contains_key("PRIO_DARWIN_BG"));

        let ios = collect_constants(
            &vec![],
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
        );
        assert!(!ios.contains_key("SIGCHLD"));
        assert!(!ios.contains_key("PCNTL_EAGAIN"));
    }

    /// Verifies the `--web` catch-all keeps top-level `define()` calls visible to the scan,
    /// while an ordinary `try` still hides the ones it guards.
    #[test]
    fn test_web_catch_all_keeps_top_level_defines() {
        use crate::codegen_support::platform::Arch;
        use crate::synthetic_class::{e_call, e_str, s_expr};

        let define = |name: &str, value: &str| s_expr(e_call("define", vec![e_str(name), e_str(value)]));
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let web = crate::web_prelude::wrap_resolved_catch_all(vec![define("WEB_PLUGIN_DIR", "/x/plugins")]);
        assert!(matches!(web.first().map(|stmt| &stmt.kind), Some(StmtKind::Try { .. })));
        let constants = collect_constants(&web, target);
        assert!(matches!(&constants["WEB_PLUGIN_DIR"], (ExprKind::StringLiteral(value), PhpType::Str)
            if value == "/x/plugins"));

        let user_try = vec![Stmt::new(
            StmtKind::Try { try_body: vec![define("GUARDED_DIR", "/y")], catches: Vec::new(),
                finally_body: Some(Vec::new()) },
            crate::span::Span::dummy(),
        )];
        assert!(!collect_constants(&user_try, target).contains_key("GUARDED_DIR"));
    }
