//! A small namespace-aware XML tree with the `System.Xml.Linq` lookups the
//! upstream RSS parsers rely on, and upstream's `XmlCleaner`.

use std::sync::LazyLock;

use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use regex::Regex;

use super::entities::html_decode;
use crate::IndexerError;

const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// A node in an element's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNode {
    Element(XmlElement),
    Text(String),
}

/// An XML element (upstream `XElement`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XmlElement {
    /// Qualified name as written (`prefix:local` or `local`).
    pub name: String,
    pub prefix: Option<String>,
    pub local_name: String,
    /// Resolved namespace URI (`None` for no namespace).
    pub namespace: Option<String>,
    /// The default namespace in scope for this element.
    pub default_namespace: Option<String>,
    /// `xmlns` / `xmlns:p` declarations on this element (`None` = default).
    pub namespace_declarations: Vec<(Option<String>, String)>,
    /// Non-namespace-declaration attributes, by qualified name.
    pub attributes: Vec<(String, String)>,
    pub children: Vec<XmlNode>,
}

impl XmlElement {
    /// Child elements.
    pub fn child_elements(&self) -> impl Iterator<Item = &XmlElement> + '_ {
        self.children.iter().filter_map(|n| match n {
            XmlNode::Element(e) => Some(e),
            XmlNode::Text(_) => None,
        })
    }

    /// Child elements with this local name and no namespace (upstream
    /// `Elements(name)`).
    pub fn elements<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XmlElement> + 'a {
        self.child_elements()
            .filter(move |e| e.namespace.is_none() && e.local_name == name)
    }

    /// First child element with this local name and no namespace (upstream
    /// `Element(name)`).
    pub fn element(&self, name: &str) -> Option<&XmlElement> {
        self.child_elements()
            .find(|e| e.namespace.is_none() && e.local_name == name)
    }

    /// Whether this element has namespace `ns` and local name `name`
    /// (upstream `XName` equality).
    pub fn is(&self, ns: Option<&str>, name: &str) -> bool {
        self.local_name == name && self.namespace.as_deref() == ns
    }

    /// Child elements with the given namespace and local name (upstream
    /// `Elements(ns + name)`).
    pub fn elements_ns<'a>(
        &'a self,
        ns: Option<&'a str>,
        name: &'a str,
    ) -> impl Iterator<Item = &'a XmlElement> + 'a {
        self.child_elements().filter(move |e| e.is(ns, name))
    }

    /// Descendants with this local name and no namespace, in document order
    /// (upstream `Descendants(name)`).
    pub fn descendants_named<'a>(&'a self, name: &'a str) -> Vec<&'a XmlElement> {
        self.descendants()
            .into_iter()
            .filter(|e| e.is(None, name))
            .collect()
    }

    /// The value of the unqualified attribute `name`.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Concatenated text content of this element and its descendants
    /// (upstream `XElement.Value`).
    pub fn value(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                XmlNode::Text(t) => out.push_str(t),
                XmlNode::Element(e) => e.collect_text(out),
            }
        }
    }

    /// All descendant elements in document order, excluding `self`.
    pub fn descendants(&self) -> Vec<&XmlElement> {
        let mut out = Vec::new();
        self.collect_descendants(&mut out);
        out
    }

    fn collect_descendants<'a>(&'a self, out: &mut Vec<&'a XmlElement>) {
        for child in self.child_elements() {
            out.push(child);
            child.collect_descendants(out);
        }
    }

    /// Descendants whose local name equals `local_name` ignoring case, in
    /// any namespace (upstream `FindDecendants`).
    pub fn find_descendants(&self, local_name: &str) -> Vec<&XmlElement> {
        self.descendants()
            .into_iter()
            .filter(|e| e.local_name.eq_ignore_ascii_case(local_name))
            .collect()
    }

    /// Value of the child `name`, or `default` when it is missing
    /// (upstream `TryGetValue`).
    pub fn try_get_value(&self, name: &str, default: &str) -> String {
        self.element(name)
            .map(XmlElement::value)
            .unwrap_or_else(|| default.to_string())
    }

    /// The item title, `"Unknown"` when missing (upstream `Title()`).
    pub fn title(&self) -> String {
        self.try_get_value("title", "Unknown")
    }

    /// The namespace declared for `prefix` on this element.
    pub fn namespace_of_prefix(&self, prefix: &str) -> Option<&str> {
        if prefix == "xml" {
            return Some(XML_NAMESPACE);
        }
        self.namespace_declarations
            .iter()
            .find(|(p, _)| p.as_deref() == Some(prefix))
            .map(|(_, ns)| ns.as_str())
    }
}

/// A parsed XML document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XmlDocument {
    pub root: Option<XmlElement>,
    /// `SYSTEM` id of the `<!DOCTYPE>`, when present.
    pub doctype_system_id: Option<String>,
}

impl XmlDocument {
    /// Parses a document.
    pub fn parse(content: &str) -> Result<XmlDocument, IndexerError> {
        parse_document(content)
    }

    /// The RSS `channel/item` elements (upstream `RssParser.GetItems`).
    pub fn rss_items(&self) -> Vec<&XmlElement> {
        self.root
            .as_ref()
            .and_then(|r| r.element("channel"))
            .map(|c| c.elements("item").collect())
            .unwrap_or_default()
    }

    /// The root element if it has the given un-namespaced name.
    pub fn root_named(&self, name: &str) -> Option<&XmlElement> {
        self.root.as_ref().filter(|r| r.is(None, name))
    }

    /// The root and its descendants with this local name and no namespace
    /// (upstream `XDocument.Descendants(name)`).
    pub fn descendants_named<'a>(&'a self, name: &'a str) -> Vec<&'a XmlElement> {
        self.all_elements()
            .into_iter()
            .filter(|e| e.is(None, name))
            .collect()
    }

    /// The root and all its descendants.
    pub fn all_elements(&self) -> Vec<&XmlElement> {
        match &self.root {
            Some(root) => {
                let mut v = vec![root];
                v.extend(root.descendants());
                v
            }
            None => Vec::new(),
        }
    }
}

static REPLACE_ENTITIES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)&[a-z]+;").unwrap_or_else(|_| unreachable!("static regex is valid"))
});

/// Replaces named (HTML) entities with numeric character references
/// (upstream `XmlCleaner.ReplaceEntities`); unknown ones become `&#38;`.
pub fn replace_entities(content: &str) -> String {
    REPLACE_ENTITIES
        .replace_all(content, |caps: &regex::Captures<'_>| {
            let decoded = html_decode(&caps[0]);
            let c = decoded.chars().next().unwrap_or('&');
            format!("&#{};", c as u32)
        })
        .into_owned()
}

/// Removes characters that are invalid in XML (upstream
/// `XmlCleaner.ReplaceUnicode`; like upstream, characters outside the BMP
/// are removed too).
pub fn replace_unicode(content: &str) -> String {
    content
        .chars()
        .filter(
            |c| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}'),
        )
        .collect()
}

/// Cleans then parses feed content, as upstream `LoadXmlDocument`.
pub fn load_feed_document(content: &str) -> Result<XmlDocument, IndexerError> {
    let cleaned = replace_unicode(&replace_entities(content));
    parse_document(&cleaned)
}

fn xml_err(e: impl std::fmt::Display) -> IndexerError {
    IndexerError::Parse(e.to_string())
}

/// The text a `&name;` or `&#n;` reference stands for. Since quick-xml 0.38
/// references arrive as their own events rather than inside the text. Only
/// the five predefined entities are known; anything else is an error, as it
/// was when the whole text was unescaped at once.
fn resolve_reference(reference: &BytesRef<'_>) -> Result<String, IndexerError> {
    if let Some(ch) = reference.resolve_char_ref().map_err(xml_err)? {
        return Ok(ch.to_string());
    }
    let name: &str = reference;
    resolve_predefined_entity(name)
        .map(str::to_string)
        .ok_or_else(|| IndexerError::Parse(format!("Reference to undeclared entity '{name}'.")))
}

fn resolve_prefix(
    prefix: Option<&str>,
    own: &[(Option<String>, String)],
    stack: &[XmlElement],
) -> Option<String> {
    let lookup = |decls: &[(Option<String>, String)]| {
        decls
            .iter()
            .find(|(p, _)| p.as_deref() == prefix)
            .map(|(_, ns)| ns.clone())
    };
    let found = lookup(own).or_else(|| {
        stack
            .iter()
            .rev()
            .find_map(|e| lookup(&e.namespace_declarations))
    });
    found.filter(|ns| !ns.is_empty())
}

fn build_element(start: &BytesStart<'_>, stack: &[XmlElement]) -> Result<XmlElement, IndexerError> {
    let name = start.name().as_ref().to_string();
    let (prefix, local_name) = match name.split_once(':') {
        Some((p, l)) => (Some(p.to_string()), l.to_string()),
        None => (None, name.clone()),
    };

    let mut namespace_declarations = Vec::new();
    let mut attributes = Vec::new();
    for attr in start.attributes() {
        let attr = attr.map_err(xml_err)?;
        let key = attr.key.as_ref().to_string();
        let value = attr
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(xml_err)?
            .into_owned();
        if key == "xmlns" {
            namespace_declarations.push((None, value));
        } else if let Some(p) = key.strip_prefix("xmlns:") {
            namespace_declarations.push((Some(p.to_string()), value));
        } else {
            attributes.push((key, value));
        }
    }

    let default_namespace = resolve_prefix(None, &namespace_declarations, stack);
    let namespace = match prefix.as_deref() {
        None => default_namespace.clone(),
        Some("xml") => Some(XML_NAMESPACE.to_string()),
        Some(p) => Some(
            resolve_prefix(Some(p), &namespace_declarations, stack)
                .ok_or_else(|| IndexerError::Parse(format!("'{p}' is an undeclared prefix")))?,
        ),
    };

    Ok(XmlElement {
        name,
        prefix,
        local_name,
        namespace,
        default_namespace,
        namespace_declarations,
        attributes,
        children: Vec::new(),
    })
}

fn attach(
    element: XmlElement,
    stack: &mut [XmlElement],
    root: &mut Option<XmlElement>,
) -> Result<(), IndexerError> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(XmlNode::Element(element));
        Ok(())
    } else if root.is_none() {
        *root = Some(element);
        Ok(())
    } else {
        Err(IndexerError::Parse(
            "There are multiple root elements.".to_string(),
        ))
    }
}

fn push_text(stack: &mut [XmlElement], text: String) {
    if let Some(top) = stack.last_mut() {
        if let Some(XmlNode::Text(prev)) = top.children.last_mut() {
            prev.push_str(&text);
        } else {
            top.children.push(XmlNode::Text(text));
        }
    }
}

/// Extracts the SYSTEM id from a DOCTYPE body (`rss SYSTEM "x"` or
/// `rss PUBLIC "p" "x"`).
fn doctype_system_id(body: &str) -> Option<String> {
    let mut quoted = Vec::new();
    let mut rest = body;
    let keyword_pos = rest.find('[').unwrap_or(rest.len());
    rest = &rest[..keyword_pos];
    let is_public = rest.split_whitespace().nth(1) == Some("PUBLIC");
    let is_system = rest.split_whitespace().nth(1) == Some("SYSTEM");
    if !is_public && !is_system {
        return None;
    }
    while let Some(start) = rest.find(['"', '\'']) {
        let quote = rest[start..].chars().next()?;
        let after = &rest[start + 1..];
        let end = after.find(quote)?;
        quoted.push(after[..end].to_string());
        rest = &after[end + 1..];
    }
    if is_public {
        quoted.into_iter().nth(1)
    } else {
        quoted.into_iter().next()
    }
}

/// Parses an XML document into a tree. DTDs are ignored.
pub fn parse_document(content: &str) -> Result<XmlDocument, IndexerError> {
    let content = content.trim_start_matches('\u{feff}');
    let mut reader = Reader::from_str(content);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<XmlElement> = Vec::new();
    let mut root: Option<XmlElement> = None;
    let mut doctype = None;

    loop {
        match reader.read_event().map_err(xml_err)? {
            Event::Start(e) => {
                let element = build_element(&e, &stack)?;
                stack.push(element);
            }
            Event::Empty(e) => {
                let element = build_element(&e, &stack)?;
                attach(element, &mut stack, &mut root)?;
            }
            Event::End(_) => {
                let element = stack
                    .pop()
                    .ok_or_else(|| IndexerError::Parse("unexpected end tag".to_string()))?;
                attach(element, &mut stack, &mut root)?;
            }
            Event::Text(t) => {
                if !stack.is_empty() {
                    push_text(&mut stack, t.into_inner().into_owned());
                }
            }
            Event::GeneralRef(r) => {
                if !stack.is_empty() {
                    push_text(&mut stack, resolve_reference(&r)?);
                }
            }
            Event::CData(c) => {
                if !stack.is_empty() {
                    push_text(&mut stack, c.into_inner().into_owned());
                }
            }
            Event::DocType(d) => {
                doctype = doctype_system_id(&d);
            }
            Event::Eof => break,
            _ => {}
        }
    }

    if !stack.is_empty() {
        return Err(IndexerError::Parse("Unexpected end of file.".to_string()));
    }
    if root.is_none() {
        return Err(IndexerError::Parse("Root element is missing.".to_string()));
    }

    Ok(XmlDocument {
        root,
        doctype_system_id: doctype,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_entity_and_character_references() {
        let doc = parse_document(
            r#"<r a="x &amp; y&#33;">Tom &amp; Jerry &lt;1&gt; &#38; &#x41;&quot;&apos;</r>"#,
        )
        .unwrap();
        let root = doc.root.as_ref().unwrap();
        assert_eq!(root.value(), "Tom & Jerry <1> & A\"'");
        assert_eq!(
            root.attributes,
            vec![("a".to_string(), "x & y!".to_string())]
        );

        assert!(parse_document("<r>&nbsp;</r>").is_err());
    }

    #[test]
    fn parses_namespaces_and_values() {
        let doc = parse_document(
            r#"<?xml version="1.0"?>
<!DOCTYPE rss SYSTEM "http://xmlns.ezrss.it/0.1/dtd/">
<rss xmlns:t="urn:t"><channel><item><title>A &amp; <![CDATA[B]]></title>
<t:size>12</t:size><x xmlns="urn:d"><size>3</size></x><enclosure url="u" /></item></channel></rss>"#,
        )
        .unwrap();
        assert_eq!(
            doc.doctype_system_id.as_deref(),
            Some("http://xmlns.ezrss.it/0.1/dtd/")
        );
        let root = doc.root.as_ref().unwrap();
        assert_eq!(root.namespace_of_prefix("t"), Some("urn:t"));
        let items = doc.rss_items();
        assert_eq!(items.len(), 1);
        let item = items[0];
        assert_eq!(item.title(), "A & B");
        assert!(item.element("size").is_none());
        let sizes = item.find_descendants("SIZE");
        assert_eq!(sizes.len(), 2);
        assert_eq!(sizes[0].namespace.as_deref(), Some("urn:t"));
        assert_eq!(sizes[1].namespace.as_deref(), Some("urn:d"));
        assert_eq!(
            item.element("enclosure").unwrap().attribute("url"),
            Some("u")
        );
    }

    #[test]
    fn cleaner_replaces_entities_and_invalid_chars() {
        assert_eq!(
            replace_entities("a &amp; &eacute; &zz;"),
            "a &#38; &#233; &#38;"
        );
        assert_eq!(replace_unicode("a\u{1}b\u{1F600}c"), "abc");
    }

    #[test]
    fn rejects_malformed() {
        assert!(parse_document("<a><b></a>").is_err());
        assert!(parse_document("").is_err());
        assert!(parse_document("<p:a/>").is_err());
        assert!(parse_document("<caps><> max=\"1\"/></caps>").is_err());
        assert!(parse_document("<caps>").is_err());
        assert!(parse_document("not xml").is_err());
    }

    // From the former Newznab-private XML model.
    #[test]
    fn parses_newznab_attributes_and_html_entities() {
        let doc = load_feed_document(
            r#"<rss xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel><item><title>a &amp; b&nbsp;c</title><newznab:attr name="size" value="10"/></item></channel></rss>"#,
        )
        .unwrap();
        let root = doc.root_named("rss").unwrap();
        let item = root.element("channel").unwrap().element("item").unwrap();
        assert_eq!(item.try_get_value("title", ""), "a & b\u{A0}c");
        let attr = item
            .elements_ns(Some(crate::common::rss::NEWZNAB_NS), "attr")
            .next()
            .unwrap();
        assert_eq!(attr.attribute("value"), Some("10"));
        assert_eq!(doc.descendants_named("item").len(), 1);
        assert!(doc.root_named("caps").is_none());
    }
}
