//! Minimal XML-RPC encoder / decoder (upstream `XmlRpcRequestBuilder` plus
//! the response handling in `RTorrentProxy`), built on quick-xml.

use base64::Engine;
use quick_xml::events::Event;
use quick_xml::Reader;

/// An XML-RPC request parameter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Param {
    String(String),
    Base64(Vec<u8>),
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
pub(crate) enum Value {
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
    /// Upstream `GetStringValue`: the `<string>` content, `None` when blank
    /// or not a string. Untyped values are strings in XML-RPC.
    pub(crate) fn as_string(&self) -> Option<&str> {
        match self {
            Value::String(s) if !s.trim().is_empty() => Some(s),
            _ => None,
        }
    }

    /// Upstream `GetLongValue` / `GetIntValue`: integer content, 0 when not
    /// an integer.
    pub(crate) fn as_i64(&self) -> i64 {
        match self {
            Value::Int(i) => *i,
            Value::Bool(b) => i64::from(*b),
            _ => 0,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    fn member(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Struct(members) => members.iter().find(|(n, _)| n == name).map(|(_, v)| v),
            _ => None,
        }
    }

    /// First string found in a depth-first walk (upstream
    /// `Descendants("string").FirstOrDefault()`).
    pub(crate) fn first_string(&self) -> Option<&str> {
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
pub(crate) enum Response {
    Params(Vec<Value>),
    Fault { code: i64, message: String },
}

fn escape(s: &str) -> String {
    quick_xml::escape::escape(s).into_owned()
}

/// Encodes a `methodCall` document.
pub(crate) fn encode_call(method: &str, params: &[Param]) -> String {
    let mut body = String::from("<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\n");
    body.push_str("<methodCall>\n  <methodName>");
    body.push_str(&escape(method));
    body.push_str("</methodName>\n");

    if !params.is_empty() {
        body.push_str("  <params>\n");
        for p in params {
            body.push_str("    <param>\n      <value>");
            match p {
                Param::String(s) => {
                    body.push_str("<string>");
                    body.push_str(&escape(s));
                    body.push_str("</string>");
                }
                Param::Base64(bytes) => {
                    body.push_str("<base64>");
                    body.push_str(&base64::engine::general_purpose::STANDARD.encode(bytes));
                    body.push_str("</base64>");
                }
            }
            body.push_str("</value>\n    </param>\n");
        }
        body.push_str("  </params>\n");
    }

    body.push_str("</methodCall>");
    body
}

/// A light XML tree, enough for XML-RPC responses.
#[derive(Debug, Default)]
struct Node {
    name: String,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }
}

fn parse_tree(xml: &str) -> Result<Node, String> {
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<Node> = vec![Node::default()];

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                stack.push(Node {
                    name,
                    ..Node::default()
                });
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Node {
                        name,
                        ..Node::default()
                    });
                }
            }
            Ok(Event::End(_)) => {
                let node = stack.pop().ok_or("unbalanced xml")?;
                let parent = stack.last_mut().ok_or("unbalanced xml")?;
                parent.children.push(node);
            }
            Ok(Event::Text(t)) => {
                let text = t.unescape().map_err(|e| e.to_string())?;
                if let Some(node) = stack.last_mut() {
                    node.text.push_str(&text);
                }
            }
            Ok(Event::CData(t)) => {
                if let Some(node) = stack.last_mut() {
                    node.text.push_str(&String::from_utf8_lossy(&t));
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
    }

    if stack.len() != 1 {
        return Err("unexpected end of xml".to_string());
    }
    stack.pop().ok_or_else(|| "empty xml".to_string())
}

fn decode_value(node: &Node) -> Value {
    let Some(typed) = node.children.first() else {
        // Untyped value: a string.
        return Value::String(node.text.clone());
    };

    let text = typed.text.trim();
    match typed.name.as_str() {
        "string" => Value::String(typed.text.clone()),
        "i4" | "i8" | "int" => text.parse().map(Value::Int).unwrap_or(Value::Int(0)),
        "boolean" => Value::Bool(text == "1" || text.eq_ignore_ascii_case("true")),
        "double" => text
            .parse()
            .map(Value::Double)
            .unwrap_or(Value::Double(0.0)),
        "base64" => base64::engine::general_purpose::STANDARD
            .decode(text.split_whitespace().collect::<String>())
            .map(Value::Base64)
            .unwrap_or(Value::Base64(Vec::new())),
        "dateTime.iso8601" => Value::DateTime(text.to_string()),
        "array" => Value::Array(
            typed
                .child("data")
                .map(|data| {
                    data.children
                        .iter()
                        .filter(|c| c.name == "value")
                        .map(decode_value)
                        .collect()
                })
                .unwrap_or_default(),
        ),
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
        "nil" => Value::Nil,
        _ => Value::String(typed.text.clone()),
    }
}

/// Decodes a `methodResponse` document.
pub(crate) fn decode_response(xml: &str) -> Result<Response, String> {
    let root = parse_tree(xml)?;
    let response = root
        .child("methodResponse")
        .ok_or_else(|| "missing methodResponse".to_string())?;

    if let Some(fault) = response.child("fault") {
        let value = fault.child("value").map(decode_value).unwrap_or(Value::Nil);
        let code = value.member("faultCode").map(Value::as_i64).unwrap_or(0);
        let message = value
            .member("faultString")
            .and_then(Value::as_string)
            .unwrap_or_default()
            .to_string();
        return Ok(Response::Fault { code, message });
    }

    let params = response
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
    fn encodes_call() {
        let body = encode_call(
            "load.raw_start",
            &[
                Param::from(""),
                Param::Base64(vec![1, 2, 3]),
                Param::from("d.custom1.set=tv&<x>"),
            ],
        );
        assert!(body.contains("<methodName>load.raw_start</methodName>"));
        assert!(body.contains("<value><string></string></value>"));
        assert!(body.contains("<value><base64>AQID</base64></value>"));
        assert!(body.contains("<string>d.custom1.set=tv&amp;&lt;x&gt;</string>"));
    }

    #[test]
    fn decodes_params() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<methodResponse><params><param><value><array><data>
<value><array><data><value><string>a&amp;b</string></value><value><i8>42</i8></value><value>plain</value></data></array></value>
</data></array></value></param></params></methodResponse>"#;
        let Response::Params(params) = decode_response(xml).unwrap() else {
            panic!("expected params");
        };
        let outer = params[0].as_array().unwrap();
        let inner = outer[0].as_array().unwrap();
        assert_eq!(inner[0].as_string(), Some("a&b"));
        assert_eq!(inner[1].as_i64(), 42);
        assert_eq!(inner[2].as_string(), Some("plain"));
    }

    #[test]
    fn decodes_fault() {
        let xml = r#"<?xml version="1.0"?><methodResponse><fault><value><struct>
<member><name>faultCode</name><value><i4>-506</i4></value></member>
<member><name>faultString</name><value><string>Method 'x' not defined</string></value></member>
</struct></value></fault></methodResponse>"#;
        assert_eq!(
            decode_response(xml).unwrap(),
            Response::Fault {
                code: -506,
                message: "Method 'x' not defined".to_string()
            }
        );
    }
}
