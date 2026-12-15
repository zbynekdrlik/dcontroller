//! A service's settings form in sections (#213, owner 8.12.2026: settings
//! in one look). An object of the schema is a section, its title said once
//! as the section's head and its fields named by their own titles; an
//! object whose items are all objects with the same fields (intercom's
//! "Hlasitosti v slúchadlách strihačov": Kamera 1 … Telefóny, each a level
//! in dB and a mute) is a table, one row per item and a column per field.
//! Items may hold objects (#227: vdisplay's screens, each with its Sound,
//! HDMI output and Picture): their leaves are the columns, each object
//! named once above its own. A map's items (vdisplay's connectors) are a
//! table even alone, each row by its key.
//! Pure: the panel (`svcpanel.rs`) draws what this gives, each input
//! bound to its [`Field`] as before (`settle`, pickers, the save unchanged).

use dcontroller_api::service as svc;
use serde_json::Value;

use super::{Field, fields, members, text, unnull};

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
    /// Above the columns, when the items hold objects (#227): each such
    /// object's title once and how many columns it spans, in order; an
    /// empty title over a field of the item itself. Empty when every field
    /// is the item's own.
    pub heads: Vec<(String, usize)>,
    /// Each column's head: the title every item gives the field, else its
    /// unit, else its key.
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The item's title (else its key); a map's item by its key (#227).
    pub title: String,
    /// A map's item: its path in the config (#227), so the page marks a row
    /// the config lacks; `None` for an item of any other group.
    pub item: Option<Vec<String>>,
    /// Its fields, one per column.
    pub cells: Vec<Field>,
}

/// An object node's members (`super::members`) with the config there.
fn object<'a>(
    root: &'a Value,
    node: &'a Value,
    config: &Value,
    path: &[String],
) -> Option<(bool, Vec<(String, &'a Value)>)> {
    members(unnull(root, node).0, svc::get(config, path))
}

/// A node's title, else `key`.
fn title_of(root: &Value, node: &Value, key: &str) -> String {
    text(unnull(root, node).0, "title")
        .or_else(|| text(node, "title"))
        .unwrap_or_else(|| key.to_owned())
}

/// The form of `schema` (with `config`'s own map items, #227) in sections,
/// every field of [`fields`] in exactly one of them, in the schema's order.
pub fn sections(schema: &Value, config: &Value) -> Vec<Section> {
    let all = fields(schema, config);
    let mut out = Vec::new();
    if object(schema, schema, config, &[]).is_none() {
        if !all.is_empty() {
            out.push(Section {
                head: String::new(),
                body: Body::Fields(all),
            });
        }
        return out;
    }
    let at = Walk {
        root: schema,
        config,
        all: &all,
    };
    at.collect(schema, &[], "", &mut out);
    out
}

/// What every step of the walk reads.
struct Walk<'a> {
    root: &'a Value,
    config: &'a Value,
    all: &'a [Field],
}

impl Walk<'_> {
    fn field(&self, path: &[String]) -> Option<&Field> {
        self.all.iter().find(|f| f.path == path)
    }

    /// The member at `at` makes a field: it is one, or holds one.
    fn has_field(&self, at: &[String]) -> bool {
        self.all.iter().any(|f| f.path.starts_with(at))
    }

    fn collect(&self, node: &Value, path: &[String], head: &str, out: &mut Vec<Section>) {
        let Some((map, list)) = object(self.root, node, self.config, path) else {
            return;
        };
        // A member that makes no field is no member (#267: a key the
        // operator does not set, `super::hidden`, or an object of only
        // such keys): it splits no section and keeps no group of items
        // from being a table.
        let list: Vec<(String, &Value)> = list
            .into_iter()
            .filter(|(k, _)| self.has_field(&path_to(path, k)))
            .collect();
        if !path.is_empty()
            && let Some(t) = self.table(map, &list, path)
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
        for (key, child) in list {
            let mut p = path.to_vec();
            p.push(key.clone());
            if object(self.root, child, self.config, &p).is_some() {
                flush(&mut leaves, out);
                let title = if map {
                    key.clone()
                } else {
                    title_of(self.root, child, &key)
                };
                let sub = if head.is_empty() {
                    title
                } else {
                    format!("{head} › {title}")
                };
                self.collect(child, &p, &sub, out);
            } else if let Some(f) = self.field(&p) {
                leaves.push(f.clone());
            }
        }
        flush(&mut leaves, out);
    }

    /// The object at `path` (its members `list`) as a table: a group of at
    /// least two items (a map's, at least one) that are all objects with
    /// the same fields, an object inside an item flattened into its
    /// leaves.
    fn table(&self, map: bool, list: &[(String, &Value)], path: &[String]) -> Option<Table> {
        if list.len() < if map { 1 } else { 2 } {
            return None;
        }
        let mut shape: Option<Vec<Vec<String>>> = None;
        let mut rows: Vec<Row> = Vec::new();
        for (item, node) in list {
            let mut at = path.to_vec();
            at.push(item.clone());
            object(self.root, node, self.config, &at)?;
            let cells: Vec<Field> = self
                .all
                .iter()
                .filter(|f| f.path.len() > at.len() && f.path.starts_with(&at))
                .cloned()
                .collect();
            let these: Vec<Vec<String>> =
                cells.iter().map(|f| f.path[at.len()..].to_vec()).collect();
            if these.is_empty() {
                return None;
            }
            match &shape {
                None => shape = Some(these),
                Some(s) if *s != these => return None,
                Some(_) => {}
            }
            rows.push(Row {
                title: if map {
                    item.clone()
                } else {
                    title_of(self.root, node, item)
                },
                item: map.then(|| at.clone()),
                cells,
            });
        }
        let shape = shape?;
        let columns = shape
            .iter()
            .enumerate()
            .map(|(j, rel)| {
                let first = &rows[0].cells[j];
                let shared = rows
                    .iter()
                    .all(|r| r.cells[j].title == first.title && r.cells[j].title != r.title);
                if shared {
                    first.title.clone()
                } else {
                    first
                        .unit
                        .clone()
                        .unwrap_or_else(|| rel[rel.len() - 1].clone())
                }
            })
            .collect();
        Some(Table {
            heads: self.heads(list[0].1, &path_to(path, &list[0].0), &shape),
            columns,
            rows,
        })
    }

    /// The head row over the columns `shape` (paths inside the first item,
    /// `node` at `at`): each object inside it named once over its columns.
    fn heads(&self, node: &Value, at: &[String], shape: &[Vec<String>]) -> Vec<(String, usize)> {
        if shape.iter().all(|rel| rel.len() == 1) {
            return Vec::new();
        }
        let inner = object(self.root, node, self.config, at)
            .map(|(_, l)| l)
            .unwrap_or_default();
        let mut out: Vec<(Option<String>, String, usize)> = Vec::new();
        for rel in shape {
            let key = (rel.len() > 1).then(|| rel[0].clone());
            match out.last_mut() {
                Some((k, _, n)) if *k == key => *n += 1,
                _ => {
                    let title = key
                        .as_ref()
                        .map(|k| {
                            inner.iter().find(|(m, _)| m == k).map_or_else(
                                || k.clone(),
                                |(m, child)| title_of(self.root, child, m),
                            )
                        })
                        .unwrap_or_default();
                    out.push((key, title, 1));
                }
            }
        }
        out.into_iter().map(|(_, t, n)| (t, n)).collect()
    }
}

fn path_to(path: &[String], key: &str) -> Vec<String> {
    let mut p = path.to_vec();
    p.push(key.to_owned());
    p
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
        // Items with no object inside: no head row above the columns; no
        // map, so no row is a map item.
        assert!(t.heads.is_empty());
        assert!(t.rows.iter().all(|r| r.item.is_none()));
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

    /// A key the operator does not set (`readOnly`, `deprecated`, #267) is
    /// no part of the form: an object of them between two fields does not
    /// split them into two sections, and one among a group's items does
    /// not keep the group from being a table (#267's review).
    #[test]
    fn a_hidden_object_splits_no_section_and_keeps_no_table_from_forming() {
        let s = json!({"type": "object", "properties": {
            "a": {"type": "number"},
            "gone": {"type": "object", "deprecated": true,
                "properties": {"x": {"type": "number"}}},
            "b": {"type": "number"}}});
        let out = sections(&s, &Value::Null);
        assert_eq!(out.len(), 1, "{out:?}");
        let Body::Fields(f) = &out[0].body else {
            panic!("{out:?}")
        };
        assert_eq!(f.iter().map(Field::key).collect::<Vec<_>>(), ["a", "b"]);
        let item = json!({"type": "object", "properties": {"level": {"type": "number"}}});
        let g = json!({"type": "object", "properties": {"g": {"type": "object", "title": "G",
            "properties": {"k1": item, "k2": item,
                "meta": {"type": "object", "readOnly": true,
                    "properties": {"n": {"type": "string"}}}}}}});
        let out = sections(&g, &Value::Null);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].head, "G");
        let Body::Table(t) = &out[0].body else {
            panic!("{out:?}")
        };
        let rows: Vec<&str> = t.rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(rows, ["k1", "k2"]);
    }

    /// The same one level down: an object that is not hidden itself but
    /// holds only hidden keys (a v0.1.46 `audio` with nothing but the
    /// retired `dante_channel`) makes no field, so it is no member either
    /// (#267's second review).
    #[test]
    fn an_object_of_only_hidden_keys_splits_no_section_and_keeps_no_table_from_forming() {
        let retired = json!({"type": "null", "readOnly": true, "deprecated": true});
        let s = json!({"type": "object", "properties": {
            "a": {"type": "number"},
            "audio": {"type": "object", "properties": {"dante_channel": retired}},
            "b": {"type": "number"}}});
        let out = sections(&s, &Value::Null);
        assert_eq!(out.len(), 1, "{out:?}");
        let Body::Fields(f) = &out[0].body else {
            panic!("{out:?}")
        };
        assert_eq!(f.iter().map(Field::key).collect::<Vec<_>>(), ["a", "b"]);
        let item = json!({"type": "object", "properties": {"level": {"type": "number"}}});
        let g = json!({"type": "object", "properties": {"g": {"type": "object", "title": "G",
            "properties": {"k1": item, "k2": item,
                "meta": {"type": "object",
                    "properties": {"n": {"type": "string", "deprecated": true}}}}}}});
        let out = sections(&g, &Value::Null);
        assert_eq!(out.len(), 1, "{out:?}");
        let Body::Table(t) = &out[0].body else {
            panic!("{out:?}")
        };
        let rows: Vec<&str> = t.rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(rows, ["k1", "k2"]);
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

    /// vdisplay's config v2 (vstack#67; v0.1.46's schema, vstack#76): `screens`
    /// is a map of the box's connectors, each a screen with objects inside.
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
        // The box's own field first (CPU cores, v0.1.43), headless, then
        // the screens.
        assert_eq!(s.len(), 2, "{s:?}");
        assert_eq!(s[0].head, "");
        let Body::Fields(top) = &s[0].body else {
            panic!("{:?}", s[0].body)
        };
        assert_eq!(
            top.iter().map(|f| f.title.as_str()).collect::<Vec<_>>(),
            ["CPU cores"]
        );
        let s = &s[1..];
        assert_eq!(s[0].head, "Screens");
        let Body::Table(t) = &s[0].body else {
            panic!("{:?}", s[0].body)
        };
        // A row per connector, by its key (every item's title is "Screen").
        let rows: Vec<&str> = t.rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(rows, ["HDMI-A-1", "HDMI-A-2", "HDMI-A-3"]);
        // A column per leaf, in the schema's order; each object inside the
        // item named once above its columns. No Dante channel: v0.1.46
        // retired it (`readOnly`, `deprecated`, vstack#76).
        assert_eq!(
            t.columns,
            [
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
                ("Sound".to_owned(), 6),
                (String::new(), 1),
                ("HDMI output".to_owned(), 2),
                ("Picture".to_owned(), 2)
            ]
        );
        // Each row knows its screen: the page marks one the config lacks.
        let items: Vec<Option<String>> = t
            .rows
            .iter()
            .map(|r| r.item.as_ref().map(|p| p.join(".")))
            .collect();
        assert_eq!(
            items,
            [
                Some("screens.HDMI-A-1".to_owned()),
                Some("screens.HDMI-A-2".to_owned()),
                Some("screens.HDMI-A-3".to_owned())
            ]
        );
        let third: Vec<String> = t.rows[2].cells.iter().map(Field::key).collect();
        assert_eq!(third[6], "screens.HDMI-A-3.enabled");
        assert_eq!(third[10], "screens.HDMI-A-3.video.ndi_source");
        // Every field is in the table but the box's CPU cores, in its own
        // section above.
        let n: usize = t.rows.iter().map(|r| r.cells.len()).sum();
        assert_eq!(n + 1, fields(&schema, &config).len());
        // The config's own key (`auto`) is a row too, after the listed ones.
        config["screens"]["auto"] = config["screens"]["HDMI-A-1"].clone();
        let Body::Table(t) = &sections(&schema, &config)[1].body else {
            panic!()
        };
        assert_eq!(t.rows.last().unwrap().title, "auto");
        // One screen on a box that lists no connector: still its row.
        let mut none = schema.clone();
        none["properties"]["screens"]["properties"] = json!({});
        let one = json!({"version": 2, "screens": {"auto": config["screens"]["auto"].clone()}});
        let s = sections(&none, &one);
        let Body::Table(t) = &s[1].body else {
            panic!("{s:?}")
        };
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.rows[0].title, "auto");
    }
}
