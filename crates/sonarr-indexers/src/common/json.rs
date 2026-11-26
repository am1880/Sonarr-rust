//! Lenient JSON helpers: Newtonsoft-style value conversions for the JSON
//! tracker APIs (BroadcasTheNet, HDBits, FileList) and the `null`-as-default
//! deserialiser for stored settings.

use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

/// Deserialises `null` as the type's default (upstream settings JSON may
/// hold explicit nulls).
pub fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Case-insensitive property lookup (Newtonsoft matches names that way).
pub fn field<'a>(obj: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    obj.get(name).or_else(|| {
        obj.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    })
}

/// A number, or a string holding one; `None` for null/empty/invalid.
pub fn as_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => {
            let s = s.trim();
            s.parse::<i64>()
                .ok()
                .or_else(|| s.parse::<f64>().ok().map(|f| f as i64))
        }
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

pub fn as_i32(value: Option<&Value>) -> Option<i32> {
    as_i64(value).and_then(|v| i32::try_from(v).ok())
}

/// A string, or a number/bool rendered as one; `None` for null.
pub fn as_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "True" } else { "False" }.to_string()),
        _ => None,
    }
}

/// A bool, or `0`/`1` / `"true"`/`"1"`.
pub fn as_bool(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => {
            let s = s.trim();
            s.eq_ignore_ascii_case("true") || s.parse::<i64>().is_ok_and(|v| v != 0)
        }
        _ => false,
    }
}

/// Upstream `$"tt{id:D7}"` for a numeric IMDb id.
pub fn format_imdb(id: i64) -> String {
    format!("tt{id:07}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_values() {
        let v: Value = serde_json::json!({"A": "12", "b": 3, "c": "x"});
        let obj = v.as_object().unwrap();
        assert_eq!(as_i64(field(obj, "a")), Some(12));
        assert_eq!(as_string(field(obj, "B")).as_deref(), Some("3"));
        assert_eq!(as_i64(field(obj, "c")), None);
        assert!(as_bool(Some(&serde_json::json!(1))));
        assert!(!as_bool(Some(&serde_json::json!(0))));
        assert_eq!(format_imdb(1234), "tt0001234");
    }
}
