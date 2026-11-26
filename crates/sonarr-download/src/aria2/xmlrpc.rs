//! A minimal XML-RPC encoder / decoder (upstream `XmlRpcRequestBuilder` and
//! the `XDocument` handling in `Aria2Proxy`).

use base64::Engine as _;
use quick_xml::events::Event;
use quick_xml::Reader;

use crate::DownloadClientError;

/// A request parameter (the argument types upstream's builder supports).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Param {
    String(String),
    StringList(Vec<String>),
    Int(i32),
    Base64(Vec<u8>),
    Struct(Vec<(String, String)>),
}

/// A decoded XML-RPC value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    String(String),
    Int(i64),
    Bool(bool),
    Double(f64),
    Base64(Vec<u8>),
    Struct(Vec<(String, Value)>),
    Array(Vec<Value>),
    Nil,
}

impl Value {
    /// The value as text (strings as-is, numbers formatted).
    pub(crate) fn as_string(&self) -> Option<String> {
        match self {
            Value::String(s) => Some(s.clone()),
            Value::Int(i) => Some(i.to_string()),
            Value::Double(d) => Some(d.to_string()),
            Value::Bool(b) => Some(if *b { "1" } else { "0" }.to_string()),
            _ => None,
        }
    }

    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    pub(crate) fn member(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Struct(members) => members.iter().find(|(k, _)| k == name).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Depth-first search for a struct member called `name` (upstream
    /// `Descendants("member")`).
    pub(crate) fn find_member(&self, name: &str) -> Option<&Value> {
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
pub(crate) fn encode_call(method: &str, params: &[Param]) -> String {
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

fn parse_tree(xml: &str) -> Result<Element, DownloadClientError> {
    let err = |e: String| DownloadClientError::Parse(format!("Invalid XML-RPC response: {e}"));
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<Element> = vec![Element::default()];
    loop {
        match reader.read_event().map_err(|e| err(e.to_string()))? {
            Event::Start(e) => stack.push(Element {
                name: String::from_utf8_lossy(e.local_name().as_ref()).into_owned(),
                ..Default::default()
            }),
            Event::Empty(e) => {
                let el = Element {
                    name: String::from_utf8_lossy(e.local_name().as_ref()).into_owned(),
                    ..Default::default()
                };
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(el);
                }
            }
            Event::End(_) => {
                let el = stack.pop().ok_or_else(|| err("unbalanced".into()))?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => return Err(err("unbalanced".into())),
                }
            }
            Event::Text(t) => {
                let text = t.unescape().map_err(|e| err(e.to_string()))?;
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&text);
                }
            }
            Event::CData(t) => {
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&String::from_utf8_lossy(&t));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return Err(err("unexpected end of document".into()));
    }
    stack
        .pop()
        .and_then(|root| root.children.into_iter().next())
        .ok_or_else(|| err("empty document".into()))
}

fn decode_value(value: &Element) -> Value {
    let Some(typed) = value.children.first() else {
        return Value::String(value.text.clone());
    };
    let text = typed.text.as_str();
    match typed.name.as_str() {
        "string" => Value::String(text.to_string()),
        "int" | "i4" | "i8" => text.trim().parse().map(Value::Int).unwrap_or(Value::Nil),
        "boolean" => Value::Bool(text.trim() == "1"),
        "double" => text.trim().parse().map(Value::Double).unwrap_or(Value::Nil),
        "base64" => base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .map(Value::Base64)
            .unwrap_or(Value::Nil),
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
        _ => Value::String(text.to_string()),
    }
}

/// An XML-RPC fault (upstream `Aria2Fault`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fault {
    pub code: i64,
    pub message: String,
}

/// Decodes a `methodResponse` into its single value, or its fault.
pub(crate) fn decode_response(xml: &str) -> Result<Result<Value, Fault>, DownloadClientError> {
    let root = parse_tree(xml)?;
    if root.name != "methodResponse" {
        return Err(DownloadClientError::Parse(
            "Invalid XML-RPC response: missing methodResponse".into(),
        ));
    }
    if let Some(fault) = root.child("fault") {
        let value = fault.child("value").map(decode_value).unwrap_or(Value::Nil);
        return Ok(Err(Fault {
            code: value
                .member("faultCode")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            message: value
                .member("faultString")
                .and_then(Value::as_string)
                .unwrap_or_default(),
        }));
    }
    let value = root
        .child("params")
        .and_then(|p| p.child("param"))
        .and_then(|p| p.child("value"))
        .map(decode_value)
        .unwrap_or(Value::Nil);
    Ok(Ok(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_call() {
        let xml = encode_call(
            "aria2.addUri",
            &[
                Param::String("token:a<b".into()),
                Param::StringList(vec!["magnet:?xt=1&b=2".into()]),
                Param::Int(3),
                Param::Base64(vec![1, 2, 3]),
                Param::Struct(vec![("dir".into(), "/x".into())]),
                Param::StringList(vec![]),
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
    }

    #[test]
    fn decodes_values_and_faults() {
        let ok = r#"<?xml version="1.0" encoding="UTF-8"?>
<methodResponse><params><param><value><struct>
<member><name>gid</name><value><string>abc</string></value></member>
<member><name>n</name><value><int>5</int></value></member>
<member><name>bare</name><value>text</value></member>
<member><name>list</name><value><array><data><value><string>x</string></value></data></array></value></member>
</struct></value></param></params></methodResponse>"#;
        let value = decode_response(ok).unwrap().unwrap();
        assert_eq!(
            value.member("gid").and_then(Value::as_string).as_deref(),
            Some("abc")
        );
        assert_eq!(value.member("n").and_then(Value::as_i64), Some(5));
        assert_eq!(
            value.member("bare").and_then(Value::as_string).as_deref(),
            Some("text")
        );
        assert_eq!(
            value
                .member("list")
                .and_then(Value::as_array)
                .map(|a| a.len()),
            Some(1)
        );

        let fault = r#"<?xml version="1.0"?><methodResponse><fault><value><struct>
<member><name>faultCode</name><value><int>1</int></value></member>
<member><name>faultString</name><value><string>Unauthorized</string></value></member>
</struct></value></fault></methodResponse>"#;
        let fault = decode_response(fault).unwrap().unwrap_err();
        assert_eq!(fault.code, 1);
        assert_eq!(fault.message, "Unauthorized");

        assert!(decode_response("<html/>").is_err());
        assert!(decode_response("not xml <").is_err());
    }
}
