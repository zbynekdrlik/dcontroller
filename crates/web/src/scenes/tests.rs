//! Unit tests of the Scenes page's pure parts.
use super::*;
use dcontroller_api::{ApplyTotals, ChannelLevel};

fn report(device: &str, frames: u64, rx: Vec<ChannelLevel>) -> MeterReport {
    MeterReport {
        device: device.into(),
        frames,
        rx,
        ..MeterReport::default()
    }
}

fn lvl(channel: u16, dbfs: Option<f32>, muted: bool) -> ChannelLevel {
    ChannelLevel {
        channel,
        label: String::new(),
        dbfs,
        clip: false,
        muted,
    }
}

#[test]
fn a_level_is_silent_below_the_floor_muted_or_unsent() {
    let r = vec![report(
        "Rx-A",
        5,
        vec![
            lvl(1, Some(-12.0), false),
            lvl(2, Some(-80.0), false),
            lvl(3, None, true),
            lvl(4, None, false),
        ],
    )];
    assert_eq!(level_of(&r, "rx-a", 1), Some(("-12.0 dB".into(), false)));
    assert_eq!(level_of(&r, "rx-a", 2), Some(("< -60 dB".into(), true)));
    assert_eq!(level_of(&r, "rx-a", 3).map(|x| x.1), Some(true));
    assert_eq!(level_of(&r, "rx-a", 4).map(|x| x.1), Some(true));
    assert_eq!(level_of(&r, "rx-a", 9), None);
    assert_eq!(level_of(&r, "rx-b", 1), None);
    // No frame yet: no level, not "no signal".
    assert_eq!(
        level_of(&[report("rx-a", 0, vec![lvl(1, None, false)])], "rx-a", 1),
        None
    );
}

#[test]
fn receivers_are_devices_with_rx_channels() {
    let dev = |name: &str, rx: usize| dcontroller_api::Device {
        name: name.into(),
        channels: Some(dcontroller_api::Channels {
            tx: vec![],
            rx: (1..=rx as u16)
                .map(|c| dcontroller_api::RxChannel {
                    channel: c,
                    ..Default::default()
                })
                .collect(),
        }),
        ..Default::default()
    };
    let mut unread = dev("unread", 0);
    unread.channels = None;
    let d = dcontroller_api::Devices {
        devices: vec![dev("rx", 2), dev("tx-only", 0), unread],
        ..Default::default()
    };
    assert_eq!(receivers(&d), vec!["rx".to_owned()]);
}

#[test]
fn texts_read_plainly() {
    assert_eq!(source_text(&chan::Index::default(), &None), "nothing");
    let r = SceneResult {
        totals: ApplyTotals {
            rows: 4,
            changed: 2,
            kept: 1,
            failed: 1,
            held: 0,
            ok: 3,
            not_ok: 1,
        },
        ..SceneResult::default()
    };
    assert_eq!(
        totals_text(&r),
        "4 rows: 2 changed, 1 kept, 1 failed · read back: 3 as the scene, 1 not"
    );
    // #251: rows held (a name not on the network) are said only when there.
    let held = SceneResult {
        totals: ApplyTotals {
            rows: 6,
            held: 2,
            ..r.totals.clone()
        },
        ..r.clone()
    };
    assert_eq!(
        totals_text(&held),
        "6 rows: 2 changed, 1 kept, 1 failed, 2 held · read back: 3 as the scene, 1 not"
    );
    let mut pr = dcontroller_api::PreviewRow {
        change: true,
        scene: None,
        ..Default::default()
    };
    assert_eq!(preview_target(&chan::Index::default(), &pr), "→ nothing");
    pr.change = false;
    assert_eq!(preview_target(&chan::Index::default(), &pr), "unchanged");
    pr.held = true;
    assert_eq!(preview_target(&chan::Index::default(), &pr), "not sent");
    let renames = vec![
        SceneRename {
            old: "songplayer".into(),
            new: "songplayer-snv".into(),
            by: "the same box on ARC port 4440".into(),
        },
        SceneRename {
            old: "strih-obs".into(),
            new: "strih-snv-obs".into(),
            by: String::new(),
        },
    ];
    assert_eq!(
        renames_text(&renames),
        "songplayer → songplayer-snv, strih-obs → strih-snv-obs"
    );
    assert_eq!(
        Ask::Rename("mixed".into(), renames).question(),
        "Use new names in “mixed”: songplayer → songplayer-snv, strih-obs → \
         strih-snv-obs? The devices are not changed."
    );
    assert!(
        Ask::Switch("snv".into(), vec![RowKey::default(); 3], vec![])
            .question()
            .starts_with("Switch to scene “snv”? 3 subscription(s) change")
    );
}

#[test]
fn a_reply_is_its_value_or_its_refusal() {
    let ok = SceneReply {
        ok: true,
        message: String::new(),
        value: Some(3),
    };
    assert_eq!(reply(ok), Ok(3));
    let no: SceneReply<u8> = SceneReply {
        ok: false,
        message: "preview again".into(),
        value: None,
    };
    assert_eq!(reply(no), Err("preview again".into()));
    let empty: SceneReply<u8> = SceneReply {
        ok: true,
        message: String::new(),
        value: None,
    };
    assert!(reply(empty).is_err());
}

#[test]
fn a_way_back_by_itself_is_in_force_once_its_source_was_heard() {
    let mut s = Standby {
        back: "mix b".into(),
        source: "mixer".into(),
        after_s: 3,
        heard: true,
        cannot: String::new(),
    };
    assert_eq!(
        standby_text(&s),
        ("mix b by itself after 3 s without mixer".into(), "chip ok")
    );
    s.heard = false;
    assert_eq!(
        standby_text(&s),
        (
            "mix b by itself: off, mixer not heard yet".into(),
            "chip warn"
        )
    );
    // What stands in its way comes first.
    (s.heard, s.cannot) = (true, "no scene named \"mix b\"".into());
    assert_eq!(
        standby_text(&s),
        (
            "mix b by itself: off, no scene named \"mix b\"".into(),
            "chip warn"
        )
    );
}

#[test]
fn the_last_switch_reads_plainly() {
    let mut l = LastSwitch {
        name: "snv".into(),
        user: "op@x".into(),
        ..Default::default()
    };
    assert_eq!(last_state(&l), "every row is as the scene");
    l.waiting = vec!["yamaha".into(), "strih".into()];
    assert_eq!(last_state(&l), "waiting for 2 receiver(s)");
    l.held = 3;
    assert_eq!(
        last_state(&l),
        "3 row(s) held: a name is not on the network"
    );
    l.differs = vec![Default::default(), Default::default()];
    assert_eq!(last_state(&l), "2 row(s) differ from the scene now");
    l.gone = true;
    assert_eq!(last_state(&l), "the scene was deleted since");
}

#[test]
fn the_follow_says_who_waits_and_what_was_set_on_arrival() {
    assert_eq!(
        waiting_text(&["yamaha".into(), "strih".into()]),
        "Set when on: yamaha, strih"
    );
    let a = SceneArrival {
        device: "yamaha".into(),
        at: 1,
        totals: ApplyTotals {
            rows: 3,
            changed: 2,
            kept: 1,
            failed: 0,
            held: 0,
            ok: 2,
            not_ok: 1,
        },
        message: String::new(),
    };
    assert_eq!(
        arrival_text(&a),
        "yamaha came online: 2 changed, 1 kept, 0 failed · read back: 2 as the scene, 1 not"
    );
    let mut held = a.clone();
    held.totals.held = 1;
    assert_eq!(
        arrival_text(&held),
        "yamaha came online: 2 changed, 1 kept, 0 failed, 1 held · read back: 2 as the scene, 1 not"
    );
}

/// #252: the rig services beside the Dante rows, said only when there are any.
#[test]
fn the_services_part_reads_plainly() {
    use dcontroller_api::{SettingsPreview, SettingsResult};
    let row = SettingRow::default();
    assert_eq!(
        Ask::Switch("snv".into(), vec![], vec![row.clone(); 2]).question(),
        "Switch to scene “snv”? 0 subscription(s) and 2 setting(s) change; the state now is \
         saved first as the way back."
    );
    let mut d = SceneDraft {
        scene: Scene {
            name: "cams".into(),
            ..Scene::default()
        },
        values: vec![SettingsPreview {
            name: "vcapture · cam2".into(),
            ..SettingsPreview::default()
        }],
        over: None,
    };
    assert_eq!(
        Ask::Save(d.clone()).question(),
        "Save scene “cams” with 0 rows of no receiver and the settings of vcapture · cam2?"
    );
    d.scene.devices = vec!["dsg".into()];
    d.values.clear();
    assert_eq!(
        Ask::Save(d).question(),
        "Save scene “cams” with 0 rows of dsg?"
    );
    // Over a stored one: what the new one no longer holds is named.
    let gone = ["mbc-snv".to_owned(), "vcapture 10.0.0.2:8896".to_owned()];
    assert_eq!(
        over_words("20. 12. 2026", &[], &[]),
        ", over the one of 20. 12. 2026?"
    );
    assert_eq!(
        over_words("20. 12. 2026", &gone, &[]),
        ", over the one of 20. 12. 2026? No longer in it: mbc-snv, vcapture 10.0.0.2:8896."
    );
    assert_eq!(
        over_words("20. 12. 2026", &[], &["strih-snv-obs".to_owned()]),
        ", over the one of 20. 12. 2026? Off the network, kept as saved: strih-snv-obs."
    );

    let mut l = LastSwitch {
        settings: vec![SettingsPreview {
            trouble: "no answer".into(),
            ..SettingsPreview::default()
        }],
        ..LastSwitch::default()
    };
    assert_eq!(last_state(&l), "1 service(s) not compared");
    l.settings_waiting = vec!["vcapture · cam2".into()];
    assert_eq!(last_state(&l), "waiting for 1 service(s)");
    l.waiting = vec!["dsg".into()];
    assert_eq!(last_state(&l), "waiting for 1 receiver(s), 1 service(s)");
    l.settings[0].rows = vec![row];
    assert_eq!(last_state(&l), "1 setting(s) differ from the scene now");
    l.differs = vec![Default::default()];
    assert_eq!(
        last_state(&l),
        "1 row(s), 1 setting(s) differ from the scene now"
    );

    let mut r = SceneResult {
        settings: vec![SettingsResult {
            action: "changed".into(),
            ok: true,
            ..SettingsResult::default()
        }],
        ..SceneResult::default()
    };
    assert!(all_ok(&r));
    assert!(totals_text(&r).ends_with(" not · services: 1 changed, 0 kept, 0 failed"));
    r.settings[0].ok = false;
    assert!(!all_ok(&r));
}

#[test]
fn a_ticked_service_that_went_off_can_still_be_unticked() {
    let s = |id: &str| SceneService {
        service: id.into(),
        name: format!("app · {id}"),
    };
    let ticked = ["b".to_owned()];
    assert_eq!(
        settings::offered(&[s("a"), s("b")], &ticked, vec![s("c")]),
        [s("c"), s("b")]
    );
    assert_eq!(
        settings::offered(&[s("b")], &ticked, vec![s("b")]),
        [s("b")]
    );
}

/// A draft that comes after the form was changed is not shown.
#[test]
fn a_draft_is_shown_only_for_the_form_as_it_stands() {
    let form = |n: &str| SceneSave {
        name: n.into(),
        devices: vec!["dsg".into()],
        ..SceneSave::default()
    };
    assert!(same_form(&form("snv"), &form("snv")));
    assert!(!same_form(&form("snv"), &form("pp")));
}

/// "Save again…" waits for the services only when the scene holds some.
#[test]
fn a_scene_is_saved_again_once_its_parts_are_read() {
    let mut s = Scene::default();
    assert!(can_save_again(&s, true, false));
    assert!(!can_save_again(&s, false, true));
    s.settings.push(dcontroller_api::SceneSetting::default());
    assert!(!can_save_again(&s, true, false));
    assert!(can_save_again(&s, true, true));
}

/// "Save again…" chooses what is there now, by its name now.
#[test]
fn a_scene_saved_again_chooses_what_it_held_and_is_there() {
    let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        held_of(&s(&["DSG", "mbc-snv"]), &s(&["dsg", "gone"])),
        ["DSG"]
    );
    // A receiver that is off stays chosen (#324).
    assert_eq!(
        again_of(&s(&["mbc-snv", "DSG"]), &s(&["off", "dsg"])),
        ["off", "DSG"]
    );
}

#[test]
fn a_chosen_receiver_is_off_only_when_it_is_not_listed() {
    let dev = |name: &str, read: bool| dcontroller_api::Device {
        name: name.into(),
        channels: read.then(|| dcontroller_api::Channels {
            rx: vec![dcontroller_api::RxChannel::default()],
            tx: vec![],
        }),
        ..Default::default()
    };
    let d = dcontroller_api::Devices {
        devices: vec![dev("a", true), dev("unread", false)],
        ..Default::default()
    };
    let chosen = ["gone".to_owned(), "unread".to_owned(), "a".to_owned()];
    let of = |v: Vec<(String, bool)>| -> Vec<String> {
        v.into_iter()
            .map(|(n, off)| if off { format!("{n} off") } else { n })
            .collect()
    };
    assert_eq!(
        of(choices(Some(&Ok(d)), &chosen)),
        ["a", "gone off", "unread"]
    );
    // Without a list nothing is known to be off.
    let failed = Err("no answer".to_owned());
    assert_eq!(of(choices(Some(&failed), &chosen)), chosen);
    assert_eq!(of(choices(None, &chosen)), chosen);
}
