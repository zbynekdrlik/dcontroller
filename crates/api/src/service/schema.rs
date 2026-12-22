//! Reading a rig service's JSON Schema (`GET /api/schema`, the common
//! contract): what a node is behind its `$ref`, `allOf` or union with null,
//! an object's members, and the keys nobody sets from here. The page's
//! settings form and the scenes' settings (#252) read a schema by these.

use serde_json::Value;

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
pub fn types(node: &Value) -> Vec<&str> {
    match node.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// The node itself and whether it may be null: `anyOf`/`oneOf` of one
/// schema and `{"type": "null"}`, or a type list holding `null`.
pub fn unnull<'a>(root: &'a Value, node: &'a Value) -> (&'a Value, bool) {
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

/// The non-empty string at `key` (`title`, `unit`, …).
pub fn text(node: &Value, key: &str) -> Option<String> {
    node.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// An object's members in the schema's order (#227), each with its schema:
/// its `properties`; for a map (an `additionalProperties` that is a
/// schema) then the keys of `at` (the config there) it does not list, each
/// by that schema. `None` for a node with no member to walk (a leaf); the
/// flag tells a map's items, named by their keys.
pub fn members<'a>(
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

/// The one value a node allows: its `const`, or an `enum` of one value. A
/// node with one value and no null is fixed (#213: vdisplay's config format
/// `version`, `const: 1`), as is a `readOnly` one: no field of the form.
pub fn one_value(node: &Value) -> Option<&Value> {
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
/// written or behind its `$ref`, `allOf` or union with null: no field of
/// the page's form and never in a new item.
pub fn hidden(root: &Value, node: &Value) -> bool {
    not_set_here(node) || not_set_here(unnull(root, node).0)
}
