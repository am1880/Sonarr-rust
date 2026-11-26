//! A small XML document model (in the spirit of .NET's `XDocument`) built on
//! `quick-xml`, plus upstream's `XmlCleaner` behaviour: HTML named entities
//! are accepted and characters that are invalid in XML are dropped.

use quick_xml::encoding::Decoder;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;

/// Namespace used by `newznab:attr` elements.
pub(crate) const NEWZNAB_NS: &str = "http://www.newznab.com/DTD/2010/feeds/attributes/";
/// Namespace used by `torznab:attr` elements.
pub(crate) const TORZNAB_NS: &str = "http://torznab.com/schemas/2015/feed";

/// An XML element. Names are matched on (namespace URI, local name), like
/// `XName` upstream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct XElement {
    pub ns: Option<String>,
    pub name: String,
    /// Attributes (namespace declarations excluded). Unprefixed attributes
    /// are stored by local name, prefixed ones by their qualified name.
    pub attrs: Vec<(String, String)>,
    pub children: Vec<XNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum XNode {
    Element(XElement),
    Text(String),
}

impl XElement {
    fn is(&self, ns: Option<&str>, name: &str) -> bool {
        self.name == name && self.ns.as_deref() == ns
    }

    /// Child elements with the given un-namespaced name.
    pub fn elements<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XElement> + 'a {
        self.elements_ns(None, name)
    }

    /// Child elements with the given namespace and name.
    pub fn elements_ns<'a>(
        &'a self,
        ns: Option<&'a str>,
        name: &'a str,
    ) -> impl Iterator<Item = &'a XElement> + 'a {
        self.children.iter().filter_map(move |c| match c {
            XNode::Element(e) if e.is(ns, name) => Some(e),
            _ => None,
        })
    }

    /// First child element with the given un-namespaced name.
    pub fn element(&self, name: &str) -> Option<&XElement> {
        self.children.iter().find_map(|c| match c {
            XNode::Element(e) if e.is(None, name) => Some(e),
            _ => None,
        })
    }

    /// All descendant elements (depth first, document order) with the given
    /// un-namespaced name.
    pub fn descendants<'a>(&'a self, name: &str, out: &mut Vec<&'a XElement>) {
        for child in &self.children {
            if let XNode::Element(e) = child {
                if e.is(None, name) {
                    out.push(e);
                }
                e.descendants(name, out);
            }
        }
    }

    /// Attribute value by (unprefixed) name.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Concatenated text of all descendant text nodes (`XElement.Value`).
    pub fn value(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                XNode::Text(t) => out.push_str(t),
                XNode::Element(e) => e.collect_text(out),
            }
        }
    }

    /// Value of the named child element, or `default` (upstream
    /// `TryGetValue`).
    pub fn try_get_value(&self, name: &str, default: &str) -> String {
        self.element(name)
            .map(XElement::value)
            .unwrap_or_else(|| default.to_string())
    }
}

/// A parsed XML document.
#[derive(Debug, Clone, Default)]
pub(crate) struct XDocument {
    pub root: Option<XElement>,
}

impl XDocument {
    /// All descendant elements with the given un-namespaced name, root
    /// included.
    pub fn descendants<'a>(&'a self, name: &str) -> Vec<&'a XElement> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            if root.is(None, name) {
                out.push(root);
            }
            root.descendants(name, &mut out);
        }
        out
    }

    /// The root element if it has the given un-namespaced name.
    pub fn root_named(&self, name: &str) -> Option<&XElement> {
        self.root.as_ref().filter(|r| r.is(None, name))
    }
}

/// Error raised for malformed XML (upstream `XmlException`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct XmlError(pub String);

impl std::fmt::Display for XmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Removes characters that are not valid in XML 1.0, the way upstream's
/// `XmlCleaner.ReplaceUnicode` does on UTF-16 (which also drops characters
/// outside the Basic Multilingual Plane).
pub(crate) fn replace_invalid_chars(content: &str) -> String {
    content
        .chars()
        .filter(|&c| {
            matches!(c, '\u{9}' | '\u{A}' | '\u{D}' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}')
        })
        .collect()
}

/// Parses an XML document leniently: a leading BOM is ignored, comments,
/// processing instructions and DTDs are skipped, HTML named entities are
/// resolved and invalid characters are removed first.
pub(crate) fn parse_document(content: &str) -> Result<XDocument, XmlError> {
    let cleaned = replace_invalid_chars(content.trim_start_matches('\u{FEFF}'));
    let mut reader = NsReader::from_str(&cleaned);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<XElement> = Vec::new();
    let mut root: Option<XElement> = None;

    loop {
        let decoder = reader.decoder();
        let (ns, event) = reader
            .read_resolved_event()
            .map_err(|e| XmlError(format!("Invalid XML: {e}")))?;
        let ns = match ns {
            ResolveResult::Bound(n) => Some(String::from_utf8_lossy(n.as_ref()).into_owned()),
            ResolveResult::Unbound => None,
            ResolveResult::Unknown(prefix) => Some(String::from_utf8_lossy(&prefix).into_owned()),
        };

        match event {
            Event::Start(start) => {
                let element = new_element(decoder, ns.clone(), &start)?;
                if stack.is_empty() && root.is_some() {
                    return Err(XmlError("Multiple root elements".into()));
                }
                stack.push(element);
            }
            Event::Empty(start) => {
                let element = new_element(decoder, ns.clone(), &start)?;
                attach(&mut stack, &mut root, element)?;
            }
            Event::End(_) => {
                let element = stack
                    .pop()
                    .ok_or_else(|| XmlError("Unexpected end element".into()))?;
                attach(&mut stack, &mut root, element)?;
            }
            Event::Text(text) => {
                let value = match text.unescape_with(resolve_html_entity) {
                    Ok(v) => v.into_owned(),
                    Err(_) => String::from_utf8_lossy(&text).into_owned(),
                };
                push_text(&mut stack, value)?;
            }
            Event::CData(cdata) => {
                let value = String::from_utf8_lossy(&cdata).into_owned();
                push_text(&mut stack, value)?;
            }
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }

    if !stack.is_empty() {
        return Err(XmlError("Unexpected end of file, unclosed elements".into()));
    }
    if root.is_none() {
        return Err(XmlError("Root element is missing".into()));
    }

    Ok(XDocument { root })
}

fn push_text(stack: &mut [XElement], value: String) -> Result<(), XmlError> {
    match stack.last_mut() {
        Some(parent) => {
            parent.children.push(XNode::Text(value));
            Ok(())
        }
        None if value.trim().is_empty() => Ok(()),
        None => Err(XmlError("Data at the root level is invalid".to_string())),
    }
}

fn attach(
    stack: &mut [XElement],
    root: &mut Option<XElement>,
    element: XElement,
) -> Result<(), XmlError> {
    match stack.last_mut() {
        Some(parent) => parent.children.push(XNode::Element(element)),
        None => {
            if root.is_some() {
                return Err(XmlError("Multiple root elements".into()));
            }
            *root = Some(element);
        }
    }
    Ok(())
}

fn new_element(
    decoder: Decoder,
    ns: Option<String>,
    start: &BytesStart<'_>,
) -> Result<XElement, XmlError> {
    let local = String::from_utf8_lossy(start.local_name().as_ref()).into_owned();
    if local.is_empty() || !local.chars().next().is_some_and(is_name_start_char) {
        return Err(XmlError(format!("Invalid element name '{local}'")));
    }

    let mut attrs = Vec::new();
    for attr in start.attributes().with_checks(false) {
        let attr = attr.map_err(|e| XmlError(format!("Invalid attribute: {e}")))?;
        let key = attr.key;
        if key.as_namespace_binding().is_some() {
            continue;
        }
        let name = String::from_utf8_lossy(key.as_ref()).into_owned();
        let value = match attr.decode_and_unescape_value_with(decoder, resolve_html_entity) {
            Ok(v) => v.into_owned(),
            Err(_) => String::from_utf8_lossy(&attr.value).into_owned(),
        };
        attrs.push((name, value));
    }

    Ok(XElement {
        ns,
        name: local,
        attrs,
        children: Vec::new(),
    })
}

fn is_name_start_char(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == ':'
}

/// Resolves the XML predefined entities and HTML named entities (upstream
/// converts HTML entities with `XmlCleaner.ReplaceEntities` before parsing).
pub(crate) fn resolve_html_entity(name: &str) -> Option<&'static str> {
    HTML_ENTITIES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| *v)
}

/// Decodes HTML entities in `s` (upstream `WebUtility.HtmlDecode`).
pub(crate) fn html_decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let decoded = after
            .find(';')
            .filter(|&end| end > 0 && end <= 32)
            .and_then(|end| {
                let entity = &after[..end];
                let ch = if let Some(num) = entity.strip_prefix('#') {
                    let code = if let Some(hex) =
                        num.strip_prefix('x').or_else(|| num.strip_prefix('X'))
                    {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        num.parse::<u32>().ok()
                    };
                    code.and_then(char::from_u32).map(String::from)
                } else {
                    resolve_html_entity(entity).map(String::from)
                };
                ch.map(|c| (c, end))
            });
        match decoded {
            Some((c, end)) => {
                out.push_str(&c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

static HTML_ENTITIES: &[(&str, &str)] = &[
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "\u{A0}"),
    ("iexcl", "¡"),
    ("cent", "¢"),
    ("pound", "£"),
    ("curren", "¤"),
    ("yen", "¥"),
    ("brvbar", "¦"),
    ("sect", "§"),
    ("uml", "¨"),
    ("copy", "©"),
    ("ordf", "ª"),
    ("laquo", "«"),
    ("not", "¬"),
    ("shy", "\u{AD}"),
    ("reg", "®"),
    ("macr", "¯"),
    ("deg", "°"),
    ("plusmn", "±"),
    ("sup2", "²"),
    ("sup3", "³"),
    ("acute", "´"),
    ("micro", "µ"),
    ("para", "¶"),
    ("middot", "·"),
    ("cedil", "¸"),
    ("sup1", "¹"),
    ("ordm", "º"),
    ("raquo", "»"),
    ("frac14", "¼"),
    ("frac12", "½"),
    ("frac34", "¾"),
    ("iquest", "¿"),
    ("Agrave", "À"),
    ("Aacute", "Á"),
    ("Acirc", "Â"),
    ("Atilde", "Ã"),
    ("Auml", "Ä"),
    ("Aring", "Å"),
    ("AElig", "Æ"),
    ("Ccedil", "Ç"),
    ("Egrave", "È"),
    ("Eacute", "É"),
    ("Ecirc", "Ê"),
    ("Euml", "Ë"),
    ("Igrave", "Ì"),
    ("Iacute", "Í"),
    ("Icirc", "Î"),
    ("Iuml", "Ï"),
    ("ETH", "Ð"),
    ("Ntilde", "Ñ"),
    ("Ograve", "Ò"),
    ("Oacute", "Ó"),
    ("Ocirc", "Ô"),
    ("Otilde", "Õ"),
    ("Ouml", "Ö"),
    ("times", "×"),
    ("Oslash", "Ø"),
    ("Ugrave", "Ù"),
    ("Uacute", "Ú"),
    ("Ucirc", "Û"),
    ("Uuml", "Ü"),
    ("Yacute", "Ý"),
    ("THORN", "Þ"),
    ("szlig", "ß"),
    ("agrave", "à"),
    ("aacute", "á"),
    ("acirc", "â"),
    ("atilde", "ã"),
    ("auml", "ä"),
    ("aring", "å"),
    ("aelig", "æ"),
    ("ccedil", "ç"),
    ("egrave", "è"),
    ("eacute", "é"),
    ("ecirc", "ê"),
    ("euml", "ë"),
    ("igrave", "ì"),
    ("iacute", "í"),
    ("icirc", "î"),
    ("iuml", "ï"),
    ("eth", "ð"),
    ("ntilde", "ñ"),
    ("ograve", "ò"),
    ("oacute", "ó"),
    ("ocirc", "ô"),
    ("otilde", "õ"),
    ("ouml", "ö"),
    ("divide", "÷"),
    ("oslash", "ø"),
    ("ugrave", "ù"),
    ("uacute", "ú"),
    ("ucirc", "û"),
    ("uuml", "ü"),
    ("yacute", "ý"),
    ("thorn", "þ"),
    ("yuml", "ÿ"),
    ("OElig", "Œ"),
    ("oelig", "œ"),
    ("Scaron", "Š"),
    ("scaron", "š"),
    ("Yuml", "Ÿ"),
    ("fnof", "ƒ"),
    ("circ", "ˆ"),
    ("tilde", "˜"),
    ("ensp", "\u{2002}"),
    ("emsp", "\u{2003}"),
    ("thinsp", "\u{2009}"),
    ("zwnj", "\u{200C}"),
    ("zwj", "\u{200D}"),
    ("lrm", "\u{200E}"),
    ("rlm", "\u{200F}"),
    ("ndash", "–"),
    ("mdash", "—"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("sbquo", "‚"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("bdquo", "„"),
    ("dagger", "†"),
    ("Dagger", "‡"),
    ("bull", "•"),
    ("hellip", "…"),
    ("permil", "‰"),
    ("prime", "′"),
    ("Prime", "″"),
    ("lsaquo", "‹"),
    ("rsaquo", "›"),
    ("oline", "‾"),
    ("frasl", "⁄"),
    ("euro", "€"),
    ("trade", "™"),
    ("larr", "←"),
    ("uarr", "↑"),
    ("rarr", "→"),
    ("darr", "↓"),
    ("harr", "↔"),
    ("hearts", "♥"),
    ("spades", "♠"),
    ("clubs", "♣"),
    ("diams", "♦"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_namespaced_elements() {
        let doc = parse_document(
            r#"<rss xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel><item><title>a &amp; b&nbsp;c</title><newznab:attr name="size" value="10"/></item></channel></rss>"#,
        )
        .unwrap();
        let root = doc.root_named("rss").unwrap();
        let item = root.element("channel").unwrap().element("item").unwrap();
        assert_eq!(item.try_get_value("title", ""), "a & b\u{A0}c");
        let attr = item.elements_ns(Some(NEWZNAB_NS), "attr").next().unwrap();
        assert_eq!(attr.attr("value"), Some("10"));
    }

    #[test]
    fn rejects_malformed_xml() {
        assert!(parse_document("<caps><> max=\"1\"/></caps>").is_err());
        assert!(parse_document("<caps>").is_err());
        assert!(parse_document("not xml").is_err());
    }

    #[test]
    fn decodes_html() {
        assert_eq!(
            html_decode("a &amp;amp; &#65;&#x42; &bogus;"),
            "a &amp; AB &bogus;"
        );
    }

    #[test]
    fn strips_invalid_chars() {
        assert_eq!(replace_invalid_chars("a\u{1}b\u{1F600}c"), "abc");
    }
}
