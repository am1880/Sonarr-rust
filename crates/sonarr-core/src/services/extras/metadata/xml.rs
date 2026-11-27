//! A small XML tree with the serialisation .NET's `XmlWriter` produces for
//! upstream's `XElement`s (`Indent = true`, two spaces, `\n` new lines as
//! on Linux), so generated files are byte-compatible with upstream's.
//!
//! Content follows `XElement` semantics: an element without content is
//! written `<name />`; an empty string is content (`<name></name>`); an
//! element holding text is written on one line, never indented inside.

/// An XML node.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

/// An element (`XElement`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
}

/// A value `XElement` converts with `XmlConvert` (`None` is no content).
pub trait XmlValue {
    fn xml(&self) -> Option<String>;
}

impl XmlValue for &str {
    fn xml(&self) -> Option<String> {
        Some((*self).to_string())
    }
}

impl XmlValue for String {
    fn xml(&self) -> Option<String> {
        Some(self.clone())
    }
}

impl XmlValue for Option<String> {
    fn xml(&self) -> Option<String> {
        self.clone()
    }
}

impl XmlValue for Option<&str> {
    fn xml(&self) -> Option<String> {
        self.map(str::to_string)
    }
}

impl XmlValue for i32 {
    fn xml(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl XmlValue for i64 {
    fn xml(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl XmlValue for Option<i32> {
    fn xml(&self) -> Option<String> {
        self.map(|v| v.to_string())
    }
}

impl XmlValue for bool {
    fn xml(&self) -> Option<String> {
        Some(if *self { "true" } else { "false" }.to_string())
    }
}

/// A `double` / `decimal` as `XmlConvert.ToString` writes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Double(pub f64);

impl XmlValue for Double {
    fn xml(&self) -> Option<String> {
        Some(format_double(self.0))
    }
}

/// A `float` as `XmlConvert.ToString(float)` writes it (shortest
/// round-trip digits).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Float(pub f32);

impl XmlValue for Float {
    fn xml(&self) -> Option<String> {
        let v = self.0;
        Some(if v.is_nan() {
            "NaN".to_string()
        } else if v.is_infinite() {
            if v > 0.0 { "INF" } else { "-INF" }.to_string()
        } else {
            v.to_string()
        })
    }
}

/// `XmlConvert.ToString(double)`: shortest round-trip digits, `INF`,
/// `-INF`, `NaN`.
pub fn format_double(v: f64) -> String {
    if v.is_nan() {
        "NaN".to_string()
    } else if v.is_infinite() {
        if v > 0.0 { "INF" } else { "-INF" }.to_string()
    } else {
        v.to_string()
    }
}

impl Element {
    /// An element without content.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            ..Default::default()
        }
    }

    /// `new XElement(name, value)`.
    pub fn with_value(name: &str, value: impl XmlValue) -> Self {
        let mut e = Self::new(name);
        if let Some(text) = value.xml() {
            e.children.push(Node::Text(text));
        }
        e
    }

    /// `SetAttributeValue`.
    pub fn attr(mut self, name: &str, value: impl XmlValue) -> Self {
        if let Some(v) = value.xml() {
            self.attributes.push((name.to_string(), v));
        }
        self
    }

    /// `Add(child)`.
    pub fn push(&mut self, child: Element) {
        self.children.push(Node::Element(child));
    }

    /// `Add(new XElement(name, value))`.
    pub fn add(&mut self, name: &str, value: impl XmlValue) {
        self.push(Element::with_value(name, value));
    }

    /// Serialises with indentation, starting at `depth`.
    pub fn write(&self, out: &mut String, depth: usize) {
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attributes {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            escape_attribute(v, out);
            out.push('"');
        }
        if self.children.is_empty() {
            out.push_str(" />");
            return;
        }
        out.push('>');
        let mixed = self.children.iter().any(|c| matches!(c, Node::Text(_)));
        if mixed {
            // Text content switches indentation off inside the element.
            for child in &self.children {
                match child {
                    Node::Text(t) => escape_text(t, out),
                    Node::Element(e) => e.write_flat(out),
                }
            }
        } else {
            for child in &self.children {
                out.push('\n');
                indent(out, depth + 1);
                if let Node::Element(e) = child {
                    e.write(out, depth + 1);
                }
            }
            out.push('\n');
            indent(out, depth);
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }

    fn write_flat(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attributes {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            escape_attribute(v, out);
            out.push('"');
        }
        if self.children.is_empty() {
            out.push_str(" />");
            return;
        }
        out.push('>');
        for child in &self.children {
            match child {
                Node::Text(t) => escape_text(t, out),
                Node::Element(e) => e.write_flat(out),
            }
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }

    /// `XElement.ToString()` / the element as written by an indenting
    /// writer at the top level.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out
    }
}

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// Characters XML 1.0 allows (`XmlWriter` with `CheckCharacters` throws on
/// others; they are dropped here).
fn is_xml_char(c: char) -> bool {
    matches!(c, '\u{9}' | '\u{A}' | '\u{D}' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn escape_text(text: &str, out: &mut String) {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            // NewLineHandling.Replace with "\n".
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
}

fn escape_attribute(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\t' => out.push_str("&#x9;"),
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_text_content() {
        let mut root = Element::new("root");
        root.add("none", None::<String>);
        root.add("empty", "");
        root.add("text", "a < b & c > d \"q\"");
        root.push(
            Element::with_value("id", 5)
                .attr("type", "tvdb")
                .attr("default", true),
        );
        let mut nested = Element::new("nested");
        nested.add("x", 1);
        root.push(nested);
        assert_eq!(
            root.to_xml(),
            "<root>\n  <none />\n  <empty></empty>\n  <text>a &lt; b &amp; c &gt; d \"q\"</text>\n  <id type=\"tvdb\" default=\"true\">5</id>\n  <nested>\n    <x>1</x>\n  </nested>\n</root>"
        );
    }

    #[test]
    fn numbers_as_xml_convert() {
        assert_eq!(Float(1920.0 / 1080.0).xml().as_deref(), Some("1.7777778"));
        assert_eq!(Float(f32::INFINITY).xml().as_deref(), Some("INF"));
        assert_eq!(Double(45.0).xml().as_deref(), Some("45"));
        assert_eq!(Double(23.976).xml().as_deref(), Some("23.976"));
    }

    #[test]
    fn new_lines_are_normalised_and_invalid_chars_dropped() {
        let e = Element::with_value("plot", "a\r\nb\rc\u{1}d");
        assert_eq!(e.to_xml(), "<plot>a\nb\ncd</plot>");
    }
}
