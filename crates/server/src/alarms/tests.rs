use super::*;

const NODE: &str = "10.0.0.22:8898";
const RESTREAMER: &str = "10.0.0.24:8910";
/// The service of the OBS on restreamer's PC.
const OBS: &str = "10.0.0.24:8899";
/// Its words (mediabox's `bundle_state_status.py`): OBS runs, is switched
/// off, and is not switched off but somebody closed its window.
const RUNS: Option<&str> = Some(r#"{"app": "obs", "state": "on", "health": "ok", "problems": []}"#);
const OFF: Option<&str> = Some(r#"{"app": "obs", "state": "off", "health": "ok", "problems": []}"#);
const CLOSED: Option<&str> = Some(
    r#"{"app": "obs", "state": "on", "health": "warn", "problems": ["OBS je zapnuté, ale nebeží"]}"#,
);
/// The wall clock when the judge starts.
const UNIX: i64 = 1_000_000;

/// A server with nothing on it but `history`.
fn shared(history: Arc<Store>, alarms: Alarms) -> Shared {
    let log = std::env::temp_dir().join("dc-alarms-no-change-is-logged.jsonl");
    Shared {
        clocks: Arc::default(),
        losses: Arc::default(),
        dsync: Arc::default(),
        video: Arc::default(),
        dante: Arc::default(),
        changes: Arc::new(crate::change::Changes::new(log)),
        history,
        meters: Arc::default(),
        far: Arc::default(),
        mdns: Arc::default(),
        scenes: Arc::default(),
        carry: Arc::default(),
        reroute: Arc::default(),
        elsewhere: Arc::default(),
        services: Arc::new(crate::services::Services::new(&[
            RESTREAMER.to_owned(),
            OBS.to_owned(),
        ])),
        switches: Arc::default(),
        resend: Arc::default(),
        resend_switch: Arc::default(),
        netcfg: Arc::default(),
        tls: None,
        dstack_pins: Arc::default(),
        addresses: Arc::default(),
        tally_wifi: Arc::default(),
        late_accepted: Arc::default(),
        readiness: Arc::default(),
        rigtest: Arc::default(),
        alarms: Arc::new(alarms),
        lipsync: Arc::default(),
        locks: Arc::default(),
    }
}

/// A venue whose restreamer says whether a production runs, with one OBS
/// box that answers and one dsync service, with its lock or without. Every
/// read is put in with the time of the looks, so no test waits.
struct Venue {
    s: Shared,
    begun: Instant,
    judge: Judge,
    unix: i64,
    production: Option<bool>,
    /// restreamer's `obs_streaming` as it stands in its status; it leaves
    /// the field out while it has no connection to OBS.
    streams: Option<&'static str>,
    /// What OBS's own service there says of OBS, `None` while it says
    /// nothing.
    obs: Option<&'static str>,
    locked: bool,
    /// The dsync service answers.
    answers: bool,
    /// strih's OBS's run.
    run: &'static str,
    cuts: &'static str,
}

impl Venue {
    fn new(history: &Arc<Store>) -> Self {
        Self::with(history, "")
    }

    /// Its config asks for the stream as well (#422), and its plan has one
    /// event: Monday 12.1.1970, 15:00 to 15:10. The looks begin at 14:46:40.
    fn planned(history: &Arc<Store>) -> Self {
        let event = api::EventSet {
            slot: "1970-01-12".into(),
            events: Some(vec![api::EventTimes {
                from: "15:00".into(),
                to: "15:10".into(),
                name: "Service".into(),
            }]),
        };
        history.set_events(&event, UNIX, "owner").unwrap();
        Self::with(history, ", on_air = \"/obs_streaming\"")
    }

    fn with(history: &Arc<Store>, on_air: &str) -> Self {
        let cfg: Config = toml::from_str(&format!(
            "production = {{ service = \"{RESTREAMER}\", pointer = \"/event_live\"{on_air} }}"
        ))
        .unwrap();
        let begun = Instant::now();
        Self {
            judge: Judge::new(cfg.clone(), begun),
            s: shared(Arc::clone(history), Alarms::new(Some(cfg), None)),
            begun,
            unix: UNIX,
            production: None,
            streams: None,
            obs: RUNS,
            locked: true,
            answers: true,
            run: "r1",
            cuts: "obs",
        }
    }

    /// The looks of the next `secs` seconds, every reader answering.
    fn looks(&mut self, secs: i64) {
        for _ in 0..secs / 5 {
            self.unix += 5;
            let up = Duration::from_secs((self.unix - UNIX).unsigned_abs());
            let now = self.begun + up;
            if let Some(on) = self.production {
                let streams =
                    (self.streams).map_or(String::new(), |s| format!(r#", "obs_streaming": {s}"#));
                let status = format!(r#"{{"app": "restreamer", "event_live": {on}{streams}}}"#);
                let read = crate::services::parse(RESTREAMER, &status).unwrap();
                self.s.services.put(read, now);
            }
            if let Some(obs) = self.obs {
                self.s
                    .services
                    .put(crate::services::parse(OBS, obs).unwrap(), now);
            }
            self.s.video.write().unwrap().nodes = vec![(
                api::VideoNode {
                    name: "strih-snv".into(),
                    kind: self.cuts.into(),
                    run_id: (!self.run.is_empty()).then(|| self.run.into()),
                    ..api::VideoNode::default()
                },
                Some(now),
            )];
            // The video reader stores a row of each line it reads.
            if self.unix % 10 == 0 {
                let ids: Vec<String> = self.s.video.read().unwrap().conns.keys().cloned().collect();
                for id in ids {
                    let p = api::VideoPoint {
                        t: self.unix - 1,
                        ..api::VideoPoint::default()
                    };
                    self.s.history.add_video(&id, &p).unwrap();
                }
            }
            *self.s.dsync.write().unwrap() = vec![(
                api::DsyncNode {
                    node: NODE.into(),
                    error: (!self.answers).then(|| "no answer: timed out".into()),
                    ptp_phase_locked: Some(self.locked),
                    mode: Some("NANO".into()),
                    ..api::DsyncNode::default()
                },
                Some(now),
            )];
            self.judge.look(&self.s, now, self.unix);
        }
    }

    fn answer(&self) -> api::Alarms {
        self.s.alarms.answer(Instant::now())
    }

    fn open(&self) -> Vec<String> {
        self.answer().open.into_iter().map(|a| a.key).collect()
    }
}

fn key() -> String {
    format!("clock-service:{NODE}")
}

const NONE: [String; 0] = [];

/// The looks up to `clock` (local) of the plan's day.
fn until(v: &mut Venue, clock: (i64, i64)) {
    let at = UNIX - (14 * 3600 + 46 * 60 + 40) + clock.0 * 3600 + clock.1 * 60;
    v.looks(at - v.unix);
}

// #422, SNV 29.12.2026 01:43: restreamer checked its keys with an event of its
// own, OBS sent nothing, and seven alarms of a production opened.
#[test]
fn an_event_that_sends_nothing_is_a_production_only_while_the_plan_has_one() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::planned(&db);
    (v.production, v.streams) = (Some(true), Some("false"));
    v.looks(60);
    assert_eq!(v.answer().production, Some(api::Production::Off));
    // The preparation of the planned one, before its stream begins.
    until(&mut v, (15, 1));
    assert_eq!(v.answer().production, Some(api::Production::On));
    until(&mut v, (15, 10));
    assert_eq!(v.answer().production, Some(api::Production::On));
    assert_eq!(v.answer().on_air, Some(false));
    until(&mut v, (15, 12));
    assert_eq!(v.answer().production, Some(api::Production::Off));
    // A stream nobody planned is one, as long as it lasts.
    v.streams = Some("true");
    v.looks(10);
    assert_eq!(v.answer().production, Some(api::Production::On));
    assert_eq!(v.answer().on_air, Some(true));
    // Its service lost OBS: the production stands, the word does not.
    v.streams = None;
    v.looks(10);
    let a = v.answer();
    assert_eq!(
        (a.production, a.on_air),
        (Some(api::Production::On), Some(false))
    );
    v.streams = Some("false");
    v.looks(70);
    assert_eq!(v.answer().production, Some(api::Production::Off));
}

#[test]
fn a_status_that_stops_saying_whether_it_streams_changes_nothing() {
    let db = Arc::new(Store::memory().unwrap());
    for (said, is) in [
        (Some("false"), api::Production::Off),
        (Some("true"), api::Production::On),
        // Never said since the start: nothing is hidden.
        (None, api::Production::On),
    ] {
        for gone in [None, Some("null")] {
            let mut v = Venue::planned(&db);
            (v.production, v.streams) = (Some(true), said);
            v.looks(30);
            assert_eq!(v.answer().production, Some(is), "{said:?}");
            v.streams = gone;
            v.looks(90);
            assert_eq!(v.answer().production, Some(is), "{said:?}, then {gone:?}");
        }
    }
}

// The review of 1.20.5: OBS closed while it streamed says no "false", and the
// kept "true" made a production of restreamer's next check.
#[test]
fn a_stream_that_obs_took_with_it_is_over_with_its_event() {
    let db = Arc::new(Store::memory().unwrap());
    for gone in [OFF, CLOSED] {
        let mut v = Venue::planned(&db);
        (v.production, v.streams) = (Some(true), Some("true"));
        v.looks(30);
        assert_eq!(v.answer().production, Some(api::Production::On));
        // OBS died in it: still a production, its alarms have to stand.
        (v.obs, v.streams) = (gone, None);
        v.looks(180);
        assert_eq!(v.answer().production, Some(api::Production::On));
        v.production = Some(false);
        v.looks(70);
        assert_eq!(v.answer().production, Some(api::Production::Off));
        // A check at night, OBS closed.
        v.production = Some(true);
        v.looks(300);
        assert_eq!(
            v.answer().production,
            Some(api::Production::Off),
            "{gone:?}"
        );
    }
}

// The review of 1.20.7: a "no" is not forgotten while nobody can say more.
#[test]
fn a_stream_pc_switched_off_with_its_event_left_on_starts_no_production() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::planned(&db);
    (v.production, v.streams) = (Some(true), Some("false"));
    v.looks(30);
    // OBS goes first, then restreamer and the PC: neither answers any more.
    (v.obs, v.streams) = (OFF, None);
    v.looks(10);
    (v.obs, v.production) = (None, None);
    v.looks(600);
    assert_eq!(v.answer().production, Some(api::Production::Off));
}

// The second review of 1.20.7: a trouble of OBS's own ended a production that
// ran, and so did a restart of the server.
#[test]
fn a_trouble_of_obs_ends_no_production_nobody_else_can_tell() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::planned(&db);
    v.production = Some(true);
    v.looks(10);
    assert_eq!(v.answer().production, Some(api::Production::On));
    v.obs = Some(
        r#"{"app": "obs", "state": "on", "health": "warn", "problems": ["Vstup kamery stojí"]}"#,
    );
    v.looks(180);
    assert_eq!(v.answer().production, Some(api::Production::On));
}

// The third review: a server started while OBS was closed by hand, or an OBS
// closed after restreamer had lost it, left no word at all.
#[test]
fn a_check_long_after_obs_was_closed_by_hand_is_no_production() {
    let db = Arc::new(Store::memory().unwrap());
    for before in [CLOSED, RUNS] {
        let mut v = Venue::planned(&db);
        (v.production, v.obs) = (Some(false), before);
        v.looks(130);
        v.obs = CLOSED;
        v.looks(10);
        v.production = Some(true);
        v.looks(300);
        assert_eq!(
            v.answer().production,
            Some(api::Production::Off),
            "{before:?}"
        );
    }
}

#[test]
fn a_production_obs_died_in_goes_on_after_a_restart_of_the_server() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::planned(&db);
    (v.production, v.streams, v.locked) = (Some(true), Some("true"), false);
    v.looks(60);
    assert_eq!(v.open(), [key()]);
    let mut v = Venue::planned(&db);
    // restreamer is not the first to answer.
    (v.obs, v.locked) = (OFF, false);
    v.looks(10);
    v.production = Some(true);
    v.looks(120);
    assert_eq!(v.answer().production, Some(api::Production::On));
    assert_eq!(v.open(), [key()]);
}

#[test]
fn a_check_during_the_start_waits_for_what_obs_says() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::planned(&db);
    (v.production, v.obs) = (Some(true), None);
    v.looks(10);
    assert_eq!(v.answer().production, None);
    let up = |v: &Venue| v.begun + Duration::from_secs((v.unix - UNIX).unsigned_abs());
    assert!(
        !v.judge.can_tell_now(&v.s, up(&v), v.unix),
        "no look in a hurry"
    );
    v.obs = OFF;
    v.looks(5);
    assert_eq!(v.answer().production, Some(api::Production::Off));
    // Nobody can say it: nothing is hidden, once every reader had its time.
    let mut v = Venue::planned(&db);
    (v.production, v.obs) = (Some(true), None);
    v.looks(115);
    assert_eq!(v.answer().production, None);
    v.looks(10);
    assert_eq!(v.answer().production, Some(api::Production::On));
}

// The same review: a "false" kept from before hid a stream nobody planned.
#[test]
fn a_stream_restreamer_cannot_see_is_hidden_by_no_old_word() {
    let db = Arc::new(Store::memory().unwrap());
    for during in [false, true] {
        let mut v = Venue::planned(&db);
        (v.production, v.streams) = (Some(during), Some("false"));
        v.looks(30);
        assert_eq!(v.answer().production, Some(api::Production::Off));
        // OBS runs on, restreamer has no connection to it any more.
        v.streams = None;
        v.looks(130);
        v.production = Some(true);
        v.looks(10);
        assert_eq!(v.answer().production, Some(api::Production::On), "{during}");
    }
}

#[test]
fn obs_started_again_in_a_check_makes_no_production_of_it() {
    let db = Arc::new(Store::memory().unwrap());
    for gone in [OFF, CLOSED] {
        let mut v = Venue::planned(&db);
        (v.production, v.streams) = (Some(true), Some("false"));
        v.looks(30);
        (v.obs, v.streams) = (gone, None);
        v.looks(200);
        assert_eq!(
            v.answer().production,
            Some(api::Production::Off),
            "{gone:?}"
        );
        v.obs = RUNS;
        v.looks(60);
        assert_eq!(v.answer().production, Some(api::Production::Off));
        v.streams = Some("false");
        v.looks(60);
        assert_eq!(v.answer().production, Some(api::Production::Off));
    }
}

#[test]
fn a_config_without_the_stream_asks_nothing_about_obs() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    (v.production, v.obs) = (Some(true), OFF);
    v.looks(30);
    assert_eq!(v.answer().production, Some(api::Production::On));
}

#[test]
fn a_plan_that_does_not_read_whole_hides_no_production() {
    for sql in [
        "INSERT INTO event_plan (slot, events, at, user) VALUES ('sunday', '{', 1, 'x')",
        "DROP TABLE event_plan",
    ] {
        let db = Arc::new(Store::memory().unwrap());
        let mut v = Venue::planned(&db);
        db.conn().execute(sql, []).unwrap();
        (v.production, v.streams) = (Some(true), Some("false"));
        v.looks(30);
        assert_eq!(v.answer().production, Some(api::Production::On), "{sql}");
    }
}

#[test]
fn during_a_production_a_fault_is_a_row_with_its_start_and_its_end() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    (v.production, v.locked) = (Some(false), false);
    v.looks(60);
    assert_eq!(v.answer().production, Some(api::Production::Off));
    assert_eq!((v.open().len(), db.open_alarms().unwrap().len()), (0, 0));
    v.production = Some(true);
    v.looks(20);
    assert_eq!(v.answer().production, Some(api::Production::On));
    assert_eq!(v.open(), NONE, "on its way");
    v.looks(5);
    assert_eq!(v.open(), [key()]);
    let row = db.open_alarms().unwrap().remove(0);
    assert_eq!(row.start, UNIX + 65, "the production's first look at it");
    assert_eq!(row.words, "10.0.0.22 clock: PTP not locked (mode NANO)");
    assert_eq!(
        (row.project.as_str(), row.production),
        ("dsync", api::Production::On)
    );
    v.locked = true;
    v.looks(60);
    assert_eq!(v.open(), [key()]);
    v.looks(5);
    assert_eq!(v.open(), NONE);
    let ended = db.ended_alarms(0, 10).unwrap();
    assert_eq!(ended.len(), 1);
    assert_eq!(
        (ended[0].end, ended[0].reason.as_deref()),
        (Some(UNIX + 90), Some(track::OVER))
    );
}

#[test]
fn a_line_that_loses_pictures_is_named_by_its_ends_as_its_reader_read_them() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    v.production = Some(true);
    let id = "jxs:strih-snv:JXS cam2 src";
    let read: crate::video::ConnRead = serde_json::from_value(serde_json::json!({
        "id": id, "source": "cam2", "sink": "strih-snv", "sink_input": "JXS cam2 src",
        "kind": "jxs", "direction": "in", "frames_received": 900,
    }))
    .unwrap();
    v.s.video.write().unwrap().conns.insert(
        id.to_owned(),
        crate::video::Seen {
            node: "strih-snv".into(),
            conn: read,
            at: Instant::now(),
            received: Some(300),
        },
    );
    let lost = api::VideoPoint {
        t: UNIX,
        lost: 4,
        ..api::VideoPoint::default()
    };
    db.add_video(id, &lost).unwrap();
    v.looks(15);
    let open = v.answer().open;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        open[0].words,
        "cam2 → strih-snv: never arrived 0 · late 0 · damaged 4 in 5 min"
    );
    assert_eq!(
        open[0].read.as_ref().map(|r| r.target.as_str()),
        Some(id),
        "its line on the Map"
    );
    // Out of the window, and over for its clear time.
    v.looks(340);
    assert_eq!(v.open(), [format!("lost:{id}")]);
    v.looks(5);
    assert_eq!(v.open(), NONE);
    assert_eq!(db.ended_alarms(0, 10).unwrap()[0].end, Some(UNIX + 300));
}

#[test]
fn what_a_line_lost_before_the_production_or_with_another_fault_is_no_alarm() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    let id = "jxs:strih-snv:JXS cam2 src";
    let conn = |received| crate::video::Seen {
        node: "strih-snv".into(),
        conn: serde_json::from_value(serde_json::json!({
            "id": id, "source": "cam2", "sink": "strih-snv", "kind": "jxs",
            "direction": "in", "frames_received": 900,
        }))
        .unwrap(),
        at: Instant::now(),
        received: Some(received),
    };
    let put = |v: &Venue, received| {
        let mut st = v.s.video.write().unwrap();
        st.conns.insert(id.to_owned(), conn(received));
    };
    let lose = |v: &Venue| {
        let lost = api::VideoPoint {
            t: v.unix,
            lost: 4,
            ..api::VideoPoint::default()
        };
        db.add_video(id, &lost).unwrap();
    };
    put(&v, 300);
    v.production = Some(false);
    v.looks(10);
    lose(&v);
    // The production begins a minute after the loss.
    v.looks(60);
    v.production = Some(true);
    v.looks(60);
    assert_eq!(v.open(), NONE);
    // The line freezes, and its first read after it counts what it lost.
    put(&v, 0);
    v.looks(40);
    assert_eq!(v.open(), [format!("still:{id}")]);
    put(&v, 300);
    v.looks(5);
    lose(&v);
    v.looks(120);
    assert_eq!(v.open(), NONE, "its freeze was the one alarm");
    // What it loses in a freeze too short to be an alarm is its own.
    put(&v, 0);
    v.looks(10);
    put(&v, 300);
    lose(&v);
    v.looks(15);
    assert_eq!(v.open(), [format!("lost:{id}")]);
}

#[test]
fn a_production_service_that_never_answers_is_no_production_said_so() {
    // A weekday: both OBS boxes answer, restreamer does not (or a build
    // that does not say `event_live`).
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    v.locked = false;
    v.looks(600);
    assert_eq!(v.answer().production, Some(api::Production::Unknown));
    assert_eq!(
        (v.open(), db.ended_alarms(0, 10).unwrap()),
        (vec![], vec![])
    );
}

#[test]
fn without_a_production_a_clock_lost_for_ten_minutes_is_an_alarm() {
    // resolume-pp ran 517 minutes without its lock, 12.12.2026.
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    (v.production, v.locked) = (Some(false), false);
    v.looks(600);
    assert_eq!(v.open(), NONE, "it may still lock");
    v.looks(5);
    assert_eq!(v.open(), [key()]);
    let row = db.open_alarms().unwrap().remove(0);
    assert_eq!(
        (row.start, row.production, row.project.as_str()),
        (UNIX + 5, api::Production::Off, "dsync")
    );
    assert_eq!(v.answer().production, Some(api::Production::Off));
    v.locked = true;
    v.looks(65);
    assert_eq!(v.open(), NONE);
    let ended = db.ended_alarms(0, 10).unwrap();
    assert_eq!(ended[0].reason.as_deref(), Some(track::OVER));
}

#[test]
fn without_a_production_nothing_but_a_clock_is_judged() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    v.production = Some(false);
    v.looks(30);
    // strih's OBS is gone: with a production `silent:strih-snv`.
    v.cuts = "";
    v.looks(900);
    assert_eq!(v.open(), NONE);
}

#[test]
fn a_clock_whose_pc_is_switched_off_is_no_alarm_any_more() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    (v.production, v.locked) = (Some(false), false);
    v.looks(605);
    assert_eq!(v.open(), [key()]);
    v.answers = false;
    v.looks(60);
    assert_eq!(v.open(), [key()], "its service may have started again");
    v.looks(5);
    assert_eq!(v.open(), NONE);
    let ended = db.ended_alarms(0, 10).unwrap();
    assert_eq!(ended[0].reason.as_deref(), Some("does not answer any more"));
}

#[test]
fn a_clock_lost_after_the_production_is_no_production_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = || Arc::new(Store::open(&path).unwrap());
    let mut v = Venue::new(&store());
    (v.production, v.locked) = (Some(false), false);
    v.looks(605);
    assert_eq!(v.open(), [key()]);
    drop(v);
    let db = store();
    let mut v = Venue::new(&db);
    v.locked = false;
    v.looks(5);
    assert_eq!(v.answer().production, None, "its service said nothing yet");
    assert_eq!(v.open(), [key()]);
    v.production = Some(false);
    v.looks(600);
    assert_eq!(v.open(), [key()], "the same row goes on");
    assert_eq!(db.open_alarms().unwrap()[0].start, UNIX + 5);
    assert_eq!(db.ended_alarms(0, 10).unwrap(), []);
    // A production begins and ends: this alarm is not of it.
    v.production = Some(true);
    v.looks(60);
    v.production = Some(false);
    v.looks(120);
    assert_eq!(v.open(), [key()]);
    assert_eq!(db.ended_alarms(0, 10).unwrap(), []);
}

#[test]
fn a_clock_still_lost_after_the_production_is_an_alarm_again_ten_minutes_later() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    (v.production, v.locked) = (Some(true), false);
    v.looks(30);
    v.production = Some(false);
    v.looks(65);
    assert_eq!(v.open(), NONE, "it ended with the production");
    v.looks(595);
    assert_eq!(v.open(), NONE);
    v.looks(5);
    assert_eq!(v.open(), [key()]);
}

#[test]
fn a_program_that_cuts_is_starting_for_a_minute_after_its_run_began() {
    let mut j = Venue::new(&Arc::new(Store::memory().unwrap())).judge;
    let node = |kind: &str, run: &str| api::VideoReport {
        nodes: vec![api::VideoNode {
            name: "strih-snv".into(),
            kind: kind.into(),
            run_id: Some(run.into()),
            ..api::VideoNode::default()
        }],
        ..api::VideoReport::default()
    };
    let mut at = |kind: &str, run: &str, unix: i64| {
        j.restarts(&node(kind, run), Some(api::Production::Off), unix);
        j.starting(unix)
    };
    // The run found at the server's own start began no one knows when.
    assert_eq!(at("obs", "r1", 0), NONE);
    assert_eq!(at("obs", "r2", 100), ["strih-snv"]);
    assert_eq!(at("obs", "r2", 160), ["strih-snv"]);
    assert_eq!(at("obs", "r2", 165), NONE);
    // vswitcher in OBS's place starts too, though it is no restart.
    assert_eq!(at("vswitcher", "v1", 200), ["strih-snv"]);
    assert_eq!(at("vswitcher", "v1", 265), NONE);
}

#[test]
fn obs_started_again_during_a_production_is_one_row_however_often_within_ten_minutes() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    v.production = Some(false);
    v.looks(30);
    // Started again outside a production: nothing, and nothing later.
    v.run = "r2";
    v.looks(30);
    v.production = Some(true);
    v.looks(30);
    assert_eq!(v.open(), NONE);
    v.run = "r3";
    v.looks(5);
    assert_eq!(v.open(), ["restart:strih-snv"]);
    v.looks(300);
    v.run = "r4";
    v.looks(5);
    let open = v.answer().open;
    assert_eq!(open.len(), 1);
    assert!(
        open[0].last.ends_with(", 2 times in 10 min"),
        "{}",
        open[0].last
    );
    v.looks(595);
    assert_eq!(v.open(), ["restart:strih-snv"]);
    v.looks(10);
    assert_eq!(v.open(), NONE);
    assert_eq!(db.ended_alarms(0, 10).unwrap().len(), 1);
}

#[test]
fn a_strih_that_goes_to_vswitcher_and_back_started_nothing_again() {
    // #329: OBS comes back with a new run, and so does vswitcher.
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    v.production = Some(true);
    v.looks(30);
    for (cuts, run) in [
        ("vswitcher", "v1"),
        ("obs", "r2"),
        ("vswitcher", "v2"),
        ("obs", "r3"),
    ] {
        (v.cuts, v.run) = (cuts, run);
        v.looks(30);
        assert_eq!(v.open(), NONE, "{cuts} {run}");
    }
    // One that does start again is said, and once.
    v.run = "r4";
    v.looks(5);
    let open = v.answer().open;
    assert_eq!(open.len(), 1);
    assert!(!open[0].last.contains("times"), "{}", open[0].last);
    // The other one is no second time of it.
    (v.cuts, v.run) = ("vswitcher", "v3");
    v.looks(30);
    v.run = "v4";
    v.looks(5);
    let last = &v.answer().open[0].last;
    assert!(
        last.starts_with("vswitcher") && !last.contains("times"),
        "{last}"
    );
}

#[test]
fn a_production_read_silent_after_its_no_is_said_how_long() {
    // Restreamer or its PC died before the event, or its answer lost the
    // field: its "no" stays, the page says how long it has said nothing.
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    v.production = Some(false);
    v.looks(30);
    assert_eq!(v.answer().unread_s, None);
    v.production = None;
    v.looks(700);
    let a = v.answer();
    assert_eq!(a.production, Some(api::Production::Off));
    assert!(
        a.unread_s.is_some_and(|s| (690..=710).contains(&s)),
        "{:?}",
        a.unread_s
    );
}

#[test]
fn a_dante_device_gone_is_said_with_how_long_ago_it_was_last_listed() {
    let s = Duration::from_secs;
    let names = |n: &[&str]| n.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    let mut v = Vanished::default();
    assert_eq!(v.look(&names(&["dsg", "amp"]), s(5)), []);
    assert_eq!(v.look(&names(&["dsg", "amp", "mbc"]), s(10)), []);
    // Its name's case aside: the same device.
    assert_eq!(
        v.look(&names(&["DSG", "mbc"]), s(15)),
        [("amp".to_owned(), s(5))]
    );
    let mut gone = v.look(&names(&[]), s(45));
    gone.sort();
    assert_eq!(
        gone,
        [
            ("amp".to_owned(), s(35)),
            ("dsg".to_owned(), s(30)),
            ("mbc".to_owned(), s(30))
        ]
    );
    // Back: no longer gone.
    assert_eq!(v.look(&names(&["amp", "dsg", "mbc"]), s(50)), []);
}

#[test]
fn the_end_of_a_production_ends_its_open_alarms_with_that_reason() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    (v.production, v.locked) = (Some(true), false);
    v.looks(30);
    assert_eq!(v.open(), [key()]);
    v.production = Some(false);
    v.looks(60);
    assert_eq!(v.open(), [key()], "its service may have started again");
    v.looks(5);
    assert_eq!(v.open(), NONE);
    let ended = db.ended_alarms(0, 10).unwrap();
    assert_eq!(ended[0].reason.as_deref(), Some(PRODUCTION_OVER));
    assert_eq!(v.answer().production, Some(api::Production::Off));
}

#[test]
fn an_alarm_open_when_the_server_stopped_goes_on_or_ends_at_the_first_look() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = || Arc::new(Store::open(&path).unwrap());
    let mut v = Venue::new(&store());
    (v.production, v.locked) = (Some(true), false);
    v.looks(30);
    assert_eq!(v.open(), [key()]);
    drop(v);
    // Still wrong: the same row goes on.
    let db = store();
    let mut v = Venue::new(&db);
    v.locked = false;
    v.looks(5);
    assert_eq!(v.open(), [key()], "before its service answered");
    assert_eq!(v.answer().production, Some(api::Production::On));
    v.production = Some(true);
    v.looks(60);
    assert_eq!(v.open(), [key()]);
    assert_eq!(db.open_alarms().unwrap()[0].start, UNIX + 5);
    assert_eq!(db.ended_alarms(0, 10).unwrap(), []);
    drop((v, db));
    // Over meanwhile: ended at the first look that can tell, saying so.
    let db = store();
    let mut v = Venue::new(&db);
    v.production = Some(true);
    v.looks(5);
    assert_eq!(v.open(), NONE);
    let ended = db.ended_alarms(0, 10).unwrap();
    assert_eq!(ended[0].reason.as_deref(), Some(track::OVER_WHILE_DOWN));
    assert_eq!(
        ended[0].end,
        Some(UNIX + 65),
        "when the server before last judged it"
    );
}

#[test]
fn nothing_starts_while_the_production_ends() {
    // The crew switches the rig off after the event's "no".
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    v.production = Some(true);
    v.looks(30);
    v.production = Some(false);
    v.locked = false;
    v.looks(55);
    assert_eq!(v.answer().production, Some(api::Production::On));
    assert_eq!(v.open(), NONE);
    v.looks(10);
    assert_eq!(v.answer().production, Some(api::Production::Off));
    assert_eq!(db.ended_alarms(0, 10).unwrap(), []);
}

#[test]
fn a_db_that_takes_nothing_hides_no_alarm_and_gets_the_rows_later() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    (v.production, v.locked) = (Some(true), false);
    v.looks(5);
    db.conn()
        .execute_batch("ALTER TABLE alarm RENAME TO away")
        .unwrap();
    v.looks(25);
    assert_eq!(v.open(), [key()]);
    v.locked = true;
    v.looks(65);
    // The store that took nothing is an alarm of its own (#259).
    assert_eq!(v.open(), ["reader:history"]);
    db.conn()
        .execute_batch("ALTER TABLE away RENAME TO alarm")
        .unwrap();
    assert_eq!(db.ended_alarms(0, 10).unwrap(), []);
    v.looks(5);
    let keys = |v: Vec<api::Alarm>| v.into_iter().map(|a| a.key).collect::<Vec<_>>();
    assert_eq!(keys(db.open_alarms().unwrap()), ["reader:history"]);
    assert_eq!(keys(db.ended_alarms(0, 10).unwrap()), [key()]);
    // It takes writes again: over once that lasts.
    v.looks(40);
    assert_eq!(db.open_alarms().unwrap(), []);
    assert_eq!(db.ended_alarms(0, 10).unwrap().len(), 2);
}

#[test]
fn an_alarm_open_for_an_hour_writes_its_start_and_when_it_was_judged_once_a_minute() {
    let db = Arc::new(Store::memory().unwrap());
    let mut v = Venue::new(&db);
    let written = || -> i64 {
        db.conn()
            .query_row("SELECT total_changes()", [], |r| r.get(0))
            .unwrap()
    };
    (v.production, v.locked) = (Some(true), false);
    let before = written();
    v.looks(30);
    assert_eq!(written(), before + 1);
    v.looks(3600);
    assert_eq!(v.open(), [key()]);
    let after = written() - before;
    assert!((60..=62).contains(&after), "{after}");
}
