//! `svcform`'s tests: the walk, the pickers and their nesting, against
//! vdisplay's and hand-written schemas.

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
    let f = fields(&schema(), &Value::Null);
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
    let f = fields(&schema(), &Value::Null);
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
    let f = &fields(&schema(), &Value::Null)[0];
    assert_eq!(
        choices(f, options(&sources, "ndi", None), "CAM 9"),
        ["", "CAM 9", "CAM 1", "CAM 2"]
    );
    assert_eq!(
        choices(f, options(&sources, "ndi", None), "CAM 2"),
        ["", "CAM 1", "CAM 2"]
    );
}

/// vdisplay's own answers at config v1 (vstack v0.1.33): `GET /api/schema`
/// as its release binary serves it, and `GET /api/sources` in its shape
/// (the NDI names neutral, the cards filled in). A box still on a vdisplay
/// before v0.1.42 serves this shape.
fn vdisplay() -> (Value, Value, Value) {
    let schema = serde_json::from_str(include_str!(
        "../../../../e2e/fixtures/vdisplay-v1-schema.json"
    ));
    let sources = serde_json::from_str(include_str!(
        "../../../../e2e/fixtures/vdisplay-v1-sources.json"
    ));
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
    let keys: Vec<String> = fields(&schema, &Value::Null)
        .iter()
        .map(Field::key)
        .collect();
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
    let keys: Vec<String> = fields(&s, &Value::Null).iter().map(Field::key).collect();
    assert_eq!(keys, ["mode", "pick", "listed", "scale", "edit", "gain"]);
    // A value or none (pydantic's `Optional[Literal]`): a choice.
    let f = fields(&s, &Value::Null);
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
    let f = fields(&schema, &Value::Null);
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
    let f = fields(&schema, &Value::Null);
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
    let f = fields(&schema, &Value::Null);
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
            nested_in(&json!({"cards": []}), bad, &json!({}), &[], None, None),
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
    let f = fields(&schema, &Value::Null);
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
    let f = fields(&schema, &Value::Null);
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
    let f = fields(&schema, &Value::Null);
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

/// One vdisplay screen as its config writes it (`ScreenConfig`): v0.1.46
/// writes no `dante_channel` (vstack#76, retired).
fn screen(enabled: bool, ndi: Value, card: &str, mode: &str) -> Value {
    json!({"audio": {"gain_db": 0.0, "latency_ms": 60,
            "limiter_ceiling_dbfs": -1.0, "pcm": "default", "source": "ndi",
            "sync": "lowest_latency"},
        "enabled": enabled, "output": {"card": card, "mode": mode},
        "video": {"bandwidth": "full", "ndi_source": ndi}})
}

/// vdisplay's own answers at config v2 (vstack#67; `cpus` since v0.1.43,
/// vstack#51; `audio.dante_channel` retired in v0.1.46, vstack#76): `GET
/// /api/schema` as the v0.1.46 release binary serves it, with a box's three
/// HDMI connectors listed as `config_schema(connectors)` lists them, and
/// `GET /api/sources` in its shape (an N100's card with HDMI-A-1..3, the
/// third with no monitor, and a second card). The config has two screens:
/// HDMI-A-3 has none yet (a port never set). The e2e double serves the
/// same files.
fn v2() -> (Value, Value, Value) {
    let schema = serde_json::from_str(include_str!(
        "../../../../e2e/fixtures/vdisplay-schema.json"
    ));
    let sources = serde_json::from_str(include_str!(
        "../../../../e2e/fixtures/vdisplay-sources.json"
    ));
    let config = json!({"version": 2, "screens": {
        "HDMI-A-1": screen(true, Value::Null, "auto", "auto"),
        "HDMI-A-2": screen(false, json!("CAM-A (Arena - TXT)"), "auto", "auto")}});
    (schema.unwrap(), sources.unwrap(), config)
}

/// The screens a form's fields are in, each once, in order.
fn items(f: &[Field]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in f
        .iter()
        .filter_map(|x| x.item.as_ref())
        .map(|i| i.path.join("."))
    {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

#[test]
fn a_maps_items_are_named_by_their_keys_and_carry_their_defaults() {
    let (schema, _, config) = v2();
    let f = fields(&schema, &config);
    // The box's CPU cores (v0.1.43, vstack#51), then three connectors of
    // eleven fields; the config format is no field, nor is the retired
    // Dante channel (v0.1.46, vstack#76).
    assert_eq!(f.len(), 34);
    assert_eq!(f[0].key(), "cpus");
    assert!(f[0].item.is_none());
    assert_eq!(
        items(&f),
        ["screens.HDMI-A-1", "screens.HDMI-A-2", "screens.HDMI-A-3"]
    );
    let keys: Vec<String> = f[12..23].iter().map(Field::key).collect();
    assert_eq!(
        keys,
        [
            "screens.HDMI-A-2.audio.gain_db",
            "screens.HDMI-A-2.audio.latency_ms",
            "screens.HDMI-A-2.audio.limiter_ceiling_dbfs",
            "screens.HDMI-A-2.audio.pcm",
            "screens.HDMI-A-2.audio.source",
            "screens.HDMI-A-2.audio.sync",
            "screens.HDMI-A-2.enabled",
            "screens.HDMI-A-2.output.card",
            "screens.HDMI-A-2.output.mode",
            "screens.HDMI-A-2.video.bandwidth",
            "screens.HDMI-A-2.video.ndi_source"
        ]
    );
    // An item of a map is named by its key, never by the item's title
    // ("Screen" for every port): the change list says which port.
    let ndi = by(&f, "screens.HDMI-A-2.video.ndi_source");
    assert_eq!(ndi.label, "Screens › HDMI-A-2 › Picture › NDI source");
    assert_eq!(ndi.title, "NDI source");
    assert_eq!(
        by(&f, "screens.HDMI-A-3.enabled").label,
        "Screens › HDMI-A-3 › On"
    );
    // Its item and what the schema gives a new one: vdisplay's own default
    // screen (`Config::default()`, the schema's `screens.default.auto`).
    let item = ndi.item.as_ref().unwrap();
    assert_eq!(item.path, ["screens", "HDMI-A-2"]);
    assert_eq!(
        item.defaults,
        schema["properties"]["screens"]["default"]["auto"]
    );
    assert_eq!(item.defaults, screen(true, Value::Null, "auto", "auto"));
    // A config v1 schema has no map: no field is in an item.
    let (v1, _, v1config) = vdisplay();
    assert!(fields(&v1, &v1config).iter().all(|x| x.item.is_none()));
}

#[test]
fn a_maps_other_keys_in_the_config_are_items_of_its_item_schema() {
    let (schema, _, mut config) = v2();
    // The default config's `auto` screen: no connector is called so, still
    // its row, after the listed ones.
    config["screens"]["auto"] = screen(true, Value::Null, "auto", "auto");
    let f = fields(&schema, &config);
    assert_eq!(f.len(), 45);
    assert_eq!(
        items(&f),
        [
            "screens.HDMI-A-1",
            "screens.HDMI-A-2",
            "screens.HDMI-A-3",
            "screens.auto"
        ]
    );
    assert_eq!(
        by(&f, "screens.auto.output.mode").label,
        "Screens › auto › HDMI output › Mode"
    );
    // A box that lists no connector (dev1's own answer: no DRM card): the
    // config's screens, never `screens` as one JSON field.
    let mut none = schema.clone();
    none["properties"]["screens"]["properties"] = json!({});
    let f = fields(&none, &config);
    assert_eq!(
        items(&f),
        ["screens.HDMI-A-1", "screens.HDMI-A-2", "screens.auto"]
    );
    assert!(f.iter().all(|x| x.kind != Kind::Json), "{f:?}");
    // With no screen, only the box's own field is left.
    let keys = |f: Vec<Field>| f.iter().map(Field::key).collect::<Vec<_>>();
    assert_eq!(
        keys(fields(&none, &json!({"version": 2, "screens": {}}))),
        ["cpus"]
    );
    assert_eq!(keys(fields(&none, &Value::Null)), ["cpus"]);
}

#[test]
fn a_mode_lists_within_its_own_screens_card_and_connector() {
    let (schema, sources, mut config) = v2();
    let f = fields(&schema, &config);
    let mode = |k: &str| by(&f, &format!("screens.{k}.output.mode")).clone();
    let modes = |k: &str, c: &Value| listed(&mode(k), &f, &sources, c).unwrap();
    // An auto card: the modes of the screen's own connector, on any card.
    assert_eq!(
        modes("HDMI-A-1", &config),
        ["1920x1080@60", "1920x1080@50", "1280x720@60", "1280x720@50"]
    );
    assert_eq!(modes("HDMI-A-2", &config), ["3840x2160@30", "1920x1080@50"]);
    // A port with no monitor has no mode listed (auto, its default, stays).
    assert!(modes("HDMI-A-3", &config).is_empty());
    // The card is the screen's own: card1's HDMI-A-1 has its own modes,
    // and card1 has no HDMI-A-2.
    config["screens"]["HDMI-A-1"]["output"]["card"] = json!("/dev/dri/card1");
    assert_eq!(modes("HDMI-A-1", &config), ["1920x1080@60", "1280x720@50"]);
    assert_eq!(modes("HDMI-A-2", &config), ["3840x2160@30", "1920x1080@50"]);
    config["screens"]["HDMI-A-2"]["output"]["card"] = json!("/dev/dri/card1");
    assert!(modes("HDMI-A-2", &config).is_empty());
    // It picks by its own screen's card; the key is no config path.
    assert_eq!(
        mode("HDMI-A-1").depends(),
        [vec!["screens", "HDMI-A-1", "output", "card"]]
    );
    // A screen key no connector has (`auto`: the first free connected
    // one): every connector's modes, as vdisplay's own page lists them.
    config["screens"]["auto"] = screen(true, Value::Null, "auto", "auto");
    let f = fields(&schema, &config);
    assert_eq!(
        listed(by(&f, "screens.auto.output.mode"), &f, &sources, &config).unwrap(),
        [
            "1920x1080@60",
            "1920x1080@50",
            "1280x720@60",
            "1280x720@50",
            "3840x2160@30",
            "2560x1440@60"
        ]
    );
}

#[test]
fn a_card_change_resets_only_its_own_screens_mode() {
    let (schema, sources, mut config) = v2();
    let f = fields(&schema, &config);
    config["screens"]["HDMI-A-1"]["output"]["mode"] = json!("1920x1080@50");
    config["screens"]["HDMI-A-2"]["output"]["mode"] = json!("1920x1080@50");
    // card1's HDMI-A-1 has no 1920x1080@50: its mode goes back to auto;
    // HDMI-A-2 keeps its.
    config["screens"]["HDMI-A-1"]["output"]["card"] = json!("/dev/dri/card1");
    assert_eq!(
        settle(&f, &sources, &mut config, "screens.HDMI-A-1.output.card"),
        ["screens.HDMI-A-1.output.mode"]
    );
    assert_eq!(
        config["screens"]["HDMI-A-1"]["output"],
        json!({"card": "/dev/dri/card1", "mode": "auto"})
    );
    assert_eq!(
        config["screens"]["HDMI-A-2"]["output"]["mode"],
        "1920x1080@50"
    );
    // A card that has the connector keeps a mode it lists.
    config["screens"]["HDMI-A-2"]["output"]["card"] = json!("/dev/dri/card0");
    assert!(settle(&f, &sources, &mut config, "screens.HDMI-A-2.output.card").is_empty());
    assert_eq!(
        config["screens"]["HDMI-A-2"]["output"]["mode"],
        "1920x1080@50"
    );
}

#[test]
fn a_change_in_a_screen_the_config_lacks_fills_it_from_the_schema_first() {
    let (schema, _, mut config) = v2();
    let f = fields(&schema, &config);
    let ndi = by(&f, "screens.HDMI-A-3.video.ndi_source");
    assert!(absent(ndi, &config));
    put(ndi, &mut config, json!("CAM-A (Arena - TXT)"));
    // The whole screen, as vdisplay makes a new one, with the change.
    assert_eq!(
        config["screens"]["HDMI-A-3"],
        screen(true, json!("CAM-A (Arena - TXT)"), "auto", "auto")
    );
    assert!(!absent(ndi, &config));
    // A screen it has keeps every other value; the config format stays.
    put(
        by(&f, "screens.HDMI-A-2.audio.gain_db"),
        &mut config,
        json!(-6),
    );
    let mut want = screen(false, json!("CAM-A (Arena - TXT)"), "auto", "auto");
    want["audio"]["gain_db"] = json!(-6);
    assert_eq!(config["screens"]["HDMI-A-2"], want);
    assert_eq!(config["version"], 2);
    // A field in no map item (v1): only the field.
    let (v1, _, _) = vdisplay();
    let f1 = fields(&v1, &Value::Null);
    let mut c = json!({});
    put(by(&f1, "output.mode"), &mut c, json!("auto"));
    assert_eq!(c, json!({"output": {"mode": "auto"}}));
    assert!(!absent(by(&f1, "output.mode"), &json!({})));
}

#[test]
fn a_new_items_defaults_take_a_const_and_the_objects_own_default() {
    // A map whose item has a fixed leaf (`const`), a leaf with its own
    // default and one whose default only the object names.
    let schema = json!({"type": "object", "properties": {"ports": {"type": "object",
        "additionalProperties": {"type": "object", "default": {"gain": -3, "on": false},
            "properties": {
                "kind": {"type": "string", "const": "hdmi"},
                "on": {"type": "boolean", "default": true},
                "gain": {"type": "number"}}},
        "properties": {"A": {"$ref": "#/properties/ports/additionalProperties"}}}}});
    let f = fields(&schema, &Value::Null);
    let on = by(&f, "ports.A.on");
    assert_eq!(
        on.item.as_ref().unwrap().defaults,
        json!({"gain": -3, "on": true, "kind": "hdmi"})
    );
    let mut config = json!({});
    put(on, &mut config, json!(false));
    assert_eq!(
        config,
        json!({"ports": {"A": {"gain": -3, "on": false, "kind": "hdmi"}}})
    );
}

/// dsg's gains by device (#456): a map of plain numbers, whose schema
/// names every item alike.
#[test]
fn a_maps_plain_value_is_titled_by_its_own_key() {
    let schema = json!({"type": "object", "properties": {"sources": {
        "type": "object", "title": "From Dante, by device",
        "additionalProperties": {"type": "number", "title": "Own gain", "unit": "dB",
            "minimum": -60, "maximum": 12, "default": 0}}}});
    let config = json!({"sources": {"songplayer-pp": -11.0, "nb-foh": 0.0}});
    let f = fields(&schema, &config);
    let titles: Vec<&str> = f.iter().map(|f| f.title.as_str()).collect();
    assert_eq!(titles, ["songplayer-pp", "nb-foh"]);
    let one = by(&f, "sources.songplayer-pp");
    assert_eq!(one.label, "From Dante, by device › songplayer-pp");
    assert_eq!((one.unit.as_deref(), one.min), (Some("dB"), Some(-60.0)));
}

#[test]
fn an_absent_value_is_offered_as_an_empty_choice() {
    let (schema, sources, config) = v2();
    let f = fields(&schema, &config);
    let card = by(&f, "screens.HDMI-A-3.output.card");
    let cards = listed(card, &f, &sources, &config).unwrap();
    // Not in the config: the empty choice shows it, not the first card.
    assert_eq!(
        choices(card, cards.clone(), ""),
        ["", "auto", "/dev/dri/card0", "/dev/dri/card1"]
    );
    // Set, a field that cannot be empty offers no empty choice.
    assert_eq!(
        choices(card, cards, "auto"),
        ["auto", "/dev/dri/card0", "/dev/dri/card1"]
    );
}

/// vdisplay v0.1.46 (vstack#76, owner 15.12.2026: no Dante inside
/// vdisplay): `audio.dante_channel` is `{"type": "null", "readOnly": true,
/// "deprecated": true}` with no title, and the sound source is `ndi` or
/// `off`. The form shows no Dante anywhere, and nothing it saves names one:
/// a new screen carries no retired key, a source is never `dante`.
#[test]
fn vdisplays_retired_dante_channel_is_no_field_and_no_save_names_dante() {
    let (schema, _, mut config) = v2();
    let f = fields(&schema, &config);
    assert!(
        f.iter()
            .all(|x| !x.key().contains("dante") && !x.label.contains("Dante")),
        "{f:?}"
    );
    for k in ["HDMI-A-1", "HDMI-A-2", "HDMI-A-3"] {
        let source = by(&f, &format!("screens.{k}.audio.source"));
        assert_eq!(source.kind, Kind::Choice(vec![json!("ndi"), json!("off")]));
        assert!(!source.nullable);
    }
    // A new screen is vdisplay's own new one (`Config::default()`): no
    // retired key.
    let third = by(&f, "screens.HDMI-A-3.audio.source");
    assert_eq!(
        third.item.as_ref().unwrap().defaults,
        schema["properties"]["screens"]["default"]["auto"]
    );
    put(third, &mut config, json!("off"));
    put(
        by(&f, "screens.HDMI-A-1.audio.source"),
        &mut config,
        json!("off"),
    );
    let mut want = screen(true, Value::Null, "auto", "auto");
    want["audio"]["source"] = json!("off");
    assert_eq!(config["screens"]["HDMI-A-3"], want);
    assert_eq!(config["screens"]["HDMI-A-1"], want);
    // The whole config the save sends names no Dante.
    assert!(!config.to_string().contains("dante"), "{config}");
}

/// A `deprecated` key (JSON Schema 2019-09) is no field, as a `readOnly`
/// one is: a leaf or a whole object, as written or behind a `$ref`. A new
/// item takes neither kind's value, even one its object's own `default`
/// names: the service keeps or ignores such a key, so the form never
/// writes one (vstack#76: v0.1.46 reads a retired `dante_channel` only as
/// null and never writes it back).
#[test]
fn a_deprecated_or_read_only_key_is_no_field_and_no_new_items_value() {
    let schema = json!({"type": "object", "properties": {
        "old": {"type": ["string", "null"], "deprecated": true, "default": null},
        "gone": {"type": "object", "deprecated": true,
            "properties": {"a": {"type": "number"}}},
        "via": {"$ref": "#/$defs/Old"},
        "kept": {"type": "number", "deprecated": false},
        "ports": {"type": "object",
            "additionalProperties": {"type": "object",
                "default": {"id": "x", "legacy": 1, "gain": -3},
                "properties": {
                    "id": {"type": "string", "readOnly": true, "default": "p"},
                    "legacy": {"type": "integer", "deprecated": true, "default": 2},
                    "on": {"type": "boolean", "default": true},
                    "gain": {"type": "number"}}},
            "properties": {"A": {"$ref": "#/properties/ports/additionalProperties"}}}},
        "$defs": {"Old": {"type": "integer", "deprecated": true}}});
    let f = fields(&schema, &Value::Null);
    let keys: Vec<String> = f.iter().map(Field::key).collect();
    assert_eq!(keys, ["kept", "ports.A.on", "ports.A.gain"]);
    let on = by(&f, "ports.A.on");
    assert_eq!(
        on.item.as_ref().unwrap().defaults,
        json!({"gain": -3, "on": true})
    );
    let mut config = json!({});
    put(on, &mut config, json!(false));
    assert_eq!(config, json!({"ports": {"A": {"gain": -3, "on": false}}}));
}

/// A key hidden only behind its `$ref` is still kept out of a new item,
/// even where the item's own `default` names it, and taking it out keeps
/// the other keys' order: the save's body and its change list follow it
/// (#267's review).
#[test]
fn a_new_item_drops_a_key_hidden_behind_its_ref_and_keeps_the_others_order() {
    let schema = json!({"type": "object", "properties": {"ports": {"type": "object",
        "additionalProperties": {"type": "object",
            "default": {"older": 5, "c": 3, "a": 1, "b": 2},
            "properties": {
                "older": {"$ref": "#/$defs/Old"},
                "c": {"type": "number"},
                "a": {"type": "number"},
                "b": {"type": "number"}}},
        "properties": {"A": {"$ref": "#/properties/ports/additionalProperties"}}}},
        "$defs": {"Old": {"type": "integer", "deprecated": true}}});
    let f = fields(&schema, &Value::Null);
    let item = by(&f, "ports.A.a").item.as_ref().unwrap();
    let keys: Vec<&String> = item.defaults.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["c", "a", "b"]);
}

/// A box still on vdisplay v0.1.43-v0.1.45 serves its own older schema:
/// `audio.dante_channel` a text-or-none field "Dante channel", the key in
/// every screen it writes. The form follows that box's schema, as it
/// follows every service's (#197: no per-service code), and a new screen
/// there is that box's own new one, the key at null.
#[test]
fn a_box_before_v0_1_46_keeps_its_own_older_screen() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../e2e/fixtures/vdisplay-0.1.43-schema.json"
    ))
    .unwrap();
    let mut old = screen(true, Value::Null, "auto", "auto");
    old["audio"]["dante_channel"] = Value::Null;
    let config = json!({"version": 2, "screens": {"HDMI-A-1": old.clone()}});
    let f = fields(&schema, &config);
    assert_eq!(f.len(), 37);
    let dante = by(&f, "screens.HDMI-A-1.audio.dante_channel");
    assert_eq!(
        (dante.title.as_str(), &dante.kind, dante.nullable),
        ("Dante channel", &Kind::Text, true)
    );
    let third = by(&f, "screens.HDMI-A-3.audio.source");
    assert_eq!(third.item.as_ref().unwrap().defaults, old);
}

/// vdisplay v0.1.43's CPU cores (vstack#51): a list of whole numbers or
/// none, typed and shown as `0, 1`, never as JSON; what the schema refuses
/// is refused by name before the save.
#[test]
fn a_list_of_numbers_is_typed_as_numbers_apart_and_checked_against_its_schema() {
    let (schema, _, config) = v2();
    let f = fields(&schema, &config);
    let cpus = by(&f, "cpus");
    assert_eq!(cpus.label, "CPU cores");
    assert_eq!(
        cpus.kind,
        Kind::Numbers {
            integer: true,
            min_items: 1,
            unique: true
        }
    );
    assert!(cpus.nullable);
    assert_eq!((cpus.min, cpus.max), (Some(0.0), Some(1023.0)));
    assert!(cpus.hint.starts_with("The core numbers"));
    // Commas, spaces or both; empty is none (every core).
    for typed in ["0, 1", "0 1", " 0,1 ", "0 ,  1"] {
        assert_eq!(parse(cpus, typed), Ok(json!([0, 1])), "{typed:?}");
    }
    assert_eq!(parse(cpus, "3"), Ok(json!([3])));
    assert_eq!(parse(cpus, " "), Ok(Value::Null));
    // Refused by name: what vdisplay's validate refuses.
    let refused = |typed: &str| parse(cpus, typed).unwrap_err();
    assert_eq!(refused("0, 0"), "CPU cores: 0 given twice");
    assert_eq!(refused("0, x"), "CPU cores: x is not a number");
    assert_eq!(refused("1.5"), "CPU cores: 1.5 is not a whole number");
    assert_eq!(refused("1024"), "CPU cores: 1024 is more than 1023");
    assert_eq!(refused("-1"), "CPU cores: -1 is less than 0");
    assert_eq!(refused("0,,1"), "CPU cores: an empty item");
    // Shown as typed: the list's numbers apart by commas; none is empty.
    assert_eq!(shown_as(cpus, Some(&json!([0, 1]))), "0, 1");
    assert_eq!(shown_as(cpus, Some(&Value::Null)), "");
    assert_eq!(shown_as(cpus, None), "");
    // Any other field as before: a list in a JSON field reads back as JSON
    // (review of #241: `a, b` would not parse again).
    let tags = fields(&schema_with_tags(), &Value::Null);
    let tag = by(&tags, "tags");
    assert_eq!(shown_as(tag, Some(&json!(["a", "b"]))), r#"["a","b"]"#);
    assert_eq!(
        parse(tag, &shown_as(tag, Some(&json!(["a", "b"])))),
        Ok(json!(["a", "b"]))
    );
    assert_eq!(shown(Some(&json!([0, 1]))), "[0,1]");
    // Whole numbers are read exactly, past 2^53 too.
    let mut big = schema.clone();
    big["properties"]["cpus"]["items"] = json!({"type": "integer"});
    let f = fields(&big, &config);
    assert_eq!(
        parse(by(&f, "cpus"), "9007199254740993, 9007199254740992"),
        Ok(json!([
            9_007_199_254_740_993_u64,
            9_007_199_254_740_992_u64
        ]))
    );
    // A field that may be a number or a list keeps its own bounds.
    let mut either = schema.clone();
    either["properties"]["cpus"] = json!({"type": ["integer", "array"], "minimum": 5, "items": {"type": "integer", "minimum": 0}});
    let f = fields(&either, &config);
    assert_eq!(by(&f, "cpus").kind, Kind::Number { integer: true });
    assert_eq!(by(&f, "cpus").min, Some(5.0));
    // A list that must hold one and may not be none: empty is refused.
    let mut must = schema.clone();
    must["properties"]["cpus"]["type"] = json!("array");
    let f = fields(&must, &config);
    let cpus = by(&f, "cpus");
    assert!(!cpus.nullable);
    assert_eq!(parse(cpus, ""), Err("CPU cores: at least 1".to_owned()));
    // A list of anything else is still edited as JSON (the generic form).
    assert_eq!(tag.kind, Kind::Json);
}

fn schema_with_tags() -> Value {
    json!({"type": "object", "properties": {
        "tags": {"type": "array", "items": {"type": "string"}}}})
}

/// The scenes name a value as the form does (#252): one rule, two readers.
#[test]
fn a_scenes_title_of_a_field_is_the_forms_label() {
    use mcontrol_api::service::restore::title_at;
    let (s1, _, c1) = vdisplay();
    let (s2, _, c2) = v2();
    for (schema, config) in [(s1, c1), (s2, c2)] {
        let all = fields(&schema, &config);
        assert!(all.len() > 3);
        for f in all {
            assert_eq!(title_at(&schema, &f.path), f.label);
        }
    }
}
