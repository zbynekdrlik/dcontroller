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
    let schema = serde_json::from_str(include_str!(
        "../../../../e2e/fixtures/vdisplay-schema.json"
    ));
    let sources = serde_json::from_str(include_str!(
        "../../../../e2e/fixtures/vdisplay-sources.json"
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
