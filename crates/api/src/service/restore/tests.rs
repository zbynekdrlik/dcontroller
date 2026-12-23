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

/// A schema with a map and a list of items, each with the service's own key.
fn items() -> Value {
    let item = json!({"type": "object", "properties": {
        "mode": {"title": "Mode", "type": "string"},
        "serial": {"type": "string", "readOnly": true}}});
    json!({"properties": {
        "screens": {"title": "Screens", "additionalProperties": item.clone()},
        "outs": {"title": "Outputs", "type": "array", "items": item.clone()},
        "extra": {"title": "Extra", "anyOf": [item, {"type": "null"}]},
        "free": {"title": "Free", "type": "object"}}})
}

#[test]
fn an_unknown_key_is_another_shape_also_inside_what_is_not_there_now() {
    let now = json!({"screens": {}, "outs": [], "extra": null, "free": {}});
    for (saved, at) in [
        (
            json!({"screens": {"B": {"mode": "x", "old": 1}}}),
            "Screens › B › old",
        ),
        (
            json!({"outs": [{"mode": "x", "old": 1}]}),
            "Outputs › 1 › old",
        ),
        (json!({"extra": {"mode": "x", "old": 1}}), "Extra › old"),
    ] {
        assert_eq!(
            restore(&items(), &now, &saved).unwrap_err(),
            format!("another config shape: {at} is not there now")
        );
    }
    // An object whose schema names no key takes any, as a new value.
    let lacks = json!({"screens": {}});
    let r = restore(&items(), &lacks, &json!({"free": {"a": 1}})).unwrap();
    assert_eq!(r.config["free"], json!({"a": 1}));
}

#[test]
fn a_list_items_own_keys_stay_the_services() {
    let now = json!({"outs": [{"mode": "x", "serial": "NOW"}]});
    let saved = json!({"outs": [{"mode": "y", "serial": "OLD"}, {"mode": "z", "serial": "OLD2"}]});
    let r = restore(&items(), &now, &saved).unwrap();
    assert_eq!(
        r.config["outs"],
        json!([{"mode": "y", "serial": "NOW"}, {"mode": "z"}])
    );
    let same = json!({"outs": [{"mode": "x", "serial": "OLD"}]});
    let r = restore(&items(), &now, &same).unwrap();
    assert!(diff(&now, &r.config).is_empty());
}

#[test]
fn the_config_version_counts_also_read_only_or_on_one_side_alone() {
    let own = json!({"properties": {"version": {"const": 2, "readOnly": true}, "a": {}}});
    for (schema, now, saved, said) in [
        (
            &own,
            json!({"version": 2, "a": 1}),
            json!({"version": 1, "a": 1}),
            "2 now, 1 saved",
        ),
        (
            &own,
            json!({"version": 2, "a": 1}),
            json!({"a": 1}),
            "2 now, none saved",
        ),
        (
            &own,
            json!({"a": 1}),
            json!({"version": 1, "a": 1}),
            "none now, 1 saved",
        ),
    ] {
        assert_eq!(
            restore(schema, &now, &saved).unwrap_err(),
            format!("another config shape: version is {said}")
        );
    }
}

#[test]
fn a_stored_config_says_which_keys_are_not_set() {
    let v = with_unset(&camera(), &json!({"version": 1, "jxs": {"host": "a"}}));
    // `hold` may be null, `bpp_max` may be left out; `old` is retired.
    assert_eq!(
        v,
        json!({"version": 1, "tags": null, "jxs": {"host": "a", "bpp_max": null, "hold": null}})
    );
    let map = with_unset(&items(), &json!({"screens": {"A": {"mode": "x"}}}));
    assert_eq!(
        map,
        json!({"screens": {"A": {"mode": "x"}}, "outs": null, "extra": null, "free": null})
    );
    // And back: what was set since is taken off.
    let now = json!({"version": 1, "jxs": {"host": "a", "hold": 5}});
    let r = restore(&camera(), &now, &v).unwrap();
    assert_eq!(r.config["jxs"], json!({"host": "a", "hold": null}));
}

/// A schema that does not name every key is open: a list as it is now, and
/// a key one of its items has now or its union may name, is no other shape.
#[test]
fn a_lists_key_the_schema_does_not_name_is_no_other_shape_while_it_is_there() {
    let now = json!({"outs": [{"mode": "x", "gain": 3}], "screens": {}});
    let r = restore(&items(), &now, &now).unwrap();
    assert_eq!(r.config, now);
    let saved = json!({"outs": [{"mode": "x", "gain": 3}, {"mode": "y", "gain": 4}]});
    let r = restore(&items(), &now, &saved).unwrap();
    assert_eq!(r.config["outs"], saved["outs"]);
    let union = json!({"properties": {"legs": {"type": "array", "items": {
        "properties": {"kind": {"type": "string"}},
        "oneOf": [{"properties": {"port": {}}}, {"properties": {"file": {}}}]}}}});
    let saved = json!({"legs": [{"kind": "udp", "port": 5}]});
    let r = restore(&union, &json!({"legs": []}), &saved).unwrap();
    assert_eq!(r.config, saved);
}

#[test]
fn a_key_stored_as_not_set_is_never_another_shape_nor_a_maps_item() {
    let saved = json!({"screens": {"B": {"mode": "x", "hold": null}}});
    let r = restore(&items(), &json!({"screens": {}}), &saved).unwrap();
    assert_eq!(r.config, json!({"screens": {"B": {"mode": "x"}}}));
    let map = json!({"properties": {"A": {"type": ["object", "null"]}},
        "additionalProperties": {"type": "object"}});
    assert_eq!(with_unset(&map, &json!({"B": {}})), json!({"B": {}}));
}

/// An item the service marks as its own by a read-only key keeps that
/// key's settings wherever it stands in the list now.
#[test]
fn a_list_item_is_found_again_by_its_read_only_keys() {
    let schema = json!({"type": "object", "properties": {"outs": {"title": "Outputs", "type": "array",
        "items": {"type": "object", "properties": {
            "serial": {"type": "string", "readOnly": true},
            "mode": {"title": "Mode", "type": "string"}}}}}});
    let saved = json!({"outs": [{"serial": "A", "mode": "a"}, {"serial": "B", "mode": "b"}]});
    let now = json!({"outs": [{"serial": "B", "mode": "b"}, {"serial": "A", "mode": "x"}]});
    let r = restore(&schema, &now, &saved).unwrap();
    assert_eq!(r.config, saved);
    // A read-only value nobody there has (it moves by itself): by place.
    let now = json!({"outs": [{"serial": "C", "mode": "x"}, {"serial": "D", "mode": "y"}]});
    let r = restore(&schema, &now, &saved).unwrap();
    assert_eq!(
        r.config,
        json!({"outs": [{"serial": "C", "mode": "a"}, {"serial": "D", "mode": "b"}]})
    );
}

/// The way back takes off a key set since that may be left out and may not
/// be null.
#[test]
fn an_optional_key_set_since_is_taken_off_again() {
    let before = with_unset(&camera(), &json!({"version": 1, "jxs": {"host": "a"}}));
    let now = json!({"version": 1, "jxs": {"host": "a", "bpp_max": 3}});
    let r = restore(&camera(), &now, &before).unwrap();
    assert_eq!(r.config, json!({"version": 1, "jxs": {"host": "a"}}));
    assert_eq!(paths(&diff(&now, &r.config)), ["jxs.bpp_max"]);
    assert!(r.kept.is_empty());
    // A key the service requires is never stored as not set.
    let mut must = camera();
    must["properties"]["jxs"]["required"] = json!(["bpp_max"]);
    let v = with_unset(&must, &json!({"jxs": {"host": "a"}}));
    assert!(v["jxs"].get("bpp_max").is_none());
}

/// A value goes through the page and back as it was: else a scene's save
/// is refused as moved.
#[test]
fn a_number_reads_back_as_it_was_written() {
    let v: Value = serde_json::from_str("2.2566299438476563").unwrap();
    let back: Value = serde_json::from_str(&v.to_string()).unwrap();
    assert_eq!(v, json!(2.256_629_943_847_656_3_f64));
    assert_eq!(v, back);
}

#[test]
fn a_scene_puts_vswitchers_settings_back_by_its_own_schema() {
    // vswitcher 0.10.0 as its simulator answers (#329): a layout that sets
    // the strih sets it through the same contract as any service.
    let read = |t: &str| serde_json::from_str::<Value>(t).unwrap();
    let schema = read(include_str!(
        "../../../../../e2e/fixtures/vswitcher-0.10.0/schema.json"
    ));
    let saved = read(include_str!(
        "../../../../../e2e/fixtures/vswitcher-0.10.0/config.json"
    ));
    let mut now = saved.clone();
    now["fadeMs"] = json!(900);
    now["moderatoriOver"] = json!("cam2");
    now["names"]["cam2"] = json!("Pódium");
    now["ndi"]["program"]["on"] = json!(true);
    let r = restore(&schema, &now, &saved).unwrap();
    assert_eq!(r.config, saved);
    assert!(r.kept.is_empty(), "{:?}", r.kept);
}
