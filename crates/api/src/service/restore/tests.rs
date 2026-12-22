use serde_json::json;

use super::super::{diff, get};
use super::*;

/// A camera's settings as its service describes them (vcapture's shape).
fn camera() -> Value {
    json!({"type": "object", "properties": {
        "version": {"const": 1},
        "jxs": {"title": "JPEG XS", "type": "object", "properties": {
            "host": {"title": "Target", "type": "string"},
            "bpp_max": {"title": "Bits per pixel, most", "type": "number"},
            "hold": {"title": "Hold", "anyOf": [{"type": "integer"}, {"type": "null"}]},
            "serial": {"type": "string", "readOnly": true},
            "old": {"type": "null", "deprecated": true}}},
        "tags": {"title": "Tags", "type": "array", "items": {"type": "string"}}}})
}

fn paths(v: &[Changed]) -> Vec<&str> {
    v.iter().map(|c| c.path.as_str()).collect()
}

#[test]
fn saved_settings_go_back_and_the_services_own_keys_stay() {
    let saved = json!({"version": 1, "tags": ["a", "b"], "jxs": {"host": "strih-snv", "bpp_max": 3.0,
        "hold": null, "serial": "A", "old": null}});
    let now = json!({"version": 1, "tags": ["b"], "jxs": {"host": "strih-pp", "bpp_max": 3,
        "hold": 40, "serial": "B", "old": null}});
    let r = restore(&camera(), &now, &saved).unwrap();
    assert_eq!(
        r.config,
        json!({"version": 1, "tags": ["a", "b"], "jxs": {"host": "strih-snv", "bpp_max": 3,
            "hold": null, "serial": "B", "old": null}})
    );
    assert_eq!(
        paths(&diff(&now, &r.config)),
        ["tags.0", "tags.1", "jxs.host", "jxs.hold"]
    );
    assert!(r.kept.is_empty());
    // Settings as saved ask for nothing.
    let same = restore(&camera(), &saved, &saved).unwrap();
    assert!(diff(&saved, &same.config).is_empty());
}

#[test]
fn a_saved_key_the_service_does_not_know_is_another_shape() {
    let now = json!({"jxs": {"host": "a"}});
    let e = restore(&camera(), &now, &json!({"jxs": {"host": "a", "port": 5}})).unwrap_err();
    assert_eq!(e, "another config shape: JPEG XS › port is not there now");
    // One its schema names is only not set now.
    let r = restore(&camera(), &now, &json!({"jxs": {"host": "a", "hold": 5}})).unwrap();
    assert_eq!(r.config, json!({"jxs": {"host": "a", "hold": 5}}));
    // A value where keys were.
    let e = restore(&camera(), &now, &json!({"jxs": "a"})).unwrap_err();
    assert_eq!(e, "another config shape: JPEG XS is of another kind now");
}

#[test]
fn another_config_version_is_another_shape_with_or_without_a_schema() {
    let (now, saved) = (json!({"version": 2, "a": 1}), json!({"version": 1, "a": 1}));
    let e = restore(&json!({}), &now, &saved).unwrap_err();
    assert_eq!(e, "another config shape: version is 2 now, 1 saved");
    let fixed = json!({"properties": {"format": {"title": "Format", "enum": ["v2"]}}});
    let e = restore(&fixed, &json!({"format": "v2"}), &json!({"format": "v1"})).unwrap_err();
    assert_eq!(e, "another config shape: Format is v2 now, v1 saved");
}

#[test]
fn a_key_the_saved_settings_do_not_name_is_kept_and_told() {
    let now = json!({"jxs": {"host": "a", "bpp_max": 3, "hold": null}});
    let r = restore(&camera(), &now, &json!({"jxs": {"host": "b"}})).unwrap();
    assert_eq!(
        r.config,
        json!({"jxs": {"host": "b", "bpp_max": 3, "hold": null}})
    );
    assert_eq!(r.kept, [["jxs".to_owned(), "bpp_max".to_owned()]]);
}

/// A map (vdisplay's screens): its items are the saved ones, each by its key.
#[test]
fn a_map_holds_the_saved_items_and_no_other() {
    let schema = json!({"properties": {"screens": {"title": "Screens", "type": "object",
        "additionalProperties": {"$ref": "#/$defs/S"}}},
        "$defs": {"S": {"title": "Screen", "type": "object", "properties": {
            "mode": {"title": "Mode", "type": "string"},
            "gone": {"type": "null", "deprecated": true}}}}});
    let now = json!({"screens": {"A": {"mode": "x"}, "C": {"mode": "z"}}});
    let saved = json!({"screens": {"A": {"mode": "y"}, "B": {"mode": "x", "gone": null}}});
    let r = restore(&schema, &now, &saved).unwrap();
    assert_eq!(
        r.config,
        json!({"screens": {"A": {"mode": "y"}, "B": {"mode": "x"}}})
    );
    assert!(r.kept.is_empty());
    let keys = |p: &str| p.split('.').map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(
        title_at(&schema, &keys("screens.B.mode")),
        "Screens › B › Mode"
    );
    assert_eq!(get(&r.config, &keys("screens.B.mode")), Some(&json!("x")));
}

#[test]
fn a_field_is_named_by_its_titles_and_a_list_item_by_its_number() {
    let s = json!({"properties": {
        "out": {"title": "Output", "properties": {"mode": {"title": "Mode"}, "same": {"title": "Output"}}},
        "in": {"title": "Inputs", "type": "array", "items": {"properties": {"gain": {"title": "Gain"}}}}}});
    let t = |k: &[&str]| title_at(&s, &k.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>());
    assert_eq!(t(&["out", "mode"]), "Output › Mode");
    assert_eq!(t(&["out", "same"]), "Output");
    assert_eq!(t(&["in", "0", "gain"]), "Inputs › 1 › Gain");
    assert_eq!(t(&["new", "x"]), "new › x");
    assert_eq!(t(&[]), "(all)");
}

#[test]
fn a_configs_values_are_its_leaves() {
    let v = values(&json!({"a": {"b": 1}, "c": null}));
    assert_eq!(paths(&v), ["a.b"]);
    assert_eq!(v[0].after, "1");
}
