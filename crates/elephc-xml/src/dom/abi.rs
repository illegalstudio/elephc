//! Purpose:
//! The panic-free `elephc_xml_dom_*` C ABI over the legacy DOM engine, declared by the
//! compiler's DOM prelude as part of the `extern "elephc_xml"` block.
//!
//! Called from:
//! - Compiled PHP programs (and `eval()` through the same compiled declarations).
//!
//! Key details:
//! - Handles are positive `i64`; 0 means PHP null/false. Tree operations return the
//!   resulting node's handle, or `-code` for a DOMException code, or `-100` for php-src's
//!   "Document Fragment is empty" warning.
//! - Nullable strings return NULL for PHP null; returned strings stay valid until the next
//!   string-returning call on this thread.
//! - Parse diagnostics go through the SimpleXML warning channel (`elephc_xml_sx_diagnostics`)
//!   and the libxml error state, exactly as SimpleXML's DOM loader reports them.

use super::*;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! { static OUTPUT: RefCell<Option<CString>> = const { RefCell::new(None) }; }

/// The code `insert`/`remove_child` report for php-src's empty-fragment warning.
const EMPTY_FRAGMENT: i64 = -100;

/// Runs an ABI operation without allowing a Rust panic to unwind into generated code.
fn guard<T: Default>(body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or_default()
}

/// Stashes a string (or PHP null) until the next string-returning call on this thread.
fn output(value: Option<Vec<u8>>) -> *const c_char {
    OUTPUT.with(|cell| {
        let mut cell = cell.borrow_mut();
        *cell = value.map(cstring);
        cell.as_ref().map_or(std::ptr::null(), |value| value.as_ptr())
    })
}

/// Copies a borrowed C string argument.
unsafe fn arg(raw: *const c_char) -> Vec<u8> {
    optional_bytes(raw).unwrap_or_default()
}

/// Encodes a tree-operation result for the prelude.
fn tree_result(owner: &Entry, result: Result<Node, i64>) -> i64 {
    match result {
        Ok(node) => handle_for(&owner.doc, node),
        Err(-1) => 0,
        Err(0) => EMPTY_FRAGMENT,
        Err(code) => -code,
    }
}

/// `new DOMDocument($version, $encoding)`.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_document_new(version: *const c_char, encoding: *const c_char) -> i64 {
    guard(|| new_document(&arg(version), &arg(encoding)))
}

/// The holder document of a node constructed without one (`new DOMElement('x')`).
#[no_mangle]
pub extern "C" fn elephc_xml_dom_orphan_document() -> i64 {
    guard(new_orphan_holder)
}

/// `DOMDocument::loadXML()`: 1 when the document was replaced, 0 on failure.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_load(handle: i64, data: *const c_char, length: i64, options: i64) -> i64 {
    guard(|| {
        if data.is_null() || length < 0 {
            return 0;
        }
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), length as usize);
        i64::from(load_xml(handle, bytes, options))
    })
}

/// `DOMDocument::load()`: 1 when the document was replaced, 0 on failure.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_load_file(handle: i64, filename: *const c_char, options: i64) -> i64 {
    guard(|| i64::from(load_file(handle, &arg(filename), options)))
}

/// `DOMDocument::saveXML()`: the document (`node` 0) or one node; NULL when saving failed.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_save(document: i64, node: i64, format: i64, no_decl: i64, no_empty_tags: i64) -> *const c_char {
    guard(|| {
        let Some(document) = entry(document) else { return output(None) };
        let node = if node == 0 { None } else { entry(node) };
        output(save_xml(&document, node.as_ref(), format != 0, no_decl != 0, no_empty_tags != 0))
    })
}

/// `DOMDocument::loadHTML()` (empty `filename`) / `loadHTMLFile()`: 1 when the document was
/// replaced, 0 on failure.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_load_html(handle: i64, data: *const c_char, length: i64,
        filename: *const c_char, options: i64) -> i64 {
    guard(|| {
        if length < 0 {
            return 0;
        }
        let bytes = if data.is_null() { &[][..] } else { std::slice::from_raw_parts(data.cast::<u8>(), length as usize) };
        let filename = arg(filename);
        let filename = if filename.is_empty() { None } else { Some(filename) };
        i64::from(load_html(handle, bytes, filename.as_deref(), options))
    })
}

/// `DOMDocument::saveHTML()`: the document (`node` 0) or one node; NULL when php returns false.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_save_html(document: i64, node: i64, format: i64) -> *const c_char {
    guard(|| {
        let Some(document) = entry(document) else { return output(None) };
        let node = if node == 0 { None } else { entry(node) };
        output(save_html(&document, node.as_ref(), format != 0))
    })
}

/// Sets the declared encoding of the document behind `document` (modern `Dom\XMLDocument`
/// factories serialize as UTF-8).
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_set_encoding(document: i64, encoding: *const c_char) {
    guard(|| {
        if let Some(entry) = entry(document) {
            let encoding = cstring(arg(encoding));
            crate::simplexml::set_document_encoding(document_raw(&entry), encoding.as_ptr());
        }
    })
}

/// The node's `nodeType`, or 0 for an unknown handle. libxml2's DTD node reports php's
/// `XML_DOCUMENT_TYPE_NODE` (php-src `dom_node_node_type_read`).
#[no_mangle]
pub extern "C" fn elephc_xml_dom_type(handle: i64) -> i64 {
    guard(|| {
        entry(handle).map_or(0, |entry| match node_type(entry.node) {
            kind::DTD => i64::from(kind::DOCUMENT_TYPE),
            other => i64::from(other),
        })
    })
}

/// `DOMDocument::$xmlStandalone`: 1 when the declaration says `standalone="yes"`.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_standalone(handle: i64) -> i64 {
    guard(|| entry(handle).map_or(0, |entry| i64::from(unsafe { ffi::doc_standalone(document_raw(&entry)) } > 0)))
}

/// A related node: 0 parent, 1 first child, 2 last child, 3 previous sibling, 4 next sibling,
/// 5 owner document, 6 document element. 0 when there is none.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_node(handle: i64, relation: i64) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        let related = unsafe {
            match relation {
                0 => ffi::parent(entry.node),
                1 => if children_valid(entry.node) || node_type(entry.node) == kind::ATTRIBUTE { ffi::child(entry.node) } else { std::ptr::null_mut() },
                2 => if children_valid(entry.node) || node_type(entry.node) == kind::ATTRIBUTE { ffi::last(entry.node) } else { std::ptr::null_mut() },
                3 => if node_type(entry.node) == kind::ATTRIBUTE { std::ptr::null_mut() } else { ffi::previous(entry.node) },
                4 => if node_type(entry.node) == kind::ATTRIBUTE { std::ptr::null_mut() } else { ffi::next(entry.node) },
                5 => match node_type(entry.node) {
                    kind::DOCUMENT | kind::HTML_DOCUMENT => std::ptr::null_mut(),
                    // A node built without a document has none in php-src.
                    _ if entry.doc.is_orphan() => std::ptr::null_mut(),
                    _ => owner_document(entry.node),
                },
                6 => ffi::root(document_raw(&entry)),
                7 => match node_type(entry.node) {
                    kind::DOCUMENT | kind::HTML_DOCUMENT => ffi::internal_dtd(entry.node),
                    _ => std::ptr::null_mut(),
                },
                _ => std::ptr::null_mut(),
            }
        };
        handle_for(&entry.doc, related)
    })
}

/// A string property: 0 nodeName, 1 nodeValue, 2 textContent, 3 localName, 4 prefix,
/// 5 namespaceURI, 6 xmlVersion, 7 xmlEncoding, 8 documentURI. NULL is PHP null.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_string(handle: i64, field: i64) -> *const c_char {
    guard(|| {
        let Some(entry) = entry(handle) else { return output(None) };
        let node = entry.node;
        let value = unsafe {
            match field {
                0 => Some(node_name(node)),
                1 => node_value(node),
                2 => text_content(node),
                3 => match node_type(node) {
                    kind::ELEMENT | kind::ATTRIBUTE => optional_bytes(ffi::name(node)),
                    kind::NAMESPACE_DECL => node_name(node).strip_prefix(b"xmlns:").map(<[u8]>::to_vec).or(Some(b"xmlns".to_vec())),
                    _ => None,
                },
                4 => match node_type(node) {
                    kind::ELEMENT | kind::ATTRIBUTE | kind::NAMESPACE_DECL => {
                        Some(optional_bytes(ffi::ns(node, 1)).unwrap_or_default())
                    }
                    _ => None,
                },
                5 => match node_type(node) {
                    kind::ELEMENT | kind::ATTRIBUTE | kind::NAMESPACE_DECL => optional_bytes(ffi::ns(node, 0)),
                    _ => None,
                },
                6 => optional_bytes(ffi::doc_string(document_raw(&entry), 0)),
                7 => optional_bytes(ffi::doc_string(document_raw(&entry), 1)),
                8 => optional_bytes(ffi::doc_string(document_raw(&entry), 2)),
                // php-src `dom_node_base_uri_read`: `xmlNodeGetBase()`, null when there is none.
                9 => owned_bytes(ffi::base(ffi::node_document(node), node)),
                10 | 11 if node_type(node) == kind::DTD => optional_bytes(ffi::dtd_string(node, (field - 10) as i32)),
                12 if node_type(node) == kind::DTD => owned_bytes(ffi::internal_subset(node)),
                _ => None,
            }
        };
        output(value)
    })
}

/// Writes `nodeValue` (`literal` 0) or `textContent` (`literal` 1).
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_set_text(handle: i64, value: *const c_char, literal: i64) {
    guard(|| {
        if let Some(entry) = entry(handle) {
            set_text(&entry, &arg(value), literal != 0);
        }
    })
}

/// The `index`-th child, or 0.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_child(handle: i64, index: i64) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        if index < 0 {
            return 0;
        }
        handle_for(&entry.doc, child_at(entry.node, index as usize))
    })
}

/// The number of children (`childNodes->length`).
#[no_mangle]
pub extern "C" fn elephc_xml_dom_child_count(handle: i64) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        let mut count = 0;
        while !child_at(entry.node, count).is_null() {
            count += 1;
        }
        count as i64
    })
}

/// `getAttribute()`: the value, or NULL when the attribute does not exist.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_attribute(handle: i64, name: *const c_char) -> *const c_char {
    guard(|| match entry(handle) {
        Some(entry) if node_type(entry.node) == kind::ELEMENT => output(get_attribute(entry.node, &arg(name))),
        _ => output(None),
    })
}

/// `getAttributeNode()`: the attribute node, or 0.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_attribute_node(handle: i64, name: *const c_char) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        if node_type(entry.node) != kind::ELEMENT {
            return 0;
        }
        match attribute_or_nsdecl(entry.node, &arg(name)) {
            AttributeLookup::Attribute(attribute) => handle_for(&entry.doc, attribute),
            // php returns a DOMNameSpaceNode for a declaration (bead elephc-8q7.18).
            _ => 0,
        }
    })
}

/// `setAttribute()`: the attribute node's handle, `SET_ATTRIBUTE_TRUE` / `_FALSE` for a
/// namespace declaration, or `-5` (INVALID_CHARACTER_ERR) for an invalid name.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_set_attribute(handle: i64, name: *const c_char, value: *const c_char) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        if node_type(entry.node) != kind::ELEMENT {
            return 0;
        }
        let name = arg(name);
        if !valid_name(&name) {
            return -error::INVALID_CHARACTER;
        }
        match set_attribute(&entry, &name, &arg(value)) {
            SetAttribute::Attribute(attribute) => handle_for(&entry.doc, attribute),
            SetAttribute::Declared(true) => SET_ATTRIBUTE_TRUE,
            SetAttribute::Declared(false) => SET_ATTRIBUTE_FALSE,
        }
    })
}

/// `elephc_xml_dom_set_attribute` results for a namespace declaration (php returns a bool).
const SET_ATTRIBUTE_TRUE: i64 = -200;
const SET_ATTRIBUTE_FALSE: i64 = -201;

/// `removeAttribute()`: 1 when an attribute was removed.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_remove_attribute(handle: i64, name: *const c_char) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        i64::from(node_type(entry.node) == kind::ELEMENT && remove_attribute(&entry, &arg(name)))
    })
}

/// The `index`-th attribute node, or 0.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_attribute_at(handle: i64, index: i64) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        if index < 0 || node_type(entry.node) != kind::ELEMENT {
            return 0;
        }
        handle_for(&entry.doc, attribute_at(entry.node, index as usize))
    })
}

/// `DOMDocument::create*()`: a detached node of `node_kind` (a libxml2 node type).
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_create(document: i64, node_kind: i64, name: *const c_char, value: *const c_char) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return 0 };
        let Ok(node_kind) = i32::try_from(node_kind) else { return 0 };
        let name = arg(name);
        if matches!(node_kind, kind::ELEMENT | kind::ATTRIBUTE | kind::PI) && !valid_name(&name) {
            return -error::INVALID_CHARACTER;
        }
        match create(&document, node_kind, &name, &arg(value)) {
            Some(node) => handle_for(&document.doc, node),
            None => 0,
        }
    })
}

/// `DOMDocument::createElementNS()` / `createAttributeNS()`: like [`elephc_xml_dom_create`],
/// with a namespace declaration for `ns_uri` under the qualified name's prefix.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_create_ns(document: i64, node_kind: i64, ns_uri: *const c_char, qname: *const c_char, value: *const c_char) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return 0 };
        let Ok(node_kind) = i32::try_from(node_kind) else { return 0 };
        let qname = arg(qname);
        if matches!(node_kind, kind::ELEMENT | kind::ATTRIBUTE) && !valid_name(&qname) {
            return -error::INVALID_CHARACTER;
        }
        match create_ns(&document, node_kind, &arg(ns_uri), &qname, &arg(value)) {
            Some(node) => handle_for(&document.doc, node),
            None => 0,
        }
    })
}

/// `appendChild()` (`reference` 0) / `insertBefore()`.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_insert(parent: i64, child: i64, reference: i64) -> i64 {
    guard(|| {
        let (Some(parent), Some(child)) = (entry(parent), entry(child)) else { return 0 };
        let reference = if reference == 0 { None } else { entry(reference) };
        let result = insert(&parent, &child, reference.as_ref());
        tree_result(&parent, result)
    })
}

/// `removeChild()`.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_remove_child(parent: i64, child: i64) -> i64 {
    guard(|| {
        let (Some(parent), Some(child)) = (entry(parent), entry(child)) else { return 0 };
        let result = remove_child(&parent, &child);
        tree_result(&parent, result)
    })
}

/// `cloneNode()`.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_clone(handle: i64, deep: i64) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        clone_node(&entry, deep != 0).map_or(0, |copy| handle_for(&entry.doc, copy))
    })
}

/// `DOMDocument::importNode()`: a copy of `node` owned by `document`.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_import(document: i64, node: i64, deep: i64) -> i64 {
    guard(|| {
        let (Some(document), Some(node)) = (entry(document), entry(node)) else { return 0 };
        import_node(&document, &node, deep != 0).map_or(0, |copy| handle_for(&document.doc, copy))
    })
}

/// `DOMDocument::getElementById()`: the element whose ID-typed attribute equals `id`, or 0.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_element_by_id(document: i64, id: *const c_char) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return 0 };
        element_by_id(&document, &arg(id)).map_or(0, |node| handle_for(&document.doc, node))
    })
}

/// `DOMXPath` context over `node` in `document`; the handle registers the raw context object.
#[no_mangle]
pub extern "C" fn elephc_xml_xpath_context(document: i64, node: i64) -> i64 {
    guard(|| {
        let (Some(document), Some(node)) = (entry(document), entry(node)) else { return 0 };
        xpath_new_context(&document, &node).map_or(0, |ctx| handle_for(&document.doc, ctx))
    })
}

/// `DOMXPath::registerNamespace()`.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_xpath_register_ns(ctx: i64, prefix: *const c_char, uri: *const c_char) -> i64 {
    guard(|| {
        let Some(ctx) = entry(ctx) else { return 0 };
        if xpath_register_ns(ctx.node, &arg(prefix), &arg(uri)) { 1 } else { 0 }
    })
}

/// `DOMXPath::query()/evaluate()`: the result handle, or -1 for an invalid expression.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_xpath_eval(ctx: i64, expression: *const c_char) -> i64 {
    guard(|| {
        let Some(ctx) = entry(ctx) else { return 0 };
        let doc = ctx.doc.clone();
        let Some(result) = xpath_eval(ctx.node, &arg(expression)) else { return -1 };
        handle_for(&doc, result)
    })
}

/// XPath result kind: 1 node-set, 2 boolean, 3 number, 4 string; 0 for an unknown handle.
#[no_mangle]
pub extern "C" fn elephc_xml_xpath_type(result: i64) -> i64 {
    guard(|| entry(result).map_or(0, |result| xpath_result_type(result.node) as i64))
}

/// Node-set size of an XPath result.
#[no_mangle]
pub extern "C" fn elephc_xml_xpath_count(result: i64) -> i64 {
    guard(|| entry(result).map_or(0, |result| xpath_result_count(result.node) as i64))
}

/// The `index`-th node of an XPath node-set result, as a document handle.
#[no_mangle]
pub extern "C" fn elephc_xml_xpath_node(result: i64, index: i64, document: i64) -> i64 {
    guard(|| {
        let (Some(result), Some(document)) = (entry(result), entry(document)) else { return 0 };
        let Ok(index) = i32::try_from(index) else { return 0 };
        handle_for(&document.doc, xpath_result_node(result.node, index))
    })
}

/// Scalar XPath result as a string (`evaluate()` on boolean/number/string).
#[no_mangle]
pub extern "C" fn elephc_xml_xpath_string(result: i64) -> *const c_char {
    guard(|| {
        let Some(result) = entry(result) else { return std::ptr::null() };
        match xpath_result_string(result.node) {
            Some(value) => match CString::new(value) {
                Ok(value) => OUTPUT.with(|output| {
                    *output.borrow_mut() = Some(value);
                    output.borrow().as_ref().unwrap().as_ptr()
                }),
                Err(_) => std::ptr::null(),
            },
            None => std::ptr::null(),
        }
    })
}

/// An XPath node-set result as a comma-joined list of document handles (empty string for
/// non-node-set results), so the prelude can build a `DOMNodeList` without a PHP loop.
#[no_mangle]
pub extern "C" fn elephc_xml_xpath_nodes(result: i64, document: i64) -> *const c_char {
    guard(|| {
        let (Some(result), Some(document)) = (entry(result), entry(document)) else { return std::ptr::null() };
        if xpath_result_type(result.node) != 1 {
            return std::ptr::null();
        }
        let count = xpath_result_count(result.node);
        let mut handles = Vec::new();
        for index in 0..count {
            let handle = handle_for(&document.doc, xpath_result_node(result.node, index));
            if handle > 0 {
                handles.push(handle.to_string());
            }
        }
        match CString::new(handles.join(",")) {
            Ok(value) => OUTPUT.with(|output| {
                *output.borrow_mut() = Some(value);
                output.borrow().as_ref().unwrap().as_ptr()
            }),
            Err(_) => std::ptr::null(),
        }
    })
}

/// Frees an XPath context (`is_context` 1) or result (0) handle.
#[no_mangle]
pub extern "C" fn elephc_xml_xpath_free(handle: i64, is_context: i64) {
    guard(|| {
        if let Some(entry) = entry(handle) {
            if is_context != 0 {
                xpath_context_free(entry.node);
            } else {
                xpath_free(entry.node);
            }
        }
    })
}

/// `DOMNode::C14N()`: the canonical XML of the node's subtree, null on failure.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_c14n(handle: i64, exclusive: i64, with_comments: i64) -> *const c_char {
    guard(|| {
        let Some(node) = entry(handle) else { return std::ptr::null() };
        match c14n(&node, exclusive != 0, with_comments != 0) {
            Some(value) => match CString::new(value) {
                Ok(value) => OUTPUT.with(|output| {
                    *output.borrow_mut() = Some(value);
                    output.borrow().as_ref().unwrap().as_ptr()
                }),
                Err(_) => std::ptr::null(),
            },
            None => std::ptr::null(),
        }
    })
}

/// `DOMDocument::schemaValidate()/schemaValidateSource()`: 1 when valid, 0 otherwise.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_schema_validate(document: i64, source: *const c_char, from_file: i64) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return 0 };
        if schema_validate(&document, &arg(source), from_file != 0) { 1 } else { 0 }
    })
}

/// `DOMDocument::relaxNGValidate()/relaxNGValidateSource()`: 1 when valid, 0 otherwise.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_relaxng_validate(document: i64, source: *const c_char, from_file: i64) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return 0 };
        if relaxng_validate(&document, &arg(source), from_file != 0) { 1 } else { 0 }
    })
}

/// `getElementsByTagNameNS()`: the matching elements as a comma-joined handle list.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_tag_handles_ns(handle: i64, ns: *const c_char, name: *const c_char) -> *const c_char {
    guard(|| {
        let Some(entry) = entry(handle) else { return std::ptr::null() };
        let doc = entry.doc.clone();
        let found = elements_by_tag_name_ns(entry.node, &arg(ns), &arg(name));
        let handles: Vec<String> = found.iter().filter_map(|node| {
            let handle = handle_for(&doc, *node);
            (handle > 0).then(|| handle.to_string())
        }).collect();
        match CString::new(handles.join(",")) {
            Ok(value) => OUTPUT.with(|output| {
                *output.borrow_mut() = Some(value);
                output.borrow().as_ref().unwrap().as_ptr()
            }),
            Err(_) => std::ptr::null(),
        }
    })
}

/// `DOMDocument::xinclude()`: processes XIncludes, returning the number of substitutions
/// (negative on failure).
#[no_mangle]
pub extern "C" fn elephc_xml_dom_xinclude(document: i64, options: i64) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return 0 };
        let Ok(flags) = i32::try_from(options) else { return 0 };
        unsafe { ffi::xinclude_process_flags(document.doc.raw, flags) as i64 }
    })
}

/// `DOMDocument::save()`: bytes written, or -1 on failure.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_save_file(document: i64, filename: *const c_char) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return -1 };
        let Ok(filename_c) = CString::new(arg(filename)) else { return -1 };
        unsafe { ffi::save_file(filename_c.as_ptr(), document.doc.raw) as i64 }
    })
}

/// `DOMDocument::saveHTMLFile()`: bytes written, or -1 on failure.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_save_html_file(document: i64, filename: *const c_char) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return -1 };
        let Ok(filename_c) = CString::new(arg(filename)) else { return -1 };
        unsafe { ffi::save_html_file(filename_c.as_ptr(), document.doc.raw) as i64 }
    })
}

/// `DOMNode::getLineNo()`: the node's 1-based line, 0 when unknown.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_line_no(handle: i64) -> i64 {
    guard(|| entry(handle).map_or(0, |node| unsafe { ffi::line_no(node.node) } as i64))
}

/// `DOMElement::setIdAttribute()`: 1 when the attribute became/was removed as ID, else 0.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_set_id_attribute(handle: i64, name: *const c_char, is_id: i64) -> i64 {
    guard(|| {
        let Some(node) = entry(handle) else { return 0 };
        if set_id_attribute(&node, &arg(name), is_id != 0) { 1 } else { 0 }
    })
}

/// `DOMNode::getRootNode()`: the topmost ancestor handle.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_root_node(handle: i64) -> i64 {
    guard(|| {
        let Some(node) = entry(handle) else { return 0 };
        handle_for(&node.doc, root_node(&node))
    })
}

/// `DOMDocument::adoptNode()`: moves the node into the document; its handle, or 0.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_adopt(document: i64, node: i64) -> i64 {
    guard(|| {
        let (Some(document), Some(node)) = (entry(document), entry(node)) else { return 0 };
        adopt_node(&document, &node).map_or(0, |node| handle_for(&document.doc, node))
    })
}

/// `DOMNode::lookupNamespaceURI()`: the URI bound to `prefix`, as a string.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_lookup_ns(handle: i64, prefix: *const c_char) -> *const c_char {
    guard(|| {
        let Some(node) = entry(handle) else { return std::ptr::null() };
        match lookup_namespace_uri(&node, &arg(prefix)) {
            Some(value) => match CString::new(value) {
                Ok(value) => OUTPUT.with(|output| {
                    *output.borrow_mut() = Some(value);
                    output.borrow().as_ref().unwrap().as_ptr()
                }),
                Err(_) => std::ptr::null(),
            },
            None => std::ptr::null(),
        }
    })
}

/// `getElementsByTagName()->length`.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_tag_count(handle: i64, name: *const c_char) -> i64 {
    guard(|| entry(handle).map_or(0, |entry| elements_by_tag_name(entry.node, &arg(name)).len() as i64))
}

/// `getElementsByTagName()->item($index)`, or 0.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_tag_item(handle: i64, name: *const c_char, index: i64) -> i64 {
    guard(|| {
        let Some(entry) = entry(handle) else { return 0 };
        if index < 0 {
            return 0;
        }
        let found = elements_by_tag_name(entry.node, &arg(name));
        found.get(index as usize).map_or(0, |node| handle_for(&entry.doc, *node))
    })
}

/// `DOMNode::compareDocumentPosition()`: the document-order bitmask.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_compare_position(a: i64, b: i64) -> i64 {
    guard(|| {
        let (Some(a), Some(b)) = (entry(a), entry(b)) else { return 0 };
        compare_position(&a, &b) as i64
    })
}

/// `DOMDocument::validate()`: 1 when the DTD validates, 0 otherwise.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_validate_dtd(document: i64) -> i64 {
    guard(|| {
        let Some(document) = entry(document) else { return 0 };
        if validate_dtd(&document) { 1 } else { 0 }
    })
}

/// `DOMElement::insertAdjacentElement()`: the inserted node's handle or a negative code.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_insert_adjacent(element: i64, position: i64, child: i64) -> i64 {
    guard(|| {
        let (Some(element), Some(child)) = (entry(element), entry(child)) else { return 0 };
        tree_result(&element, insert_adjacent(&element, position as i32, &child))
    })
}

/// `DOMElement::setAttributeNS()`: 1 on success, or a negative DOMException code.
#[no_mangle]
pub unsafe extern "C" fn elephc_xml_dom_set_attribute_ns(element: i64, ns: *const c_char, qname: *const c_char, value: *const c_char) -> i64 {
    guard(|| {
        let Some(element) = entry(element) else { return 0 };
        match set_attribute_ns(&element, &arg(ns), &arg(qname), &arg(value)) {
            Ok(()) => 1,
            Err(code) => -code,
        }
    })
}

/// `Dom\Document::$title`: the HTML title text, or NULL.
#[no_mangle]
pub extern "C" fn elephc_xml_dom_title(document: i64) -> *const c_char {
    guard(|| {
        let Some(document) = entry(document) else { return std::ptr::null() };
        output(document_title(&document))
    })
}
