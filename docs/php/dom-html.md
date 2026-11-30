---
title: "DOM HTML (Termwind subset)"
description: "A pay-for-use DOMDocument HTML fragment walker for Termwind-style tree walks, not full PHP DOM."
sidebar:
  order: 24
---

elephc injects a small **HTML-only DOM subset** when a program names `DOMDocument`,
`DOMNode`, `DOMElement`, `DOMText`, `DOMComment`, `DOMCharacterData`, `DOMProcessingInstruction`, or
`DOMNodeList` through the global prelude surface, including references inside
Composer-autoloaded application classes. References bound to user-defined
classes, including namespace and import aliases, keep their own definitions and
do not trigger conflicting prelude declarations. The surface is enough for Termwind's `HtmlRenderer::parse` to
walk a fragment such as `<div class="text-green-500">Hi</div>`: load the HTML,
take `body`, and read tag names, attributes, text, comments, and siblings.

This is **not** a second native libxml/DOM stack. Draft
[PR #654](https://github.com/illegalstudio/elephc/pull/654) (issue
[#622](https://github.com/illegalstudio/elephc/issues/622)) remains the path to
full PHP 8.5 DOM, libxml, and SimpleXML on a statically linked `elephc-dom`
bridge. This prelude uses the same class names and `LIBXML_*` integers so that
work can replace it without changing Termwind call sites.

```php
<?php
$dom = new DOMDocument();
$dom->loadHTML(
    '<div class="text-green-500">Hi</div>',
    LIBXML_NOERROR | LIBXML_COMPACT | LIBXML_HTML_NODEFDTD | LIBXML_NOBLANKS | LIBXML_NOXMLDECL
);
$body = $dom->getElementsByTagName('body')->item(0);
foreach ($body->childNodes as $node) {
    echo $node->nodeName, ' ', $node->getAttribute('class'), ' ', $node->nodeValue;
}
```

## Supported surface

| Piece | Behavior |
|---|---|
| `new DOMDocument()` | Empty document. Optional constructor args are accepted and ignored. |
| `loadHTML(string $source, int $options = 0): bool` | Forgiving HTML fragment parse. Wraps element/text content in `html`/`body`; unmatched closing tags are ignored, and a matching ancestor closes its open descendants. Text and attributes decode HTML4 named entities, `&apos;`, and numeric references. Script/style content remains raw until its matching closing tag. This is not full HTML tree-repair semantics. |
| `loadXML(string $source, int $options = 0): bool` | Parses XML through the managed libxml2 bridge, preserving namespaces and sharing mutations with imported SimpleXML views. Requires the managed `libxml2` package. |
| `DOMDocument::$documentElement` | Returns the first document element, or `null` for a rootless document. |
| `getElementsByTagName(string $name): DOMNodeList` | Document-order descendant elements. HTML names are compared literally after parsing lowercases tag names; XML-backed elements match their local name, as in legacy PHP DOM. `*` matches every element. |
| `DOMNodeList::item(int $index)` / `$length` / `count()` / `foreach` | Indexed access, `Countable` counts, and independent `IteratorAggregate` traversals, including nested walks and descendant queries during a walk. |
| `nodeName`, `nodeValue`, `textContent` | HTML tag names are lowercased; XML element `nodeName` includes its namespace prefix. Element `nodeValue` and `textContent` read concatenated descendant text, excluding comments and processing instructions. Document `nodeValue` is `null`; document `textContent` reads the document text. Document writes have no effect after value coercion. A `DOMComment` retains its own body and serializes normally. On XML-backed nodes, or HTML nodes bound by `simplexml_import_dom`, writing either text property updates the shared tree. Element `nodeValue` parses entity and character references; `textContent` writes literal text. Text, CDATA, comment and processing-instruction writes remain literal. Unbound HTML text writes do not rebuild descendant nodes. |
| `childNodes`, `previousSibling`, `nextSibling`, `parentNode`, `ownerDocument` | Unbound HTML links are wired after parsing. Nodes in the shared native tree keep object identity across accesses; parent and sibling reads follow the current links, including detached nodes. Native `childNodes` reads enumerate the current children. The document's `ownerDocument` is `null`; child nodes refer to their document. |
| `DOMElement::getAttribute(string $name): string` | HTML attribute names are lowercased on parse; duplicate names keep their first value. HTML queries are literal, so `class` matches parsed `CLASS`, but a query for `CLASS` does not. XML-backed queries resolve prefixes to namespace URIs and can read local namespace declarations. Missing attributes return `""`. |
| `DOMElement::setAttribute(string $qualifiedName, string $value): bool` | Replaces an existing attribute or adds a new one. HTML-only nodes update their stored attributes; XML-backed nodes resolve qualified names and update the tree shared with SimpleXML. Existing namespace declarations return `false` without modification. Empty names throw `ValueError`; invalid XML names throw `DOMException` with code 5. |
| `DOMDocument::createElement(string $localName, string $value = ""): DOMElement` | Creates a detached element owned by the document. A non-empty value becomes its text child. Invalid or empty names throw `DOMException` with code 5. |
| `DOMNode::appendChild(DOMNode $node): DOMNode` | Attaches the node to the end of the child list, detaching it from a previous parent. On a node bound by `simplexml_import_dom()`, text and element children are written into the shared native tree. Appending a new document root after the document was imported is not supported; append roots before importing. |
| `DOMNode::append(string\|DOMNode ...$nodes): void` | Appends each argument in order; a string becomes a `DOMText` child. Text appended to an imported SimpleXML view is visible from both the DOM serializer and the SimpleXML view. |
| `DOMNode::removeChild(DOMNode $node): DOMNode` | Removes the node from an unbound child list and clears its parent link. |
| `instanceof DOMElement` / `DOMText` / `DOMComment` / `DOMDocument` | Class hierarchy matches PHP (`DOMText`/`DOMComment` extend `DOMCharacterData` extend `DOMNode`). |
| `DOMProcessingInstruction` | Extends `DOMNode`; parsed instructions preserve target case, `target`, `data`, `nodeName`, `nodeValue`, and ordinary node links. Serialization emits `<?target data?>`. Legacy HTML consumes through `>`, retaining a preceding `?` in the data. |
| `saveXML(?DOMNode $node = null, int $options = 0): string` | Serializes a node or the whole document. Text escapes `&`, `<`, `>`, and CR; double-quoted attributes also escape `"`, LF, and TAB, but not `'`. Non-ASCII attribute code points use uppercase hexadecimal references, while text stays UTF-8. Script/style raw text serializes as safely split CDATA. Options are accepted for PHP signature compatibility and ignored: `LIBXML_NOEMPTYTAG` formatting is unavailable. HTML-backed documents have no XML declaration. A document created in memory serializes the XML declaration even when it is empty, including after its root node was unlinked. HTML output keeps this legacy formatter before and after SimpleXML import. For documents loaded with `loadXML()`, the whole-document form uses the declared encoding; passing a node, including the document itself, writes UTF-8 bytes. |

On HTML nodes, `setAttribute('xmlns', $uri)` creates a default namespace declaration
and returns `false` on subsequent writes. It serializes before ordinary attributes,
preserves UTF-8 URI bytes, and survives `simplexml_import_dom()`. An `xmlns` attribute
present in HTML source remains a literal attribute, separate from this declaration.
Legacy DOM namespace queries read declarations; SimpleXML offsets read the literal attributes.

Leading comments and processing instructions remain document-level siblings before
`html`. After an explicit `</html>`, trailing comments and instructions remain
document-level siblings after it; trailing whitespace is ignored without adding
another `html` or `body`. Comment-only and instruction-only sources do not create `html` or `body`.
Ignored closing tags do not split adjacent text nodes. An unfinished comment and
its remaining input are discarded, following the legacy libxml HTML tokenizer.

An explicit `</body>` is honored: in `<body>A</body><div>B</div>`, the `div` is
a sibling of `body`, whose child walk contains only `A`. Extra content after an
explicit `</html>` follows the legacy PHP/libxml 2.9.14 fallback: it reopens an
`html` child without adding another `body` when one already exists. If the
original document contained only a head, the reopened content receives its first
body. Immediately trailing comments
and instructions stay after the outer `html`. This is not a promise to preserve
source order for malformed whole documents; newer libxml tree-repair rules can differ.

When an explicit `html` has no `body`, its `head` and leading wrapper nodes stay
outside the implied body. Head-compatible metadata (`base`, `link`, `meta`,
`title`, `script`, and `style`) also stays outside until body content begins.
Content following that closed `html` is attached only
after the original body is built; an explicit reopened `html` is not wrapped in
another `html`. A repeated `html` start tag while the original is still open is
ignored, including its attributes. A head-only document does not gain an empty
body. Legacy void elements include `frame` and `isindex` but exclude `embed`,
`source`, `track`, and `wbr`, which can retain children
under the libxml 2.9.14 compatibility behavior used here.

Ordinary content creates an implied body that an explicit `</body>` can close.
While a body is open, an extra non-self-closing `body` and its paired structural
end tag are ignored, including redundant attributes. Its contents stay in the
existing body. An extra self-closing `<body/>` closes the current top element
immediately (which can be a descendant of the body), then consumes the next
`body`, `html`, or `head` end tag. Separate explicit bodies after a closed body
remain separate and retain their attributes. The legacy `frame`, `frameset`,
and `noframes` tags do not themselves imply a body; a later explicit body is
kept, including when nested inside `frameset` or `noframes`. This follows the
libxml 2.9.14 subset, not newer `noframes` CDATA or HTML5 tree repair.

Only an immediate `/>` self-closes a start tag. A slash beginning a malformed
attribute consumes that run through its next whitespace or closing `>`; slashes
inside unquoted attribute values remain part of the value.

### `LIBXML_*` flags Termwind uses

These constants are always available (including inside a namespace, and in
`eval()`), with php-src's integer values:

| Constant | Value | Effect here |
|---|---|---|
| `LIBXML_NOXMLDECL` | 2 | Accepted save flag; save options are ignored. HTML-backed `saveXML()` output omits an XML declaration. |
| `LIBXML_HTML_NODEFDTD` | 4 | No default doctype is added (none is added anyway). |
| `LIBXML_NOERROR` | 32 | Parse is silent and forgiving. |
| `LIBXML_NOBLANKS` | 256 | Drops trailing document-level whitespace padding and whitespace-only text that remains directly under `html` or `head` after body insertion. Whitespace moved into an implied body is retained, including between body siblings and after the last child. Whitespace inside `body`, `title`, and other elements remains. Without this flag, wrapper whitespace and trailing fragment padding are preserved; padding after an explicit `</html>` is always ignored. XML blank-node filtering is outside this HTML-only subset. |
| `LIBXML_COMPACT` | 65536 | Accepted and ignored (libxml compaction is an optimizer hint). |

## Remaining gaps versus full PHP DOM

Tracked against PHP's `ext/dom` / `ext/libxml` and against #654:

Unknown `<!...>` markup stays text, while a doctype is ignored. This follows
the legacy libxml HTML tokenizer used by PHP with libxml 2.9.14; newer libxml
versions can tokenize malformed declarations differently.

Processing instructions follow that same legacy HTML tokenizer. For example,
`<div>a<?php echo 1; ?>b</div>` has three children and element `nodeValue` `ab`;
`saveXML()` emits `<div>a<?php echo 1; ??>b</div>`. At end of input a bare
unterminated target such as `<?foo` becomes text, while an incomplete instruction
with data is discarded.

- HTML loading uses the built-in parser without libxml2 or Lexbor. `DOMDocument::loadXML()` and `simplexml_import_dom()` use the [SimpleXML/libxml2 bridge](xml.md), which requires the managed `libxml2` package. XML `load()` remains unimplemented.
- No modern `Dom\` HTML API (`Dom\HTMLDocument`, `Dom\Element`, …).
- No XPath, CSS selectors, DTD/schema validation, XInclude, C14N, or token lists.
- No general tree construction or structural mutation (`appendChild`, `removeChild`, `createElement`, etc.). Attribute writes and XML-backed `nodeValue`/`textContent` writes are supported as described above.
- No `DOMAttr` / `DOMNamedNodeMap`, `DOMCdataSection` / entity-node APIs, or notations. HTML entity decoding and script/style CDATA serialization are supported internally.
- The HTML subset exposes the five Termwind `LIBXML_*` flags; the XML bridge also provides its XML parsing flags.
- `loadHTMLFile()`, encoding detection, error collection (`libxml_use_internal_errors`), and default `<head>` insertion are unimplemented.
- Specialized Termwind renderers that need richer markup (`<table>`, `<code>`, `<pre>` via `getHtml()` / `saveXML` of mixed subtrees) are not the goal of this subset; `saveXML` covers a simple element so those paths can be added later.
- Opaque `eval()` source alone does not trigger DOM injection. Once static program references load the prelude, `eval()` can discover, construct, and query the registered DOM classes through native dispatch. This remains a limited HTML subset, not full PHP DOM.

Do not vendor Termwind itself. Compile programs that already depend on Termwind
against this subset; keep Termwind's sources in the application tree.

<!-- elephc:generated:symbols:begin -->

## Functions {#functions}

Generated from the shared symbol catalog by `scripts/docs/gen_module_sections.py`; do not edit this section by hand. Each function links to its reference page.

Classes: `Dom\XMLDocument`, `DOMAttr`, `DOMCdataSection`, `DOMCharacterData`, `DOMComment`, `DOMDocument`, `DOMDocumentFragment`, `DOMDocumentType`, `DOMElement`, `DOMEntityReference`, `DOMException`, `DOMImplementation`, `DOMNamedNodeMap`, `DOMNode`, `DOMNodeList`, `DOMProcessingInstruction`, `DOMText`.

Constants: `DOMSTRING_SIZE_ERR`, `DOM_HIERARCHY_REQUEST_ERR`, `DOM_INDEX_SIZE_ERR`, `DOM_INUSE_ATTRIBUTE_ERR`, `DOM_INVALID_ACCESS_ERR`, `DOM_INVALID_CHARACTER_ERR`, `DOM_INVALID_MODIFICATION_ERR`, `DOM_INVALID_STATE_ERR`, `DOM_NAMESPACE_ERR`, `DOM_NOT_FOUND_ERR`, `DOM_NOT_SUPPORTED_ERR`, `DOM_NO_DATA_ALLOWED_ERR`, `DOM_NO_MODIFICATION_ALLOWED_ERR`, `DOM_PHP_ERR`, `DOM_SYNTAX_ERR`, `DOM_VALIDATION_ERR`, `DOM_WRONG_DOCUMENT_ERR`, `XML_ATTRIBUTE_CDATA`, `XML_ATTRIBUTE_DECL_NODE`, `XML_ATTRIBUTE_ENTITY`, `XML_ATTRIBUTE_ENUMERATION`, `XML_ATTRIBUTE_ID`, `XML_ATTRIBUTE_IDREF`, `XML_ATTRIBUTE_IDREFS`, `XML_ATTRIBUTE_NMTOKEN`, `XML_ATTRIBUTE_NMTOKENS`, `XML_ATTRIBUTE_NODE`, `XML_ATTRIBUTE_NOTATION`, `XML_CDATA_SECTION_NODE`, `XML_COMMENT_NODE`, `XML_DOCUMENT_FRAG_NODE`, `XML_DOCUMENT_NODE`, `XML_DOCUMENT_TYPE_NODE`, `XML_DTD_NODE`, `XML_ELEMENT_DECL_NODE`, `XML_ELEMENT_NODE`, `XML_ENTITY_DECL_NODE`, `XML_ENTITY_NODE`, `XML_ENTITY_REF_NODE`, `XML_HTML_DOCUMENT_NODE`, `XML_LOCAL_NAMESPACE`, `XML_NAMESPACE_DECL_NODE`, `XML_NOTATION_NODE`, `XML_PI_NODE`, `XML_TEXT_NODE`.

<!-- elephc:generated:symbols:end -->
