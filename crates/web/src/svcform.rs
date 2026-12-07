//! A rig service's settings form from its JSON Schema (#197, the common
//! contract's `GET /api/schema`): one field per leaf of the config, with
//! its input kind, range, unit and picker list. Pure, so it is tested on
//! the host; the panel (`svcpanel.rs`) only draws what this gives.

use serde_json::Value;

/// How a field is edited.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Text,
    /// A number; `integer` refuses a fraction.
    Number {
        integer: bool,
    },
    Bool,
    /// One of the schema's `enum` values.
    Choice(Vec<Value>),
    /// One of the names `GET /api/sources[key]` lists (`x-options`).
    Picker(String),
    /// Anything else (a list, an object with no properties): edited as JSON.
    Json,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Its keys in the config (`["output", "mode"]`).
    pub path: Vec<String>,
    /// Its title (else its key), under its parents' titles.
    pub label: String,
    /// The schema's description: the field's hover.
    pub hint: String,
    pub kind: Kind,
    /// It may be empty (`null`).
    pub nullable: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
}

impl Field {
    /// Its path as the change list and the page's test ids write it.
    pub fn key(&self) -> String {
        self.path.join(".")
    }
}

/// `node` with a `$ref` (`#/$defs/X`, `#/definitions/X`) or a single
/// `allOf` followed, at most a few steps deep.
fn resolve<'a>(root: &'a Value, mut node: &'a Value) -> &'a Value {
    for _ in 0..8 {
        if let Some(r) = node.get("$ref").and_then(Value::as_str) {
            let found = r
                .strip_prefix("#/")
                .and_then(|p| p.split('/').try_fold(root, |at, k| at.get(k)));
            match found {
                Some(n) => node = n,
                None => return node,
            }
        } else if let Some([one]) = node
            .get("allOf")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        {
            node = one;
        } else {
            return node;
        }
    }
    node
}

/// A node's type words (`"type": "x"` or `["x", "null"]`).
fn types(node: &Value) -> Vec<&str> {
    match node.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// The node itself and whether it may be null: `anyOf`/`oneOf` of one
/// schema and `{"type": "null"}`, or a type list holding `null`.
fn unnull<'a>(root: &'a Value, node: &'a Value) -> (&'a Value, bool) {
    let node = resolve(root, node);
    for key in ["anyOf", "oneOf"] {
        if let Some(list) = node.get(key).and_then(Value::as_array) {
            let (null, rest): (Vec<&Value>, Vec<&Value>) =
                list.iter().partition(|n| types(n) == ["null"]);
            if let ([one], false) = (rest.as_slice(), null.is_empty()) {
                return (resolve(root, one), true);
            }
        }
    }
    (node, types(node).contains(&"null"))
}

fn text(node: &Value, key: &str) -> Option<String> {
    node.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Every field of `schema`, in the schema's order; an object's fields
/// under its own title.
pub fn fields(schema: &Value) -> Vec<Field> {
    let mut out = Vec::new();
    walk(schema, schema, &[], "", &mut out);
    out
}

fn walk(root: &Value, node: &Value, path: &[String], label: &str, out: &mut Vec<Field>) {
    let (node, nullable) = unnull(root, node);
    let props = node.get("properties").and_then(Value::as_object);
    if let Some(props) = props.filter(|p| !p.is_empty()) {
        for (key, child) in props {
            let child_node = unnull(root, child).0;
            let title = text(child_node, "title")
                .or_else(|| text(child, "title"))
                .unwrap_or_else(|| key.clone());
            let label = if label.is_empty() {
                title
            } else {
                format!("{label} › {title}")
            };
            let mut p = path.to_vec();
            p.push(key.clone());
            walk(root, child, &p, &label, out);
        }
        return;
    }
    let t = types(node);
    let kind = if let Some(key) = text(node, "x-options") {
        Kind::Picker(key)
    } else if let Some(e) = node.get("enum").and_then(Value::as_array) {
        Kind::Choice(e.iter().filter(|v| !v.is_null()).cloned().collect())
    } else if t.contains(&"boolean") {
        Kind::Bool
    } else if t.contains(&"integer") {
        Kind::Number { integer: true }
    } else if t.contains(&"number") {
        Kind::Number { integer: false }
    } else if t.contains(&"string") {
        Kind::Text
    } else {
        Kind::Json
    };
    let enum_null = node
        .get("enum")
        .and_then(Value::as_array)
        .is_some_and(|e| e.iter().any(Value::is_null));
    out.push(Field {
        path: path.to_vec(),
        label: if label.is_empty() {
            "(all)".to_owned()
        } else {
            label.to_owned()
        },
        hint: text(node, "description").unwrap_or_default(),
        kind,
        nullable: nullable || enum_null,
        min: node.get("minimum").and_then(Value::as_f64),
        max: node.get("maximum").and_then(Value::as_f64),
        unit: text(node, "unit").or_else(|| text(node, "x-unit")),
    });
}

/// A value as its input shows it: empty for none.
pub fn shown(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// What a field's input says, as the value to store; `Err` names the field.
pub fn parse(f: &Field, input: &str) -> Result<Value, String> {
    let t = input.trim();
    if t.is_empty() && f.nullable {
        return Ok(Value::Null);
    }
    match &f.kind {
        Kind::Text | Kind::Picker(_) => Ok(Value::String(input.to_owned())),
        Kind::Bool => match t {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(format!("{}: yes or no", f.label)),
        },
        Kind::Number { integer } => {
            let n: f64 = t
                .parse()
                .map_err(|_| format!("{}: not a number", f.label))?;
            if *integer && (n.fract() != 0.0 || !n.is_finite()) {
                return Err(format!("{}: a whole number", f.label));
            }
            if let Some(min) = f.min.filter(|m| n < *m) {
                return Err(format!("{}: at least {min}", f.label));
            }
            if let Some(max) = f.max.filter(|m| n > *m) {
                return Err(format!("{}: at most {max}", f.label));
            }
            // A whole number stays one (`-3`, not `-3.0`): the change list
            // and the log read as the operator typed it.
            if n.fract() == 0.0 && n.is_finite() && n.abs() < 9.0e15 {
                Ok(Value::from(n as i64))
            } else {
                serde_json::Number::from_f64(n)
                    .map(Value::Number)
                    .ok_or_else(|| format!("{}: not a number", f.label))
            }
        }
        Kind::Choice(options) => options
            .iter()
            .find(|o| shown(Some(o)) == input)
            .cloned()
            .ok_or_else(|| format!("{}: not one of its values", f.label)),
        Kind::Json => serde_json::from_str(t).map_err(|e| format!("{}: not JSON ({e})", f.label)),
    }
}

/// The names `sources[key]` lists: a text item as it is, an object by its
/// `name`, `path`, `id` or `value`.
pub fn options(sources: &Value, key: &str) -> Vec<String> {
    sources
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|item| match item {
                    Value::String(s) => Some(s.clone()),
                    Value::Object(o) => ["name", "path", "id", "value"]
                        .iter()
                        .find_map(|k| o.get(*k).and_then(Value::as_str).map(str::to_owned)),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The choices a picker or a choice offers for a value now `current`: the
/// listed ones, the current one first among them when the list lacks it
/// (a source gone from the network is still what is set), and none when it
/// may be empty.
pub fn choices(f: &Field, listed: Vec<String>, current: &str) -> Vec<String> {
    let mut out = Vec::new();
    if f.nullable {
        out.push(String::new());
    }
    if !current.is_empty() && !listed.iter().any(|x| x == current) {
        out.push(current.to_owned());
    }
    out.extend(listed);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A schema as schemars writes one for a config like vdisplay's.
    fn schema() -> Value {
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "Config", "type": "object",
            "properties": {
                "ndi": {"$ref": "#/$defs/Ndi"},
                "output": {"title": "Output", "type": "object", "properties": {
                    "mode": {"type": "string", "title": "Mode", "x-options": "modes",
                             "description": "The HDMI mode"},
                    "scale": {"type": "string", "enum": ["fit", "fill", "stretch"]}
                }},
                "volume_db": {"type": "number", "minimum": -60, "maximum": 6, "unit": "dB"},
                "delay_frames": {"type": ["integer", "null"], "minimum": 0},
                "mute": {"type": "boolean", "title": "Mute"},
                "tags": {"type": "array", "items": {"type": "string"}}
            },
            "$defs": {"Ndi": {"title": "NDI", "type": "object", "properties": {
                "source": {"anyOf": [{"type": "string", "x-options": "ndi"}, {"type": "null"}],
                           "title": "Source"},
                "timeout_s": {"allOf": [{"$ref": "#/$defs/Secs"}]}
            }}, "Secs": {"type": "integer", "minimum": 1, "maximum": 60, "unit": "s"}}
        })
    }

    #[test]
    fn a_schema_gives_one_field_per_leaf_in_its_order_with_its_kind() {
        let f = fields(&schema());
        let keys: Vec<String> = f.iter().map(Field::key).collect();
        assert_eq!(
            keys,
            [
                "ndi.source",
                "ndi.timeout_s",
                "output.mode",
                "output.scale",
                "volume_db",
                "delay_frames",
                "mute",
                "tags"
            ]
        );
        assert_eq!(
            (f[0].label.as_str(), &f[0].kind, f[0].nullable),
            ("NDI › Source", &Kind::Picker("ndi".into()), true)
        );
        assert_eq!(
            (&f[1].kind, f[1].min, f[1].max, f[1].unit.as_deref()),
            (
                &Kind::Number { integer: true },
                Some(1.0),
                Some(60.0),
                Some("s")
            )
        );
        assert_eq!(
            (f[2].label.as_str(), f[2].hint.as_str()),
            ("Output › Mode", "The HDMI mode")
        );
        assert_eq!(
            f[3].kind,
            Kind::Choice(vec![json!("fit"), json!("fill"), json!("stretch")])
        );
        assert_eq!(
            (&f[4].kind, f[4].unit.as_deref(), f[4].nullable),
            (&Kind::Number { integer: false }, Some("dB"), false)
        );
        assert_eq!(
            (&f[5].kind, f[5].nullable),
            (&Kind::Number { integer: true }, true)
        );
        assert_eq!((f[6].label.as_str(), &f[6].kind), ("Mute", &Kind::Bool));
        assert_eq!(f[7].kind, Kind::Json);
    }

    #[test]
    fn an_input_reads_back_as_its_fields_value_or_names_the_field() {
        let f = fields(&schema());
        let by = |k: &str| f.iter().find(|x| x.key() == k).unwrap();
        assert_eq!(parse(by("ndi.timeout_s"), " 5 "), Ok(json!(5)));
        assert!(
            parse(by("ndi.timeout_s"), "2.5")
                .unwrap_err()
                .contains("whole number")
        );
        assert_eq!(parse(by("volume_db"), "-3.5"), Ok(json!(-3.5)));
        assert_eq!(parse(by("volume_db"), "-3"), Ok(json!(-3)));
        assert_eq!(
            parse(by("volume_db"), "7"),
            Err("volume_db: at most 6".to_owned())
        );
        assert_eq!(
            parse(by("volume_db"), "-61"),
            Err("volume_db: at least -60".to_owned())
        );
        assert_eq!(
            parse(by("ndi.timeout_s"), "0"),
            Err("NDI › timeout_s: at least 1".to_owned())
        );
        assert!(
            parse(by("volume_db"), "loud")
                .unwrap_err()
                .starts_with("volume_db")
        );
        assert!(parse(by("volume_db"), "").is_err(), "not nullable");
        assert_eq!(parse(by("delay_frames"), ""), Ok(Value::Null));
        assert_eq!(parse(by("ndi.source"), ""), Ok(Value::Null));
        assert_eq!(parse(by("ndi.source"), "CAM 2"), Ok(json!("CAM 2")));
        assert_eq!(parse(by("output.scale"), "fill"), Ok(json!("fill")));
        assert!(parse(by("output.scale"), "zoom").is_err());
        assert_eq!(parse(by("mute"), "true"), Ok(json!(true)));
        assert_eq!(parse(by("tags"), r#"["a"]"#), Ok(json!(["a"])));
        assert_eq!(shown(Some(&json!(5))), "5");
        assert_eq!(shown(Some(&Value::Null)), "");
        assert_eq!(shown(Some(&json!("x"))), "x");
    }

    #[test]
    fn a_picker_lists_the_sources_names_and_keeps_what_is_set() {
        let sources = json!({"ndi": [{"name": "CAM 1", "address": "a"}, {"name": "CAM 2"}],
            "pcms": ["hw:0", "hw:1"], "cards": [{"path": "/dev/dri/card0"}], "errors": []});
        assert_eq!(options(&sources, "ndi"), ["CAM 1", "CAM 2"]);
        assert_eq!(options(&sources, "pcms"), ["hw:0", "hw:1"]);
        assert_eq!(options(&sources, "cards"), ["/dev/dri/card0"]);
        assert!(options(&sources, "none").is_empty());
        assert!(options(&Value::Null, "ndi").is_empty());
        let f = &fields(&schema())[0];
        assert_eq!(
            choices(f, options(&sources, "ndi"), "CAM 9"),
            ["", "CAM 9", "CAM 1", "CAM 2"]
        );
        assert_eq!(
            choices(f, options(&sources, "ndi"), "CAM 2"),
            ["", "CAM 1", "CAM 2"]
        );
    }
}
