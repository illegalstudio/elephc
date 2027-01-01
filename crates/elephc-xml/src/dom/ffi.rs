//! Purpose:
//! The libxml2 2.15.3 public tree API and the Elephc shim readers the legacy DOM engine calls.
//!
//! Called from:
//! - `crate::dom` and `crate::dom::abi`.
//!
//! Key details:
//! - Rust never declares or dereferences a libxml2 structure layout: struct fields are read
//!   through `elephc_libxml2_v1_sx_*` / `elephc_libxml2_v1_dom_*` shim functions
//!   (`src/native_deps/recipes/libxml2_simplexml*.c`, `libxml2_dom.c`).
//! - Node pointers are opaque `*mut c_void`.

use std::ffi::{c_char, c_int, c_void};

/// An opaque libxml2 node, document or attribute pointer.
pub(crate) type Node = *mut c_void;

extern "C" {
    // -- shim readers (struct fields) --
    #[link_name = "elephc_libxml2_v1_sx_type"]
    pub(crate) fn node_type(node: Node) -> c_int;
    #[link_name = "elephc_libxml2_v1_sx_name"]
    pub(crate) fn name(node: Node) -> *const c_char;
    #[link_name = "elephc_libxml2_v1_sx_ns"]
    pub(crate) fn ns(node: Node, prefix: c_int) -> *const c_char;
    #[link_name = "elephc_libxml2_v1_sx_child"]
    pub(crate) fn child(node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_next"]
    pub(crate) fn next(node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_prev"]
    pub(crate) fn previous(node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_parent"]
    pub(crate) fn parent(node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_attrs"]
    pub(crate) fn attrs(node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_string_free"]
    pub(crate) fn string_free(value: Node);
    #[link_name = "elephc_libxml2_v1_sx_parse"]
    pub(crate) fn parse(data: *const c_char, len: c_int, options: c_int, url: *const c_char,
        diagnostic_style: c_int, diagnostics: *mut *mut c_char) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_parse_file"]
    pub(crate) fn parse_file(filename: *const c_char, options: c_int, diagnostics: *mut *mut c_char) -> Node;
    #[link_name = "elephc_libxml2_v1_dom_save"]
    pub(crate) fn save(doc: Node, node: Node, format: c_int, no_decl: c_int, no_empty_tags: c_int,
        length: *mut c_int) -> *mut c_char;
    #[link_name = "elephc_libxml2_v1_dom_node_document"]
    pub(crate) fn node_document(node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_dom_doc_string"]
    pub(crate) fn doc_string(doc: Node, which: c_int) -> *const c_char;
    #[link_name = "elephc_libxml2_v1_dom_doc_standalone"]
    pub(crate) fn doc_standalone(doc: Node) -> c_int;
    #[link_name = "elephc_libxml2_v1_dom_ns_def"]
    pub(crate) fn ns_def(node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_dom_ns_next"]
    pub(crate) fn ns_next(ns: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_dom_ns_field"]
    pub(crate) fn ns_field(ns: Node, which: c_int) -> *const c_char;
    #[link_name = "elephc_libxml2_v1_dom_dtd_string"]
    pub(crate) fn dtd_string(dtd: Node, which: c_int) -> *const c_char;
    #[link_name = "elephc_libxml2_v1_dom_internal_subset"]
    pub(crate) fn internal_subset(dtd: Node) -> *mut c_char;
    #[link_name = "elephc_libxml2_v1_dom_parse_html"]
    pub(crate) fn parse_html(data: *const c_char, len: c_int, filename: *const c_char, options: c_int,
        diagnostics: *mut *mut c_char) -> Node;
    #[link_name = "elephc_libxml2_v1_dom_save_html"]
    pub(crate) fn save_html(doc: Node, node: Node, format: c_int, length: *mut c_int) -> *mut c_char;
    #[link_name = "elephc_libxml2_v1_dom_last"]
    pub(crate) fn last(node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_dom_link_text_last"]
    pub(crate) fn link_text_last(parent: Node, child: Node);
    #[link_name = "elephc_libxml2_v1_dom_link_text_before"]
    pub(crate) fn link_text_before(reference: Node, child: Node);

    // -- libxml2 public tree API --
    #[link_name = "xmlNewDoc"]
    pub(crate) fn new_doc(version: *const c_char) -> Node;
    #[link_name = "xmlFreeDoc"]
    pub(crate) fn free_doc(doc: Node);
    #[link_name = "xmlFreeNode"]
    pub(crate) fn free_node(node: Node);
    #[link_name = "xmlFreeProp"]
    pub(crate) fn free_prop(attribute: Node);
    #[link_name = "xmlDocGetRootElement"]
    pub(crate) fn root(doc: Node) -> Node;
    #[link_name = "xmlNewDocNode"]
    pub(crate) fn new_element(doc: Node, ns: Node, name: *const c_char, content: *const c_char) -> Node;
    #[link_name = "xmlNewDocText"]
    pub(crate) fn new_text(doc: Node, content: *const c_char) -> Node;
    #[link_name = "xmlNewDocComment"]
    pub(crate) fn new_comment(doc: Node, content: *const c_char) -> Node;
    #[link_name = "xmlNewCDataBlock"]
    pub(crate) fn new_cdata(doc: Node, content: *const c_char, length: c_int) -> Node;
    #[link_name = "xmlNewDocPI"]
    pub(crate) fn new_pi(doc: Node, target: *const c_char, content: *const c_char) -> Node;
    #[link_name = "xmlNewDocProp"]
    pub(crate) fn new_attribute(doc: Node, name: *const c_char, value: *const c_char) -> Node;
    #[link_name = "xmlNewDocFragment"]
    pub(crate) fn new_fragment(doc: Node) -> Node;
    #[link_name = "xmlNewReference"]
    pub(crate) fn new_reference(doc: Node, name: *const c_char) -> Node;
    #[link_name = "xmlAddChild"]
    pub(crate) fn add_child(parent: Node, node: Node) -> Node;
    #[link_name = "xmlAddPrevSibling"]
    pub(crate) fn add_prev_sibling(sibling: Node, node: Node) -> Node;
    #[link_name = "xmlUnlinkNode"]
    pub(crate) fn unlink(node: Node);
    #[link_name = "xmlDocCopyNode"]
    pub(crate) fn copy_node(node: Node, doc: Node, extended: c_int) -> Node;
    #[link_name = "xmlGetID"]
    pub(crate) fn get_id(doc: Node, id: *const c_char) -> Node;
    #[link_name = "xmlNodeGetContent"]
    pub(crate) fn content(node: Node) -> *mut c_char;
    #[link_name = "xmlNodeSetContent"]
    pub(crate) fn set_content(node: Node, content: *const c_char) -> c_int;
    #[link_name = "xmlNodeSetContentLen"]
    pub(crate) fn set_content_len(node: Node, content: *const c_char, len: c_int) -> c_int;
    #[link_name = "xmlNewDocTextLen"]
    pub(crate) fn new_text_len(doc: Node, content: *const c_char, len: c_int) -> Node;
    #[link_name = "xmlHasProp"]
    pub(crate) fn has_prop(node: Node, name: *const c_char) -> Node;
    #[link_name = "xmlSetTreeDoc"]
    pub(crate) fn set_tree_doc(tree: Node, doc: Node) -> c_int;
    #[link_name = "xmlNewNs"]
    pub(crate) fn new_ns(node: Node, href: *const c_char, prefix: *const c_char) -> Node;
    #[link_name = "xmlSetNs"]
    pub(crate) fn set_ns(node: Node, ns: Node);
    #[link_name = "elephc_libxml2_v1_sx_xpath_context"]
    pub(crate) fn xpath_context(doc: Node, node: Node) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_xpath_context_free"]
    pub(crate) fn xpath_context_free(ctx: Node);
    #[link_name = "elephc_libxml2_v1_sx_xpath_register"]
    pub(crate) fn xpath_register(ctx: Node, prefix: *const c_char, uri: *const c_char) -> c_int;
    #[link_name = "elephc_libxml2_v1_sx_xpath_eval"]
    pub(crate) fn xpath_eval(ctx: Node, expression: *const c_char, diagnostics: *mut *mut c_char) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_xpath_type"]
    pub(crate) fn xpath_type(result: Node) -> c_int;
    #[link_name = "elephc_libxml2_v1_sx_xpath_count"]
    pub(crate) fn xpath_count(result: Node) -> c_int;
    #[link_name = "elephc_libxml2_v1_sx_xpath_node"]
    pub(crate) fn xpath_node(result: Node, index: c_int) -> Node;
    #[link_name = "elephc_libxml2_v1_sx_xpath_free"]
    pub(crate) fn xpath_free(result: Node);
    #[link_name = "xmlXPathCastToString"]
    pub(crate) fn xpath_cast_string(result: Node) -> *mut c_char;
    #[link_name = "xmlXPathCmpNodes"]
    pub(crate) fn xpath_cmp_nodes(a: Node, b: Node) -> c_int;
    #[link_name = "xmlNewValidCtxt"]
    pub(crate) fn new_valid_ctxt() -> Node;
    #[link_name = "xmlValidateDocument"]
    pub(crate) fn validate_document(ctxt: Node, doc: Node) -> c_int;
    #[link_name = "xmlFreeValidCtxt"]
    pub(crate) fn free_valid_ctxt(ctxt: Node);
    #[link_name = "xmlSetNsProp"]
    pub(crate) fn set_ns_prop(node: Node, ns: Node, name: *const c_char, value: *const c_char) -> Node;
    #[link_name = "xmlC14NDocDumpMemory"]
    pub(crate) fn c14n_dump_memory(doc: Node, nodes: *mut Node, exclusive: c_int, with_comments: c_int, out: *mut *mut c_char) -> c_int;
    #[link_name = "xmlHasNsProp"]
    pub(crate) fn has_ns_prop(node: Node, name: *const c_char, href: *const c_char) -> Node;
    #[link_name = "xmlSearchNs"]
    pub(crate) fn search_ns(doc: Node, node: Node, prefix: *const c_char) -> Node;
    #[link_name = "xmlAddID"]
    pub(crate) fn add_id(doc: Node, attr: Node, value: *const c_char) -> Node;
    #[link_name = "xmlDelID"]
    pub(crate) fn del_id(doc: Node, attr: Node) -> c_int;
    #[link_name = "xmlGetIntSubset"]
    pub(crate) fn internal_dtd(doc: Node) -> Node;
    #[link_name = "xmlNodeSetBase"]
    pub(crate) fn set_base(node: Node, uri: *const c_char);
    #[link_name = "xmlNodeGetBase"]
    pub(crate) fn base(doc: Node, node: Node) -> *mut c_char;
    #[link_name = "xmlSetProp"]
    pub(crate) fn set_prop(node: Node, name: *const c_char, value: *const c_char) -> Node;
    #[link_name = "xmlSchemaNewParserCtxt"]
    pub(crate) fn schema_new_parser_ctxt(path: *const c_char) -> Node;
    #[link_name = "xmlSchemaNewMemParserCtxt"]
    pub(crate) fn schema_new_mem_parser_ctxt(data: *const c_char, length: c_int) -> Node;
    #[link_name = "xmlSchemaParse"]
    pub(crate) fn schema_parse(ctxt: Node) -> Node;
    #[link_name = "xmlSchemaNewValidCtxt"]
    pub(crate) fn schema_new_valid_ctxt(schema: Node) -> Node;
    #[link_name = "xmlSchemaValidateDoc"]
    pub(crate) fn schema_validate_doc(valid_ctxt: Node, doc: Node) -> c_int;
    #[link_name = "xmlSchemaFree"]
    pub(crate) fn schema_free(schema: Node);
    #[link_name = "xmlSchemaFreeParserCtxt"]
    pub(crate) fn schema_free_parser_ctxt(ctxt: Node);
    #[link_name = "xmlSchemaFreeValidCtxt"]
    pub(crate) fn schema_free_valid_ctxt(ctxt: Node);
    #[link_name = "xmlRelaxNGNewParserCtxt"]
    pub(crate) fn relaxng_new_parser_ctxt(path: *const c_char) -> Node;
    #[link_name = "xmlRelaxNGNewMemParserCtxt"]
    pub(crate) fn relaxng_new_mem_parser_ctxt(data: *const c_char, length: c_int) -> Node;
    #[link_name = "xmlRelaxNGParse"]
    pub(crate) fn relaxng_parse(ctxt: Node) -> Node;
    #[link_name = "xmlRelaxNGNewValidCtxt"]
    pub(crate) fn relaxng_new_valid_ctxt(schema: Node) -> Node;
    #[link_name = "xmlRelaxNGValidateDoc"]
    pub(crate) fn relaxng_validate_doc(valid_ctxt: Node, doc: Node) -> c_int;
    #[link_name = "xmlRelaxNGFree"]
    pub(crate) fn relaxng_free(schema: Node);
    #[link_name = "xmlRelaxNGFreeParserCtxt"]
    pub(crate) fn relaxng_free_parser_ctxt(ctxt: Node);
    #[link_name = "xmlRelaxNGFreeValidCtxt"]
    pub(crate) fn relaxng_free_valid_ctxt(ctxt: Node);
    #[link_name = "xmlSaveFile"]
    pub(crate) fn save_file(filename: *const c_char, doc: Node) -> c_int;
    #[link_name = "htmlDocDumpFile"]
    pub(crate) fn save_html_file(filename: *const c_char, doc: Node) -> c_int;
    #[link_name = "xmlGetLineNo"]
    pub(crate) fn line_no(node: Node) -> std::ffi::c_long;
    #[link_name = "xmlXIncludeProcessFlags"]
    pub(crate) fn xinclude_process_flags(doc: Node, flags: c_int) -> c_int;
}
