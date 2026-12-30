//! Purpose: compare the ownership operations of bridge producers and consumers.
//! Called from: the stable checkout gate before per-file policy checks.
//! Key details: inspect parsed bodies, including closures, and reject missing or duplicate events.

use super::*;
use quote::ToTokens;
use syn::visit::{self, Visit};

/// Summarize calls in evaluation order and retain output assignments and early exits.
#[derive(Default)]
struct Summary(Vec<String>);

/// Normalize parsed syntax independently of layout and comments.
fn compact(expression: impl ToTokens) -> String {
    expression
        .to_token_stream()
        .to_string()
        .split_whitespace()
        .collect()
}

impl<'a> Visit<'a> for Summary {
    /// Include nested argument evaluations before the outer invocation.
    fn visit_expr_call(&mut self, call: &'a syn::ExprCall) {
        visit::visit_expr_call(self, call);
        self.0.push(compact(call));
    }

    /// Keep receivers to distinguish cloning from moving an unrelated field.
    fn visit_expr_method_call(&mut self, call: &'a syn::ExprMethodCall) {
        visit::visit_expr_method_call(self, call);
        // A cast of a call result does not execute the receiver a second time.
        if call.method == "cast" {
            return;
        }
        self.0.push(compact(call));
    }

    /// Record the actual borrowed buffer published to an output slot.
    fn visit_expr_assign(&mut self, assign: &'a syn::ExprAssign) {
        visit::visit_expr_assign(self, assign);
        self.0.push(compact(assign));
    }

    /// Pin the conditions guarding cleanup and the success or failure alternatives.
    fn visit_expr_if(&mut self, branch: &'a syn::ExprIf) {
        self.0.push(format!("if:{}", compact(&branch.cond)));
        visit::visit_expr_if(self, branch);
    }

    /// Keep match patterns so a swapped rollback branch cannot pass as a release.
    fn visit_arm(&mut self, arm: &'a syn::Arm) {
        self.0.push(format!("arm:{}", compact(&arm.pat)));
        visit::visit_arm(self, arm);
    }

    /// Account for null and error exits before acquisition.
    fn visit_expr_return(&mut self, ret: &'a syn::ExprReturn) {
        visit::visit_expr_return(self, ret);
        self.0.push(compact(ret));
    }
}

/// Require a unique ordered sequence, rejecting unexpected direct ownership operations.
fn check(body: &syn::Block, expected: &[&str]) -> bool {
    let mut summary = Summary::default();
    summary.visit_block(body);
    let mut events = summary.0.iter().filter(|s| {
        expected.iter().any(|e| s.starts_with(e))
            || [
                "Box::into_raw(",
                "Box::from_raw(",
                "libc::free(",
                "libc::calloc(",
                "std::mem::forget(",
                "std::mem::take(",
                "return",
                "*ptr=",
                "if:",
                "arm:",
            ]
            .iter()
            .any(|e| s.starts_with(e))
    });
    expected.iter().all(|e| {
        events.next().is_some_and(|s| {
            if e.ends_with('(') {
                s.starts_with(e)
            } else {
                s == e
            }
        })
    }) && events.next().is_none()
}

/// Check both sides of each transfer without linking a native dependency into the gate.
pub fn verify(root: &Path) -> Result<()> {
    for (file, contracts) in CONTRACTS {
        let path = root.join("crates").join(file);
        let ast = syn::parse_file(&fs::read_to_string(&path)?)?;
        for (name, expected) in *contracts {
            let mut candidates = ast.items.iter().filter_map(|item| match item {
                syn::Item::Fn(f) if f.sig.ident == *name => Some(&*f.block),
                _ => None,
            });
            if !candidates.next().is_some_and(|b| check(b, expected)) || candidates.next().is_some() {
                return Err(
                    format!("bridge ownership mismatch in {file}::{name}, expected {expected:?}").into(),
                );
            }
        }
    }
    Ok(())
}

type Contract = (&'static str, &'static [&'static str]);
const CONTRACTS: &[(&str, &[Contract])] = &[
    (
        "elephc-crypto/src/lib.rs",
        &[
            (
                "into_handle",
                &[
                    "arm:Some(state)",
                    "Box::into_raw(Box::new(Ctx{state,finalized:false}))",
                    "arm:None",
                    "std::ptr::null_mut()",
                ],
            ),
            (
                "elephc_crypto_init_spec",
                &["into_handle(spec_ctx(slice(spec_ptr,spec_len)))"],
            ),
            (
                "elephc_crypto_clone",
                &[
                    "if:ctx.is_null()",
                    "returnstd::ptr::null_mut()",
                    "ctx.state.clone_box()",
                    "Box::into_raw(Box::new(Ctx{state:ctx.state.clone_box(),finalized:ctx.finalized}))",
                ],
            ),
            (
                "elephc_crypto_free",
                &[
                    "if:ctx.is_null()",
                    "return",
                    "Box::from_raw(ctxas*mutCtx)",
                    "drop(Box::from_raw(ctxas*mutCtx))",
                ],
            ),
        ],
    ),
    (
        "elephc-pcntl/src/exec.rs",
        &[
            (
                "elephc_pcntl_exec_new",
                &[
                    "if:bytes_contain_nul(path,path_len)",
                    "returnstd::ptr::null_mut()",
                    "returnstd::ptr::null_mut()",
                    "Box::into_raw(Box::new(builder))",
                ],
            ),
            (
                "elephc_pcntl_exec_run",
                &[
                    "if:builder.is_null()",
                    "return0",
                    "Box::from_raw(builder.cast::<ExecBuilder>())",
                    "arm:Some(environment)",
                    "libc::execve(",
                    "arm:None",
                    "libc::execv(",
                ],
            ),
            ("elephc_pcntl_exec_free", &["drop_exec_builder(builder)"]),
            (
                "drop_exec_builder",
                &[
                    "if:!builder.is_null()",
                    "Box::from_raw(builder.cast::<ExecBuilder>())",
                    "drop(Box::from_raw(builder.cast::<ExecBuilder>()))",
                ],
            ),
        ],
    ),
    (
        "elephc-memoir/src/eval_buffers.rs",
        &[
            ("allocate_payload", &["libc::calloc(bytes,1)"]),
            ("free_payload", &["libc::free(payloadas*mutlibc::c_void)"]),
            (
                "allocate",
                &[
                    "allocate_payload(payload_bytes.max(1))",
                    "if:payload.is_null()",
                    "payload.is_null()",
                    "returnErr(BufferError::Unavailable)",
                    "registry.insert(payloadasusize,length)",
                    "arm:Ok(Some(handle))",
                    "arm:_",
                    "free_payload(payloadasusize)",
                ],
            ),
            (
                "release",
                &[
                    "if:handle==0",
                    "returnOk(())",
                    "registry.remove(handle)",
                    "free_payload(view.payload)",
                ],
            ),
        ],
    ),
    (
        "elephc-memoir/src/runtime_opaque_owner.rs",
        &[
            ("publish", &["Box::into_raw(owner.0)"]),
            ("reclaim", &["if:pointer.is_null()", "Box::from_raw(pointer)"]),
        ],
    ),
    (
        "elephc-curl/src/abi.rs",
        &[
            (
                "elephc_curl_easy_take_body",
                &[
                    "return0",
                    "entry.taken_body=entry.body.clone()",
                    "write_out_len(len,entry.taken_body.len())",
                    "if:!ptr.is_null()",
                    "*ptr=entry.taken_body.as_mut_ptr()",
                ],
            ),
            (
                "elephc_curl_easy_take_scratch",
                &[
                    "return0",
                    "write_out_len(len,entry.scratch.len())",
                    "if:!ptr.is_null()",
                    "*ptr=entry.scratch.as_mut_ptr()",
                ],
            ),
        ],
    ),
    (
        "elephc-magician/src/curl_ffi.rs",
        &[
            (
                "easy_str_op",
                &[
                    "if:produced==0",
                    "returnNone",
                    "if:unsafe{elephc_curl_easy_take_scratch(id,&mutptr,&mutlen)}==0",
                    "elephc_curl_easy_take_scratch(id,&mutptr,&mutlen)",
                    "returnNone",
                    "if:len==0||ptr.is_null()",
                    "returnSome(Vec::new())",
                    "elephc_memoir::runtime_bytes::copy_borrowed(ptr,len)",
                ],
            ),
            (
                "easy_take_body",
                &[
                    "if:unsafe{elephc_curl_easy_take_body(id,&mutptr,&mutlen)}==0",
                    "elephc_curl_easy_take_body(id,&mutptr,&mutlen)",
                    "returnNone",
                    "if:len==0||ptr.is_null()",
                    "returnSome(Vec::new())",
                    "elephc_memoir::runtime_bytes::copy_borrowed(ptr,len)",
                ],
            ),
        ],
    ),
];

#[test]
/// Removing, repeating, or bypassing a release must change the summary.
fn bridge_mutants() {
    let expected = &["Box::from_raw(p)", "drop(Box::from_raw(p))"];
    for (source, valid) in [
        ("{drop(Box::from_raw(p));}", true),
        ("{}", false),
        ("{if false {drop(Box::from_raw(p));}}", false),
        ("{drop(Box::from_raw(q));}", false),
        ("{return;drop(Box::from_raw(p));}", false),
        ("{drop(Box::from_raw(p));drop(Box::from_raw(p));}", false),
    ] {
        assert_eq!(check(&syn::parse_str(source).unwrap(), expected), valid);
    }
}
