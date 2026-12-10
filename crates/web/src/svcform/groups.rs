//! A service's settings form in sections (#213, owner 8.12.2026: settings
//! in one look). An object of the schema is a section, its title said once
//! as the section's head and its fields named by their own titles; an
//! object whose items are all objects with the same fields (intercom's
//! "Hlasitosti v slúchadlách strihačov": Kamera 1 … Telefóny, each a level
//! in dB and a mute) is a table, one row per item and a column per field.
//! Pure: the panel (`svcpanel.rs`) draws what this gives, each input
//! bound to its [`Field`] as before (`settle`, pickers, the save unchanged).

use serde_json::{Map, Value};

use super::{Field, fields, text, unnull};

/// One part of the form, in the schema's order.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// The object's title (`A › B` for an object inside another); empty for
    /// the fields at the top of the config.
    pub head: String,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// Fields one after another, each by its own title.
    Fields(Vec<Field>),
    /// A row per item, a column per field the items share.
    Table(Table),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// Each column's head: the title every item gives the field, else its
    /// unit, else its key.
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The item's title (else its key).
    pub title: String,
    /// Its fields, one per column.
    pub cells: Vec<Field>,
}

/// An object node's properties, when it has any.
fn props<'a>(root: &'a Value, node: &'a Value) -> Option<&'a Map<String, Value>> {
    unnull(root, node)
        .0
        .get("properties")
        .and_then(Value::as_object)
        .filter(|p| !p.is_empty())
}

/// A node's title, else `key`.
fn title_of(root: &Value, node: &Value, key: &str) -> String {
    text(unnull(root, node).0, "title")
        .or_else(|| text(node, "title"))
        .unwrap_or_else(|| key.to_owned())
}

/// The form of `schema` in sections, every field of [`fields`] in exactly
/// one of them, in the schema's order.
pub fn sections(schema: &Value) -> Vec<Section> {
    let all = fields(schema);
    let mut out = Vec::new();
    if props(schema, schema).is_none() {
        if !all.is_empty() {
            out.push(Section {
                head: String::new(),
                body: Body::Fields(all),
            });
        }
        return out;
    }
    collect(schema, schema, &[], "", &all, &mut out);
    out
}

fn field<'a>(all: &'a [Field], path: &[String]) -> Option<&'a Field> {
    all.iter().find(|f| f.path == path)
}

fn collect(
    root: &Value,
    node: &Value,
    path: &[String],
    head: &str,
    all: &[Field],
    out: &mut Vec<Section>,
) {
    let Some(map) = props(root, node) else {
        return;
    };
    if !path.is_empty()
        && let Some(t) = table(root, map, path, all)
    {
        out.push(Section {
            head: head.to_owned(),
            body: Body::Table(t),
        });
        return;
    }
    let mut leaves: Vec<Field> = Vec::new();
    let flush = |leaves: &mut Vec<Field>, out: &mut Vec<Section>| {
        if !leaves.is_empty() {
            out.push(Section {
                head: head.to_owned(),
                body: Body::Fields(std::mem::take(leaves)),
            });
        }
    };
    for (key, child) in map {
        let mut p = path.to_vec();
        p.push(key.clone());
        if props(root, child).is_some() {
            flush(&mut leaves, out);
            let title = title_of(root, child, key);
            let sub = if head.is_empty() {
                title
            } else {
                format!("{head} › {title}")
            };
            collect(root, child, &p, &sub, all, out);
        } else if let Some(f) = field(all, &p) {
            leaves.push(f.clone());
        }
    }
    flush(&mut leaves, out);
}

/// The object `map` (at `path`) as a table, when it is a group of at least
/// two items that are all objects with the same leaf fields.
fn table(root: &Value, map: &Map<String, Value>, path: &[String], all: &[Field]) -> Option<Table> {
    if map.len() < 2 {
        return None;
    }
    let mut keys: Option<Vec<&String>> = None;
    let mut rows: Vec<Row> = Vec::new();
    for (item, node) in map {
        let leaves = props(root, node)?;
        if leaves.values().any(|v| props(root, v).is_some()) {
            return None;
        }
        let these: Vec<&String> = leaves.keys().collect();
        match &keys {
            None => keys = Some(these.clone()),
            Some(k) if *k != these => return None,
            Some(_) => {}
        }
        let mut cells = Vec::new();
        for leaf in these {
            let mut p = path.to_vec();
            p.extend([item.clone(), leaf.clone()]);
            cells.push(field(all, &p)?.clone());
        }
        rows.push(Row {
            title: title_of(root, node, item),
            cells,
        });
    }
    let keys = keys?;
    let columns = keys
        .iter()
        .enumerate()
        .map(|(j, key)| {
            let first = &rows[0].cells[j];
            let shared = rows
                .iter()
                .all(|r| r.cells[j].title == first.title && r.cells[j].title != r.title);
            if shared {
                first.title.clone()
            } else {
                first.unit.clone().unwrap_or_else(|| (*key).clone())
            }
        })
        .collect();
    Some(Table { columns, rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svcform::Kind;
    use serde_json::json;

    fn intercom() -> Value {
        serde_json::from_str(include_str!(
            "../../../../e2e/fixtures/intercom-schema.json"
        ))
        .expect("the hub's schema")
    }

    #[test]
    fn a_group_of_items_with_the_same_fields_is_a_table_and_its_title_a_head() {
        let s = sections(&intercom(), &Value::Null);
        let heads: Vec<&str> = s.iter().map(|x| x.head.as_str()).collect();
        assert_eq!(
            heads,
            [
                "Hlasitosti v slúchadlách strihačov",
                "Pípanie v slúchadlách"
            ]
        );
        let Body::Table(t) = &s[0].body else {
            panic!("{:?}", s[0].body)
        };
        // A column per shared field: the level's titles differ per item
        // (they are the item's name), so its head is its unit.
        assert_eq!(t.columns, ["dB", "Stlmené"]);
        let titles: Vec<&str> = t.rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Kamera 1",
                "Kamera 2",
                "Kamera 3",
                "Kamera 4",
                "Kamera 5",
                "Kamera 6",
                "Kamera 7",
                "Click",
                "FOH",
                "LV1",
                "Master",
                "Telefóny"
            ]
        );
        let cam1 = &t.rows[0].cells;
        assert_eq!(cam1[0].key(), "levels.cam1.db");
        assert_eq!(cam1[0].kind, Kind::Number { integer: false });
        assert_eq!(
            (cam1[0].unit.as_deref(), cam1[0].min, cam1[0].max),
            (Some("dB"), Some(-60.0), Some(12.0))
        );
        assert_eq!(
            (cam1[1].key(), &cam1[1].kind),
            ("levels.cam1.muted".into(), &Kind::Bool)
        );
        // No breadcrumb: the change list says the item once.
        assert_eq!(
            cam1[0].label,
            "Hlasitosti v slúchadlách strihačov › Kamera 1"
        );
        assert_eq!(
            cam1[1].label,
            "Hlasitosti v slúchadlách strihačov › Kamera 1 › Stlmené"
        );
        // The other object is a section of its fields by their own titles.
        let Body::Fields(f) = &s[1].body else {
            panic!("{:?}", s[1].body)
        };
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].title, "Pípanie v slúchadlách (každých 10 s)");
        // Every field once.
        let n: usize = s
            .iter()
            .map(|x| match &x.body {
                Body::Fields(f) => f.len(),
                Body::Table(t) => t.rows.iter().map(|r| r.cells.len()).sum(),
            })
            .sum();
        assert_eq!(n, fields(&intercom(), &Value::Null).len());
        // Items with no object inside: no head row above the columns.
        assert!(t.heads.is_empty());
    }

    #[test]
    fn objects_of_leaves_are_sections_and_top_fields_one_with_no_head() {
        let v: Value = serde_json::from_str(include_str!(
            "../../../../e2e/fixtures/vdisplay-v1-schema.json"
        ))
        .unwrap();
        let s = sections(&v, &Value::Null);
        let heads: Vec<&str> = s.iter().map(|x| x.head.as_str()).collect();
        // The config format (`const`) is no field (#213): no headless
        // section of its own.
        assert_eq!(heads, ["Sound", "HDMI output", "Picture"]);
        assert!(s.iter().all(|x| matches!(x.body, Body::Fields(_))));
        let Body::Fields(sound) = &s[0].body else {
            unreachable!()
        };
        assert_eq!(sound[1].title, "Gain");
        assert_eq!(sound[1].label, "Sound › Gain");
    }

    #[test]
    fn items_that_differ_or_nest_are_no_table() {
        // Different fields: sections, not a table.
        let differ = json!({"type": "object", "properties": {"g": {"title": "G", "type": "object", "properties": {
            "a": {"type": "object", "properties": {"x": {"type": "number"}}},
            "b": {"type": "object", "properties": {"y": {"type": "number"}}}
        }}}});
        let s = sections(&differ, &Value::Null);
        assert!(s.iter().all(|x| matches!(x.body, Body::Fields(_))), "{s:?}");
        assert_eq!(s[0].head, "G › a");
        // One item only: no table either.
        let one = json!({"type": "object", "properties": {"g": {"type": "object", "properties": {
            "a": {"type": "object", "properties": {"x": {"type": "number"}, "on": {"type": "boolean"}}}
        }}}});
        assert!(matches!(
            sections(&one, &Value::Null)[0].body,
            Body::Fields(_)
        ));
        // A shared title that is no item's name heads its column.
        let titled = json!({"type": "object", "properties": {"g": {"type": "object", "properties": {
            "a": {"title": "A", "type": "object", "properties": {"x": {"title": "Level", "type": "number"}}},
            "b": {"title": "B", "type": "object", "properties": {"x": {"title": "Level", "type": "number"}}}
        }}}});
        let Body::Table(t) = &sections(&titled, &Value::Null)[0].body else {
            panic!()
        };
        assert_eq!(t.columns, ["Level"]);
        // A schema with no object: one headless section of its one field.
        let flat = json!({"type": "integer"});
        assert_eq!(sections(&flat, &Value::Null).len(), 1);
    }

    /// vdisplay v0.1.42 (config v2, vstack#67): `screens` is a map of the
    /// box's connectors, each a screen with objects inside.
    fn vdisplay_v2() -> (Value, Value) {
        let schema: Value = serde_json::from_str(include_str!(
            "../../../../e2e/fixtures/vdisplay-schema.json"
        ))
        .unwrap();
        let screen = schema["properties"]["screens"]["default"]["auto"].clone();
        let config =
            json!({"version": 2, "screens": {"HDMI-A-1": screen.clone(), "HDMI-A-2": screen}});
        (schema, config)
    }

    #[test]
    fn a_maps_items_with_objects_inside_are_one_table_a_row_per_key() {
        let (schema, mut config) = vdisplay_v2();
        let s = sections(&schema, &config);
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].head, "Screens");
        let Body::Table(t) = &s[0].body else {
            panic!("{:?}", s[0].body)
        };
        // A row per connector, by its key (every item's title is "Screen").
        let rows: Vec<&str> = t.rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(rows, ["HDMI-A-1", "HDMI-A-2", "HDMI-A-3"]);
        // A column per leaf, in the schema's order; each object inside the
        // item named once above its columns.
        assert_eq!(
            t.columns,
            [
                "Dante channel",
                "Gain",
                "Device buffer",
                "Limiter ceiling",
                "Sound device",
                "Sound source",
                "Sound and picture",
                "On",
                "Graphics card",
                "Mode",
                "NDI stream",
                "NDI source"
            ]
        );
        assert_eq!(
            t.heads,
            [
                ("Sound".to_owned(), 7),
                (String::new(), 1),
                ("HDMI output".to_owned(), 2),
                ("Picture".to_owned(), 2)
            ]
        );
        let third: Vec<String> = t.rows[2].cells.iter().map(Field::key).collect();
        assert_eq!(third[7], "screens.HDMI-A-3.enabled");
        assert_eq!(third[11], "screens.HDMI-A-3.video.ndi_source");
        let n: usize = t.rows.iter().map(|r| r.cells.len()).sum();
        assert_eq!(n, fields(&schema, &config).len());
        // The config's own key (`auto`) is a row too, after the listed ones.
        config["screens"]["auto"] = config["screens"]["HDMI-A-1"].clone();
        let Body::Table(t) = &sections(&schema, &config)[0].body else {
            panic!()
        };
        assert_eq!(t.rows.last().unwrap().title, "auto");
        // One screen on a box that lists no connector: still its row.
        let mut none = schema.clone();
        none["properties"]["screens"]["properties"] = json!({});
        let one = json!({"version": 2, "screens": {"auto": config["screens"]["auto"].clone()}});
        let s = sections(&none, &one);
        let Body::Table(t) = &s[0].body else {
            panic!("{s:?}")
        };
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.rows[0].title, "auto");
    }
}
