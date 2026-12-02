use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub session_id: String,
    pub app: String,
    pub app_icon: Option<String>,
    pub device: String,
    pub events: Vec<Event>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    pub at_ms: u64,
    pub correlation_id: Option<String>,
    #[serde(flatten)]
    pub data: Data,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum Data {
    State {
        source: String,
        store: String,
        action: String,
        revision_before: u64,
        revision_after: u64,
        before: Value,
        after: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload: Option<Value>,
    },
    Network {
        method: String,
        path: String,
        status: Option<u16>,
        duration_ms: Option<u64>,
        response: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<NetworkResult>,
    },
    Js(Log),
    Native(Log),
}
pub const STATE_SOURCES: [(&str, &str); 3] = [
    ("zustand", "Zustand"),
    ("redux", "Redux"),
    ("jotai", "Jotai"),
];

pub fn state_source_label(source: &str) -> &str {
    STATE_SOURCES
        .iter()
        .find_map(|(key, label)| (*key == source).then_some(*label))
        .unwrap_or(source)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateTransition {
    pub source: String,
    pub store: String,
    pub action: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub before: Value,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub after: Value,
    #[serde(default, deserialize_with = "explicit_payload")]
    pub payload: Option<Value>,
    pub correlation_id: Option<String>,
}

fn explicit_payload<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkOutcome {
    Response,
    Failed,
    Cancelled,
    Disconnected,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkResult {
    pub at_ms: u64,
    pub outcome: NetworkOutcome,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Log {
    pub level: String,
    pub message: String,
    pub subsystem: Option<String>,
    #[serde(default)]
    pub args: Vec<Value>,
}

impl Event {
    pub fn network_status_at(
        &self,
        cursor: u64,
    ) -> Option<(Option<u16>, Option<u64>, Option<NetworkOutcome>)> {
        let Data::Network {
            status,
            duration_ms,
            result,
            ..
        } = &self.data
        else {
            return None;
        };
        Some(match result {
            Some(result) if result.at_ms > cursor => (None, None, None),
            Some(result) => (*status, *duration_ms, Some(result.outcome)),
            None => (*status, *duration_ms, None),
        })
    }

    pub fn log(&self, native: bool) -> Option<&Log> {
        match (&self.data, native) {
            (Data::Js(log), false) | (Data::Native(log), true) => Some(log),
            _ => None,
        }
    }
    pub fn related(&self, other: &Self) -> bool {
        self.id != other.id
            && self
                .correlation_id
                .as_ref()
                .is_some_and(|id| !id.trim().is_empty())
            && self.correlation_id == other.correlation_id
    }
}

/// One changed leaf between two state snapshots. `None` means the path is absent on that side.
#[derive(Debug, PartialEq)]
pub struct Change {
    pub path: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

/// Lists changed paths such as `cart.items[1].qty`. Arrays of different length are reported whole.
pub fn state_changes(before: &Value, after: &Value) -> Vec<Change> {
    fn walk(path: String, before: Option<&Value>, after: Option<&Value>, out: &mut Vec<Change>) {
        if before == after {
            return;
        }
        match (before, after) {
            (Some(Value::Object(left)), Some(Value::Object(right))) => {
                for key in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
                    let child = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    walk(child, left.get(key), right.get(key), out);
                }
            }
            (Some(Value::Array(left)), Some(Value::Array(right))) if left.len() == right.len() => {
                for (index, (old, new)) in left.iter().zip(right).enumerate() {
                    walk(format!("{path}[{index}]"), Some(old), Some(new), out);
                }
            }
            _ => out.push(Change {
                path: if path.is_empty() {
                    "state".into()
                } else {
                    path
                },
                before: before.cloned(),
                after: after.cloned(),
            }),
        }
    }
    let mut out = Vec::new();
    walk(String::new(), Some(before), Some(after), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn state_changes_report_nested_paths() {
        let before =
            json!({"cart": {"items": [{"qty": 2}, {"qty": 1}], "subtotal": 140.4}, "user": null});
        let after = json!({"cart": {"items": [{"qty": 1}, {"qty": 1}], "subtotal": 121.4}, "flag": true, "user": null});
        let paths: Vec<_> = state_changes(&before, &after)
            .into_iter()
            .map(|change| (change.path, change.before, change.after))
            .collect();
        assert_eq!(
            paths,
            [
                ("cart.items[0].qty".into(), Some(json!(2)), Some(json!(1))),
                (
                    "cart.subtotal".into(),
                    Some(json!(140.4)),
                    Some(json!(121.4))
                ),
                ("flag".into(), None, Some(json!(true))),
            ]
        );
    }

    #[test]
    fn state_changes_handle_scalars_and_resized_arrays() {
        assert!(state_changes(&json!(1), &json!(1)).is_empty());
        let scalar = state_changes(&json!(0), &json!(1));
        assert_eq!(scalar[0].path, "state");
        let resized = state_changes(&json!({"items": [1]}), &json!({"items": [1, 2]}));
        assert_eq!(resized.len(), 1);
        assert_eq!(resized[0].after, Some(json!([1, 2])));
    }
}
