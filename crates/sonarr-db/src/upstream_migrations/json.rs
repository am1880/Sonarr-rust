//! A small order-preserving JSON model for porting upstream's data migrations.
//!
//! Upstream's migrations read JSON columns into `JObject` (Newtonsoft.Json) or
//! `JsonObject` (System.Text.Json), change a few properties and write the whole
//! document back. Both keep the document's property order and append new
//! properties at the end, and each writes numbers and strings in its own way.
//! `serde_json` (without `preserve_order`, which would change ordering for the
//! whole workspace) sorts object keys and normalises numbers, so the
//! migrations use this model instead:
//!
//! * [`parse`] keeps property order and the raw text of every number;
//! * [`to_newtonsoft_indented`] writes what `NzbDrone.Common.Serializer.Json
//!   .ToJson()` writes (`Formatting.Indented`, two spaces, `\n` line breaks as
//!   on Linux, integers as parsed, doubles in .NET round-trip format with a
//!   forced `.0`, Newtonsoft's default string escaping);
//! * [`to_stj_compact`] writes what System.Text.Json writes with
//!   `WriteIndented = false` and the default encoder (numbers keep their source
//!   text, non-ASCII and HTML-sensitive characters escaped as `\uXXXX`).

use std::fmt::Write as _;

/// Maximum nesting depth (Newtonsoft's and System.Text.Json's default is 64).
const MAX_DEPTH: usize = 64;

/// A parsed JSON value. Objects keep their property order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    /// The number's source text (or the text we generated for it).
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Object),
}

/// A JSON object: ordered properties.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Object(pub(crate) Vec<(String, Value)>);

impl Object {
    /// Exact (ordinal) lookup, as `JObject`'s indexer.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Exact lookup, mutable.
    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Set a property: replace the value in place if it exists, otherwise
    /// append it (`JObject[key] = value`).
    pub(crate) fn set(&mut self, key: &str, value: Value) {
        match self.get_mut(key) {
            Some(slot) => *slot = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }

    /// Remove a property by exact name.
    pub(crate) fn remove(&mut self, key: &str) {
        self.0.retain(|(k, _)| k != key);
    }

    /// Case-insensitive lookup (`JsonObject` created with
    /// `PropertyNameCaseInsensitive = true`). The first match wins.
    pub(crate) fn get_ci(&self, key: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// Case-insensitive set: replaces the value of the first matching
    /// property (keeping its spelling), otherwise appends.
    pub(crate) fn set_ci(&mut self, key: &str, value: Value) {
        match self.0.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            Some((_, slot)) => *slot = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }

    /// Case-insensitive removal.
    pub(crate) fn remove_ci(&mut self, key: &str) {
        if let Some(pos) = self.0.iter().position(|(k, _)| k.eq_ignore_ascii_case(key)) {
            self.0.remove(pos);
        }
    }
}

impl Value {
    /// An integer value.
    pub(crate) fn int(n: i64) -> Value {
        Value::Number(n.to_string())
    }

    /// The raw text if this is an integer literal (no fraction or exponent).
    pub(crate) fn as_integer(&self) -> Option<i64> {
        match self {
            Value::Number(raw) if is_integer_literal(raw) => raw.parse().ok(),
            _ => None,
        }
    }
}

fn is_integer_literal(raw: &str) -> bool {
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// A JSON syntax error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParseError(pub(crate) String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Parse a JSON document (trailing commas tolerated, as both upstream
/// serializers do in the configurations the migrations use).
pub(crate) fn parse(text: &str) -> Result<Value, ParseError> {
    let mut p = Parser {
        s: text.as_bytes(),
        text,
        i: 0,
    };
    p.ws();
    let v = p.value(0)?;
    p.ws();
    if p.i != p.s.len() {
        return Err(p.err("unexpected content after the JSON value"));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    text: &'a str,
    i: usize,
}

impl Parser<'_> {
    fn err(&self, msg: &str) -> ParseError {
        ParseError(format!("{msg} at offset {}", self.i))
    }

    fn ws(&mut self) {
        while let Some(b) = self.s.get(self.i) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn literal(&mut self, word: &str, v: Value) -> Result<Value, ParseError> {
        if self.s[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            Ok(v)
        } else {
            Err(self.err("invalid literal"))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, ParseError> {
        if depth > MAX_DEPTH {
            return Err(self.err("maximum nesting depth exceeded"));
        }
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => Err(self.err("unexpected character")),
            None => Err(self.err("unexpected end of input")),
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, ParseError> {
        self.i += 1;
        let mut props = Vec::new();
        loop {
            self.ws();
            match self.peek() {
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Value::Object(Object(props)));
                }
                Some(b'"') => {}
                _ => return Err(self.err("expected a property name")),
            }
            let key = self.string()?;
            self.ws();
            if self.peek() != Some(b':') {
                return Err(self.err("expected ':'"));
            }
            self.i += 1;
            self.ws();
            let v = self.value(depth + 1)?;
            props.push((key, v));
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {}
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, ParseError> {
        self.i += 1;
        let mut items = Vec::new();
        loop {
            self.ws();
            if self.peek() == Some(b']') {
                self.i += 1;
                return Ok(Value::Array(items));
            }
            items.push(self.value(depth + 1)?);
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {}
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        let int_start = self.i;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.i += 1;
        }
        let int_len = self.i - int_start;
        if int_len == 0 || (int_len > 1 && self.s[int_start] == b'0') {
            return Err(self.err("invalid number"));
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            let frac = self.i;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
            if self.i == frac {
                return Err(self.err("invalid number"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            let exp = self.i;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
            if self.i == exp {
                return Err(self.err("invalid number"));
            }
        }
        Ok(Value::Number(self.text[start..self.i].to_owned()))
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let digits = self
            .text
            .get(self.i..self.i + 4)
            .ok_or_else(|| self.err("truncated \\u escape"))?;
        let n = u32::from_str_radix(digits, 16).map_err(|_| self.err("invalid \\u escape"))?;
        self.i += 4;
        Ok(n)
    }

    fn string(&mut self) -> Result<String, ParseError> {
        self.i += 1; // opening quote
        let mut out = String::new();
        loop {
            let start = self.i;
            while let Some(b) = self.peek() {
                if b == b'"' || b == b'\\' || b < 0x20 {
                    break;
                }
                self.i += 1;
            }
            out.push_str(&self.text[start..self.i]);
            match self.peek() {
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 1;
                    let c = self.peek().ok_or_else(|| self.err("truncated escape"))?;
                    self.i += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi)
                                && self.s[self.i..].starts_with(b"\\u")
                            {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    self.i = save;
                                    0xFFFD
                                }
                            } else {
                                hi
                            };
                            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        }
                        _ => return Err(self.err("invalid escape")),
                    }
                }
                Some(_) => return Err(self.err("control character in string")),
                None => return Err(self.err("unterminated string")),
            }
        }
    }
}

// ------------------------------------------------------------ Newtonsoft

/// Serialise like `NzbDrone.Common.Serializer.Json.ToJson()` (Newtonsoft,
/// `Formatting.Indented`).
pub(crate) fn to_newtonsoft_indented(value: &Value) -> String {
    let mut out = String::new();
    write_newtonsoft(&mut out, value, 0);
    out
}

fn indent(out: &mut String, level: usize) {
    out.push('\n');
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_newtonsoft(out: &mut String, value: &Value, level: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(raw) => out.push_str(&newtonsoft_number(raw)),
        Value::String(s) => newtonsoft_string(out, s),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                indent(out, level + 1);
                write_newtonsoft(out, item, level + 1);
            }
            indent(out, level);
            out.push(']');
        }
        Value::Object(obj) => {
            if obj.0.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (n, (k, v)) in obj.0.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                indent(out, level + 1);
                newtonsoft_string(out, k);
                out.push_str(": ");
                write_newtonsoft(out, v, level + 1);
            }
            indent(out, level);
            out.push('}');
        }
    }
}

/// Newtonsoft reads integers as `long` (or `BigInteger`) and everything else
/// as `double`, and writes them back in that form.
fn newtonsoft_number(raw: &str) -> String {
    if is_integer_literal(raw) {
        return match raw.parse::<i64>() {
            Ok(n) => n.to_string(),
            // BigInteger: written back digit for digit.
            Err(_) => raw.to_owned(),
        };
    }
    match raw.parse::<f64>() {
        Ok(v) => newtonsoft_double(v),
        Err(_) => raw.to_owned(),
    }
}

/// A `double` as Newtonsoft writes it: .NET's shortest round-trip format
/// (`R`), plus `.0` when that has no decimal point or exponent.
pub(crate) fn newtonsoft_double(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let text = dotnet_round_trip(v);
    if text.contains(['.', 'E', 'e']) {
        text
    } else {
        text + ".0"
    }
}

/// .NET Core 3.0+ `double.ToString("R")`: the shortest representation that
/// round-trips, in scientific notation (`1E+15`, `1.5E-05`) when the decimal
/// exponent is at least 15 or below -4 (as .NET: `0.0001`, but `1E-05`).
fn dotnet_round_trip(v: f64) -> String {
    if v == 0.0 {
        return if v.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    let sci = format!("{v:e}"); // e.g. "1.5e-6", "-1e15"
    let (mantissa, exp) = match sci.split_once('e') {
        Some((m, e)) => (m.to_owned(), e.parse::<i32>().unwrap_or(0)),
        None => (sci.clone(), 0),
    };
    if !(-4..15).contains(&exp) {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{mantissa}E{sign}{:02}", exp.abs())
    } else {
        format!("{v}")
    }
}

fn newtonsoft_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}') => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Newtonsoft's `StringUtils.ToCamelCase` (used by
/// `CamelCasePropertyNamesContractResolver` for dictionary keys).
pub(crate) fn newtonsoft_camel_case(s: &str) -> String {
    let mut chars: Vec<char> = s.chars().collect();
    if chars.first().is_none_or(|c| !c.is_uppercase()) {
        return s.to_owned();
    }
    for i in 0..chars.len() {
        if i == 1 && !chars[i].is_uppercase() {
            break;
        }
        let has_next = i + 1 < chars.len();
        if i > 0 && has_next && !chars[i + 1].is_uppercase() {
            if is_separator(chars[i + 1]) {
                chars[i] = to_lower(chars[i]);
            }
            break;
        }
        chars[i] = to_lower(chars[i]);
    }
    chars.into_iter().collect()
}

fn is_separator(c: char) -> bool {
    // .NET char.IsSeparator: Unicode categories Zs, Zl and Zp.
    matches!(
        c,
        ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

fn to_lower(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

// ------------------------------------------------------------ System.Text.Json

/// Serialise like System.Text.Json with `WriteIndented = false` and the
/// default `JavaScriptEncoder`.
pub(crate) fn to_stj_compact(value: &Value) -> String {
    let mut out = String::new();
    write_stj(&mut out, value);
    out
}

fn write_stj(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        // A JsonElement-backed number is written with its source text.
        Value::Number(raw) => out.push_str(raw),
        Value::String(s) => stj_string(out, s),
        Value::Array(items) => {
            out.push('[');
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                write_stj(out, item);
            }
            out.push(']');
        }
        Value::Object(obj) => {
            out.push('{');
            for (n, (k, v)) in obj.0.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                stj_string(out, k);
                out.push(':');
                write_stj(out, v);
            }
            out.push('}');
        }
    }
}

fn stj_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            // Printable ASCII minus the HTML-sensitive characters the default
            // encoder refuses to emit literally.
            ' '..='~' if !matches!(c, '"' | '<' | '>' | '&' | '\'' | '+' | '`') => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{:04X}", unit);
                }
            }
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_and_number_text() {
        let v = parse(r#"{"b":1,"a":[1.50,2e3,-0],"c":{"z":null,"y":true}}"#).unwrap();
        assert_eq!(
            to_stj_compact(&v),
            r#"{"b":1,"a":[1.50,2e3,-0],"c":{"z":null,"y":true}}"#
        );
        assert_eq!(
            to_newtonsoft_indented(&v),
            "{\n  \"b\": 1,\n  \"a\": [\n    1.5,\n    2000.0,\n    0\n  ],\n  \"c\": {\n    \"z\": null,\n    \"y\": true\n  }\n}"
        );
    }

    #[test]
    fn empty_containers_and_trailing_commas() {
        let v = parse(r#"{"a":[],"b":{},"c":[1,],}"#).unwrap();
        assert_eq!(
            to_newtonsoft_indented(&v),
            "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1\n  ]\n}"
        );
    }

    #[test]
    fn rejects_invalid_json() {
        for bad in ["", "{", "{\"a\"}", "[1 2]", "eng/rum", "01", "{\"a\":1}x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let deep = "[".repeat(100) + &"]".repeat(100);
        assert!(parse(&deep).is_err());
    }

    #[test]
    fn string_escaping() {
        let v = Value::String("a+b <c> & 'd' \"e\" \u{e9} \u{1F600}\n\u{1}".to_owned());
        // `\uXXXX` built at run time to keep the escapes readable here.
        let u = |hex: &str| format!("{}u{hex}", '\\');
        let expected_stj = format!(
            "\"a{}b {}c{} {} {}d{} {}e{} {} {}{}{}n{}\"",
            u("002B"),
            u("003C"),
            u("003E"),
            u("0026"),
            u("0027"),
            u("0027"),
            u("0022"),
            u("0022"),
            u("00E9"),
            u("D83D"),
            u("DE00"),
            '\\',
            u("0001"),
        );
        assert_eq!(to_stj_compact(&v), expected_stj);
        let expected_newtonsoft = format!(
            "\"a+b <c> & 'd' \\\"e\\\" \u{e9} \u{1F600}\\n{}\"",
            u("0001")
        );
        assert_eq!(to_newtonsoft_indented(&v), expected_newtonsoft);
        let source = format!("\"{}{}{}\\/\"", u("00e9"), u("d83d"), u("de00"));
        let parsed = parse(&source).unwrap();
        assert_eq!(parsed, Value::String("\u{e9}\u{1F600}/".to_owned()));
    }

    #[test]
    fn doubles_like_dotnet() {
        assert_eq!(newtonsoft_double(2.0), "2.0");
        assert_eq!(newtonsoft_double(17.1), "17.1");
        assert_eq!(newtonsoft_double(0.0), "0.0");
        assert_eq!(newtonsoft_double(1e15), "1E+15");
        assert_eq!(newtonsoft_double(123456789012345.0), "123456789012345.0");
        assert_eq!(newtonsoft_double(0.000015), "1.5E-05");
        assert_eq!(newtonsoft_double(0.0001), "0.0001");
    }

    #[test]
    fn camel_case_like_newtonsoft() {
        for (input, expected) in [
            ("BaseUrl", "baseUrl"),
            ("baseUrl", "baseUrl"),
            ("URL", "url"),
            ("APIKey", "apiKey"),
            ("ID", "id"),
            ("I", "i"),
            ("", ""),
            ("Seed Criteria", "seed Criteria"),
        ] {
            assert_eq!(newtonsoft_camel_case(input), expected, "{input}");
        }
    }

    #[test]
    fn object_editing() {
        let Value::Object(mut o) = parse(r#"{"A":1,"b":2}"#).unwrap() else {
            panic!("object expected")
        };
        o.set("b", Value::int(3));
        o.set("c", Value::Null);
        assert_eq!(o.get_ci("a"), Some(&Value::int(1)));
        o.set_ci("a", Value::int(5));
        o.remove_ci("B");
        o.remove("c");
        assert_eq!(to_stj_compact(&Value::Object(o)), r#"{"A":5}"#);
    }
}
