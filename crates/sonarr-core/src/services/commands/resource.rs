//! Upstream `Sonarr.Api.V3/Commands/CommandResource.cs` as JSON, built here
//! so the runtime can broadcast command updates without the API crate.
//! The API's `GET /command` uses the same function.

use serde_json::{Map, Value};

use super::model::{format_utc, split_camel_case, CommandModel};

/// `UserAgentParser.SimplifyUserAgent`: browser agents are dropped.
pub fn simplify_user_agent(agent: Option<&str>) -> Option<String> {
    match agent {
        None => None,
        Some(a) if a.starts_with("Mozilla/5.0") => None,
        Some(a) => Some(a.to_string()),
    }
}

/// A .NET `TimeSpan` in its `c` format; negative spans get a leading `-`.
pub fn format_timespan(delta: chrono::TimeDelta) -> String {
    let negative = delta < chrono::TimeDelta::zero();
    let abs = delta.abs().to_std().unwrap_or_default();
    let text = crate::serde_helpers::timespan::format(&abs);
    if negative {
        format!("-{text}")
    } else {
        text
    }
}

/// The `CommandResource` JSON of a command (camelCase, nulls omitted).
pub fn command_resource_json(model: &CommandModel) -> Value {
    let mut out = Map::new();
    if model.id.get() != 0 {
        out.insert("id".into(), Value::from(model.id.get()));
    }
    out.insert("name".into(), Value::String(model.name.clone()));
    out.insert(
        "commandName".into(),
        Value::String(split_camel_case(&model.name)),
    );
    if let Some(message) = &model.message {
        out.insert("message".into(), Value::String(message.clone()));
    }
    out.insert("body".into(), model.body.to_json());
    out.insert(
        "priority".into(),
        Value::String(model.priority.as_str().into()),
    );
    out.insert("status".into(), Value::String(model.status.as_str().into()));
    out.insert("result".into(), Value::String(model.result.as_str().into()));
    out.insert("queued".into(), Value::String(format_utc(&model.queued_at)));
    if let Some(t) = &model.started_at {
        out.insert("started".into(), Value::String(format_utc(t)));
    }
    if let Some(t) = &model.ended_at {
        out.insert("ended".into(), Value::String(format_utc(t)));
    }
    if let Some(d) = model.duration {
        out.insert("duration".into(), Value::String(format_timespan(d)));
    }
    if let Some(e) = &model.exception {
        out.insert("exception".into(), Value::String(e.clone()));
    }
    out.insert(
        "trigger".into(),
        Value::String(model.trigger.as_str().into()),
    );
    if let Some(agent) = simplify_user_agent(model.body.client_user_agent.as_deref()) {
        out.insert("clientUserAgent".into(), Value::String(agent));
    }
    if let Some(t) = model.started_at.or(model.ended_at) {
        out.insert("stateChangeTime".into(), Value::String(format_utc(&t)));
    }
    out.insert(
        "sendUpdatesToClient".into(),
        Value::Bool(model.body.send_updates_to_client()),
    );
    out.insert(
        "updateScheduledTask".into(),
        Value::Bool(model.body.update_scheduled_task()),
    );
    if let Some(t) = &model.body.last_execution_time {
        out.insert("lastExecutionTime".into(), Value::String(format_utc(t)));
    }
    Value::Object(out)
}
