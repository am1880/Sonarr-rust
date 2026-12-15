//! A minimal XML-RPC encoder / decoder (upstream `XmlRpcRequestBuilder`
//! plus the `XDocument` response handling in `RTorrentProxy` and
//! `Aria2Proxy`), built on quick-xml.

use base64::Engine as _;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesRef, Event};
use quick_xml::Reader;

use crate::DownloadClientError;

/// A request parameter (the argument types upstream's builder supports).
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    String(String),
    /// An `<array>` of strings.
    StringList(Vec<String>),
    Int(i32),
    Base64(Vec<u8>),
    /// A `<struct>` with untyped (string) member values.
    Struct(Vec<(String, String)>),
}

impl From<&str> for Param {
    fn from(s: &str) -> Self {
        Param::String(s.to_string())
    }
}

impl From<String> for Param {
    fn from(s: String) -> Self {
        Param::String(s)
    }
}

/// A decoded XML-RPC value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    String(String),
    Int(i64),
    Bool(bool),
    Double(f64),
    Base64(Vec<u8>),
    DateTime(String),
    Array(Vec<Value>),
    Struct(Vec<(String, Value)>),
    Nil,
}

impl Value {
    /// The `<string>` content (untyped values are strings in XML-RPC).
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    /// Upstream rTorrent `GetStringValue`: the string content, `None` when
    /// blank or not a string.
    pub fn non_blank_str(&self) -> Option<&str> {
        self.as_str().filter(|s| !s.trim().is_empty())
    }

    /// The value as text: strings as-is, scalars formatted.
    pub fn to_text(&self) -> Option<String> {
        match self {
            Value::String(s) | Value::DateTime(s) => Some(s.clone()),
            Value::Int(i) => Some(i.to_string()),
            Value::Double(d) => Some(d.to_string()),
            Value::Bool(b) => Some(if *b { "1" } else { "0" }.to_string()),
            _ => None,
        }
    }

    /// Integer content; booleans count as 0/1 and numeric strings parse.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Bool(b) => Some(i64::from(*b)),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    /// Upstream rTorrent `GetLongValue` / `GetIntValue`: the `<i4>`/`<i8>`
    /// content, 0 when the value is not an integer.
    pub fn int_value(&self) -> i64 {
        match self {
            Value::Int(i) => *i,
            Value::Bool(b) => i64::from(*b),
            _ => 0,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    /// A direct struct member.
    pub fn member(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Struct(members) => members.iter().find(|(k, _)| k == name).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Depth-first search for a struct member called `name` (upstream
    /// `Descendants("member")`).
    pub fn find_member(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Struct(members) => members.iter().find_map(|(k, v)| {
                if k == name {
                    Some(v)
                } else {
                    v.find_member(name)
                }
            }),
            Value::Array(items) => items.iter().find_map(|v| v.find_member(name)),
            _ => None,
        }
    }

    /// First string in a depth-first walk (upstream
    /// `Descendants("string").FirstOrDefault()`).
    pub fn first_string(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            Value::Array(items) => items.iter().find_map(Value::first_string),
            Value::Struct(members) => members.iter().find_map(|(_, v)| v.first_string()),
            _ => None,
        }
    }
}

/// A decoded `methodResponse`.
#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Params(Vec<Value>),
    Fault(Fault),
}

impl Response {
    /// The first parameter (`Nil` when there is none), or the fault.
    pub fn into_value(self) -> Result<Value, Fault> {
        match self {
            Response::Params(params) => Ok(params.into_iter().next().unwrap_or(Value::Nil)),
            Response::Fault(fault) => Err(fault),
        }
    }
}

/// An XML-RPC fault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub code: i64,
    pub message: String,
}

fn escape(text: &str) -> String {
    quick_xml::escape::escape(text).into_owned()
}

fn encode_param(param: &Param) -> String {
    let inner = match param {
        Param::String(s) => format!("<string>{}</string>", escape(s)),
        Param::StringList(items) => {
            let values: String = items
                .iter()
                .map(|s| format!("<value><string>{}</string></value>", escape(s)))
                .collect();
            if values.is_empty() {
                "<array><data /></array>".to_string()
            } else {
                format!("<array><data>{values}</data></array>")
            }
        }
        Param::Int(i) => format!("<int>{i}</int>"),
        Param::Base64(bytes) => format!(
            "<base64>{}</base64>",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ),
        Param::Struct(members) => {
            let members: String = members
                .iter()
                .map(|(k, v)| {
                    format!(
                        "<member><name>{}</name><value>{}</value></member>",
                        escape(k),
                        escape(v)
                    )
                })
                .collect();
            if members.is_empty() {
                "<struct />".to_string()
            } else {
                format!("<struct>{members}</struct>")
            }
        }
    };
    format!("<value>{inner}</value>")
}

/// Encodes a `methodCall` document.
pub fn encode_call(method: &str, params: &[Param]) -> String {
    let mut body = String::from("<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>");
    body.push_str("<methodCall><methodName>");
    body.push_str(&escape(method));
    body.push_str("</methodName>");
    if !params.is_empty() {
        body.push_str("<params>");
        for p in params {
            body.push_str("<param>");
            body.push_str(&encode_param(p));
            body.push_str("</param>");
        }
        body.push_str("</params>");
    }
    body.push_str("</methodCall>");
    body
}

/// A tiny element tree.
#[derive(Debug, Default)]
struct Element {
    name: String,
    text: String,
    children: Vec<Element>,
}

impl Element {
    fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }
}

fn parse_error(e: impl std::fmt::Display) -> DownloadClientError {
    DownloadClientError::Parse(format!("Invalid XML-RPC response: {e}"))
}

/// The text a `&name;` or `&#n;` reference stands for. Since quick-xml 0.38
/// references arrive as their own events rather than inside the text. Only
/// the five predefined entities are known; anything else is an error, as it
/// was when the whole text was unescaped at once.
fn resolve_reference(reference: &BytesRef<'_>) -> Result<String, DownloadClientError> {
    if let Some(ch) = reference.resolve_char_ref().map_err(parse_error)? {
        return Ok(ch.to_string());
    }
    let name: &str = reference;
    resolve_predefined_entity(name)
        .map(str::to_string)
        .ok_or_else(|| parse_error(format!("undeclared entity '{name}'")))
}

/// Parses `xml` and returns its root element.
fn parse_tree(xml: &str) -> Result<Element, DownloadClientError> {
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<Element> = vec![Element::default()];
    loop {
        match reader.read_event().map_err(parse_error)? {
            Event::Start(e) => stack.push(Element {
                name: e.local_name().as_ref().to_string(),
                ..Default::default()
            }),
            Event::Empty(e) => {
                let el = Element {
                    name: e.local_name().as_ref().to_string(),
                    ..Default::default()
                };
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(el);
                }
            }
            Event::End(_) => {
                let el = stack.pop().ok_or_else(|| parse_error("unbalanced"))?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => return Err(parse_error("unbalanced")),
                }
            }
            Event::Text(t) => {
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&t);
                }
            }
            Event::GeneralRef(r) => {
                let text = resolve_reference(&r)?;
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&text);
                }
            }
            Event::CData(t) => {
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&t);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return Err(parse_error("unexpected end of document"));
    }
    stack
        .pop()
        .and_then(|doc| doc.children.into_iter().next())
        .ok_or_else(|| parse_error("empty document"))
}

fn decode_value(value: &Element) -> Value {
    let Some(typed) = value.children.first() else {
        // Untyped value: a string.
        return Value::String(value.text.clone());
    };
    let text = typed.text.trim();
    match typed.name.as_str() {
        "string" => Value::String(typed.text.clone()),
        "int" | "i4" | "i8" => text.parse().map(Value::Int).unwrap_or(Value::Nil),
        "boolean" => Value::Bool(text == "1" || text.eq_ignore_ascii_case("true")),
        "double" => text.parse().map(Value::Double).unwrap_or(Value::Nil),
        "base64" => base64::engine::general_purpose::STANDARD
            .decode(text.split_whitespace().collect::<String>())
            .map(Value::Base64)
            .unwrap_or(Value::Nil),
        "dateTime.iso8601" => Value::DateTime(text.to_string()),
        "struct" => Value::Struct(
            typed
                .children
                .iter()
                .filter(|m| m.name == "member")
                .filter_map(|m| {
                    let name = m.child("name")?.text.clone();
                    let value = m.child("value").map(decode_value).unwrap_or(Value::Nil);
                    Some((name, value))
                })
                .collect(),
        ),
        "array" => Value::Array(
            typed
                .child("data")
                .map(|d| {
                    d.children
                        .iter()
                        .filter(|v| v.name == "value")
                        .map(decode_value)
                        .collect()
                })
                .unwrap_or_default(),
        ),
        "nil" => Value::Nil,
        _ => Value::String(typed.text.clone()),
    }
}

/// Decodes a `methodResponse` document.
pub fn decode_response(xml: &str) -> Result<Response, DownloadClientError> {
    let root = parse_tree(xml)?;
    if root.name != "methodResponse" {
        return Err(parse_error("missing methodResponse"));
    }
    if let Some(fault) = root.child("fault") {
        let value = fault.child("value").map(decode_value).unwrap_or(Value::Nil);
        return Ok(Response::Fault(Fault {
            code: value
                .member("faultCode")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            message: value
                .member("faultString")
                .and_then(Value::to_text)
                .unwrap_or_default(),
        }));
    }
    let params = root
        .child("params")
        .map(|params| {
            params
                .children
                .iter()
                .filter(|p| p.name == "param")
                .filter_map(|p| p.child("value"))
                .map(decode_value)
                .collect()
        })
        .unwrap_or_default();
    Ok(Response::Params(params))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_entity_and_character_references() {
        let root = parse_tree("<v><string>a &amp; b &#60;c&#x3E;</string></v>").unwrap();
        assert_eq!(root.child("string").unwrap().text, "a & b <c>");
        assert!(parse_tree("<v>&nbsp;</v>").is_err());
    }

    #[test]
    fn encodes_call() {
        let xml = encode_call(
            "aria2.addUri",
            &[
                Param::from("token:a<b"),
                Param::StringList(vec!["magnet:?xt=1&b=2".into()]),
                Param::Int(3),
                Param::Base64(vec![1, 2, 3]),
                Param::Struct(vec![("dir".into(), "/x".into())]),
                Param::StringList(vec![]),
                Param::from(""),
            ],
        );
        assert!(xml.contains("<methodName>aria2.addUri</methodName>"));
        assert!(xml.contains("<value><string>token:a&lt;b</string></value>"));
        assert!(xml.contains(
            "<value><array><data><value><string>magnet:?xt=1&amp;b=2</string></value></data></array></value>"
        ));
        assert!(xml.contains("<value><int>3</int></value>"));
        assert!(xml.contains("<value><base64>AQID</base64></value>"));
        assert!(xml.contains("<struct><member><name>dir</name><value>/x</value></member></struct>"));
        assert!(xml.contains("<array><data /></array>"));
        assert!(xml.contains("<value><string></string></value>"));
    }

    #[test]
    fn decodes_params() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<methodResponse><params><param><value><array><data>
<value><array><data><value><string>a&amp;b</string></value><value><i8>42</i8></value><value>plain</value><value><boolean>true</boolean></value></data></array></value>
</data></array></value></param></params></methodResponse>"#;
        let Response::Params(params) = decode_response(xml).unwrap() else {
            panic!("expected params");
        };
        let outer = params[0].as_array().unwrap();
        let inner = outer[0].as_array().unwrap();
        assert_eq!(inner[0].non_blank_str(), Some("a&b"));
        assert_eq!(inner[1].int_value(), 42);
        assert_eq!(inner[2].as_str(), Some("plain"));
        assert_eq!(inner[3].int_value(), 1);
        assert_eq!(inner[0].int_value(), 0);
    }

    #[test]
    fn decodes_structs() {
        let ok = r#"<?xml version="1.0" encoding="UTF-8"?>
<methodResponse><params><param><value><struct>
<member><name>gid</name><value><string>abc</string></value></member>
<member><name>n</name><value><int>5</int></value></member>
<member><name>bare</name><value>text</value></member>
<member><name>list</name><value><array><data><value><struct><member><name>deep</name><value>d</value></member></struct></value></data></array></value></member>
</struct></value></param></params></methodResponse>"#;
        let value = decode_response(ok).unwrap().into_value().unwrap();
        assert_eq!(value.member("gid").and_then(Value::as_str), Some("abc"));
        assert_eq!(value.member("n").and_then(Value::as_i64), Some(5));
        assert_eq!(
            value.member("n").and_then(Value::to_text).as_deref(),
            Some("5")
        );
        assert_eq!(value.member("bare").and_then(Value::as_str), Some("text"));
        assert_eq!(value.find_member("deep").and_then(Value::as_str), Some("d"));
        assert_eq!(value.first_string(), Some("abc"));
    }

    #[test]
    fn decodes_faults_and_rejects_garbage() {
        let fault = r#"<?xml version="1.0"?><methodResponse><fault><value><struct>
<member><name>faultCode</name><value><i4>-506</i4></value></member>
<member><name>faultString</name><value><string>Method 'x' not defined</string></value></member>
</struct></value></fault></methodResponse>"#;
        assert_eq!(
            decode_response(fault).unwrap(),
            Response::Fault(Fault {
                code: -506,
                message: "Method 'x' not defined".to_string()
            })
        );
        assert!(decode_response("<html/>").is_err());
        assert!(decode_response("not xml <").is_err());
        assert!(decode_response("").is_err());
    }
}
