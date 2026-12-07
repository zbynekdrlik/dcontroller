//! Rig services under the common contract (dcontroller #197, airuleset
//! rules/av-rig-services.md): `GET /api/status` {app, version, run_id,
//! health, problems, ...}, `GET`/`PUT /api/config` with an ETag, `GET
//! /api/schema` (JSON Schema) and `GET /api/sources` (picker lists). The
//! server reads them, the Map shows them; both sides share these types and
//! the change list a save confirms and logs.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The status fields the contract names; every other field of a status is
/// the service's own and is shown as it is.
pub const CONTRACT_FIELDS: [&str; 5] = ["app", "version", "run_id", "health", "problems"];

/// `GET /api/services`: one configured service as last read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    /// `host:port` as the box's config names it: its id in the API.
    pub id: String,
    /// The host part of `id`: what the Map matches a box against.
    pub host: String,
    pub app: Option<String>,
    pub version: Option<String>,
    pub run_id: Option<String>,
    /// The service's own judgement, `ok`, `warn` or `bad`; never derived
    /// here. `None` when its status names none.
    pub health: Option<String>,
    pub problems: Vec<String>,
    /// The whole status as the service gave it (`null` before an answer).
    pub status: Value,
    /// Seconds since its last answer; `None`: never.
    pub age_s: Option<i64>,
    /// Why the last asks failed; `None` while it answers.
    pub error: Option<String>,
}

/// What [`Service::state`] says before the reader asked it once.
pub const NOT_ASKED: &str = "not asked yet";

impl Service {
    /// Its state for the Map: `ok`, `warn`, `bad` as the service says, or
    /// `unknown`; with its first problem (or why there is none). A service
    /// that stopped answering is `bad`: that is no threshold, it is gone.
    pub fn state(&self) -> (&'static str, String) {
        if let Some(e) = &self.error {
            if self.age_s.is_none() && e == NOT_ASKED {
                return ("unknown", NOT_ASKED.to_owned());
            }
            return ("bad", format!("no answer: {e}"));
        }
        let first = self.problems.first().cloned();
        match self.health.as_deref() {
            Some("ok") => ("ok", first.unwrap_or_else(|| "ok".to_owned())),
            Some("warn") => ("warn", first.unwrap_or_else(|| "warn".to_owned())),
            Some("bad") => ("bad", first.unwrap_or_else(|| "bad".to_owned())),
            Some(other) => (
                "unknown",
                format!("health \"{other}\" is not ok, warn or bad"),
            ),
            None => ("unknown", "its status names no health".to_owned()),
        }
    }

    /// Its name on the Map: the app it says it is, else its id.
    pub fn name(&self) -> String {
        self.app.clone().unwrap_or_else(|| self.id.clone())
    }

    /// The status fields beyond the contract's, in the service's order, as
    /// text.
    pub fn own_fields(&self) -> Vec<(String, String)> {
        self.status
            .as_object()
            .map(|o| {
                o.iter()
                    .filter(|(k, _)| !CONTRACT_FIELDS.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), text(v)))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// `GET /api/services/{id}/config`: what the settings form is built from.
/// A refusal or a service that does not answer is `ok: false` with the
/// reason, never an HTTP error (the browser would log one).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceForm {
    pub ok: bool,
    pub message: String,
    pub config: Value,
    /// The config's ETag as the service sent it, for the save's `If-Match`.
    pub etag: Option<String>,
    pub schema: Value,
    /// `GET /api/sources` as it answered; `null` when it did not.
    pub sources: Value,
    /// Why the picker lists are missing or short: the sources' own
    /// `errors`, or why they were not read.
    pub sources_errors: Vec<String>,
}

/// `PUT /api/services/{id}/config`: the whole config, and the ETag it was
/// read with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceSave {
    pub config: Value,
    pub etag: String,
}

/// A save's answer: `ok: false` with the service's own words for a refusal
/// (412 stale, 400 a field); the config read back after it either way.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceSaved {
    pub ok: bool,
    pub message: String,
    pub config: Value,
    pub etag: Option<String>,
    /// The fields the save changed, as read back.
    pub changed: Vec<Changed>,
}

/// One field that differs between two configs: its path and both values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// `output.mode`; an array item as `inputs.0`.
    pub path: String,
    pub before: String,
    pub after: String,
}

/// A value as one line of text: a string bare, `null` as `none`, anything
/// else as compact JSON.
pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "none".to_owned(),
        other => other.to_string(),
    }
}

/// Every leaf that differs between `before` and `after`, in `after`'s order
/// (then the fields only `before` has). An array is compared item by item;
/// a field that appears or goes reads `none` on the other side.
pub fn diff(before: &Value, after: &Value) -> Vec<Changed> {
    let mut out = Vec::new();
    walk("", before, after, &mut out);
    out
}

/// A [`Changed::path`] as its keys (`output.mode` = `["output", "mode"]`).
pub fn split(path: &str) -> Vec<String> {
    path.split('.').map(str::to_owned).collect()
}

/// The value at `path` in `v` (an array item by its index); `None` when
/// there is none.
pub fn get<'a>(v: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(v, |at, key| match at {
        Value::Object(o) => o.get(key),
        Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    })
}

/// `v` with `new` at `path`; the objects on the way are made when missing.
/// An array item past the end, or a path through a plain value, is left
/// as it is (`false`).
pub fn set(v: &mut Value, path: &[String], new: Value) -> bool {
    let Some((last, way)) = path.split_last() else {
        *v = new;
        return true;
    };
    let mut at = v;
    for key in way {
        if at.is_null() {
            *at = Value::Object(serde_json::Map::new());
        }
        at = match at {
            Value::Object(o) => o.entry(key.clone()).or_insert(Value::Null),
            Value::Array(a) => match key.parse::<usize>().ok().and_then(|i| a.get_mut(i)) {
                Some(x) => x,
                None => return false,
            },
            _ => return false,
        };
    }
    if at.is_null() {
        *at = Value::Object(serde_json::Map::new());
    }
    match at {
        Value::Object(o) => {
            o.insert(last.clone(), new);
            true
        }
        Value::Array(a) => match last.parse::<usize>().ok().and_then(|i| a.get_mut(i)) {
            Some(x) => {
                *x = new;
                true
            }
            None => false,
        },
        _ => false,
    }
}

fn join(at: &str, key: &str) -> String {
    if at.is_empty() {
        key.to_owned()
    } else {
        format!("{at}.{key}")
    }
}

fn walk(at: &str, a: &Value, b: &Value, out: &mut Vec<Changed>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, vb) in y {
                walk(&join(at, k), x.get(k).unwrap_or(&Value::Null), vb, out);
            }
            for (k, va) in x.iter().filter(|(k, _)| !y.contains_key(*k)) {
                walk(&join(at, k), va, &Value::Null, out);
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for i in 0..x.len().max(y.len()) {
                walk(
                    &join(at, &i.to_string()),
                    x.get(i).unwrap_or(&Value::Null),
                    y.get(i).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        _ if a != b => out.push(Changed {
            path: if at.is_empty() {
                "(all)".to_owned()
            } else {
                at.to_owned()
            },
            before: text(a),
            after: text(b),
        }),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_services_state_is_its_own_health_and_no_answer_is_bad() {
        let mut s = Service {
            id: "cam:8790".into(),
            health: Some("warn".into()),
            problems: vec!["NDI source not found".into(), "second".into()],
            age_s: Some(1),
            ..Service::default()
        };
        assert_eq!(s.state(), ("warn", "NDI source not found".to_owned()));
        s.health = Some("ok".into());
        s.problems.clear();
        assert_eq!(s.state(), ("ok", "ok".to_owned()));
        s.health = Some("fine".into());
        assert_eq!(s.state().0, "unknown");
        s.health = None;
        assert_eq!(s.state().0, "unknown");
        s.error = Some("connection refused".into());
        assert_eq!(
            s.state(),
            ("bad", "no answer: connection refused".to_owned())
        );
        let fresh = Service {
            error: Some(NOT_ASKED.into()),
            ..Service::default()
        };
        assert_eq!(fresh.state().0, "unknown");
    }

    #[test]
    fn a_status_shows_the_services_own_fields_beside_the_contracts() {
        let s = Service {
            status: json!({"app": "vdisplay", "health": "ok", "problems": [],
                "ndi_connected": true, "fps": 50.0, "ndi_source_name": null, "out": {"mode": "1080p50"}}),
            ..Service::default()
        };
        assert_eq!(
            s.own_fields(),
            vec![
                ("ndi_connected".to_owned(), "true".to_owned()),
                ("fps".to_owned(), "50.0".to_owned()),
                ("ndi_source_name".to_owned(), "none".to_owned()),
                ("out".to_owned(), r#"{"mode":"1080p50"}"#.to_owned()),
            ]
        );
    }

    #[test]
    fn a_diff_names_every_changed_leaf_by_its_path() {
        let a = json!({"ndi": {"source": "CAM 1", "timeout_s": 5}, "alsa": "hw:0", "keep": [1, 2]});
        let b = json!({"ndi": {"source": "CAM 2", "timeout_s": 5}, "alsa": null, "keep": [1, 3, 4], "new": true});
        assert_eq!(
            diff(&a, &b),
            vec![
                Changed {
                    path: "ndi.source".into(),
                    before: "CAM 1".into(),
                    after: "CAM 2".into()
                },
                Changed {
                    path: "alsa".into(),
                    before: "hw:0".into(),
                    after: "none".into()
                },
                Changed {
                    path: "keep.1".into(),
                    before: "2".into(),
                    after: "3".into()
                },
                Changed {
                    path: "keep.2".into(),
                    before: "none".into(),
                    after: "4".into()
                },
                Changed {
                    path: "new".into(),
                    before: "none".into(),
                    after: "true".into()
                },
            ]
        );
        assert!(diff(&a, &a).is_empty());
        let gone = diff(&json!({"x": 1, "y": 2}), &json!({"x": 1}));
        assert_eq!(
            gone,
            vec![Changed {
                path: "y".into(),
                before: "2".into(),
                after: "none".into()
            }]
        );
        assert_eq!(diff(&json!(1), &json!(2))[0].path, "(all)");
    }

    #[test]
    fn a_path_reads_and_writes_nested_fields_and_array_items() {
        let mut v = json!({"output": {"mode": "1080p50"}, "inputs": [{"name": "a"}]});
        assert_eq!(get(&v, &split("output.mode")), Some(&json!("1080p50")));
        assert_eq!(get(&v, &split("inputs.0.name")), Some(&json!("a")));
        assert_eq!(get(&v, &split("inputs.3.name")), None);
        assert!(set(&mut v, &split("output.mode"), json!("720p50")));
        assert!(set(&mut v, &split("audio.pcm"), json!("hw:1")));
        assert!(set(&mut v, &split("inputs.0.name"), json!("b")));
        assert!(!set(&mut v, &split("inputs.5.name"), json!("c")));
        assert!(!set(&mut v, &split("output.mode.x"), json!(1)));
        assert_eq!(
            v,
            json!({"output": {"mode": "720p50"}, "inputs": [{"name": "b"}], "audio": {"pcm": "hw:1"}})
        );
        // Every changed path written into a copy of the old one gives the new.
        let old = json!({"a": {"b": 1, "c": [1, 2]}, "d": "x"});
        let new = json!({"a": {"b": 2, "c": [1, 5]}, "d": null});
        let mut built = old.clone();
        for c in diff(&old, &new) {
            let value = get(&new, &split(&c.path)).cloned().unwrap_or(Value::Null);
            assert!(set(&mut built, &split(&c.path), value));
        }
        assert_eq!(built, new);
    }
}
