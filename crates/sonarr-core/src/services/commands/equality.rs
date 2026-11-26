//! Upstream `CommandEqualityComparer`: two commands are duplicates when they
//! are the same class and every property declared on that class (not on
//! `Command`) is equal; collections are compared as sets.
//!
//! Upstream's quirk is kept: the first property that is null on both sides
//! ends the comparison as *equal*.

use serde_json::Value;

use super::model::CommandBody;

/// Whether `y` duplicates `x`.
pub fn commands_equal(x: &CommandBody, y: &CommandBody) -> bool {
    if !x.name.eq_ignore_ascii_case(&y.name) {
        return false;
    }
    let Some(spec) = x.spec() else {
        // UnknownCommand declares SendUpdatesToClient, CompletionMessage
        // (constants) and ContractName (never set): null == null.
        return true;
    };
    for property in spec.declared {
        let xv = property_value(x, property);
        let yv = property_value(y, property);
        match (xv.is_null(), yv.is_null()) {
            (true, true) => return true,
            (true, false) | (false, true) => return false,
            _ => {}
        }
        let equal = match (&xv, &yv) {
            (Value::Array(xs), Value::Array(ys)) => {
                xs.iter()
                    .all(|a| ys.iter().any(|b| items_equal(property, a, b)))
                    && ys
                        .iter()
                        .all(|b| xs.iter().any(|a| items_equal(property, a, b)))
            }
            _ => xv == yv,
        };
        if !equal {
            return false;
        }
    }
    true
}

/// Element equality for collections: `BulkMoveSeries` compares by series id
/// and `ManualImportFile` by path, as their `Equals` overrides do.
fn items_equal(property: &str, a: &Value, b: &Value) -> bool {
    let key = match property {
        "series" => Some("seriesId"),
        "files" if a.is_object() || b.is_object() => Some("path"),
        _ => None,
    };
    match key {
        Some(key) => a.get(key) == b.get(key),
        None => a == b,
    }
}

fn property_value(body: &CommandBody, property: &str) -> Value {
    match property {
        "sendUpdatesToClient" => Value::Bool(body.send_updates_to_client()),
        "updateScheduledTask" => Value::Bool(body.update_scheduled_task()),
        "completionMessage" => body
            .completion_message()
            .map_or(Value::Null, |m| Value::String(m.into())),
        "requiresDiskAccess" => Value::Bool(body.requires_disk_access()),
        "isExclusive" => Value::Bool(body.is_exclusive()),
        "isLongRunning" => Value::Bool(body.is_long_running()),
        other => body
            .fields
            .get(other)
            .cloned()
            .or_else(|| {
                body.computed_fields()
                    .into_iter()
                    .find(|(k, _)| *k == other)
                    .map(|(_, v)| v)
            })
            .unwrap_or(Value::Null),
    }
}
