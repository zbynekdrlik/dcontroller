//! A rig service's settings form from its JSON Schema (#197, the common
//! contract's `GET /api/schema`): one field per leaf of the config, with
//! its input kind, range, unit and picker list. Pure, so it is tested on
//! the host; the panel (`svcpanel.rs`) only draws what this gives.
//!
//! A picker's list comes from `GET /api/sources`: `x-options: "<key>"`
//! names a list, `x-option-value` the item field the config takes;
//! `x-options-in` names a list inside another field's choice
//! (`cards[path = output.card].connectors[].name`: the connectors of the
//! card `output.card` names), so a parent's change re-checks its children
//! ([`settle`]).

use dcontroller_api::service as svc;
use serde_json::Value;

pub mod groups;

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
    /// One of the names a path into the sources lists, picked by other
    /// fields' values (`x-options-in`).
    Nested(String),
    /// Anything else (a list, an object with no properties): edited as JSON.
    Json,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Its keys in the config (`["output", "mode"]`).
    pub path: Vec<String>,
    /// Its title (else its key), under its parents' titles: the change
    /// list names it so. A title equal to its parent's is said once.
    pub label: String,
    /// Its own title (else its key): its name in its section (#213).
    pub title: String,
    /// The schema's description: the field's hover.
    pub hint: String,
    pub kind: Kind,
    /// It may be empty (`null`).
    pub nullable: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
    /// The item field a picker's list gives (`x-option-value`).
    pub option_value: Option<String>,
    /// The schema's `default`: a picker offers it too (vdisplay's `auto`).
    pub default: Option<Value>,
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

/// Every field of `schema` the operator can change, in the schema's
/// order; an object's fields under its own title.
pub fn fields(schema: &Value) -> Vec<Field> {
    let mut out = Vec::new();
    walk(schema, schema, &[], "", &mut out);
    out
}

/// The one value a node allows: its `const`, or an `enum` of one value.
fn one_value(node: &Value) -> Option<&Value> {
    node.get("const")
        .or_else(|| match node.get("enum")?.as_array()?.as_slice() {
            [one] => Some(one),
            _ => None,
        })
}

fn read_only(node: &Value) -> bool {
    node.get("readOnly") == Some(&Value::Bool(true))
}

/// A value the operator cannot change (#213): a `const`, an `enum` of one
/// value, or `readOnly` (vdisplay's config format `version`, `const: 1`).
fn fixed(node: &Value) -> bool {
    read_only(node) || one_value(node).is_some()
}

fn walk(root: &Value, node: &Value, path: &[String], label: &str, out: &mut Vec<Field>) {
    // The leaf's own title: the last of its label's.
    let own = label.rsplit(" › ").next().unwrap_or(label);
    // A value the operator cannot change is no field (nor is any field of
    // such an object): the config read keeps it and the save sends it back
    // as it was read.
    if fixed(node) {
        return;
    }
    let (node, nullable) = unnull(root, node);
    // The one value or none (pydantic's `Optional[Literal]`) is a choice.
    let one = one_value(node);
    if read_only(node) || (one.is_some() && !nullable) {
        return;
    }
    let props = node.get("properties").and_then(Value::as_object);
    if let Some(props) = props.filter(|p| !p.is_empty()) {
        for (key, child) in props {
            let child_node = unnull(root, child).0;
            let title = text(child_node, "title")
                .or_else(|| text(child, "title"))
                .unwrap_or_else(|| key.clone());
            // A title its parent already says is not said twice (#213:
            // intercom's "Kamera 1 › Kamera 1 (dB)").
            let label = if label.is_empty() {
                title
            } else if label.rsplit(" › ").next() == Some(title.as_str()) {
                label.to_owned()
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
    } else if let Some(path) = text(node, "x-options-in") {
        Kind::Nested(path)
    } else if let Some(v) = one {
        Kind::Choice(vec![v.clone()])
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
        title: text(node, "title")
            .or_else(|| (!own.is_empty()).then(|| own.to_owned()))
            .unwrap_or_else(|| "(all)".to_owned()),
        hint: text(node, "description").unwrap_or_default(),
        kind,
        nullable: nullable || enum_null,
        min: node.get("minimum").and_then(Value::as_f64),
        max: node.get("maximum").and_then(Value::as_f64),
        unit: text(node, "unit").or_else(|| text(node, "x-unit")),
        option_value: text(node, "x-option-value"),
        default: node.get("default").cloned(),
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
        Kind::Text | Kind::Picker(_) | Kind::Nested(_) => Ok(Value::String(input.to_owned())),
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

/// A list item as its picker shows it: a text as it is, an object by its
/// `field` when the schema names one (`x-option-value`), else by its
/// `name`, `path`, `id` or `value`.
fn item_text(item: &Value, field: Option<&str>) -> Option<String> {
    match (item, field) {
        (Value::String(s), _) => Some(s.clone()),
        (Value::Object(o), Some(k)) => o.get(k).and_then(Value::as_str).map(str::to_owned),
        (Value::Object(o), None) => ["name", "path", "id", "value"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str).map(str::to_owned)),
        _ => None,
    }
}

/// The names `sources[key]` lists, each item by [`item_text`].
pub fn options(sources: &Value, key: &str, field: Option<&str>) -> Vec<String> {
    sources
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            let mut out: Vec<String> = Vec::new();
            for t in a.iter().filter_map(|i| item_text(i, field)) {
                if !out.contains(&t) {
                    out.push(t);
                }
            }
            out
        })
        .unwrap_or_default()
}

/// One step of an `x-options-in` path: a key, and for a list the items it
/// keeps (`[]` all, `[field = config.path]` those whose field is the
/// config's value there).
#[derive(Debug, Clone, PartialEq)]
struct Step {
    key: String,
    pick: Option<Pick>,
}

#[derive(Debug, Clone, PartialEq)]
enum Pick {
    All,
    Where { field: String, at: Vec<String> },
}

/// `cards[path = output.card].connectors[].name` as its steps; `None` when
/// it does not read as such a path.
fn steps(spec: &str) -> Option<Vec<Step>> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (i, ch) in spec.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => depth = depth.checked_sub(1)?,
            '.' if depth == 0 => {
                parts.push(&spec[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    parts.push(&spec[start..]);
    parts
        .into_iter()
        .map(|p| {
            let p = p.trim();
            let (key, pick) = match p.split_once('[') {
                None => (p, None),
                Some((key, rest)) => {
                    let inner = rest.strip_suffix(']')?.trim();
                    if inner.contains(['[', ']']) {
                        return None;
                    }
                    let pick = if inner.is_empty() {
                        Pick::All
                    } else {
                        let (field, at) = inner.split_once('=')?;
                        Pick::Where {
                            field: field.trim().to_owned(),
                            at: at.trim().split('.').map(str::to_owned).collect(),
                        }
                    };
                    (key, Some(pick))
                }
            };
            (!key.is_empty()).then(|| Step {
                key: key.trim().to_owned(),
                pick,
            })
        })
        .collect()
}

/// The config paths an `x-options-in` path picks by (`output.card`).
pub fn depends_on(spec: &str) -> Vec<Vec<String>> {
    steps(spec)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|s| match s.pick {
            Some(Pick::Where { at, .. }) => Some(at),
            _ => None,
        })
        .collect()
}

/// The names an `x-options-in` path lists for `config` now, without
/// repeats, a list's items by `value_field` (`x-option-value`) when given;
/// `None` when the sources do not carry its list at all (not read, or the
/// service could not list it). A pick by a field left at its default or
/// null (vdisplay's `auto` card: the service chooses) keeps every item,
/// since any may be the one meant; a value that matches no item (a card
/// gone) keeps none.
pub fn nested(
    sources: &Value,
    spec: &str,
    config: &Value,
    fields: &[Field],
    value_field: Option<&str>,
) -> Option<Vec<String>> {
    let steps = steps(spec)?;
    sources.get(&steps.first()?.key)?;
    let mut at: Vec<&Value> = vec![sources];
    let mut field = value_field;
    for (n, step) in steps.iter().enumerate() {
        let last = n + 1 == steps.len();
        if step.pick.is_none() && last && n > 0 {
            field = Some(step.key.as_str());
            break;
        }
        let next: Vec<&Value> = at.iter().filter_map(|v| v.get(&step.key)).collect();
        at = match &step.pick {
            None => next,
            Some(pick) => {
                let items: Vec<&Value> =
                    next.iter().filter_map(|v| v.as_array()).flatten().collect();
                match pick {
                    Pick::All => items,
                    Pick::Where { field, at } => {
                        let now = svc::get(config, at);
                        let open = now.is_none_or(Value::is_null)
                            || fields
                                .iter()
                                .find(|f| f.path == *at)
                                .is_some_and(|f| f.default.as_ref() == now);
                        let want = shown(now);
                        let kept: Vec<&Value> = items
                            .iter()
                            .copied()
                            .filter(|i| shown(i.get(field)) == want)
                            .collect();
                        if kept.is_empty() && open { items } else { kept }
                    }
                }
            }
        };
    }
    let mut out: Vec<String> = Vec::new();
    for v in at {
        if let Some(t) = item_text(v, field)
            && !out.contains(&t)
        {
            out.push(t);
        }
    }
    Some(out)
}

/// What a picker or a choice lists for `config` now (before [`choices`]
/// adds the empty, default and current ones); `None` for a nested picker
/// whose list the sources do not carry.
pub fn listed(f: &Field, fields: &[Field], sources: &Value, config: &Value) -> Option<Vec<String>> {
    match &f.kind {
        Kind::Picker(key) => Some(options(sources, key, f.option_value.as_deref())),
        Kind::Nested(spec) => nested(sources, spec, config, fields, f.option_value.as_deref()),
        Kind::Choice(o) => Some(o.iter().map(|v| shown(Some(v))).collect()),
        _ => None,
    }
}

/// The empty choice's name: "default" when the schema's default is null
/// (vdisplay's NDI source: null = the fleet default), else "none".
pub fn empty_name(f: &Field) -> &'static str {
    if f.default.as_ref().is_some_and(Value::is_null) {
        "default"
    } else {
        "none"
    }
}

/// After the field `changed` took a new value: every nested picker that
/// picks by it (and, in the schema's order, by those it changes in turn)
/// keeps a value its new list still holds, else takes its default, else
/// the list's first. A list the sources do not carry changes nothing.
/// Gives the keys it changed.
pub fn settle(fields: &[Field], sources: &Value, config: &mut Value, changed: &str) -> Vec<String> {
    let mut moved = vec![changed.to_owned()];
    let mut out: Vec<String> = Vec::new();
    // Again until nothing moves: a child may stand before its parent in
    // the service's order. Each pass that goes on moves one more field to
    // its default or first item, so as many passes as fields suffice.
    for _ in 0..=fields.len() {
        let mut again = false;
        for f in fields {
            let Kind::Nested(spec) = &f.kind else {
                continue;
            };
            if !depends_on(spec)
                .iter()
                .any(|at| moved.contains(&at.join(".")))
            {
                continue;
            }
            let Some(list) = nested(sources, spec, config, fields, f.option_value.as_deref())
            else {
                continue;
            };
            let now = svc::get(config, &f.path).cloned();
            let ok = list.contains(&shown(now.as_ref()))
                || now == f.default
                || (f.nullable && now.as_ref().is_none_or(Value::is_null));
            if ok {
                continue;
            }
            let new = match (&f.default, list.first()) {
                (Some(d), _) => d.clone(),
                (None, Some(first)) => Value::String(first.clone()),
                (None, None) if f.nullable => Value::Null,
                (None, None) => continue,
            };
            svc::set(config, &f.path, new);
            if !moved.contains(&f.key()) {
                moved.push(f.key());
            }
            if !out.contains(&f.key()) {
                out.push(f.key());
            }
            again = true;
        }
        if !again {
            break;
        }
    }
    out
}

/// The choices a picker or a choice offers for a value now `current`: the
/// listed ones; before them the empty one when it may be empty, the
/// schema's default when the list lacks it (vdisplay's `auto`), and the
/// current one when the list lacks it (a source gone from the network is
/// still what is set).
pub fn choices(f: &Field, listed: Vec<String>, current: &str) -> Vec<String> {
    let mut out = Vec::new();
    if f.nullable {
        out.push(String::new());
    }
    let add = |x: &str, out: &mut Vec<String>| {
        if !x.is_empty() && !listed.iter().any(|l| l == x) && !out.iter().any(|o| o == x) {
            out.push(x.to_owned());
        }
    };
    if let Some(Value::String(d)) = &f.default {
        add(d, &mut out);
    }
    add(current, &mut out);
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
        assert_eq!(options(&sources, "ndi", None), ["CAM 1", "CAM 2"]);
        assert_eq!(options(&sources, "pcms", None), ["hw:0", "hw:1"]);
        assert_eq!(options(&sources, "cards", None), ["/dev/dri/card0"]);
        assert!(options(&sources, "none", None).is_empty());
        assert!(options(&Value::Null, "ndi", None).is_empty());
        let f = &fields(&schema())[0];
        assert_eq!(
            choices(f, options(&sources, "ndi", None), "CAM 9"),
            ["", "CAM 9", "CAM 1", "CAM 2"]
        );
        assert_eq!(
            choices(f, options(&sources, "ndi", None), "CAM 2"),
            ["", "CAM 1", "CAM 2"]
        );
    }

    /// vdisplay's own answers (vstack v0.1.33): `GET /api/schema` as its
    /// release binary serves it, and `GET /api/sources` in its shape (the
    /// NDI names neutral, the cards filled in). The e2e double serves the
    /// same files.
    fn vdisplay() -> (Value, Value, Value) {
        let schema =
            serde_json::from_str(include_str!("../../../e2e/fixtures/vdisplay-schema.json"));
        let sources =
            serde_json::from_str(include_str!("../../../e2e/fixtures/vdisplay-sources.json"));
        let config = json!({"version": 1, "video": {"ndi_source": null},
            "audio": {"source": "ndi", "dante_channel": null, "pcm": "default", "latency_ms": 60,
                "gain_db": 0.0, "limiter_ceiling_dbfs": -1.0},
            "output": {"card": "auto", "connector": "auto", "mode": "auto"}});
        (schema.unwrap(), sources.unwrap(), config)
    }

    fn by<'a>(f: &'a [Field], k: &str) -> &'a Field {
        f.iter().find(|x| x.key() == k).unwrap()
    }

    #[test]
    fn a_field_the_operator_cannot_change_is_no_input() {
        // vdisplay's config format (`version`: `const: 1`, required): the
        // config's own, never the operator's.
        let (schema, _, _) = vdisplay();
        let keys: Vec<String> = fields(&schema).iter().map(Field::key).collect();
        assert!(!keys.contains(&"version".to_owned()), "{keys:?}");
        assert_eq!(keys.len(), 10);
        // A `const`, a one-value `enum` and `readOnly` (a leaf, or an object
        // with every field in it) are no fields; an enum of a value and
        // null, or of two values, is a choice.
        let s = json!({"type": "object", "properties": {
            "format": {"const": 2, "type": "integer", "title": "Format"},
            "kind": {"enum": ["hdmi"], "type": "string"},
            "id": {"type": "string", "readOnly": true},
            "info": {"type": "object", "readOnly": true, "properties": {"a": {"type": "number"}}},
            "mode": {"enum": ["a", null]},
            "pick": {"anyOf": [{"const": "x"}, {"type": "null"}]},
            "listed": {"const": "y", "type": ["string", "null"]},
            "scale": {"enum": ["fit", "fill"]},
            "edit": {"type": "boolean", "readOnly": false},
            "gain": {"type": "number"}
        }});
        let keys: Vec<String> = fields(&s).iter().map(Field::key).collect();
        assert_eq!(keys, ["mode", "pick", "listed", "scale", "edit", "gain"]);
        // A value or none (pydantic's `Optional[Literal]`): a choice.
        let f = fields(&s);
        let pick = by(&f, "pick");
        assert_eq!(
            (&pick.kind, pick.nullable),
            (&Kind::Choice(vec![json!("x")]), true)
        );
        // Written with a type list, the same choice.
        let listed = by(&f, "listed");
        assert_eq!(
            (&listed.kind, listed.nullable),
            (&Kind::Choice(vec![json!("y")]), true)
        );
    }

    #[test]
    fn vdisplays_pickers_take_the_item_field_its_schema_names() {
        let (schema, sources, config) = vdisplay();
        let f = fields(&schema);
        let ndi = by(&f, "video.ndi_source");
        assert_eq!(
            (&ndi.kind, ndi.option_value.as_deref(), ndi.nullable),
            (&Kind::Picker("ndi".into()), Some("name"), true)
        );
        assert_eq!(
            listed(ndi, &f, &sources, &config).unwrap(),
            ["CAM-A (Arena - BG)", "CAM-A (Arena - TXT)"]
        );
        // null is the fleet default here, so its choice says so.
        assert_eq!(empty_name(ndi), "default");
        let card = by(&f, "output.card");
        assert_eq!(card.option_value.as_deref(), Some("path"));
        assert_eq!(
            listed(card, &f, &sources, &config).unwrap(),
            ["/dev/dri/card0", "/dev/dri/card1"]
        );
        // The schema's field wins over the guess: a card listed by a
        // `name` too still gives its path.
        let both = json!({"cards": [{"name": "Intel", "path": "/dev/dri/card3"}]});
        assert_eq!(
            listed(card, &f, &both, &config).unwrap(),
            ["/dev/dri/card3"]
        );
        // `auto` is no listed card, but the schema's default: offered first.
        assert_eq!(
            choices(card, listed(card, &f, &sources, &config).unwrap(), "auto"),
            ["auto", "/dev/dri/card0", "/dev/dri/card1"]
        );
        let pcm = by(&f, "audio.pcm");
        assert_eq!(
            (pcm.option_value.as_deref(), empty_name(pcm)),
            (None, "none")
        );
        assert_eq!(
            choices(pcm, listed(pcm, &f, &sources, &config).unwrap(), "pulse")[..3],
            ["default", "null", "lavrate"]
        );
    }

    #[test]
    fn vdisplays_connector_and_mode_list_within_the_chosen_card_and_connector() {
        let (schema, sources, mut config) = vdisplay();
        let f = fields(&schema);
        let (conn, mode) = (by(&f, "output.connector"), by(&f, "output.mode"));
        assert_eq!(
            conn.kind,
            Kind::Nested("cards[path = output.card].connectors[].name".into())
        );
        assert_eq!(
            depends_on(match &mode.kind {
                Kind::Nested(s) => s,
                _ => panic!("mode is no nested picker"),
            }),
            [
                vec!["output".to_owned(), "card".to_owned()],
                vec!["output".to_owned(), "connector".to_owned()]
            ]
        );
        // An `auto` card: any card's connectors, any connector's modes.
        assert_eq!(
            listed(conn, &f, &sources, &config).unwrap(),
            ["HDMI-A-1", "DP-1", "HDMI-A-2"]
        );
        assert_eq!(
            listed(mode, &f, &sources, &config).unwrap(),
            [
                "1920x1080@60",
                "1920x1080@50",
                "1280x720@60",
                "1280x720@50",
                "3840x2160@30"
            ]
        );
        assert_eq!(
            choices(conn, listed(conn, &f, &sources, &config).unwrap(), "auto"),
            ["auto", "HDMI-A-1", "DP-1", "HDMI-A-2"]
        );
        // A chosen card: its own connectors; a chosen connector: its modes.
        config["output"]["card"] = json!("/dev/dri/card1");
        assert_eq!(listed(conn, &f, &sources, &config).unwrap(), ["HDMI-A-2"]);
        config["output"]["connector"] = json!("HDMI-A-2");
        assert_eq!(
            listed(mode, &f, &sources, &config).unwrap(),
            ["3840x2160@30", "1920x1080@50"]
        );
        config["output"]["card"] = json!("/dev/dri/card0");
        config["output"]["connector"] = json!("DP-1");
        assert!(listed(mode, &f, &sources, &config).unwrap().is_empty());
        // Sources that carry no cards list (not read): no list at all.
        assert_eq!(
            listed(conn, &f, &json!({"errors": ["no DRM"]}), &config),
            None
        );
    }

    #[test]
    fn a_parent_change_keeps_a_still_valid_child_else_its_default() {
        let (schema, sources, mut config) = vdisplay();
        let f = fields(&schema);
        config["output"] = json!({"card": "/dev/dri/card0", "connector": "HDMI-A-1",
            "mode": "1920x1080@50"});
        // card1 also has 1920x1080@50, but not HDMI-A-1: the connector goes
        // back to auto, and the mode, listed under any connector, stays.
        config["output"]["card"] = json!("/dev/dri/card1");
        assert_eq!(
            settle(&f, &sources, &mut config, "output.card"),
            ["output.connector"]
        );
        assert_eq!(
            config["output"],
            json!({"card": "/dev/dri/card1", "connector": "auto", "mode": "1920x1080@50"})
        );
        // A connector whose sink lists other modes: the mode goes to auto.
        config["output"]["connector"] = json!("HDMI-A-2");
        assert!(settle(&f, &sources, &mut config, "output.connector").is_empty());
        config["output"]["mode"] = json!("3840x2160@30");
        config["output"]["card"] = json!("/dev/dri/card0");
        assert_eq!(
            settle(&f, &sources, &mut config, "output.card"),
            ["output.connector", "output.mode"]
        );
        assert_eq!(
            config["output"],
            json!({"card": "/dev/dri/card0", "connector": "auto",
            "mode": "auto"})
        );
        // auto children are always valid; an unrelated field changes nothing.
        assert!(settle(&f, &sources, &mut config, "output.card").is_empty());
        assert!(settle(&f, &sources, &mut config, "audio.gain_db").is_empty());
        // Sources with no cards list: nothing is judged, nothing moves.
        config["output"] = json!({"card": "/dev/dri/card7", "connector": "HDMI-A-9",
            "mode": "640x480@60"});
        assert!(settle(&f, &json!({}), &mut config, "output.card").is_empty());
        assert_eq!(config["output"]["connector"], "HDMI-A-9");
    }

    #[test]
    fn a_path_that_does_not_read_lists_nothing() {
        for bad in [
            "cards[path = output.card",
            "cards[path].name",
            "cards]",
            ".x",
            "cards[x=y][]",
        ] {
            assert_eq!(
                nested(&json!({"cards": []}), bad, &json!({}), &[], None),
                None,
                "{bad}"
            );
        }
        assert!(depends_on("cards[").is_empty());
    }

    #[test]
    fn a_child_before_its_parent_in_the_schema_still_settles() {
        // The same pickers with mode first and no defaults: the connector
        // falls back to its first item, then the mode is judged again.
        let schema = json!({"type": "object", "properties": {"output": {"type": "object",
        "properties": {
            "mode": {"type": "string",
                "x-options-in": "cards[path = output.card].connectors[name = output.connector].modes[]"},
            "connector": {"type": "string",
                "x-options-in": "cards[path = output.card].connectors[].name"},
            "card": {"type": "string", "x-options": "cards", "x-option-value": "path"}
        }}}});
        let (_, sources, _) = vdisplay();
        let f = fields(&schema);
        let mut config = json!({"output": {"card": "/dev/dri/card1", "connector": "HDMI-A-1",
            "mode": "1280x720@50"}});
        let mut moved = settle(&f, &sources, &mut config, "output.card");
        moved.sort();
        assert_eq!(moved, ["output.connector", "output.mode"]);
        assert_eq!(
            config["output"],
            json!({"card": "/dev/dri/card1", "connector": "HDMI-A-2", "mode": "3840x2160@30"})
        );
    }

    #[test]
    fn a_parent_value_no_item_has_lists_nothing_unless_it_is_the_default() {
        let (schema, sources, mut config) = vdisplay();
        let f = fields(&schema);
        let conn = by(&f, "output.connector");
        // A card gone from the box: none of its connectors is known.
        config["output"]["card"] = json!("/dev/dri/card7");
        assert_eq!(listed(conn, &f, &sources, &config), Some(vec![]));
        config["output"]["connector"] = json!("HDMI-A-1");
        assert_eq!(
            settle(&f, &sources, &mut config, "output.card"),
            ["output.connector"]
        );
        assert_eq!(config["output"]["connector"], "auto");
        // A null parent (the service chooses) keeps them all, as auto does.
        config["output"]["card"] = Value::Null;
        assert_eq!(
            listed(conn, &f, &sources, &config).unwrap(),
            ["HDMI-A-1", "DP-1", "HDMI-A-2"]
        );
    }

    #[test]
    fn a_nested_list_of_objects_takes_the_field_its_schema_names() {
        let schema = json!({"type": "object", "properties": {"card": {"type": "string",
            "x-options-in": "cards[]", "x-option-value": "path"}}});
        let f = fields(&schema);
        let sources = json!({"cards": [{"name": "Intel", "path": "/dev/dri/card0"},
            {"name": "Intel", "path": "/dev/dri/card0"}]});
        assert_eq!(
            listed(&f[0], &f, &sources, &json!({})).unwrap(),
            ["/dev/dri/card0"]
        );
        // The same for a plain picker: one choice per name, never twice.
        assert_eq!(
            options(
                &json!({"ndi": [{"name": "A"}, {"name": "A"}, "B"]}),
                "ndi",
                None
            ),
            ["A", "B"]
        );
    }
}
