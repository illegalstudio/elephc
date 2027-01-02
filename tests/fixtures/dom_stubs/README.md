# Minimal `Dom\` stub set for flow-php/flow

Reference fixture for bead `elephc-b7o0.4` — the PSR-4 autoload fallthrough in
partially-builtin namespaces.

## What flow references

flow-php/flow `src/core/etl/src` (16 files) references these `Dom\` classes:

| Class | Files | Usage |
|---|---|---|
| `Dom\HTMLDocument` | HtmlDocumentPhysical, HtmlElementPhysical, HTMLDefinition, HTMLQuerySelector, HTMLQuerySelectorAll | **static call** `HTMLDocument::createFromString(...)`, `::class`, `use` import, PHPDoc |
| `Dom\HTMLElement` | HtmlElementPhysical, HTMLElementDefinition, DOMElementNamespaceValue, DOMElementNextSibling, DOMElementPreviousSibling, DOMElementValue, DOMElementParent, DOMElementAttributeValue, HTMLQuerySelector, HTMLQuerySelectorAll | **type hint** (constructors), `::class`, `use` import, PHPDoc |
| `Dom\HTMlElement` (typo) | DOMElementAttributesCount | **type hint** (constructor union `ScalarFunction\|DOMNode\|HTMlElement`) |
| `Dom\Element` | XmlElementPhysical, ElementPosition, XMLElementDefinition, DOMElementNamespaceValue, HTMLQuerySelectorAll | `use` import, PHPDoc, `instanceof` |
| `Dom\CharacterData` | DOMElementNextSibling, DOMElementPreviousSibling, DOMElementValue | `use` import, PHPDoc |
| `Dom\XPath` | DOMElementNamespaceValue | **instantiation** `new XPath($document)` |
| `Dom\Document` | DOMElementNamespaceValue | **`instanceof`** `$document instanceof Document` |
| `Dom\XMLDocument` | (builtin) | Provided by elephc's dom prelude — do NOT stub |

`Dom\Node` is NOT referenced anywhere in `src/core/etl/src` (the original bead
analysis listed it, but grep confirms zero occurrences).

## Do stubs suffice for a basic non-HTML pipeline?

**Yes — for a basic `from_array → transform → collect` pipeline with scalar
types, NO `Dom\` stubs are needed at all.** Here's why:

1. The always-loaded files (composer `autoload.files`: `Flow/ETL/DSL/functions.php`,
   `Flow/Floe/DSL/functions.php`, `Flow/Serializer/DSL/functions.php`) reference
   `HTMLDefinition` and `HTMLElementDefinition`, but those classes only mention
   `Dom\HTMLDocument` / `Dom\HTMLElement` in lazy `use` imports and PHPDoc
   `@var`/`@implements` annotations — **no actual PHP type hints**.
2. elephc does not resolve bare `use` imports (verified: `use Dom\NonExistentClass;`
   compiles fine) and does not process PHPDoc `@var` types for class resolution
   (verified: `/** @var \Dom\NonExistentClass $x */` compiles fine).
3. The files with **actual** PHP type hints / static calls / instantiations
   (`Flow/ETL/Functions/DOMElement*.php`, `HTMLQuerySelector*.php`,
   `Flow/ETL/Values/Column/Physical/Html*.php`) are only loaded when the pipeline
   actually references them — which a basic non-HTML pipeline does not.

**When stubs ARE needed:** any pipeline that loads a file with an actual `Dom\`
reference — e.g. using `dom_element_value()`, `html_query_selector()`, or HTML
column types. In that case the stubs in `src/` provide the classes, and the
fallthrough fix (case-insensitive PSR-4 lookup + post-autoload name
re-resolution) makes them resolve — including the `Dom\HTMlElement` typo
spelling.

**When real parsing is needed:** the stubs in `src/` are resolution-only. Code
paths that actually call `HTMLDocument::createFromString()`,
`new XPath($document)`, `->saveHtml()`, `->querySelector()`, etc. need real
HTML parsing — that is the deferred full `Dom\` HTML parser feature (separate
bead), NOT covered here.

## Contents

- `composer.json` — PSR-4 mapping `Dom\` → `src/`
- `src/HTMLElement.php` — `Dom\HTMLElement` (also resolves the `Dom\HTMlElement` typo via case-insensitive lookup)
- `src/HTMLDocument.php` — `Dom\HTMLDocument` with `createFromString` stub
- `src/Element.php` — `Dom\Element`
- `src/CharacterData.php` — `Dom\CharacterData`
- `src/XPath.php` — `Dom\XPath`
- `src/Document.php` — `Dom\Document`

`Dom\XMLDocument` is intentionally absent — it is a builtin provided by
elephc's dom prelude and must NOT be shadowed by a user package.
