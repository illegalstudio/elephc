//! Oracle tests for `elephc_abi` that need the root's runtime generator.
//! Relocated from `codegen_support::abi::borrowed_numeric` (split step 16).

#[cfg(test)]
mod tests {
    use crate::codegen::generate_runtime_with_features_pic;
    use crate::codegen::RuntimeFeatures;
    use crate::codegen_support::platform::{Arch, Target};

    /// Numeric consumers may not route borrowed operand pointers to retaining or escaping helpers.
    #[test]
    fn borrowed_numeric_consumers_keep_the_read_only_call_contract() {
        let allowed = ["__rt_mixed_unbox", "__rt_mixed_cast_int", "__rt_mixed_cast_float",
            "__rt_mixed_from_value", "__rt_mixed_str_operand_is_float"];
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for pic in [false, true] {
                let runtime = generate_runtime_with_features_pic(
                    65_536, target, RuntimeFeatures::none(), pic);
                let (label, mnemonic) = if target.arch == Arch::AArch64 {
                    ("__rt_mixed_numeric_common:\n", "bl ")
                } else {
                    ("__rt_mixed_numeric_common_linux_x86_64:\n", "call ")
                };
                let (_, body) = runtime.split_once(label).expect("numeric common entry");
                let (body, _) = body.split_once("\n    ret\n").expect("numeric return");
                let calls: Vec<_> = body.lines().filter_map(|line| line.trim().strip_prefix(mnemonic)).collect();
                assert!(!calls.is_empty(), "{name}, PIC {pic}");
                for callee in calls {
                    assert!(allowed.contains(&callee),
                        "{name}, PIC {pic}: re-audit stack operand lifetime for {callee}");
                }
            }
        }
    }
}
