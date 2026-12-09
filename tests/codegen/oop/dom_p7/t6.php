<?php
// saveHTML of a node (and of the root) of a document parsed by loadXML: the attributes and the
// default namespace declaration survive the import into libxml2's HTML serializer.
foreach ([
    '<r a="1"><g f="n" s="2"><p d="x" onclick="y"/><p/></g></r>',
    '<r xmlns="http://www.w3.org/2000/svg" a="1"><g f="n"><p d="x"/></g></r>',
] as $xml) {
    $document = new DOMDocument();
    $document->preserveWhiteSpace = false;
    $document->loadXML($xml);
    $g = $document->documentElement->firstChild;
    echo $document->saveHTML($g), "\n";
    echo $document->saveHTML($document->documentElement), "\n";
}
