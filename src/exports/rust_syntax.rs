//! Purpose:
//! Turns the compiler's generated Rust token streams into a validated, formatted module.
//!
//! Called from:
//! - `crate::exports::rust` after it builds the v3 or v4 module items with `quote!`.
//!
//! Key details:
//! - `syn::parse2::<syn::File>` is the AST gate: a malformed item panics at codegen time
//!   instead of writing invalid Rust beside the library.
//! - `prettyplease::unparse` gives the generated file a readable, stable shape.
//! - This module owns no ABI knowledge; it only validates and formats tokens.

use proc_macro2::TokenStream;
use quote::quote;

/// Validates a list of item token streams and formats them as one Rust module.
pub fn render_module(items: Vec<TokenStream>) -> String {
    let tokens = quote! { #(#items)* };
    let file = syn::parse2::<syn::File>(tokens)
        .expect("generated Rust module must parse as a syn::File");
    prettyplease::unparse(&file)
}
