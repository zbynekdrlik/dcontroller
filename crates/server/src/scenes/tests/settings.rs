//! #252: a scene's rig service settings, against the services tests' HTTP
//! double: saved, previewed, switched to, refused, and set on an arrival.
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};

use super::*;
use crate::scenes::settings::*;
use crate::services::Services;
use crate::services::tests::fake::{Fake, serve};

/// A box with its rig services, and no Dante device.
struct Site {
    _dir: tempfile::TempDir,
    store: Store,
    changes: Changes,
    dante: Shared,
    services: Arc<Services>,
    scenes: Scenes,
}

impl Site {
    fn new(ids: &[&str]) -> Site {
        let ids: Vec<String> = ids.iter().map(|i| (*i).to_owned()).collect();
        let services = Arc::new(Services::new(&ids));
        services.read_all();
        let dir = tempfile::tempdir().unwrap();
        Site {
            changes: Changes::new(dir.path().join("changes.jsonl")),
            _dir: dir,
            store: Store::memory().unwrap(),
            dante: Arc::new(std::sync::RwLock::new(dante::State::off(None, None))),
            scenes: Scenes::with_services(Arc::clone(&services)),
            services,
        }
    }

    fn draft(&self, name: &str, ids: &[&str]) -> Result<api::SceneDraft, String> {
        let ask = api::SceneSave {
            name: name.into(),
            services: ids.iter().map(|i| (*i).to_owned()).collect(),
            ..api::SceneSave::default()
        };
        self.scenes
            .draft(&self.store, &self.dante, &ask)
            .map_err(|e| e.to_string())
    }

    fn store_draft(&self, d: api::SceneDraft) -> Result<api::Scene, String> {
        let ask = api::SceneSave {
            name: d.scene.name,
            settings: d.scene.settings,
            over: d.over.map_or(0, |o| o.saved_at),
            ..api::SceneSave::default()
        };
        self.scenes
            .save(&self.store, &self.changes, &self.dante, now_by("op"), &ask)
            .map_err(|e| e.to_string())
    }

    fn save(&self, name: &str, ids: &[&str]) -> api::Scene {
        self.store_draft(self.draft(name, ids).unwrap()).unwrap()
    }

    fn preview(&self, name: &str) -> api::ScenePreview {
        self.scenes.preview(&self.store, &self.dante, name).unwrap()
    }

    /// The switch the operator confirmed on `p`.
    fn switch(&self, p: &api::ScenePreview) -> Result<api::SceneResult, String> {
        let ask = api::SceneApply {
            name: p.name.clone(),
            at: "14:00".into(),
            rows: vec![],
            settings: p.settings.iter().flat_map(|s| s.rows.clone()).collect(),
        };
        self.scenes
            .apply(&self.store, &self.changes, &self.dante, now_by("op"), &ask)
            .map_err(|e| e.to_string())
    }

    fn pass(&self) {
        self.scenes
            .follow_settings(&self.store, &self.changes)
            .unwrap();
    }

    fn last(&self) -> api::LastSwitch {
        self.scenes.last(&self.store, &self.dante).unwrap().unwrap()
    }

    /// The Changes entries of `kind` and `what`, the newest first.
    fn log(&self, kind: &str, what: &str) -> Vec<api::ChangeEntry> {
        let mut v = self.changes.list().unwrap();
        v.retain(|e| e.kind == kind && e.what == what);
        v.sort_by_key(|e| std::cmp::Reverse(e.at));
        v
    }
}

fn now_by(user: &str) -> Asked<'_> {
    Asked {
        user,
        since: Instant::now(),
    }
}

type Double = Arc<Mutex<Fake>>;

/// A running service holding `fps`, its schema naming the fields.
fn service(fps: u32) -> (String, Double) {
    let (at, f) = serve();
    {
        let mut f = f.lock().unwrap();
        f.config = json!({"ndi": {"source": "CAM 1"}, "fps": fps});
        f.schema = json!({"type": "object", "properties": {
            "ndi": {"title": "Input", "properties": {"source": {"title": "Source"}}},
            "fps": {"title": "Rate", "type": "integer"}}});
    }
    (at, f)
}

fn fps(f: &Double) -> Value {
    f.lock().unwrap().config["fps"].clone()
}

fn puts(f: &Double) -> usize {
    let f = f.lock().unwrap();
    f.asked.iter().filter(|(m, ..)| m == "PUT").count()
}

/// Changes a value by hand on the service.
fn by_hand(f: &Double, fps: u32) {
    let mut f = f.lock().unwrap();
    f.config["fps"] = fps.into();
    f.rev += 1;
}

fn off(f: &Double, off: bool) {
    f.lock().unwrap().off = off;
}

#[test]
fn a_draft_shows_the_values_and_the_save_stores_them_only_while_they_hold() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    let offered = site.scenes.services();
    assert_eq!(offered.len(), 1);
    assert_eq!(
        (offered[0].service.as_str(), offered[0].name.as_str()),
        (a.as_str(), "vdisplay · 127.0.0.1")
    );
    let d = site.draft("snv", &[&a, &a]).unwrap();
    let shown: Vec<_> = d.values[0]
        .rows
        .iter()
        .map(|r| (r.title.as_str(), r.scene.as_str()))
        .collect();
    assert_eq!(shown, [("Input › Source", "CAM 1"), ("Rate", "50")]);
    assert_eq!(d.scene.settings.len(), 1);
    // Moved between the draft and the confirm: nothing stored.
    by_hand(&fa, 30);
    let e = site.store_draft(d).unwrap_err();
    assert!(e.starts_with("the services report other settings"), "{e}");
    assert!(site.store.scenes().unwrap().is_empty());
    let saved = site.save("snv", &[&a]);
    assert_eq!(site.store.scene("snv").unwrap(), Some(saved.clone()));
    assert_eq!(saved.settings[0].app, "vdisplay");
    assert_eq!(saved.settings[0].config["fps"], 30);
    assert_eq!(puts(&fa), 0);
}

#[test]
fn only_a_service_that_answers_and_serves_settings_is_taken() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a, "127.0.0.1:1"]);
    assert_eq!(site.scenes.services().len(), 1);
    let e = site.draft("s", &["127.0.0.1:1"]).unwrap_err();
    assert!(
        e.starts_with("settings not read: 127.0.0.1:1: no answer"),
        "{e}"
    );
    assert!(
        site.draft("s", &["cam9:80"])
            .unwrap_err()
            .contains("not read here now")
    );
    // No receiver and no service is no scene.
    assert_eq!(
        site.draft("s", &[]).unwrap_err(),
        "choose at least one receiver"
    );
    off(&fa, true);
    assert!(site.scenes.services().is_empty());
}

#[test]
fn a_switch_writes_each_differing_service_once_reads_it_back_and_leaves_a_way_back() {
    let ((a, fa), (b, fb)) = (service(50), service(25));
    let site = Site::new(&[&a, &b]);
    site.save("snv", &[&a, &b]);
    by_hand(&fa, 30);
    let p = site.preview("snv");
    assert_eq!(
        p.settings[0].rows,
        [api::SettingRow {
            service: a.clone(),
            keys: vec!["fps".into()],
            title: "Rate".into(),
            now: "30".into(),
            scene: "50".into(),
        }]
    );
    assert!(p.settings[1].rows.is_empty() && p.settings[1].trouble.is_empty());
    let r = site.switch(&p).unwrap();
    let did: Vec<_> = r
        .settings
        .iter()
        .map(|s| (s.action.as_str(), s.ok))
        .collect();
    assert_eq!(did, [("changed", true), ("kept", true)]);
    assert_eq!((fps(&fa), puts(&fa), puts(&fb)), (json!(50), 1, 0));
    // Logged as any save, with the operator; the switch says it too.
    let log = site.log("service", "config");
    assert_eq!(log.len(), 1);
    assert_eq!((log[0].user.as_str(), log[0].ok), ("op", true));
    assert_eq!(log[0].name_after.as_deref(), Some("fps: 50"));
    let entry = &site.log("scene", "switch")[0];
    assert!(entry.ok);
    assert!(
        entry
            .message
            .contains("services: 1 changed, 1 kept, 0 failed"),
        "{}",
        entry.message
    );
    // The way back holds only what the switch changed.
    let back = site.store.scene(&r.before).unwrap().unwrap();
    assert_eq!(back.settings.len(), 1);
    assert_eq!(back.settings[0].config["fps"], 30);
    let r = site.switch(&site.preview(&r.before)).unwrap();
    assert!(r.settings[0].ok);
    assert_eq!(fps(&fa), json!(30));
}

#[test]
fn settings_that_moved_since_the_preview_are_refused_with_nothing_sent() {
    let ((a, fa), (b, fb)) = (service(50), service(25));
    let site = Site::new(&[&a, &b]);
    site.save("snv", &[&a, &b]);
    by_hand(&fa, 30);
    by_hand(&fb, 30);
    let p = site.preview("snv");
    // The same field differs, from another value than the one shown.
    by_hand(&fb, 31);
    let e = site.switch(&p).unwrap_err();
    assert!(e.contains("changed since the preview"), "{e}");
    assert_eq!((puts(&fa), puts(&fb)), (0, 0));
    assert_eq!(site.store.scenes().unwrap().len(), 1, "no way back stored");
    assert_eq!(site.store.last_switch().unwrap(), None);
}

#[test]
fn a_refusal_stands_in_the_services_words_and_stops_no_other() {
    let ((a, fa), (b, fb)) = (service(50), service(25));
    let site = Site::new(&[&a, &b]);
    site.save("snv", &[&a, &b]);
    by_hand(&fa, 30);
    by_hand(&fb, 30);
    fa.lock().unwrap().refuse = Some((409, "OBS is streaming".into()));
    let r = site.switch(&site.preview("snv")).unwrap();
    assert_eq!(r.settings[0].action, "failed");
    assert_eq!(
        r.settings[0].message,
        "refused by the service: HTTP 409: OBS is streaming"
    );
    assert_eq!(
        (r.settings[1].action.as_str(), fps(&fb)),
        ("changed", json!(25))
    );
    let entry = &site.log("scene", "switch")[0];
    assert!(
        !entry.ok && entry.message.contains("OBS is streaming"),
        "{}",
        entry.message
    );
    // It answered, so nothing sets it later by itself; the page offers it.
    fa.lock().unwrap().refuse = None;
    for _ in 0..4 {
        site.services.read_all();
        site.pass();
    }
    assert_eq!((fps(&fa), puts(&fa)), (json!(30), 1));
    let last = site.last();
    assert!(last.settings_waiting.is_empty());
    assert_eq!(last.settings.len(), 1);
    assert_eq!(last.settings[0].rows[0].scene, "50");
}

#[test]
fn a_service_of_another_shape_or_app_is_named_and_never_written() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    site.save("snv", &[&a]);
    {
        let mut f = fa.lock().unwrap();
        f.config = json!({"ndi": {"source": "CAM 2"}});
        f.schema = json!({"properties": {}});
    }
    let p = site.preview("snv");
    assert_eq!(
        p.settings[0].trouble,
        "another config shape: fps is not there now"
    );
    assert!(p.settings[0].rows.is_empty() && !p.settings[0].waits);
    let r = site.switch(&p).unwrap();
    assert_eq!(
        (r.settings[0].action.as_str(), r.settings[0].ok),
        ("held", false)
    );
    fa.lock().unwrap().status = r#"{"app": "vcapture", "health": "ok"}"#.into();
    site.services.read_all();
    assert_eq!(
        site.preview("snv").settings[0].trouble,
        "vcapture answers there now, vdisplay saved"
    );
    assert_eq!(puts(&fa), 0);
}

#[test]
fn a_service_silent_at_the_switch_gets_its_settings_once_also_after_a_restart() {
    let ((a, fa), (b, fb)) = (service(50), service(25));
    let mut site = Site::new(&[&a, &b]);
    site.save("snv", &[&a, &b]);
    by_hand(&fa, 30);
    by_hand(&fb, 30);
    off(&fa, true);
    let r = site.switch(&site.preview("snv")).unwrap();
    assert_eq!(
        (r.settings[0].action.as_str(), r.settings[1].ok),
        ("waiting", true)
    );
    assert_eq!(site.last().settings_waiting, ["vdisplay · 127.0.0.1"]);
    // Its config did not answer though its status was fresh: still waiting.
    site.pass();
    site.pass();
    // dcontroller starts anew while it is off.
    site.services = Arc::new(Services::new(&[a.clone(), b.clone()]));
    site.scenes = Scenes::with_services(Arc::clone(&site.services));
    site.services.read_all();
    for _ in 0..3 {
        site.pass();
    }
    assert_eq!(puts(&fa), 0);
    off(&fa, false);
    by_hand(&fb, 31);
    site.services.read_all();
    site.pass();
    assert_eq!(fps(&fa), json!(30), "it may still be starting");
    site.pass();
    assert_eq!((fps(&fa), puts(&fa)), (json!(50), 1));
    let entry = &site.log("scene", "arrival")[0];
    assert!(entry.ok, "{}", entry.message);
    assert_eq!(entry.user, "scene snv (op)");
    let last = site.last();
    assert!(last.settings_waiting.is_empty());
    assert_eq!(last.settings_arrivals.len(), 1);
    // Once: a change by hand after it holds, also through off and on.
    by_hand(&fa, 40);
    for on in [true, false, false, false, false, true, true, true] {
        off(&fa, !on);
        site.services.read_all();
        site.pass();
    }
    assert_eq!((fps(&fa), puts(&fa)), (json!(40), 1));
    // The one that stayed on was never set again.
    assert_eq!((fps(&fb), puts(&fb)), (json!(31), 1));
}

#[test]
fn a_refused_arrival_is_tried_three_times_and_a_new_switch_ends_the_old_ones() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    site.save("snv", &[&a]);
    by_hand(&fa, 30);
    let away = |site: &Site| {
        off(&fa, true);
        for _ in 0..3 {
            site.services.read_all();
        }
        site.switch(&site.preview("snv")).unwrap();
        off(&fa, false);
        site.services.read_all();
    };
    away(&site);
    fa.lock().unwrap().refuse = Some((409, "OBS is streaming".into()));
    for _ in 0..7 {
        site.pass();
    }
    assert_eq!(puts(&fa), 3);
    let log = site.log("scene", "arrival");
    assert_eq!(log.len(), 3);
    assert_eq!(
        log.iter()
            .filter(|e| e.message.ends_with("given up"))
            .count(),
        1
    );
    // Waiting again, then switched while it answers: nothing left to do.
    fa.lock().unwrap().refuse = None;
    away(&site);
    assert_eq!(site.last().settings_waiting.len(), 1);
    site.pass();
    site.switch(&site.preview("snv")).unwrap();
    assert_eq!(fps(&fa), json!(50));
    by_hand(&fa, 30);
    for _ in 0..4 {
        site.pass();
    }
    assert_eq!(fps(&fa), json!(30));
}

#[test]
fn a_save_that_moved_since_it_was_read_is_the_services_412() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    let saved = site.save("snv", &[&a]);
    by_hand(&fa, 30);
    let set = Settings::new(Arc::clone(&site.services));
    let read = set.read(&saved.settings);
    by_hand(&fa, 31);
    let r = set.write(&site.changes, "op", &read, start_by());
    assert_eq!(r[0].action, "failed");
    assert!(r[0].message.contains("HTTP 412"), "{}", r[0].message);
    assert_eq!(fps(&fa), json!(31));
}

#[test]
fn a_switch_waits_for_its_turn_with_the_time_its_services_may_take() {
    let s = std::time::Duration::from_secs;
    assert_eq!(switch_time(0), s(0));
    assert_eq!(switch_time(1), s(35));
    // Even the most services fit one request.
    assert!(SWITCH + switch_time(SERVICES_MAX) < crate::asked::REQUEST);
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    site.save("snv", &[&a]);
    by_hand(&fa, 30);
    let p = site.preview("snv");
    let ask = api::SceneApply {
        name: "snv".into(),
        settings: rows(
            &Settings::new(Arc::clone(&site.services))
                .read(&site.store.scene("snv").unwrap().unwrap().settings),
        ),
        ..api::SceneApply::default()
    };
    assert_eq!(p.settings[0].rows, ask.settings);
    let late = Asked {
        user: "op",
        since: Instant::now().checked_sub(s(20)).unwrap(),
    };
    let e = site
        .scenes
        .apply(&site.store, &site.changes, &site.dante, late, &ask)
        .unwrap_err();
    assert!(e.to_string().contains("nothing sent, preview again"), "{e}");
    assert_eq!(puts(&fa), 0);
}

#[test]
fn a_scene_stored_before_the_services_reads_and_switches_as_before() {
    let site = Site::new(&[]);
    site.store
        .conn()
        .execute(
            "INSERT INTO scene (name, saved_at, saved_by, body) VALUES ('old', 5, 'op',
             '{\"name\":\"old\",\"saved_at\":5,\"saved_by\":\"op\",\"devices\":[\"rx\"],
               \"rows\":[{\"rx_device\":\"rx\",\"rx_channel\":1,\"rx_label\":\"L\",\"source\":null}],
               \"addresses\":[]}')",
            [],
        )
        .unwrap();
    let p = site.preview("old");
    assert!(p.settings.is_empty() && p.rows.len() == 1);
    let r = site.switch(&p).unwrap();
    assert!(r.settings.is_empty() && r.before.is_empty());
    let m = &site.log("scene", "switch")[0].message;
    assert!(!m.contains("services"), "{m}");
    site.pass();
}

/// A key the service leaves out while it is not set: the way back takes
/// off what the switch added.
#[test]
fn the_way_back_unsets_a_key_the_switch_set() {
    let (a, fa) = service(50);
    {
        let mut f = fa.lock().unwrap();
        f.schema["properties"]["hold"] =
            json!({"title": "Hold", "anyOf": [{"type": "integer"}, {"type": "null"}]});
        f.config["hold"] = json!(5);
    }
    let site = Site::new(&[&a]);
    site.save("snv", &[&a]);
    fa.lock().unwrap().config = json!({"ndi": {"source": "CAM 1"}, "fps": 50});
    let r = site.switch(&site.preview("snv")).unwrap();
    assert_eq!(fa.lock().unwrap().config["hold"], json!(5));
    let back = site.preview(&r.before);
    assert_eq!(back.settings[0].rows[0].title, "Hold");
    assert!(site.switch(&back).unwrap().settings[0].ok);
    assert_eq!(fa.lock().unwrap().config["hold"], Value::Null);
}

/// Services that take long over a save hold up no other: together they
/// end in about the time of one.
#[test]
fn services_slow_to_save_hold_up_no_other() {
    let made: Vec<_> = (0..4).map(|_| service(50)).collect();
    let ids: Vec<&str> = made.iter().map(|(a, _)| a.as_str()).collect();
    let site = Site::new(&ids);
    site.save("snv", &ids);
    let slow = std::time::Duration::from_secs(1);
    for (_, f) in &made {
        by_hand(f, 30);
        f.lock().unwrap().slow = slow;
    }
    let p = site.preview("snv");
    let at = Instant::now();
    let r = site.switch(&p).unwrap();
    assert!(at.elapsed() < slow * 3, "{:?}", at.elapsed());
    assert!(r.settings.iter().all(|s| s.ok));
    let order: Vec<&str> = r.settings.iter().map(|s| s.service.as_str()).collect();
    assert_eq!(order, ids, "in the scene's order");
    assert!(made.iter().all(|(_, f)| fps(f) == json!(50)));
    assert_eq!(site.log("service", "config").len(), 4);
}

/// Its status answers and its settings do not: asked again a few passes in
/// a row, then once in a while, and set when they answer.
#[test]
fn a_service_whose_settings_do_not_answer_is_asked_ever_less() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    site.save("snv", &[&a]);
    by_hand(&fa, 30);
    off(&fa, true);
    site.switch(&site.preview("snv")).unwrap();
    off(&fa, false);
    fa.lock().unwrap().broken = true;
    site.services.read_all();
    let reads = |f: &Double| {
        let f = f.lock().unwrap();
        f.asked
            .iter()
            .filter(|(_, p, _)| p == "/api/config")
            .count()
    };
    let before = reads(&fa);
    for _ in 0..26 {
        site.pass();
    }
    let asked = reads(&fa) - before;
    assert!((3..=6).contains(&asked), "asked {asked} times in 26 passes");
    fa.lock().unwrap().broken = false;
    for _ in 0..13 {
        site.pass();
    }
    assert_eq!((fps(&fa), puts(&fa)), (json!(50), 1));
}

/// A switch that is not stored has nothing that waits: no arrival follows.
#[test]
fn a_silent_service_does_not_wait_when_the_switch_was_not_stored() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    site.save("snv", &[&a]);
    off(&fa, true);
    let p = site.preview("snv");
    site.store
        .conn()
        .execute("DROP TABLE scene_last", [])
        .unwrap();
    let r = site.switch(&p).unwrap();
    assert_eq!(r.settings[0].action, "failed");
    assert!(
        r.settings[0].message.ends_with("; not waited for"),
        "{}",
        r.settings[0].message
    );
}

/// Past its time a switch starts no further save, and a save of a service
/// whose other save still runs is given up at that time.
#[test]
fn no_save_starts_past_its_time() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    let saved = site.save("snv", &[&a]);
    by_hand(&fa, 30);
    let set = Settings::new(Arc::clone(&site.services));
    let read = set.read(&saved.settings);
    let r = set.write(&site.changes, "op", &read, Instant::now());
    assert_eq!(
        (r[0].action.as_str(), r[0].message.as_str()),
        ("failed", "not sent: the services before it took too long")
    );
    assert_eq!(puts(&fa), 0);
    let lock = site.services.save_lock(&a);
    let held = lock.lock().unwrap();
    let by = Instant::now() + std::time::Duration::from_millis(200);
    let r = set.write(&site.changes, "op", &read, by);
    assert_eq!(
        r[0].message,
        "not sent: another save of this service still runs"
    );
    assert_eq!(puts(&fa), 0);
    drop(held);
    assert!(set.write(&site.changes, "op", &read, start_by())[0].ok);
}

/// A switch made while an arrival still read its service: the arrival
/// sends nothing.
#[test]
fn an_arrival_read_before_another_switch_sends_nothing() {
    let (a, fa) = service(50);
    let site = Site::new(&[&a]);
    let saved = site.save("snv", &[&a]);
    by_hand(&fa, 30);
    site.save("other", &[&a]);
    site.switch(&site.preview("snv")).unwrap();
    by_hand(&fa, 30);
    let (name, at, _) = site.store.last_switch().unwrap().unwrap();
    let old = crate::scenes::follow::Target { name, at };
    let set = Settings::new(Arc::clone(&site.services));
    let read = || set.read(&saved.settings).remove(0);
    let late = read();
    site.switch(&site.preview("other")).unwrap();
    let was = puts(&fa);
    let arrive = |target| {
        site.scenes
            .arrive_at(
                &site.store,
                &site.changes,
                target,
                "op",
                &saved.settings[0],
                late.clone(),
            )
            .unwrap()
    };
    assert!(!arrive(&old));
    assert_eq!((fps(&fa), puts(&fa)), (json!(30), was));
}

/// Saved again over itself (#252): the box goes on following its scene.
#[test]
fn a_scene_saved_again_keeps_being_the_one_switched_to() {
    let ((a, fa), (b, _fb)) = (service(50), service(25));
    let site = Site::new(&[&a, &b]);
    let mut old = site.save("snv", &[&a, &b]);
    site.switch(&site.preview("snv")).unwrap();
    // Saved a while ago, so the two saves are told apart.
    let was = old.clone();
    old.saved_at -= 100;
    assert!(site.store.replace_scene(&was, &old).unwrap());
    let at = site.store.last_switch().unwrap();
    by_hand(&fa, 30);
    let d = site.draft("SNV", &[&a]).unwrap();
    let over = d.over.clone().unwrap();
    assert_eq!(
        (over.saved_at, over.gone),
        (old.saved_at, vec![format!("vdisplay {b}")])
    );
    let new = site.store_draft(d.clone()).unwrap();
    assert_eq!(new.name, "snv", "the stored name stays as it is");
    assert_eq!(site.store.scenes().unwrap(), vec![new.clone()]);
    assert_eq!(
        (new.settings.len(), &new.settings[0].config["fps"]),
        (1, &json!(30))
    );
    assert_eq!(site.store.last_switch().unwrap(), at);
    assert!(site.last().settings.is_empty());
    assert!(
        site.log("scene", "save")[0]
            .message
            .starts_with("saved over the one of "),
        "{:?}",
        site.log("scene", "save")[0]
    );
    // The scene confirmed as replaced is no longer the stored one.
    let e = site.store_draft(d).unwrap_err();
    assert_eq!(
        e,
        "the scene \"snv\" was saved again or deleted since: look at it again"
    );
    // Without the confirm a name in use stays refused.
    let mut d = site.draft("snv", &[&a]).unwrap();
    d.over = None;
    let e = site.store_draft(d).unwrap_err();
    assert_eq!(e, "a scene named \"snv\" exists already");
    // A new name replaces nothing.
    assert_eq!(site.draft("other", &[&a]).unwrap().over, None);
}

/// #324: the save itself keeps the rows of a receiver that is off, says so
/// in Changes, and never undoes names moved in the scene meanwhile.
#[test]
fn a_save_over_a_scene_keeps_the_receiver_that_is_off() {
    let site = Site::new(&[]);
    let was = api::Scene {
        name: "snv".into(),
        devices: vec!["strih-obs".into()],
        rows: vec![row("strih-obs", 1, "Program L", src("Out 1", "dsg"))],
        saved_at: 100,
        saved_by: "op".into(),
        ..api::Scene::default()
    };
    site.store.add_scene(&was).unwrap();
    let mut ask = api::SceneSave {
        name: "snv".into(),
        devices: vec!["strih-obs".into()],
        ..api::SceneSave::default()
    };
    let d = site
        .scenes
        .draft(&site.store, &site.dante, &ask)
        .map_err(|e| e.to_string())
        .unwrap();
    let over = d.over.unwrap();
    assert_eq!((over.saved_at, over.kept), (100, was.devices.clone()));
    ask.rows = d.scene.rows;
    let save = |ask: &api::SceneSave| {
        site.scenes
            .save(&site.store, &site.changes, &site.dante, now_by("op"), ask)
            .map_err(|e| e.to_string())
    };
    // Not confirmed as a replacement, it has no rows to keep.
    assert!(save(&ask).unwrap_err().contains("strih-obs"));
    ask.over = 100;
    let new = save(&ask).unwrap();
    assert_eq!((&new.rows, &new.devices), (&was.rows, &was.devices));
    let log = &site.log("scene", "save")[0].message;
    assert!(
        log.contains("(off the network, rows as saved: strih-obs)"),
        "{log}"
    );
    // A re-route moved its source after the save read it.
    let read = site.store.scene("snv").unwrap().unwrap();
    let mut moved = read.clone();
    moved.rows[0].source = src("Out 1", "soundgrid");
    assert!(site.store.replace_scene(&read, &moved).unwrap());
    let mut late = read.clone();
    assert!(
        site.store
            .save_over(&mut late, Some(&read), read.saved_at)
            .is_err()
    );
    assert_eq!(site.store.scene("snv").unwrap(), Some(moved));
}

/// The scene saved again while a service of it still waits (#252): its
/// arrival sets what the scene holds now, or nothing once it is out of it.
#[test]
fn a_scene_saved_again_is_what_a_waiting_service_gets() {
    let ((a, fa), (b, _fb)) = (service(50), service(25));
    let site = Site::new(&[&a, &b]);
    let was = site.save("snv", &[&a, &b]);
    by_hand(&fa, 30);
    off(&fa, true);
    site.switch(&site.preview("snv")).unwrap();
    off(&fa, false);
    let (name, at, _) = site.store.last_switch().unwrap().unwrap();
    let target = crate::scenes::follow::Target { name, at };
    let read = Settings::new(Arc::clone(&site.services))
        .read(&was.settings)
        .remove(0);
    let mut now = was.clone();
    now.settings[0].config["fps"] = json!(40);
    assert!(site.store.replace_scene(&was, &now).unwrap());
    // Read for the scene before: not sent, the others go on.
    let go_on = site
        .scenes
        .arrive_at(
            &site.store,
            &site.changes,
            &target,
            "op",
            &was.settings[0],
            read,
        )
        .unwrap();
    assert!(go_on);
    assert_eq!((fps(&fa), puts(&fa)), (json!(30), 0));
    // Saved without it: it waits no more, also when it answers.
    let mut without = now.clone();
    without.settings.remove(0);
    assert!(site.store.replace_scene(&now, &without).unwrap());
    site.services.read_all();
    for _ in 0..4 {
        site.pass();
    }
    assert_eq!((fps(&fa), puts(&fa)), (json!(30), 0));
    assert_eq!(
        site.store.settings_waiting("snv", at).unwrap(),
        Vec::<String>::new()
    );
}
