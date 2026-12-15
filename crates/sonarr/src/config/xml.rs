//! Reading and writing upstream's `config.xml`.
//!
//! The file is a flat `<Config>` element whose children are the settings,
//! e.g. `<Port>8989</Port>`. Every child is kept in its original order,
//! including keys this implementation does not know about, so a rewrite
//! never loses anything upstream (or a newer upstream) put there.
//!
//! Output matches .NET's `XDocument.ToString()`: no XML declaration, children
//! indented by two spaces, `\n` line endings.

use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;

use super::ConfigError;

/// Name of the root element (`ConfigFileProvider.CONFIG_ELEMENT_NAME`).
pub const CONFIG_ELEMENT_NAME: &str = "Config";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    /// `<Name>text</Name>`: the (unescaped) text.
    Element { name: String, value: String },
    /// An element with nested markup we do not interpret; kept verbatim.
    Raw {
        name: String,
        text: String,
        xml: String,
    },
    /// `<!-- ... -->`, kept verbatim.
    Comment(String),
}

impl Node {
    fn name(&self) -> Option<&str> {
        match self {
            Node::Element { name, .. } | Node::Raw { name, .. } => Some(name),
            Node::Comment(_) => None,
        }
    }
}

/// An in-memory `config.xml` document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigDocument {
    nodes: Vec<Node>,
}

impl ConfigDocument {
    /// An empty `<Config />` document.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses the contents of a `config.xml` file. `path` is only used in error messages.
    pub fn parse(contents: &str, path: &Path) -> Result<Self, ConfigError> {
        let invalid = |reason: &str| ConfigError::InvalidConfigFile {
            path: path.to_path_buf(),
            reason: reason.to_string(),
        };

        if contents.trim().is_empty() {
            return Err(invalid(
                "is empty. Please delete the config file and Sonarr will recreate it.",
            ));
        }
        if contents.chars().all(char::is_control) {
            return Err(invalid(
                "is corrupt. Please delete the config file and Sonarr will recreate it.",
            ));
        }

        let corrupt = || {
            invalid(
                "is corrupt or invalid. Please delete the config file and Sonarr will recreate it.",
            )
        };

        let contents = contents.strip_prefix('\u{feff}').unwrap_or(contents);
        let mut reader = Reader::from_str(contents);
        reader.config_mut().trim_text(true);

        let mut nodes = Vec::new();
        let mut seen_root = false;
        let mut in_root = false;

        loop {
            let event = reader.read_event().map_err(|_| corrupt())?;
            match event {
                Event::Eof => break,
                Event::Decl(_) | Event::DocType(_) | Event::PI(_) => {}
                Event::Comment(c) if in_root => {
                    nodes.push(Node::Comment(c.to_string()));
                }
                Event::Comment(_) => {}
                Event::Start(start) if !in_root => {
                    if seen_root || start.name().as_ref() != CONFIG_ELEMENT_NAME {
                        return Err(invalid("is invalid. Please delete the config file and Sonarr will recreate it."));
                    }
                    seen_root = true;
                    in_root = true;
                }
                Event::Empty(start) if !in_root => {
                    if seen_root || start.name().as_ref() != CONFIG_ELEMENT_NAME {
                        return Err(invalid("is invalid. Please delete the config file and Sonarr will recreate it."));
                    }
                    seen_root = true;
                }
                Event::Start(start) => {
                    let name = start.name().as_ref().to_string();
                    let end = start.to_end().into_owned();
                    let inner = reader.read_text(end.name()).map_err(|_| corrupt())?;
                    let inner: &str = &inner;
                    if inner.contains('<') {
                        let text = inner_text(inner).ok_or_else(corrupt)?;
                        let attrs = start.attributes_raw().to_string();
                        let xml = format!("<{name}{attrs}>{inner}</{name}>");
                        nodes.push(Node::Raw { name, text, xml });
                    } else {
                        let value = quick_xml::escape::unescape(inner)
                            .map_err(|_| corrupt())?
                            .into_owned();
                        nodes.push(Node::Element { name, value });
                    }
                }
                Event::Empty(start) => {
                    let name = start.name().as_ref().to_string();
                    nodes.push(Node::Element {
                        name,
                        value: String::new(),
                    });
                }
                Event::End(_) if in_root => in_root = false,
                Event::End(_) => return Err(corrupt()),
                // Stray text directly inside <Config> (or outside it) carries no setting.
                Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {}
            }
        }

        if !seen_root || in_root {
            return Err(invalid(
                "is invalid. Please delete the config file and Sonarr will recreate it.",
            ));
        }

        Ok(ConfigDocument { nodes })
    }

    /// The trimmed value of `key`, or `None` when the key is absent.
    ///
    /// Like upstream (`Descendants(key)` must match exactly once), a key that
    /// appears more than once is treated as absent. Names are case-sensitive.
    pub fn get(&self, key: &str) -> Option<&str> {
        let mut found = self.nodes.iter().filter(|n| n.name() == Some(key));
        let node = found.next()?;
        if found.next().is_some() {
            return None;
        }
        match node {
            Node::Element { value, .. } => Some(value.trim()),
            Node::Raw { text, .. } => Some(text.trim()),
            Node::Comment(_) => None,
        }
    }

    /// Whether `key` is present (at least once).
    pub fn contains(&self, key: &str) -> bool {
        self.nodes.iter().any(|n| n.name() == Some(key))
    }

    /// Sets `key` to `value` (trimmed, as upstream does). Returns whether the
    /// document changed. Appends the key when absent; when duplicated, the
    /// first occurrence is set and the others removed.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        let value = value.trim();
        let mut changed = false;
        let mut first = true;
        self.nodes.retain_mut(|node| {
            if node.name() != Some(key) {
                return true;
            }
            if !first {
                changed = true;
                return false;
            }
            first = false;
            match node {
                Node::Element { value: v, .. } if v == value => {}
                _ => {
                    *node = Node::Element {
                        name: key.to_string(),
                        value: value.to_string(),
                    };
                    changed = true;
                }
            }
            true
        });
        if first {
            self.nodes.push(Node::Element {
                name: key.to_string(),
                value: value.to_string(),
            });
            changed = true;
        }
        changed
    }

    /// Removes every occurrence of `key`. Returns whether anything was removed.
    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.nodes.len();
        self.nodes.retain(|n| n.name() != Some(key));
        before != self.nodes.len()
    }

    /// The names of all keys, in document order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(Node::name)
    }

    /// Serialises the document the way upstream's `XDocument.ToString()` does.
    pub fn to_xml_string(&self) -> String {
        if self.nodes.is_empty() {
            return format!("<{CONFIG_ELEMENT_NAME} />");
        }
        let mut out = format!("<{CONFIG_ELEMENT_NAME}>\n");
        for node in &self.nodes {
            out.push_str("  ");
            match node {
                Node::Element { name, value } => {
                    out.push('<');
                    out.push_str(name);
                    out.push('>');
                    out.push_str(&escape_text(value));
                    out.push_str("</");
                    out.push_str(name);
                    out.push('>');
                }
                Node::Raw { xml, .. } => out.push_str(xml),
                Node::Comment(text) => {
                    out.push_str("<!--");
                    out.push_str(text);
                    out.push_str("-->");
                }
            }
            out.push('\n');
        }
        out.push_str("</");
        out.push_str(CONFIG_ELEMENT_NAME);
        out.push('>');
        out
    }
}

/// Escapes element text like `XText` does (`&`, `<`, `>`).
fn escape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// The concatenated text of an XML fragment (`XElement.Value`).
fn inner_text(fragment: &str) -> Option<String> {
    let wrapped = format!("<r>{fragment}</r>");
    let mut reader = Reader::from_str(&wrapped);
    let mut text = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Eof => break,
            Event::Text(t) => text.push_str(&t),
            Event::GeneralRef(r) => match r.resolve_char_ref().ok()? {
                Some(ch) => text.push(ch),
                None => text.push_str(quick_xml::escape::resolve_predefined_entity(&r)?),
            },
            Event::CData(c) => text.push_str(&c),
            _ => {}
        }
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn parse(s: &str) -> Result<ConfigDocument, ConfigError> {
        ConfigDocument::parse(s, Path::new("/config/config.xml"))
    }

    #[test]
    fn parses_flat_config_with_declaration_and_bom() -> Result<(), ConfigError> {
        let doc = parse(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\n<Config>\n  <Port>8989</Port>\n  <UrlBase />\n  <ApiKey> abc </ApiKey>\n  <Name>a &amp; b</Name>\n</Config>\n",
        )?;
        assert_eq!(doc.get("Port"), Some("8989"));
        assert_eq!(doc.get("UrlBase"), Some(""));
        assert_eq!(doc.get("ApiKey"), Some("abc"));
        assert_eq!(doc.get("Name"), Some("a & b"));
        assert_eq!(doc.get("port"), None, "names are case-sensitive");
        Ok(())
    }

    #[test]
    fn duplicate_keys_read_as_absent_and_collapse_on_set() -> Result<(), ConfigError> {
        let mut doc = parse("<Config><Port>1</Port><Port>2</Port></Config>")?;
        assert_eq!(doc.get("Port"), None);
        assert!(doc.set("Port", "3"));
        assert_eq!(doc.get("Port"), Some("3"));
        assert_eq!(doc.keys().count(), 1);
        Ok(())
    }

    #[test]
    fn rejects_empty_corrupt_and_wrong_root() {
        assert!(matches!(
            parse("   "),
            Err(ConfigError::InvalidConfigFile { .. })
        ));
        assert!(matches!(
            parse("<Config><Port>1</Config>"),
            Err(ConfigError::InvalidConfigFile { .. })
        ));
        assert!(matches!(
            parse("<Settings />"),
            Err(ConfigError::InvalidConfigFile { .. })
        ));
        assert!(matches!(
            parse("<Config/><Config/>"),
            Err(ConfigError::InvalidConfigFile { .. })
        ));
    }

    #[test]
    fn serialises_like_xdocument() -> Result<(), ConfigError> {
        let mut doc = parse("<Config>\n  <!-- note -->\n  <Port>8989</Port>\n  <Nested a=\"1\"><X>y</X></Nested>\n</Config>")?;
        assert_eq!(doc.get("Nested"), Some("y"));
        doc.set("UrlBase", "/a<b>&c");
        assert_eq!(
            doc.to_xml_string(),
            "<Config>\n  <!-- note -->\n  <Port>8989</Port>\n  <Nested a=\"1\"><X>y</X></Nested>\n  <UrlBase>/a&lt;b&gt;&amp;c</UrlBase>\n</Config>"
        );
        let again = parse(&doc.to_xml_string())?;
        assert_eq!(again, doc);
        assert_eq!(ConfigDocument::new().to_xml_string(), "<Config />");
        Ok(())
    }

    #[test]
    fn set_reports_changes_and_remove_works() {
        let mut doc = ConfigDocument::new();
        assert!(doc.set("A", " 1 "));
        assert!(!doc.set("A", "1"));
        assert!(doc.remove("A"));
        assert!(!doc.remove("A"));
        assert!(!doc.contains("A"));
    }
}
