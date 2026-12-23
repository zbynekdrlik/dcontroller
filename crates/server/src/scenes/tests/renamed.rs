//! #251: rows of a scene naming a device renamed outside dcontroller.
use super::*;
use crate::known::beside::Beside;

// #251: a device a scene names was renamed outside dcontroller (Dante
// Controller), as at SNV on 12.12.2026: `mixed` still names `songplayer`,
// `strih-obs`, while the box lists `songplayer-snv`, `strih-snv-obs`.

/// A listed device with its clock id (its box) and its RX and TX labels.
fn boxed(name: &str, address: &str, clock: &str, rx: &[&str], tx: &[&str]) -> api::Device {
    let n = |i: usize| u16::try_from(i + 1).unwrap();
    api::Device {
        name: name.into(),
        address: address.into(),
        clock: Some(api::Clock {
            id: clock.into(),
            ..api::Clock::default()
        }),
        channels: Some(api::Channels {
            rx: rx
                .iter()
                .enumerate()
                .map(|(i, l)| api::RxChannel {
                    channel: n(i),
                    label: (*l).into(),
                    ..api::RxChannel::default()
                })
                .collect(),
            tx: tx
                .iter()
                .enumerate()
                .map(|(i, l)| api::TxChannel {
                    channel: n(i),
                    label: (*l).into(),
                })
                .collect(),
        }),
        ..api::Device::default()
    }
}

/// The SNV rig after the renames: dsg's "TO SG 1/2" re-routed by hand to
/// songplayer-snv, RX 3 "Spare" on songplayer-snv too (a real difference
/// from the scene), the strih PC's two apps on ports 4440 and 4441, the
/// OBS's "Program L" on dsg's STREAM master L (as set at 17:15).
fn renamed_rig() -> api::Devices {
    let mut dsg = boxed(
        "dsg",
        "10.0.0.50:4440",
        "dsg-box",
        &["TO SG 1", "TO SG 2", "Spare"],
        &["STREAM master L"],
    );
    let rx = &mut dsg.channels.as_mut().unwrap().rx;
    rx[0].source = src("01", "songplayer-snv");
    rx[1].source = src("02", "songplayer-snv");
    rx[2].source = src("01", "songplayer-snv");
    let mut obs = boxed(
        "strih-snv-obs",
        "10.0.0.115:4440",
        "strih-pc",
        &["Program L", "Program R"],
        &[],
    );
    obs.channels.as_mut().unwrap().rx[0].source = src("STREAM master L", "dsg");
    net(vec![
        dsg,
        boxed(
            "songplayer-snv",
            "10.0.0.107:4440",
            "sp-box",
            &[],
            &["01", "02"],
        ),
        obs,
        boxed(
            "strih-snv-intercom",
            "10.0.0.115:4441",
            "strih-pc",
            &["REPRO L", "REPRO R"],
            &[],
        ),
    ])
}

/// What the box remembers: the old names' last records (before the
/// renames), and every device listed now (written on each known pass).
fn remembered(now: &api::Devices) -> Vec<(api::Device, i64)> {
    let mut k = vec![
        (
            boxed(
                "songplayer",
                "10.0.0.107:4440",
                "sp-box",
                &[],
                &["01", "02"],
            ),
            100,
        ),
        (
            boxed(
                "strih-obs",
                "10.0.0.115:4440",
                "strih-pc",
                &["Program L", "Program R"],
                &[],
            ),
            100,
        ),
    ];
    k.extend(now.devices.iter().map(|d| (d.clone(), 200)));
    k
}

fn addr(device: &str, address: &str) -> api::SceneAddress {
    api::SceneAddress {
        device: device.into(),
        address: address.into(),
    }
}

/// `mixed` as saved on 1.12.: the old names, and dsg's RX 3 with nothing.
fn mixed() -> api::Scene {
    api::Scene {
        name: "mixed".into(),
        devices: vec!["dsg".into(), "strih-obs".into()],
        rows: vec![
            row("dsg", 1, "TO SG 1", src("01", "songplayer")),
            row("dsg", 2, "TO SG 2", src("02", "songplayer")),
            row("dsg", 3, "Spare", None),
            row("strih-obs", 1, "Program L", src("STREAM master L", "dsg")),
            row("strih-obs", 2, "Program R", None),
        ],
        addresses: vec![
            addr("dsg", "10.0.0.50:4440"),
            addr("songplayer", "10.0.0.107:4440"),
            addr("strih-obs", "10.0.0.115:4440"),
        ],
        ..api::Scene::default()
    }
}

const BY_BOX: &str = "the same box on ARC port 4440";

fn rename(old: &str, new: &str, by: &str) -> api::SceneRename {
    api::SceneRename {
        old: old.into(),
        new: new.into(),
        by: by.into(),
    }
}

#[test]
fn a_device_renamed_outside_is_matched_by_its_box_and_its_rows_are_never_sent() {
    let now = renamed_rig();
    let known = remembered(&now);
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    assert!(absent.is_empty(), "{absent:?}");
    let scene = mixed();
    let fates = renames::resolve(&scene, &now, &known, &absent);
    // strih-snv-intercom is the same PC (clock id) on another port: not it.
    assert_eq!(
        fates.renames(),
        vec![
            rename("songplayer", "songplayer-snv", BY_BOX),
            rename("strih-obs", "strih-snv-obs", BY_BOX)
        ]
    );
    let p = preview_with(&scene, &now, &absent, &fates);
    assert_eq!(p.renames, fates.renames());
    // Only the real difference is a change: dsg's Spare.
    assert_eq!(p.changes, 1);
    assert!(p.rows[2].change && !p.rows[2].held);
    for i in [0, 1] {
        let r = &p.rows[i];
        assert!(r.held && !r.change && !r.missing, "{r:?}");
        assert_eq!(
            r.warnings[0],
            "source songplayer is songplayer-snv now: not sent until the scene takes the new name"
        );
    }
    for i in [3, 4] {
        let r = &p.rows[i];
        assert!(r.held && r.missing && !r.change, "{r:?}");
        assert_eq!(
            r.warnings[0],
            "the receiver is strih-snv-obs now: this row cannot be set until the scene takes the new name"
        );
    }
    let all = p.warnings.join(" | ");
    assert!(
        all.contains(
            "songplayer is songplayer-snv now (renamed outside dcontroller, the same box on ARC \
             port 4440): its rows are not set until the scene takes the new name"
        ),
        "{all}"
    );
    assert!(all.contains("strih-obs is strih-snv-obs now"), "{all}");
    assert!(!all.contains("strih-obs is not on the network"), "{all}");
    // The switch holds those rows: nothing is sent to a name not on the
    // network, and the receiver renamed away does not wait for its old name.
    let steps = plan(&scene, &p);
    assert_eq!(steps[2], Step::Send);
    for i in [0, 1, 3, 4] {
        assert!(
            matches!(&steps[i], Step::Hold(m) if *m == p.rows[i].warnings[0]),
            "{:?}",
            steps[i]
        );
    }
    let mut sent = Vec::new();
    let done = run_steps(&scene, &steps, |c| {
        sent.push(c.clone());
        api::ChangeResult {
            ok: true,
            message: "done".into(),
            channel: None,
        }
    });
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].rx_device.as_str(), sent[0].rx_channel), ("dsg", 3));
    assert!(
        sent.iter()
            .all(|c| c.source.as_ref().is_none_or(|s| s.device != "songplayer"))
    );
    let actions: Vec<&str> = done.iter().map(|(_, a, _)| a.as_str()).collect();
    assert_eq!(actions, ["held", "held", "changed", "held", "held"]);
    assert!(not_set(&scene, &now, &fates).is_empty());
    let mk = |action: &str| api::ApplyRow {
        action: action.into(),
        ..api::ApplyRow::default()
    };
    let t = totals(&[mk("held"), mk("held"), mk("changed")]);
    assert_eq!((t.held, t.changed, t.failed, t.not_ok), (2, 1, 0, 3));
}

#[test]
fn two_apps_of_one_pc_are_told_apart_by_their_channels() {
    // The strih PC's apps came up the other way round: the intercom on
    // 4440, where strih-obs was, the OBS (renamed) on 4441. Same box: the
    // one with the scene's channels is strih-obs, on its new port.
    let mut now = renamed_rig();
    for d in &mut now.devices {
        d.address = match d.name.as_str() {
            "strih-snv-obs" => "10.0.0.115:4441".into(),
            "strih-snv-intercom" => "10.0.0.115:4440".into(),
            _ => d.address.clone(),
        };
    }
    let known = remembered(&now);
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    let scene = mixed();
    let fates = renames::resolve(&scene, &now, &known, &absent);
    assert_eq!(
        fates.renames(),
        vec![
            rename("songplayer", "songplayer-snv", BY_BOX),
            rename(
                "strih-obs",
                "strih-snv-obs",
                "the same box with the scene's channels, on ARC port 4441 now"
            )
        ]
    );
    let p = preview_with(&scene, &now, &absent, &fates);
    assert!(p.rows[3].held && p.rows[4].held);
    assert!(not_set(&scene, &now, &fates).is_empty());

    // Only the intercom is on (the OBS is off): it holds strih-obs's old
    // port, with none of the scene's channels for strih-obs: another app.
    // strih-obs is off: it waits, and a row from it is sent (unresolved
    // until it is back). One shared channel would make it unsure (below).
    let off = net(now
        .devices
        .iter()
        .filter(|d| d.name != "strih-snv-obs")
        .cloned()
        .collect());
    let known = remembered(&off);
    let absent = crate::known::absent_in(&known, &Beside::default(), &off.devices, 300);
    let mut from_obs = mixed();
    from_obs.rows[2].source = src("Program L", "strih-obs");
    let fates = renames::resolve(&from_obs, &off, &known, &absent);
    assert_eq!(fates.of("strih-obs"), Some(&renames::Fate::Offline));
    let p = preview_with(&from_obs, &off, &absent, &fates);
    assert!(p.rows[3].missing && !p.rows[3].held, "{:?}", p.rows[3]);
    assert!(p.rows[2].change && !p.rows[2].held, "{:?}", p.rows[2]);
    assert_eq!(plan(&from_obs, &p)[2], Step::Send);
    assert_eq!(not_set(&from_obs, &off, &fates), ["strih-obs"]);
    // The intercom shares a channel label with the scene's strih-obs rows:
    // it may be strih-obs renamed and relabelled. Unsure: held, it waits.
    let mut shared = off.clone();
    shared
        .devices
        .iter_mut()
        .filter(|d| d.name == "strih-snv-intercom")
        .for_each(|d| d.channels.as_mut().unwrap().rx[0].label = "Program L".into());
    let known = remembered(&shared);
    let absent = crate::known::absent_in(&known, &Beside::default(), &shared.devices, 300);
    let fates = renames::resolve(&from_obs, &shared, &known, &absent);
    let p = preview_with(&from_obs, &shared, &absent, &fates);
    assert!(
        p.warnings.join(" | ").contains(
            "strih-obs is not on the network under that name (its box answers as \
             strih-snv-intercom, whose channels differ from the scene's): its rows are not set"
        ),
        "{:?}",
        p.warnings
    );
    assert!(p.rows[2].held && !p.rows[2].change, "{:?}", p.rows[2]);
    assert!(matches!(&plan(&from_obs, &p)[2], Step::Hold(_)));
    assert_eq!(not_set(&from_obs, &shared, &fates), ["strih-obs"]);

    // Two devices of that box on that port with its channels (a stand-in):
    // not one device. Flagged, and it still waits: nothing is sent to it.
    let mut twice = renamed_rig();
    twice.devices.push(boxed(
        "strih-obs-2",
        "10.0.0.115:4440",
        "strih-pc",
        &["Program L", "Program R"],
        &[],
    ));
    let known = remembered(&twice);
    let absent = crate::known::absent_in(&known, &Beside::default(), &twice.devices, 300);
    let fates = renames::resolve(&scene, &twice, &known, &absent);
    assert_eq!(
        fates.renames(),
        vec![rename("songplayer", "songplayer-snv", BY_BOX)]
    );
    let p = preview_with(&scene, &twice, &absent, &fates);
    let all = p.warnings.join(" | ");
    assert!(
        all.contains(
            "strih-obs is not on the network under that name (its box answers on ARC port 4440 \
             as strih-obs-2 and strih-snv-obs)"
        ),
        "{all}"
    );
    assert!(p.rows[3].missing && !p.rows[3].held, "{:?}", p.rows[3]);
    assert!(matches!(&plan(&scene, &p)[3], Step::Fail(_)));
    assert_eq!(not_set(&scene, &twice, &fates), ["strih-obs"]);
}

#[test]
fn a_receiver_not_surely_renamed_still_waits_in_the_follow() {
    let st = Store::memory().unwrap();
    st.add_scene(&mixed()).unwrap();
    st.set_last_switch("mixed", 10, "op@x").unwrap();
    let mut twice = renamed_rig();
    twice.devices.push(boxed(
        "strih-obs-2",
        "10.0.0.115:4440",
        "strih-pc",
        &["Program L", "Program R"],
        &[],
    ));
    st.remember(100, &[remembered(&twice)[1].0.clone()])
        .unwrap();
    st.remember(200, &twice.devices).unwrap();
    let mut f = follow::Follow::default();
    follow_step(&st, &mut f, &twice, true).unwrap();
    assert_eq!(st.last_waiting().unwrap(), ["strih-obs"]);
}

#[test]
fn with_no_record_the_scene_s_saved_address_matches_only_one_device_there() {
    // The box never read the old name (forgotten, or listed under 30 s):
    // the scene's saved address is the evidence.
    let now = renamed_rig();
    let scene = api::Scene {
        devices: vec!["dsg".into()],
        rows: mixed().rows[..3].to_vec(),
        ..mixed()
    };
    let p = preview(&scene, &now, &[]);
    assert_eq!(
        p.renames,
        vec![rename(
            "songplayer",
            "songplayer-snv",
            "the one device at the scene's saved address 10.0.0.107:4440"
        )]
    );
    assert!(p.rows[0].held && p.rows[1].held && p.changes == 1);
    let unsure = |now: &api::Devices, scene: &api::Scene| {
        let p = preview(scene, now, &[]);
        assert!(p.renames.is_empty(), "{:?}", p.renames);
        assert!(p.rows[0].held && !p.rows[0].change);
        p.warnings.join(" | ")
    };
    // Two devices answer there.
    let mut two = renamed_rig();
    two.devices.push(boxed(
        "songplayer-pp",
        "10.0.0.107:4440",
        "pp-box",
        &[],
        &["01", "02"],
    ));
    assert!(unsure(&two, &scene).contains(
        "songplayer is not on the network under that name (its saved address \
             10.0.0.107:4440 answers as songplayer-pp and songplayer-snv): its rows are not set"
    ));
    // The one there has no TX "02".
    let mut other = renamed_rig();
    other.devices[1].channels.as_mut().unwrap().tx.truncate(1);
    assert!(unsure(&other, &scene).contains(
        "(its saved address 10.0.0.107:4440 answers as songplayer-snv, whose channels differ \
         from the scene's)"
    ));
    // Its channels not read yet.
    let mut unread = renamed_rig();
    unread.devices[1].channels = None;
    assert!(unsure(&unread, &scene).contains(
        "(its saved address 10.0.0.107:4440 answers as songplayer-snv, whose channels are not \
         read yet)"
    ));
    // A name the scene holds already.
    let mut holds = scene.clone();
    holds
        .rows
        .push(row("dsg", 4, "Four", src("01", "songplayer-snv")));
    assert!(unsure(&now, &holds).contains(
        "(its saved address 10.0.0.107:4440 answers as songplayer-snv, which the scene names too)"
    ));
    // Two old names of the scene on that one device.
    let mut both = scene.clone();
    both.rows
        .push(row("dsg", 4, "Four", src("01", "songplayer-old")));
    both.addresses
        .push(addr("songplayer-old", "10.0.0.107:4440"));
    assert!(unsure(&now, &both).contains(
        "(its saved address 10.0.0.107:4440 answers as songplayer-snv, which songplayer-old \
         matches too)"
    ));
    // Nothing there and never listed here: not on the network, not sent.
    let mut gone = renamed_rig();
    gone.devices.remove(1);
    let p = preview(&scene, &gone, &[]);
    assert!(p.renames.is_empty() && p.rows[0].held && !p.rows[0].change);
    assert_eq!(
        p.rows[0].warnings[0],
        "source songplayer is not on the network: not sent"
    );
    assert!(matches!(&plan(&scene, &p)[0], Step::Hold(_)));
}

#[test]
fn an_offline_device_is_still_sent_and_waited_for_as_before() {
    // Off, remembered, its box under no other name: it comes back as it is
    // (dsg and the tascam at SNV in the `snv` scene).
    let mut now = renamed_rig();
    let dsg = now.devices.remove(0);
    let known = vec![(dsg, 100), (now.devices[0].clone(), 200)];
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    assert_eq!(absent.len(), 1);
    let scene = api::Scene {
        name: "snv".into(),
        devices: vec!["dsg".into(), "strih-snv-obs".into()],
        rows: vec![
            row("dsg", 1, "TO SG 1", src("01", "songplayer-snv")),
            row(
                "strih-snv-obs",
                2,
                "Program R",
                src("STREAM master R", "dsg"),
            ),
        ],
        addresses: vec![addr("dsg", "10.0.0.50:4440")],
        ..api::Scene::default()
    };
    let fates = renames::resolve(&scene, &now, &known, &absent);
    let p = preview_with(&scene, &now, &absent, &fates);
    assert!(p.renames.is_empty());
    assert!(p.rows[0].missing && !p.rows[0].held);
    assert!(p.rows[1].change && !p.rows[1].held, "{:?}", p.rows[1]);
    assert!(
        p.rows[1]
            .warnings
            .iter()
            .any(|w| w.starts_with("source dsg is offline (last listed"))
    );
    assert_eq!(plan(&scene, &p)[1], Step::Send);
    assert_eq!(not_set(&scene, &now, &fates), ["dsg"]);
    // Renamed later to a name that is off now: not the old name's to wait
    // for or send to.
    let now = net(vec![boxed(
        "dsg",
        "10.0.0.50:4440",
        "dsg-box",
        &["TO SG 1"],
        &[],
    )]);
    let known = vec![
        (
            boxed("songplayer", "10.0.0.107:4440", "sp-box", &[], &["01"]),
            100,
        ),
        (
            boxed("songplayer-snv", "10.0.0.107:4440", "sp-box", &[], &["01"]),
            200,
        ),
    ];
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    let scene = api::Scene {
        name: "mixed".into(),
        devices: vec!["dsg".into()],
        rows: vec![row("dsg", 1, "TO SG 1", src("01", "songplayer"))],
        ..api::Scene::default()
    };
    let fates = renames::resolve(&scene, &now, &known, &absent);
    let p = preview_with(&scene, &now, &absent, &fates);
    assert!(p.rows[0].held && !p.rows[0].change);
    assert!(
        p.warnings.join(" | ").contains(
            "songplayer is not on the network under that name (its box was listed later as \
             songplayer-snv, which is offline): its rows are not set"
        ),
        "{:?}",
        p.warnings
    );
    // Listed later on that port with none of the scene's channels for it:
    // another app. songplayer is off: a row from it is sent.
    let known = vec![
        known[0].clone(),
        (
            boxed("intercom", "10.0.0.107:4440", "sp-box", &[], &["Talk"]),
            200,
        ),
    ];
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    let fates = renames::resolve(&scene, &now, &known, &absent);
    assert_eq!(fates.of("songplayer"), Some(&renames::Fate::Offline));
    let p = preview_with(&scene, &now, &absent, &fates);
    assert!(p.rows[0].change && !p.rows[0].held, "{:?}", p.rows[0]);
}

#[test]
fn a_label_changed_with_the_rename_is_held_never_sent() {
    // dsg renamed to dsg-snv on its port, its RX 3 relabelled "PILOT" since
    // the scene was saved: not surely dsg, so the OBS row from dsg's STREAM
    // master is held, never sent to `dsg`; dsg as a receiver still waits.
    let mut now = renamed_rig();
    now.devices[0].name = "dsg-snv".into();
    now.devices[0].channels.as_mut().unwrap().rx[2].label = "PILOT".into();
    let mut known = remembered(&now);
    known.push((
        boxed(
            "dsg",
            "10.0.0.50:4440",
            "dsg-box",
            &["TO SG 1", "TO SG 2", "Spare"],
            &["STREAM master L"],
        ),
        100,
    ));
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    let scene = api::Scene {
        devices: vec!["dsg".into(), "strih-snv-obs".into()],
        rows: vec![
            row("dsg", 3, "Spare", None),
            row(
                "strih-snv-obs",
                2,
                "Program R",
                src("STREAM master L", "dsg"),
            ),
        ],
        ..mixed()
    };
    let fates = renames::resolve(&scene, &now, &known, &absent);
    assert!(fates.renames().is_empty());
    let p = preview_with(&scene, &now, &absent, &fates);
    assert!(p.rows[1].held && !p.rows[1].change, "{:?}", p.rows[1]);
    assert!(matches!(&plan(&scene, &p)[1], Step::Hold(_)));
    assert!(p.rows[0].missing && !p.rows[0].held);
    assert_eq!(not_set(&scene, &now, &fates), ["dsg"]);
}

#[test]
fn identical_apps_on_two_ports_are_not_told_apart() {
    // Two OBS of the strih PC with the same channels, on 4440 and 4441:
    // either could be strih-obs.
    let mut now = renamed_rig();
    now.devices.push(boxed(
        "strih-obs-copy",
        "10.0.0.115:4442",
        "strih-pc",
        &["Program L", "Program R"],
        &[],
    ));
    let known = remembered(&now);
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    let fates = renames::resolve(&mixed(), &now, &known, &absent);
    assert_eq!(
        fates.renames(),
        vec![rename("songplayer", "songplayer-snv", BY_BOX)]
    );
    assert_eq!(
        fates.of("strih-obs"),
        Some(&renames::Fate::Unsure {
            why: "its box answers with the scene's channels as strih-obs-copy and strih-snv-obs"
                .into()
        })
    );
}

#[test]
fn a_renamed_app_on_another_port_is_matched_though_its_old_port_is_empty() {
    // The strih OBS came up renamed on 4441 and nothing holds 4440: the
    // absent list has strih-obs (no device on its port), its box's device
    // with its channels is the rename all the same.
    let mut now = renamed_rig();
    now.devices.retain(|d| d.name != "strih-snv-intercom");
    now.devices
        .iter_mut()
        .filter(|d| d.name == "strih-snv-obs")
        .for_each(|d| d.address = "10.0.0.115:4441".into());
    let known: Vec<(api::Device, i64)> = remembered(&now);
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    assert!(absent.iter().any(|a| a.device.name == "strih-obs"));
    let fates = renames::resolve(&mixed(), &now, &known, &absent);
    assert_eq!(
        fates.renames()[1],
        rename(
            "strih-obs",
            "strih-snv-obs",
            "the same box with the scene's channels, on ARC port 4441 now"
        )
    );
    // A name with no row to compare (a receiver with no channels): any
    // device of its box may be it. Unsure, never matched.
    let mut scene = mixed();
    scene.devices.push("ghost".into());
    let mut known = known;
    known.push((boxed("ghost", "10.0.0.115:4443", "strih-pc", &[], &[]), 100));
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    let fates = renames::resolve(&scene, &now, &known, &absent);
    assert_eq!(
        fates.of("ghost"),
        Some(&renames::Fate::Unsure {
            why: "its box answers as strih-snv-obs, with no channel of the scene to compare".into()
        })
    );
}

/// strih-obs's fate in `mixed` against the renamed rig changed by `f`.
fn strih_obs_in(f: impl FnOnce(&mut Vec<api::Device>)) -> (renames::Fates, api::Devices) {
    let mut now = renamed_rig();
    f(&mut now.devices);
    let known = remembered(&now);
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    (renames::resolve(&mixed(), &now, &known, &absent), now)
}

fn obs(name: &str, port: u16, rx: &[&str]) -> api::Device {
    boxed(name, &format!("10.0.0.115:{port}"), "strih-pc", rx, &[])
}

#[test]
fn a_device_of_the_box_that_may_be_it_is_never_passed_over() {
    let unsure = |f: fn(&mut Vec<api::Device>), why: &str| {
        let (fates, now) = strih_obs_in(f);
        assert_eq!(
            fates.of("strih-obs"),
            Some(&renames::Fate::Unsure { why: why.into() }),
            "{why}"
        );
        // It still waits as a receiver; nothing of it is sent.
        let p = preview_with(&mixed(), &now, &[], &fates);
        assert!(p.rows[3].missing && !p.rows[3].held);
        assert_eq!(not_set(&mixed(), &now, &fates), ["strih-obs"], "{why}");
    };
    // Renamed on its port with RX 2 relabelled, and an identical OBS on 4442.
    unsure(
        |d| {
            d.retain(|x| x.name != "strih-snv-obs");
            d.push(obs("strih-relabelled", 4440, &["Program L", "PGM R"]));
            d.push(obs("strih-obs-copy", 4442, &["Program L", "Program R"]));
        },
        "its box answers as strih-obs-copy and strih-relabelled",
    );
    // Renamed onto another port with RX 2 relabelled, its old port empty.
    unsure(
        |d| {
            d.retain(|x| x.name != "strih-snv-obs" && x.name != "strih-snv-intercom");
            d.push(obs("strih-moved", 4441, &["Program L", "PGM R"]));
        },
        "its box answers as strih-moved, whose channels differ from the scene's",
    );
    // Renamed onto another port, its channels not read yet.
    unsure(
        |d| {
            d.retain(|x| x.name != "strih-snv-obs" && x.name != "strih-snv-intercom");
            let mut m = obs("strih-moved", 4441, &[]);
            m.channels = None;
            d.push(m);
        },
        "its box answers as strih-moved, whose channels are not read yet",
    );
    // Its port's device not read, the scene's channels on another port.
    unsure(
        |d| {
            d.iter_mut()
                .filter(|x| x.name == "strih-snv-intercom")
                .for_each(|x| x.channels = None);
            d.iter_mut()
                .filter(|x| x.name == "strih-snv-obs")
                .for_each(|x| x.address = "10.0.0.115:4442".into());
            d.iter_mut()
                .filter(|x| x.name == "strih-snv-intercom")
                .for_each(|x| x.address = "10.0.0.115:4440".into());
        },
        "its box answers as strih-snv-intercom and strih-snv-obs",
    );
    // Two OBS with the scene's channels on other ports.
    unsure(
        |d| {
            d.iter_mut()
                .filter(|x| x.name == "strih-snv-obs")
                .for_each(|x| x.address = "10.0.0.115:4442".into());
            d.iter_mut()
                .filter(|x| x.name == "strih-snv-intercom")
                .for_each(|x| x.address = "10.0.0.115:4440".into());
            d.push(obs("strih-obs-copy", 4443, &["Program L", "Program R"]));
        },
        "its box answers with the scene's channels as strih-obs-copy and strih-snv-obs",
    );
}

/// #324: a save keeps the rows of a receiver that is off, never of one
/// that is there under a new name.
#[test]
fn a_renamed_receiver_is_never_kept_as_off() {
    let now = renamed_rig();
    let known = remembered(&now);
    let fates = renames::resolve(&mixed(), &now, &known, &[]);
    let e = renames::none_renamed(&mixed(), &fates, &["Strih-OBS".into()]).unwrap_err();
    assert!(e.contains("strih-snv-obs"), "{e}");
    // Off, with another app of its PC there: kept.
    let mut off = now;
    off.devices.retain(|d| d.name != "strih-snv-obs");
    let known: Vec<_> = remembered(&off);
    let fates = renames::resolve(&mixed(), &off, &known, &[]);
    assert_eq!(
        renames::none_renamed(&mixed(), &fates, &["strih-obs".into()]),
        Ok(())
    );
    // Nor one whose source is there under a new name: the receivers that
    // are on name the new one already.
    let mut old = mixed();
    old.rows[4].source = src("02", "songplayer");
    let fates = renames::resolve(&old, &off, &known, &[]);
    let e = renames::none_renamed(&old, &fates, &["strih-obs".into()]).unwrap_err();
    assert!(
        e.starts_with("songplayer is songplayer-snv now") && e.ends_with("or take strih-obs out"),
        "{e}"
    );
}

#[test]
fn the_scene_takes_the_new_names_only_as_confirmed() {
    let now = renamed_rig();
    let known = remembered(&now);
    let absent = crate::known::absent_in(&known, &Beside::default(), &now.devices, 300);
    let scene = mixed();
    let found = renames::resolve(&scene, &now, &known, &absent).renames();
    // The operator's confirm names the same renames, in any order, case
    // aside; another set is refused (preview again).
    let asked = vec![
        rename("STRIH-OBS", "strih-snv-obs", ""),
        rename("songplayer", "songplayer-snv", ""),
    ];
    assert!(renames::same_renames(&found, &asked));
    assert!(!renames::same_renames(&found, &asked[..1]));
    assert!(!renames::same_renames(
        &found,
        &[
            rename("strih-obs", "strih-snv-intercom", ""),
            rename("songplayer", "songplayer-snv", "")
        ]
    ));
    assert!(!renames::same_renames(&[], &[]));
    let taken = renames::take_names(&scene, &found, &now);
    assert_eq!(taken.name, "mixed");
    assert_eq!(taken.devices, ["dsg", "strih-snv-obs"]);
    assert_eq!(
        taken.rows,
        vec![
            row("dsg", 1, "TO SG 1", src("01", "songplayer-snv")),
            row("dsg", 2, "TO SG 2", src("02", "songplayer-snv")),
            row("dsg", 3, "Spare", None),
            row(
                "strih-snv-obs",
                1,
                "Program L",
                src("STREAM master L", "dsg")
            ),
            row("strih-snv-obs", 2, "Program R", None),
        ]
    );
    assert_eq!(
        taken.addresses,
        vec![
            addr("dsg", "10.0.0.50:4440"),
            addr("songplayer-snv", "10.0.0.107:4440"),
            addr("strih-snv-obs", "10.0.0.115:4440"),
        ]
    );
    // Now only the real difference is left.
    let fates = renames::resolve(&taken, &now, &known, &absent);
    let p = preview_with(&taken, &now, &absent, &fates);
    assert!(
        p.renames.is_empty() && p.warnings.is_empty(),
        "{:?}",
        p.warnings
    );
    assert!(p.rows.iter().all(|r| !r.held));
    assert_eq!(
        changed_keys(&p),
        vec![api::RowKey {
            rx_device: "dsg".into(),
            rx_channel: 3,
            source: None,
        }]
    );
    // The rename's decision: refused unless confirmed as found, else the
    // scene under the new names and the rows that moved.
    let (decided, moved) = renames::rename_of(&scene, &found, &asked, &now).unwrap();
    assert_eq!((decided, moved), (taken.clone(), 4));
    let no = renames::rename_of(&scene, &found, &asked[..1], &now).unwrap_err();
    assert_eq!(
        no,
        "the renamed devices are not the ones confirmed (2 found now: songplayer → \
         songplayer-snv, strih-obs → strih-snv-obs): preview again"
    );
    // Stored over the scene as it was read, by name; a scene gone or
    // changed since (a re-route moved its names meanwhile) is not.
    let st = Store::memory().unwrap();
    st.add_scene(&scene).unwrap();
    assert!(st.replace_scene(&scene, &taken).unwrap());
    assert_eq!(st.scene("mixed").unwrap(), Some(taken.clone()));
    assert!(!st.replace_scene(&scene, &taken).unwrap());
    st.delete_scene("mixed").unwrap();
    assert!(!st.replace_scene(&scene, &taken).unwrap());
    assert_eq!(st.scene("mixed").unwrap(), None);
    st.add_scene(&scene).unwrap();
    st.move_scene_names("dsg", "dsg-pp").unwrap();
    let moved_since = st.scene("mixed").unwrap().unwrap();
    assert!(!st.replace_scene(&scene, &taken).unwrap());
    assert_eq!(st.scene("mixed").unwrap(), Some(moved_since));
}

#[test]
fn a_receiver_renamed_away_is_not_waited_for_under_its_old_name() {
    let st = Store::memory().unwrap();
    st.add_scene(&mixed()).unwrap();
    st.set_last_switch("mixed", 10, "op@x").unwrap();
    // Stored before the rename was known: strih-obs waits.
    st.set_last_waiting("mixed", 10, &["strih-obs".to_owned()])
        .unwrap();
    let now = renamed_rig();
    let old = remembered(&now);
    st.remember(100, &[old[1].0.clone()]).unwrap();
    st.remember(200, &now.devices).unwrap();
    let mut f = follow::Follow::default();
    for _ in 0..3 {
        let s = follow_step(&st, &mut f, &now, true).unwrap();
        assert!(s.due.is_empty(), "{:?}", s.due);
        assert!(st.last_waiting().unwrap().is_empty());
    }
    // An offline receiver (its box under no other name) still waits.
    let off = net(now.devices[1..].to_vec());
    follow_step(&st, &mut f, &off, true).unwrap();
    assert_eq!(st.last_waiting().unwrap(), ["dsg"]);
}

#[test]
fn a_name_the_scene_holds_no_more_is_not_waited_for() {
    // The scene took strih-obs's new name while strih-obs was stored as
    // waiting (a pass whose remembered devices did not read): it is no
    // receiver of the scene now, so it waits no more, stored or in memory.
    let st = Store::memory().unwrap();
    let now = renamed_rig();
    let taken = renames::take_names(
        &mixed(),
        &[rename("strih-obs", "strih-snv-obs", BY_BOX)],
        &now,
    );
    assert!(!taken.devices.iter().any(|d| d == "strih-obs"));
    st.add_scene(&taken).unwrap();
    st.set_last_switch("mixed", 10, "op@x").unwrap();
    st.set_last_waiting("mixed", 10, &["strih-obs".to_owned()])
        .unwrap();
    let mut f = follow::Follow::default();
    let s = follow_step(&st, &mut f, &now, true).unwrap();
    assert!(s.due.is_empty());
    assert!(st.last_waiting().unwrap().is_empty());
    // The follow held it for this target already: it goes there too.
    let target = s.target.unwrap();
    f.switched(target.clone(), &["strih-obs".to_owned(), "dsg".to_owned()]);
    let off = net(now.devices[1..].to_vec());
    follow_step(&st, &mut f, &off, true).unwrap();
    assert_eq!(f.state_of(&target).0, ["dsg"]);
    assert_eq!(st.last_waiting().unwrap(), ["dsg"]);
}

// #337, seen at SNV on 23.12.2026: wall-songs and dasio run on the songs PC
// side by side, their inputs named the same. wall-songs switched off is off,
// not renamed to dasio's device.
#[test]
fn an_app_listed_beside_the_old_name_is_never_its_new_name() {
    let (ears, wall) = (["FFT RESOLUME L", "FFT RESOLUME R"], "wall-songs-snv");
    let dasio = boxed("songs-snv", "10.0.0.126:4440", "songs-pc", &ears, &[]);
    let wall_on = boxed(wall, "10.0.0.126:4441", "songs-pc", &ears, &[]);
    let scene = api::Scene {
        name: "snv".into(),
        devices: vec![wall.into()],
        rows: vec![api::SceneRow {
            rx_device: wall.into(),
            rx_channel: 1,
            rx_label: ears[0].into(),
            ..api::SceneRow::default()
        }],
        ..api::Scene::default()
    };
    let fate = |st: &Store, listed: &[api::Device]| {
        let now = api::Devices {
            devices: listed.to_vec(),
            ..api::Devices::default()
        };
        let (_, fates) = renames::read(st, &scene, &now).unwrap();
        fates.of(wall).cloned()
    };
    let renamed = |f: Option<renames::Fate>| matches!(f, Some(renames::Fate::Renamed { .. }));

    let st = Store::memory().unwrap();
    for pass in 0..20 {
        st.remember(1000 + 30 * pass, &[dasio.clone(), wall_on.clone()])
            .unwrap();
    }
    // The PC starts again without wall-songs and dasio takes its port: the
    // rename alarm, its re-route and the absent list say off too.
    let mut moved = dasio.clone();
    moved.address = "10.0.0.126:4441".into();
    moved.channels.as_mut().unwrap().rx[0].source = Some(api::Source {
        device: wall.into(),
        channel: "01".into(),
    });
    let on = std::slice::from_ref(&moved);
    let (absent, moved_to) = crate::known::absent_and_renamed(&st, on, 1700);
    assert_eq!(
        absent
            .iter()
            .map(|a| a.device.name.as_str())
            .collect::<Vec<_>>(),
        [wall]
    );
    assert!(moved_to.is_empty(), "{moved_to:?}");
    assert!(crate::known::renamed(&st, on).is_empty());
    // The next passes list dasio alone: that never undoes it.
    st.remember(1600, std::slice::from_ref(&dasio)).unwrap();
    assert_eq!(
        fate(&st, std::slice::from_ref(&dasio)),
        Some(renames::Fate::Offline)
    );

    // An old name still listed for a moment beside the new one is a rename.
    let st = Store::memory().unwrap();
    for pass in 0..3 {
        st.remember(1000 + 30 * pass, &[dasio.clone(), wall_on.clone()])
            .unwrap();
    }
    assert!(renamed(fate(&st, std::slice::from_ref(&dasio))));

    // Moments add up to nothing: only passes in a row count.
    let st = Store::memory().unwrap();
    for time in 0..5 {
        for pass in 0..4 {
            st.remember(
                1000 + 3600 * time + 30 * pass,
                &[dasio.clone(), wall_on.clone()],
            )
            .unwrap();
        }
    }
    assert!(renamed(fate(&st, std::slice::from_ref(&dasio))));

    // Two names of one port are one app, however long the old one lingers.
    let mut old = wall_on.clone();
    old.address = dasio.address.clone();
    let st = Store::memory().unwrap();
    for pass in 0..20 {
        st.remember(1000 + 30 * pass, &[dasio.clone(), old.clone()])
            .unwrap();
    }
    assert!(renamed(fate(&st, std::slice::from_ref(&dasio))));

    // A name carried to a new one starts anew.
    let st = Store::memory().unwrap();
    for pass in 0..20 {
        st.remember(1000 + 30 * pass, &[dasio.clone(), wall_on.clone()])
            .unwrap();
    }
    st.carry_name(wall, "wall-new").unwrap();
    st.remember(1600, std::slice::from_ref(&wall_on)).unwrap();
    assert!(renamed(fate(&st, std::slice::from_ref(&dasio))));

    // So does a name forgotten.
    let st = Store::memory().unwrap();
    for pass in 0..20 {
        st.remember(1000 + 30 * pass, &[dasio.clone(), wall_on.clone()])
            .unwrap();
    }
    st.forget(wall).unwrap();
    st.remember(1600, std::slice::from_ref(&wall_on)).unwrap();
    assert!(renamed(fate(&st, std::slice::from_ref(&dasio))));
}
