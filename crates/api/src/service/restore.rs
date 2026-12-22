//! Putting saved settings back into a rig service (#252): the config a
//! service is sent so it holds what a scene saved, built over the config it
//! holds now. The service's own schema says which keys are the operator's:
//! a read-only or retired key keeps its value of now, a map holds the
//! saved items and no other, a key the saved config does not know keeps
//! its value. A saved config of another shape is refused, never written.

use serde_json::{Map, Value};

use super::schema::{hidden, one_value, text, unnull};
use super::{Changed, same};

/// The config that puts saved settings back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Restored {
    pub config: Value,
    /// The keys the service has a value for and the saved config does not
    /// name: left as they are.
    pub kept: Vec<Vec<String>>,
}

/// `saved` put back over `now` as `schema` describes the service's config;
/// `Err`: the service has another config shape (a saved key it lacks, a
/// list of keys where a value was, another config version), named by the
/// field's title.
pub fn restore(schema: &Value, now: &Value, saved: &Value) -> Result<Restored, String> {
    let w = Walk { schema };
    // The config's version is its shape (contract §1.2), whatever the
    // schema says of the key; one that only one side has is another too.
    let version = |c: &Value| c.get("version").filter(|v| !v.is_null()).cloned();
    let (is, was) = (version(now), version(saved));
    if !same(
        is.as_ref().unwrap_or(&Value::Null),
        was.as_ref().unwrap_or(&Value::Null),
    ) {
        let say = |v: Option<Value>| v.map_or_else(|| "none".to_owned(), |v| super::text(&v));
        let why = format!("is {} now, {} saved", say(is), say(was));
        return Err(w.other_shape(&["version".to_owned()], &why));
    }
    let mut kept = Vec::new();
    let mut at = Vec::new();
    let config = over(&w, Some(schema), now, saved, &mut at, &mut kept)?;
    Ok(Restored { config, kept })
}

/// The walk's constant part.
struct Walk<'a> {
    schema: &'a Value,
}

impl Walk<'_> {
    fn other_shape(&self, at: &[String], why: &str) -> String {
        format!("another config shape: {} {why}", title_at(self.schema, at))
    }
}

/// The schema of `key` in an object's `node`: its property, else (a map)
/// its items'.
fn child<'a>(node: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    let node = node?;
    node.get("properties")
        .and_then(|p| p.get(key))
        .or_else(|| items_of_map(node))
}

/// Whether an object of `node` must have `key`.
fn required(node: &Value, key: &str) -> bool {
    node.get("required")
        .and_then(Value::as_array)
        .is_some_and(|r| r.iter().any(|k| k == key))
}

/// The item of `now` each item of `saved` is: the one with the same values
/// of the keys the operator does not set (a serial), else the one at its
/// place that no other is.
fn found_again<'a>(
    w: &Walk<'_>,
    item: Option<&Value>,
    now: &'a [Value],
    saved: &[Value],
) -> Vec<Option<&'a Value>> {
    let item = item.map(|n| unnull(w.schema, n).0);
    let is = |n: &Value, s: &Value| {
        let mut own = s
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| !v.is_null() && child(item, k).is_some_and(|c| hidden(w.schema, c)))
            .peekable();
        own.peek().is_some() && own.all(|(k, v)| n.get(k).is_some_and(|n| same(n, v)))
    };
    let mut taken = vec![false; now.len()];
    let mut out = vec![None; saved.len()];
    for (i, s) in saved.iter().enumerate() {
        let at = std::iter::once(i)
            .chain(0..now.len())
            .find(|n| now.get(*n).is_some_and(|x| !taken[*n] && is(x, s)));
        if let Some(n) = at {
            taken[n] = true;
            out[i] = now.get(n);
        }
    }
    for (i, o) in out.iter_mut().enumerate().filter(|(_, o)| o.is_none()) {
        *o = now.get(i).filter(|_| !taken[i]);
    }
    out
}

/// A map's item schema (`additionalProperties` that is a schema).
fn items_of_map(node: &Value) -> Option<&Value> {
    node.get("additionalProperties").filter(|a| a.is_object())
}

fn over(
    w: &Walk<'_>,
    node: Option<&Value>,
    now: &Value,
    saved: &Value,
    at: &mut Vec<String>,
    kept: &mut Vec<Vec<String>>,
) -> Result<Value, String> {
    let (node, nullable) = node.map_or((None, false), |n| {
        let (n, null) = unnull(w.schema, n);
        (Some(n), null)
    });
    // A value the service allows one of.
    let fixed = !nullable && node.is_some_and(|n| one_value(n).is_some());
    if fixed && !same(now, saved) {
        return Err(w.other_shape(
            at,
            &format!("is {} now, {} saved", super::text(now), super::text(saved)),
        ));
    }
    match (now, saved) {
        (Value::Object(n), Value::Object(s)) => objects(w, node, n, s, at, kept),
        // Set or taken off as a whole.
        (Value::Null, _) => fresh(w, node, None, &[], saved, at),
        (_, Value::Null) => Ok(Value::Null),
        _ if now.is_object() != saved.is_object() || now.is_array() != saved.is_array() => {
            Err(w.other_shape(at, "is of another kind now"))
        }
        // One value by two spellings (50, 50.0) stays as the service has it.
        _ if same(now, saved) => Ok(now.clone()),
        _ => {
            let v = fresh(w, node, Some(now), &[], saved, at)?;
            Ok(if same(now, &v) { now.clone() } else { v })
        }
    }
}

fn objects(
    w: &Walk<'_>,
    node: Option<&Value>,
    now: &Map<String, Value>,
    saved: &Map<String, Value>,
    at: &mut Vec<String>,
    kept: &mut Vec<Vec<String>>,
) -> Result<Value, String> {
    let map = node.is_some_and(|n| items_of_map(n).is_some());
    let mut out = Map::new();
    for (k, n) in now {
        let c = child(node, k);
        at.push(k.clone());
        match saved.get(k) {
            _ if c.is_some_and(|c| hidden(w.schema, c)) => {
                out.insert(k.clone(), n.clone());
            }
            // Stored as not set, and not a null the service would take.
            Some(Value::Null)
                if c.is_some_and(|c| !unnull(w.schema, c).1)
                    && !node.is_some_and(|n| required(n, k)) => {}
            Some(s) => {
                out.insert(k.clone(), over(w, c, n, s, at, kept)?);
            }
            // An item the map did not have then.
            None if map => {}
            None => {
                if !n.is_null() {
                    kept.push(at.clone());
                }
                out.insert(k.clone(), n.clone());
            }
        }
        at.pop();
    }
    for (k, s) in saved.iter().filter(|(k, _)| !now.contains_key(*k)) {
        let c = child(node, k);
        if s.is_null() || c.is_some_and(|c| hidden(w.schema, c)) {
            continue;
        }
        at.push(k.clone());
        if c.is_none() {
            return Err(w.other_shape(at, "is not there now"));
        }
        out.insert(k.clone(), fresh(w, c, None, &[], s, at)?);
        at.pop();
    }
    Ok(Value::Object(out))
}

/// `saved` as a new value of `node`, taken whole: what is `now` there (a
/// list's item as [`found_again`]) gives only the keys the operator does not
/// set, and a new item never carries one (contract §1.3). A key its schema
/// does not name is another shape here too, unless one of `peers` (the
/// list's items now) has it.
fn fresh(
    w: &Walk<'_>,
    node: Option<&Value>,
    now: Option<&Value>,
    peers: &[Value],
    saved: &Value,
    at: &mut Vec<String>,
) -> Result<Value, String> {
    let node = node.map(|n| unnull(w.schema, n).0);
    match saved {
        Value::Array(list) => {
            let item = node.and_then(|n| n.get("items")).filter(|i| i.is_object());
            let peers = now.and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            let mut out = Vec::with_capacity(list.len());
            let was = found_again(w, item, peers, list);
            for (i, (x, was)) in list.iter().zip(was).enumerate() {
                at.push(i.to_string());
                out.push(fresh(w, item, was, peers, x, at)?);
                at.pop();
            }
            Ok(Value::Array(out))
        }
        Value::Object(o) => {
            // Its schema lists its keys and names no others beside them.
            let closed = node.is_some_and(|n| {
                n.get("properties").is_some()
                    && n.get("additionalProperties") != Some(&true.into())
                    && ["oneOf", "anyOf", "allOf"]
                        .iter()
                        .all(|k| n.get(k).is_none())
            });
            let there = |k: &str| now.into_iter().chain(peers).any(|n| n.get(k).is_some());
            let own = |k: &str| child(node, k).is_some_and(|c| hidden(w.schema, c));
            let mut out = Map::new();
            for (k, x) in o.iter().filter(|(k, _)| !own(k)) {
                let c = child(node, k);
                at.push(k.clone());
                if closed && c.is_none() && !there(k) {
                    // Stored as not set (`with_unset`), and gone since.
                    if x.is_null() {
                        at.pop();
                        continue;
                    }
                    return Err(w.other_shape(at, "is not there now"));
                }
                out.insert(
                    k.clone(),
                    fresh(w, c, now.and_then(|n| n.get(k)), &[], x, at)?,
                );
                at.pop();
            }
            for (k, n) in now.and_then(Value::as_object).into_iter().flatten() {
                if own(k) {
                    out.insert(k.clone(), n.clone());
                }
            }
            Ok(Value::Object(out))
        }
        _ => Ok(saved.clone()),
    }
}

/// `config` as a scene stores it: a key the service leaves out while it is
/// not set, and may hold null or be left out, is written as null, so
/// putting the config back takes off what was set since.
pub fn with_unset(schema: &Value, config: &Value) -> Value {
    unset_in(schema, schema, config)
}

fn unset_in(root: &Value, node: &Value, v: &Value) -> Value {
    let Value::Object(o) = v else {
        return v.clone();
    };
    let node = unnull(root, node).0;
    let mut out: Map<String, Value> = o
        .iter()
        .map(|(k, x)| {
            let x = child(Some(node), k).map_or_else(|| x.clone(), |c| unset_in(root, c, x));
            (k.clone(), x)
        })
        .collect();
    // A map's item that is not there is no key left unset.
    let named = node
        .get("properties")
        .filter(|_| items_of_map(node).is_none())
        .and_then(Value::as_object);
    for (k, c) in named.into_iter().flatten() {
        let (at, nullable) = unnull(root, c);
        let optional = !required(node, k) && one_value(at).is_none();
        if !o.contains_key(k) && (nullable || optional) && !hidden(root, c) {
            out.insert(k.clone(), Value::Null);
        }
    }
    Value::Object(out)
}

/// The field at `keys` named by `schema`'s titles, as the settings form
/// names it: each title under its parents' (`Output › Mode`), one its
/// parent already says said once, a map's item by its key, a list's item
/// by its number from 1; a key the schema does not know by itself.
pub fn title_at(schema: &Value, keys: &[String]) -> String {
    let mut node = Some(unnull(schema, schema).0);
    let mut said: Vec<String> = Vec::new();
    for key in keys {
        let list = node.and_then(|n| n.get("items"));
        let raw = child(node, key);
        let title = match (list, key.parse::<usize>()) {
            (Some(_), Ok(i)) => (i + 1).to_string(),
            _ if node.is_some_and(|n| items_of_map(n).is_some()) => key.clone(),
            _ => raw
                .and_then(|r| text(unnull(schema, r).0, "title").or_else(|| text(r, "title")))
                .unwrap_or_else(|| key.clone()),
        };
        if said.last() != Some(&title) {
            said.push(title);
        }
        node = raw.or(list).map(|n| unnull(schema, n).0);
    }
    if said.is_empty() {
        "(all)".to_owned()
    } else {
        said.join(" › ")
    }
}

/// The fields a config holds, each with its value (`Changed::after`).
pub fn values(config: &Value) -> Vec<Changed> {
    super::diff(&Value::Null, config)
}

#[cfg(test)]
mod tests;
