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
//!
//! A map (#227, vdisplay's config v2): an object whose
//! `additionalProperties` is a schema. Its items are its `properties` (the
//! box's HDMI connectors) and the config's other keys there (`auto`), each
//! named by its key; a field in one carries it ([`Item`]), its picker paths
//! read inside it, and a change where the config lacks it fills the item
//! from the schema first ([`put`]).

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
    /// A list of numbers (vdisplay v0.1.43's CPU cores, #241): typed and
    /// shown apart by commas or spaces; its items' bounds are the field's
    /// `min` and `max`, and it holds at least `min_items`, each once when
    /// `unique`.
    Numbers {
        integer: bool,
        min_items: usize,
        unique: bool,
    },
    /// Anything else (a list of other items, an object with no
    /// properties): edited as JSON.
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
    /// The map item it is in, the innermost (#227: vdisplay's screen
    /// `screens.HDMI-A-1`); `None` outside any map.
    pub item: Option<Item>,
}

/// An item of a map (#227): an object whose `additionalProperties` is a
/// schema holds items under keys of the config's own (vdisplay's screens,
/// one per HDMI connector).
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Its keys in the config; the last is its own key.
    pub path: Vec<String>,
    /// What the schema gives a new one: every leaf's `default`.
    pub defaults: Value,
}

impl Field {
    /// Its path as the change list and the page's test ids write it.
    pub fn key(&self) -> String {
        self.path.join(".")
    }

    /// The config paths a nested picker picks by, each read inside the
    /// field's map item (#227: HDMI-A-1's mode by `screens.HDMI-A-1.output.card`);
    /// a `<…>` key ([`placeholder`]) is no config path. None for any other
    /// field.
    pub fn depends(&self) -> Vec<Vec<String>> {
        let Kind::Nested(spec) = &self.kind else {
            return Vec::new();
        };
        depends_on(spec)
            .into_iter()
            .filter(|at| !placeholder(at))
            .map(|at| within(self.item.as_ref(), &at))
            .collect()
    }
}

/// `at` as a config path inside `item` (the config's root without one).
fn within(item: Option<&Item>, at: &[String]) -> Vec<String> {
    let mut p = item.map(|i| i.path.clone()).unwrap_or_default();
    p.extend(at.iter().cloned());
    p
}

/// A `<…>` value in an `x-options-in` path (vstack's `<screen key>`): the
/// key of the field's map item, not a config path.
fn placeholder(at: &[String]) -> bool {
    matches!(at, [one] if one.starts_with('<') && one.ends_with('>'))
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
/// order; an object's fields under its own title. A map's items are its
/// listed ones and then `config`'s other keys there (#227).
pub fn fields(schema: &Value, config: &Value) -> Vec<Field> {
    let mut out = Vec::new();
    walk(schema, schema, &[], "", config, None, &mut out);
    out
}

/// An object's members in the schema's order (#227), each with its schema:
/// its `properties`; for a map (an `additionalProperties` that is a
/// schema) then the keys of `at` (the config there) it does not list, each
/// by that schema. `None` for a node with no member to walk (a leaf); the
/// flag tells a map's items, named by their keys.
pub(crate) fn members<'a>(
    node: &'a Value,
    at: Option<&Value>,
) -> Option<(bool, Vec<(String, &'a Value)>)> {
    let mut out: Vec<(String, &Value)> = node
        .get("properties")
        .and_then(Value::as_object)
        .map(|p| p.iter().map(|(k, v)| (k.clone(), v)).collect())
        .unwrap_or_default();
    match node.get("additionalProperties").filter(|a| a.is_object()) {
        Some(item) => {
            for k in at
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|o| o.keys())
            {
                if !out.iter().any(|(o, _)| o == k) {
                    out.push((k.clone(), item));
                }
            }
            Some((true, out))
        }
        None => (!out.is_empty()).then_some((false, out)),
    }
}

/// What the schema gives a new object (#227): the object's own `default`
/// with every leaf's `default` (else its one fixed value, a `const`) over
/// it, an object inside built the same way; a leaf with neither is left
/// out, and so is a key the operator does not set ([`hidden`]), even one
/// the object's own `default` names at that level (#267: vdisplay
/// v0.1.46's retired `dante_channel`, whose `default: null` a new screen
/// must not carry). Taking it out keeps the other keys' order (the save's
/// body, the change list).
fn defaults(root: &Value, node: &Value) -> Option<Value> {
    let (inner, _) = unnull(root, node);
    let own = inner.get("default").or_else(|| node.get("default"));
    if let Some(props) = inner
        .get("properties")
        .and_then(Value::as_object)
        .filter(|p| !p.is_empty())
    {
        let mut all = own.and_then(Value::as_object).cloned().unwrap_or_default();
        for (k, child) in props {
            if hidden(root, child) {
                all.shift_remove(k);
            } else if let Some(d) = defaults(root, child) {
                all.insert(k.clone(), d);
            }
        }
        return (!all.is_empty()).then_some(Value::Object(all));
    }
    own.or_else(|| one_value(inner)).cloned()
}

/// `v` into `config` at the field's path. When the config lacks the
/// field's map item (#227: a port with no screen yet), the item's schema
/// defaults go in first, so the save sends a whole item, as the service
/// makes a new one.
pub fn put(f: &Field, config: &mut Value, v: Value) {
    if let Some(item) = f.item.as_ref().filter(|_| absent(f, config)) {
        svc::set(config, &item.path, item.defaults.clone());
    }
    svc::set(config, &f.path, v);
}

/// The config lacks the field's map item (#227): its row reads empty.
pub fn absent(f: &Field, config: &Value) -> bool {
    f.item.as_ref().is_some_and(|i| missing(config, &i.path))
}

/// The config holds nothing at `path` (none, or null).
pub fn missing(config: &Value, path: &[String]) -> bool {
    svc::get(config, path).is_none_or(Value::is_null)
}

/// The one value a node allows: its `const`, or an `enum` of one value. A
/// node with one value and no null is fixed (#213: vdisplay's config format
/// `version`, `const: 1`), as is a `readOnly` one: no field of the form.
fn one_value(node: &Value) -> Option<&Value> {
    node.get("const")
        .or_else(|| match node.get("enum")?.as_array()?.as_slice() {
            [one] => Some(one),
            _ => None,
        })
}

/// A key the operator does not set: `readOnly` (the service's own value)
/// or `deprecated` (a retired key the service only tolerates, #267:
/// vdisplay v0.1.46's `audio.dante_channel`, read only as null and never
/// written back). It is no field, and a new item never carries it.
fn not_set_here(node: &Value) -> bool {
    ["readOnly", "deprecated"]
        .iter()
        .any(|k| node.get(*k) == Some(&Value::Bool(true)))
}

/// `node` is a key the operator does not set ([`not_set_here`]), as
/// written or behind its `$ref`, `allOf` or union with null: no field (so
/// no member of the form's sections, [`groups`]) and never in a new item.
fn hidden(root: &Value, node: &Value) -> bool {
    not_set_here(node) || not_set_here(unnull(root, node).0)
}

fn walk(
    root: &Value,
    node: &Value,
    path: &[String],
    label: &str,
    config: &Value,
    item: Option<&Item>,
    out: &mut Vec<Field>,
) {
    // The leaf's own title: the last of its label's.
    let own = label.rsplit(" › ").next().unwrap_or(label);
    // A value the operator cannot change, or a retired key, is no field
    // (nor is any field of such an object): the config read keeps it and
    // the save sends it back as it was read.
    if hidden(root, node) {
        return;
    }
    let (node, nullable) = unnull(root, node);
    // The one value or none (pydantic's `Optional[Literal]`) is a choice.
    let one = one_value(node);
    if one.is_some() && !nullable {
        return;
    }
    if let Some((map, list)) = members(node, svc::get(config, path)) {
        for (key, child) in list {
            let child_node = unnull(root, child).0;
            // A map's item by its key (#227): every screen's title is
            // "Screen", its connector is its name.
            let title = if map {
                key.clone()
            } else {
                text(child_node, "title")
                    .or_else(|| text(child, "title"))
                    .unwrap_or_else(|| key.clone())
            };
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
            let this_item = map.then(|| Item {
                defaults: defaults(root, child)
                    .unwrap_or_else(|| Value::Object(serde_json::Map::new())),
                path: p.clone(),
            });
            walk(
                root,
                child,
                &p,
                &label,
                config,
                this_item.as_ref().or(item),
                out,
            );
        }
        return;
    }
    let t = types(node);
    // The node's own bounds, or a number list's items' (below).
    let mut bounds = node;
    // A list's items, when they are numbers: their bounds are the field's.
    let numbers = t
        .contains(&"array")
        .then(|| node.get("items"))
        .flatten()
        .map(|i| unnull(root, i).0)
        .filter(|i| types(i).iter().any(|w| *w == "integer" || *w == "number"));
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
    } else if let Some(items) = numbers {
        bounds = items;
        Kind::Numbers {
            integer: !types(items).contains(&"number"),
            min_items: node
                .get("minItems")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
            unique: node.get("uniqueItems").and_then(Value::as_bool) == Some(true),
        }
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
        min: bounds.get("minimum").and_then(Value::as_f64),
        max: bounds.get("maximum").and_then(Value::as_f64),
        unit: text(node, "unit").or_else(|| text(node, "x-unit")),
        option_value: text(node, "x-option-value"),
        default: node.get("default").cloned(),
        item: item.cloned(),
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

/// `f`'s value as its input shows it: a list of numbers apart by commas
/// (`0, 1`, #241), anything else as [`shown`] (a JSON field's list as JSON,
/// which its parse takes back).
pub fn shown_as(f: &Field, v: Option<&Value>) -> String {
    match (&f.kind, v) {
        (Kind::Numbers { .. }, Some(Value::Array(a))) => a
            .iter()
            .map(|x| shown(Some(x)))
            .collect::<Vec<_>>()
            .join(", "),
        _ => shown(v),
    }
}

/// A number as typed, as JSON stores it: a whole one stays whole (`-3`, not
/// `-3.0`), so the change list and the log read as the operator typed it.
fn number(n: f64) -> Option<Value> {
    if n.fract() == 0.0 && n.is_finite() && n.abs() < 9.0e15 {
        Some(Value::from(n as i64))
    } else {
        serde_json::Number::from_f64(n).map(Value::Number)
    }
}

/// A list of numbers as typed (`0, 1` or `0 1`), checked as its schema
/// says; `Err` names the field and the item.
fn numbers(
    f: &Field,
    t: &str,
    integer: bool,
    min_items: usize,
    unique: bool,
) -> Result<Value, String> {
    let name = &f.label;
    let mut out: Vec<Value> = Vec::new();
    for part in t.split(',') {
        let words: Vec<&str> = part.split_whitespace().collect();
        if words.is_empty() && t.contains(',') {
            return Err(format!("{name}: an empty item"));
        }
        for w in words {
            let n: f64 = w
                .parse()
                .ok()
                .filter(|n: &f64| n.is_finite())
                .ok_or_else(|| format!("{name}: {w} is not a number"))?;
            if integer && n.fract() != 0.0 {
                return Err(format!("{name}: {w} is not a whole number"));
            }
            if let Some(min) = f.min.filter(|m| n < *m) {
                return Err(format!("{name}: {w} is less than {min}"));
            }
            if let Some(max) = f.max.filter(|m| n > *m) {
                return Err(format!("{name}: {w} is more than {max}"));
            }
            // A whole number as typed, exactly (past 2^53 an f64 is not).
            let v = match w.parse::<i64>() {
                Ok(i) if integer => Value::from(i),
                _ => match w.parse::<u64>() {
                    Ok(u) if integer => Value::from(u),
                    _ => number(n).ok_or_else(|| format!("{name}: {w} is not a number"))?,
                },
            };
            if unique && out.contains(&v) {
                return Err(format!("{name}: {w} given twice"));
            }
            out.push(v);
        }
    }
    if out.len() < min_items {
        return Err(format!("{name}: at least {min_items}"));
    }
    Ok(Value::Array(out))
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
            number(n).ok_or_else(|| format!("{}: not a number", f.label))
        }
        Kind::Numbers {
            integer,
            min_items,
            unique,
        } => numbers(f, t, *integer, *min_items, *unique),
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
/// gone) keeps none. With no `item` (a field in no map item) its paths
/// read from the config's root.
///
/// In a map item (#227): `[field = a.b]` reads `a.b` inside `item`, and
/// `[field = <…>]` keeps the items whose field is the item's own key
/// (vdisplay's `<screen key>`: the screen's connector; none on a card that
/// lacks it). A key no item has anywhere in the sources (the `auto`
/// screen, the first free connected port) keeps every item, as any may be
/// the one the service drives.
pub fn nested_in(
    sources: &Value,
    spec: &str,
    config: &Value,
    fields: &[Field],
    value_field: Option<&str>,
    item: Option<&Item>,
) -> Option<Vec<String>> {
    let steps = steps(spec)?;
    sources.get(&steps.first()?.key)?;
    let mut at: Vec<&Value> = vec![sources];
    // The same steps with every item kept: what the sources name anywhere.
    let mut wide: Vec<&Value> = vec![sources];
    let mut field = value_field;
    for (n, step) in steps.iter().enumerate() {
        let last = n + 1 == steps.len();
        if step.pick.is_none() && last && n > 0 {
            field = Some(step.key.as_str());
            break;
        }
        let everywhere = under(&wide, &step.key, step.pick.is_some());
        let items = under(&at, &step.key, step.pick.is_some());
        at = match &step.pick {
            None | Some(Pick::All) => items,
            Some(Pick::Where { field, at }) if placeholder(at) => {
                let key = item.and_then(|i| i.path.last());
                let named = |i: &&Value| key.is_some_and(|k| shown(i.get(field)) == *k);
                if everywhere.iter().any(named) {
                    items.into_iter().filter(named).collect()
                } else {
                    items
                }
            }
            Some(Pick::Where { field, at }) => {
                let at = within(item, at);
                let now = svc::get(config, &at);
                let open = now.is_none_or(Value::is_null)
                    || fields
                        .iter()
                        .find(|f| f.path == at)
                        .is_some_and(|f| f.default.as_ref() == now);
                let want = shown(now);
                let kept: Vec<&Value> = items
                    .iter()
                    .copied()
                    .filter(|i| shown(i.get(field)) == want)
                    .collect();
                if kept.is_empty() && open { items } else { kept }
            }
        };
        wide = everywhere;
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

/// The values under `key` of each of `v`; with `pick`, the items of the
/// lists there.
fn under<'a>(v: &[&'a Value], key: &str, pick: bool) -> Vec<&'a Value> {
    let next = v.iter().filter_map(|x| x.get(key));
    if pick {
        next.filter_map(Value::as_array).flatten().collect()
    } else {
        next.collect()
    }
}

/// What a picker or a choice lists for `config` now (before [`choices`]
/// adds the empty, default and current ones); `None` for a nested picker
/// whose list the sources do not carry.
pub fn listed(f: &Field, fields: &[Field], sources: &Value, config: &Value) -> Option<Vec<String>> {
    match &f.kind {
        Kind::Picker(key) => Some(options(sources, key, f.option_value.as_deref())),
        Kind::Nested(spec) => nested_in(
            sources,
            spec,
            config,
            fields,
            f.option_value.as_deref(),
            f.item.as_ref(),
        ),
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
            if !f.depends().iter().any(|at| moved.contains(&at.join("."))) {
                continue;
            }
            let Some(list) = nested_in(
                sources,
                spec,
                config,
                fields,
                f.option_value.as_deref(),
                f.item.as_ref(),
            ) else {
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
/// listed ones; before them the empty one when it may be empty or is empty
/// now (#227: a port with no screen reads none, never the first card), the
/// schema's default when the list lacks it (vdisplay's `auto`), and the
/// current one when the list lacks it (a source gone from the network is
/// still what is set).
pub fn choices(f: &Field, listed: Vec<String>, current: &str) -> Vec<String> {
    let mut out = Vec::new();
    if f.nullable || current.is_empty() {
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
mod tests;
