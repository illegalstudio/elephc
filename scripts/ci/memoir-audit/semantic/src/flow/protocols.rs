//! Purpose: resolve native ABI contracts to the effects used by MIR.
//! Called from: inventory validation and call-graph construction.
//! Key details: local exports are analyzed through their implementations.

use super::*;

/// Each ABI shape pins the position of the pointer or output slot.
pub(crate) const RULES: &[(&str, &str, &str)] = &[
    ("curl_ffi::elephc_curl_easy_take_body(-ww)->-", "borrow", "curl"),
    (
        "curl_ffi::elephc_curl_easy_take_scratch(-ww)->-",
        "borrow",
        "curl",
    ),
    (
        "elephc_chopper::syntax::php_tokenizer::highlight::highlight_release(w)->-",
        "retire",
        "local",
    ),
    ("elephc_crypto::elephc_crypto_clone(w)->ptr", "acquire", "crypto"),
    ("elephc_crypto::elephc_crypto_free(w)->-", "retire", "crypto"),
    (
        "elephc_crypto::elephc_crypto_init_spec(r-)->ptr",
        "acquire",
        "crypto",
    ),
    (
        "elephc_pcntl::elephc_pcntl_exec_add_arg(wr-)->-",
        "borrow",
        "exec",
    ),
    (
        "elephc_pcntl::elephc_pcntl_exec_add_env(w--r-)->-",
        "borrow",
        "exec",
    ),
    ("elephc_pcntl::elephc_pcntl_exec_free(w)->-", "retire", "exec"),
    ("elephc_pcntl::elephc_pcntl_exec_new(r--)->ptr", "acquire", "exec"),
    ("elephc_pcntl::elephc_pcntl_exec_run(w)->-", "retire", "exec"),
    (
        "ffi::context::__elephc_eval_context_free(w)->ptr",
        "retire",
        "local",
    ),
    (
        "ffi::context::__elephc_eval_context_new()->ptr",
        "acquire",
        "local",
    ),
    (
        "ffi::native_catalog::__elephc_eval_context_new_with_native_catalog(w)->ptr",
        "acquire",
        "local",
    ),
    (
        "ffi::native_catalog::release_transient_reflection_context(w)->-",
        "retire",
        "local",
    ),
    ("ffi::scope::__elephc_eval_scope_free(w)->ptr", "retire", "local"),
    ("ffi::scope::__elephc_eval_scope_new()->ptr", "acquire", "local"),
    (
        "interpreter::builtins::math::bcmath_dispatch::elephc_bcmath_free(w-)->-",
        "retire",
        "local",
    ),
    ("libc::calloc(--)->ptr", "acquire", "libc"),
    ("libc::free(w)->-", "retire", "libc"),
];

/// Local exports and callback handoffs have separate ownership checks.
pub(crate) fn reviewed(target: &str, role: &str) -> bool {
    if let Some(&(shape, expected, _)) = RULES
        .iter()
        .find(|r| r.0.split('(').next() == target.split('(').next())
    {
        return shape == target && expected == role;
    }
    !matches!(role, "acquire" | "retire" | "transfer")
}

/// Resolve exact definitions, including local declarations of foreign symbols.
pub(super) fn resolve(tcx: TyCtxt<'_>, id: DefId) -> Option<Effect> {
    let item = tcx.opt_item_name(id)?;
    let name = item.as_str();
    if !matches!(name, "calloc" | "free" | "new") && !name.starts_with("elephc_") {
        return None;
    }
    let mut path = tcx.def_path_str(id);
    if id.is_local()
        && matches!(
            tcx.crate_name(id.krate).as_str(),
            "libc" | "elephc_crypto" | "elephc_pcntl"
        )
    {
        path = format!("{}::{path}", tcx.crate_name(id.krate));
    }
    if path == "stream_resources::types::EvalHashContext::new" {
        return Some(Effect {
            family: Some("crypto"),
            consumes: [0].into(),
            ..Default::default()
        });
    }
    let &(_, role, family) = RULES
        .iter()
        .find(|r| r.2 != "local" && r.0.split('(').next() == Some(path.as_str()))?;
    Some(Effect {
        family: Some(family),
        fresh: role == "acquire",
        consumes: if role == "retire" {
            [0].into()
        } else {
            Default::default()
        },
        borrows: if (role == "borrow" && family != "curl") || name == "elephc_crypto_clone" {
            [0].into()
        } else {
            Default::default()
        },
        ..Default::default()
    })
}
