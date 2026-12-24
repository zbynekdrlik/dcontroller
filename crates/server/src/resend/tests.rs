use super::*;
use dstack::info::resend_links::{Name, Outcome, SlotEntry, Switched};
use std::collections::VecDeque;

fn counts(lost: u64, recovered: u64) -> AskCounts {
    AskCounts {
        asked: lost,
        lost,
        recovered,
        ..AskCounts::default()
    }
}

fn slot(slot: u8, source: &str, state: SlotState, c: AskCounts) -> SlotEntry {
    SlotEntry {
        slot,
        state,
        target: None,
        lease_left_ms: 0,
        source: Name::new(source),
        counts: c,
    }
}

/// A version-1 read (dstack before v0.6.278: no `given_up`, so still
/// missing is the two-reads estimate).
fn read(started: u64, links: &[&str], slots: Vec<SlotEntry>) -> ResendState {
    ResendState {
        version: 1,
        started_unix_ms: started,
        ability: Ability::Asks,
        links: links.iter().map(|n| Name::new(n)).collect(),
        links_total: u16::try_from(links.len()).unwrap(),
        slots,
        ..ResendState::default()
    }
}

/// `device`'s read, of a dstack before v0.6.313 (its links switched on one
/// by one).
fn by_hand(device: &str, state: ResendState) -> Read {
    Read {
        device: device.into(),
        state,
        automatic: false,
        at: Instant::now(),
    }
}

/// `device`'s read, of a dstack from v0.6.313 (every dstack source linked
/// by itself).
fn automatic(device: &str, state: ResendState) -> Read {
    Read {
        automatic: true,
        ..by_hand(device, state)
    }
}

fn no_hardware(_: &str) -> bool {
    false
}

fn c(lost: u64, recovered: u64) -> Counts {
    Counts {
        asked: lost,
        lost,
        recovered,
        missing: lost.saturating_sub(recovered),
        ..Counts::default()
    }
}

/// `c` with the still missing given (settled holes, [`step`]).
fn m(mut c: Counts, missing: u64) -> Counts {
    c.missing = missing;
    c
}

#[test]
fn two_reads_give_what_the_second_added_per_source() {
    let first = read(
        1000,
        &["mbc-snv"],
        vec![
            slot(1, "MBC-SNV", SlotState::Granted, counts(100, 90)),
            slot(2, "mbc-snv", SlotState::Granted, counts(10, 10)),
            slot(3, "dsg", SlotState::Off, counts(5, 0)),
        ],
    );
    // The first read is a baseline: the counts' time is not known.
    let (rows, base) = step(None, &first);
    assert!(rows.is_empty());
    let second = read(
        1000,
        &["mbc-snv"],
        vec![
            slot(1, "MBC-SNV", SlotState::Granted, counts(130, 115)),
            slot(2, "mbc-snv", SlotState::Granted, counts(12, 12)),
            slot(3, "dsg", SlotState::Off, counts(5, 0)),
        ],
    );
    // Both flows of one source add up (case aside); a slot that counted
    // nothing is no row. Its 5 new open holes are not missing yet.
    let (rows, base) = step(Some(&base), &second);
    assert_eq!(rows, [("MBC-SNV".to_owned(), m(c(32, 27), 0))]);
    // Still open at the next read: missing now, counted once.
    let (rows, base) = step(Some(&base), &second);
    assert_eq!(rows, [("MBC-SNV".to_owned(), m(Counts::default(), 5))]);
    let (rows, _) = step(Some(&base), &second);
    assert!(rows.is_empty());
}

#[test]
fn a_hole_open_at_one_read_and_recovered_by_the_next_is_never_missing() {
    let r = |lost: u64, recovered: u64| {
        read(
            1000,
            &["a"],
            vec![slot(1, "a", SlotState::Granted, counts(lost, recovered))],
        )
    };
    let (_, base) = step(None, &r(10, 10));
    // Two lost, one still waiting for its resend at this read.
    let (rows, base) = step(Some(&base), &r(12, 11));
    assert_eq!(rows, [("a".to_owned(), m(c(2, 1), 0))]);
    // Its resend came right after: recovered, never missing.
    let (rows, base) = step(Some(&base), &r(12, 12));
    assert_eq!(rows, [("a".to_owned(), m(c(0, 1), 0))]);
    // A hole still open at the next read with nothing new lost or
    // recovered (the same hole) is missing, once.
    let (rows, base) = step(Some(&base), &r(13, 12));
    assert_eq!(rows[0].1.missing, 0);
    let (rows, base) = step(Some(&base), &r(13, 12));
    assert_eq!(rows, [("a".to_owned(), m(Counts::default(), 1))]);
    let (rows, _) = step(Some(&base), &r(13, 12));
    assert!(rows.is_empty());
}

#[test]
fn a_restart_counts_from_zero_and_a_counter_that_fell_too() {
    let (_, base) = step(
        None,
        &read(
            1000,
            &["a"],
            vec![slot(1, "a", SlotState::Granted, counts(500, 480))],
        ),
    );
    // Another start: everything it counted since is new.
    let again = read(
        2000,
        &["a"],
        vec![slot(1, "a", SlotState::Granted, counts(4, 3))],
    );
    let (rows, after) = step(Some(&base), &again);
    assert_eq!(rows, [("a".to_owned(), m(c(4, 3), 0))]);
    // Its hole, still open at the next read, is missing.
    let (rows, _) = step(Some(&after), &again);
    assert_eq!(rows, [("a".to_owned(), m(Counts::default(), 1))]);
    // The same start, a counter below its last read: counted from zero.
    let fell = read(
        1000,
        &["a"],
        vec![slot(1, "a", SlotState::Granted, counts(510, 7))],
    );
    let (rows, _) = step(Some(&base), &fell);
    let d = rows[0].1;
    assert_eq!((d.lost, d.recovered, d.missing), (510, 7, 0));
}

#[test]
fn a_new_slot_counts_whole_and_a_slot_with_another_source_is_a_new_baseline() {
    let (_, base) = step(
        None,
        &read(1000, &[], vec![slot(1, "a", SlotState::Off, counts(50, 0))]),
    );
    let now = read(
        1000,
        &["b"],
        vec![
            // Slot 1 now carries b: its counts cannot be split.
            slot(1, "b", SlotState::Asking, counts(60, 0)),
            // Slot 2 was not listed: it had no counts.
            slot(2, "c", SlotState::Granted, counts(3, 3)),
            // No flow: no line to count on.
            slot(3, "", SlotState::Off, counts(9, 0)),
        ],
    );
    let (rows, base) = step(Some(&base), &now);
    assert_eq!(rows, [("c".to_owned(), m(c(3, 3), 0))]);
    // From the new baseline on, slot 1 counts for b.
    let later = read(
        1000,
        &["b"],
        vec![
            slot(1, "b", SlotState::Asking, counts(64, 0)),
            slot(2, "c", SlotState::Granted, counts(3, 3)),
            slot(3, "", SlotState::Off, counts(9, 0)),
        ],
    );
    let (rows, _) = step(Some(&base), &later);
    assert_eq!(rows, [("b".to_owned(), m(c(4, 0), 0))]);
}

#[test]
fn a_line_says_whether_it_is_on_and_the_worst_of_its_slots() {
    let s = read(
        1,
        &["mbc-snv", "far", "gone"],
        vec![
            slot(1, "mbc-snv", SlotState::Granted, counts(0, 0)),
            slot(2, "MBC-snv", SlotState::Silent, counts(0, 0)),
            slot(3, "far", SlotState::Multicast, counts(0, 0)),
            slot(4, "dsg", SlotState::Off, counts(7, 0)),
        ],
    );
    assert_eq!(line_state(&s, "mbc-snv", false), (true, "silent"));
    assert_eq!(line_state(&s, "FAR", false), (true, "multicast"));
    // On, no flow from it now.
    assert_eq!(line_state(&s, "gone", false), (true, "no_slot"));
    // Off, listed for its counts.
    assert_eq!(line_state(&s, "dsg", false), (false, "off"));
    assert_eq!(line_state(&s, "other", false), (false, "off"));
    let ok = read(
        1,
        &["a"],
        vec![slot(1, "a", SlotState::Granted, counts(0, 0))],
    );
    assert_eq!(line_state(&ok, "a", false), (true, "granted"));
}

/// A line's windows: recovered and still missing, nothing filled late.
fn win(rx: &str, tx: &str, recovered: [u64; 4], missing: [u64; 4]) -> store::Window {
    store::Window {
        rx: rx.into(),
        tx: tx.into(),
        recovered,
        missing,
        filled: [0; 4],
    }
}

#[test]
fn the_links_part_has_every_read_line_and_every_line_with_counts() {
    let reads = vec![by_hand(
        "stream-obs",
        read(
            1,
            &["mbc-snv"],
            vec![slot(1, "MBC-SNV", SlotState::Granted, counts(0, 0))],
        ),
    )];
    let windows: store::Windows = vec![
        win("stream-obs", "mbc-snv", [1, 2, 3, 4], [0, 1, 1, 1]),
        // Counts on a line that is off now, into a receiver that answers.
        win("stream-obs", "dsg", [0, 5, 5, 5], [0, 0, 0, 0]),
        // Counts into a receiver that no longer answers.
        win("old-rx", "dsg", [0, 0, 0, 9], [0, 0, 0, 2]),
    ];
    let listed = ["mbc-snv".to_owned(), "dsg".to_owned()];
    let (lines, devices) = lines(&reads, &windows, |n| name_in(&listed, n), no_hardware);
    type Row<'a> = (&'a str, &'a str, bool, &'a str, [u64; 4], [u64; 4]);
    let got: Vec<Row> = lines
        .iter()
        .map(|l| {
            (
                l.from.as_str(),
                l.to.as_str(),
                l.on,
                l.state.as_str(),
                l.recovered,
                l.missing,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("dsg", "old-rx", false, "", [0, 0, 0, 9], [0, 0, 0, 2]),
            ("dsg", "stream-obs", false, "off", [0, 5, 5, 5], [0; 4]),
            (
                "mbc-snv",
                "stream-obs",
                true,
                "granted",
                [1, 2, 3, 4],
                [0, 1, 1, 1]
            ),
        ]
    );
    assert_eq!(
        devices,
        [api::ResendDevice {
            device: "stream-obs".into(),
            ability: "asks".into(),
            serves: false,
            links_on: 1,
            automatic: false,
        }]
    );
}

#[test]
fn the_store_keeps_the_counts_per_window_and_per_bucket_and_rolls_them_up() {
    let st = Store::memory().unwrap();
    let now = 1_800_003_600;
    st.add_resend(now - 10, "stream-obs", &[("mbc-snv".into(), c(30, 25))])
        .unwrap();
    // A second read in the same second adds; a read of nothing is no row.
    st.add_resend(
        now - 10,
        "stream-obs",
        &[
            ("MBC-SNV".into(), c(2, 2)),
            ("dsg".into(), Counts::default()),
        ],
    )
    .unwrap();
    st.add_resend(now - 2000, "stream-obs", &[("mbc-snv".into(), c(4, 0))])
        .unwrap();
    st.add_resend(now - 4 * 3600, "Stream-OBS", &[("mbc-snv".into(), c(1, 1))])
        .unwrap();
    let w = st.resend_windows(now).unwrap();
    assert_eq!(w.len(), 1);
    let store::Window {
        rx,
        tx,
        recovered: rec,
        missing: miss,
        ..
    } = &w[0];
    assert_eq!((rx.as_str(), tx.as_str()), ("stream-obs", "mbc-snv"));
    assert_eq!(*rec, [27, 27, 27, 28]);
    assert_eq!(*miss, [5, 9, 9, 9]);

    // The chart's buckets: an hour of minutes, read from the reads before
    // the rollup, from the minutes after it.
    let hist = |st: &Store| {
        let mut h = dcontroller_api::History {
            device: "stream-obs".into(),
            step_s: 60,
            tier_s: 60,
            t: (0..60).map(|k| now - 3600 + k * 60).collect(),
            ..dcontroller_api::History::default()
        };
        st.resend_series(&mut h).unwrap();
        h.resend
    };
    let before = hist(&st);
    st.roll_resend(now, 5 * 3600).unwrap();
    let after = hist(&st);
    assert_eq!(before, after);
    assert_eq!(before.len(), 1);
    let s = &before[0];
    assert_eq!(s.source, "mbc-snv");
    assert_eq!(s.recovered.iter().sum::<u64>(), 27);
    assert_eq!(s.missing.iter().sum::<u64>(), 9);
    // Each count in the minute it was read in.
    let k = |t: i64| usize::try_from((t - (now - 3600)).div_euclid(60)).unwrap();
    assert_eq!(
        (s.recovered[k(now - 10)], s.missing[k(now - 2000)]),
        (27, 4)
    );
    // An hour's tier reads the hours.
    let mut h = dcontroller_api::History {
        device: "stream-obs".into(),
        step_s: 3600,
        tier_s: 3600,
        t: (0..6).map(|k| now - 6 * 3600 + k * 3600).collect(),
        ..dcontroller_api::History::default()
    };
    st.resend_series(&mut h).unwrap();
    assert_eq!(h.resend[0].recovered.iter().sum::<u64>(), 28);
    // Past the reads' day only the minutes and hours keep them.
    st.roll_resend(now + 2 * 24 * 3600, 600).unwrap();
    assert!(st.resend_windows(now + 2 * 24 * 3600).unwrap().is_empty());
}

#[test]
fn a_rename_moves_a_lines_counts_as_receiver_and_as_source() {
    let st = Store::memory().unwrap();
    let now = 1_800_003_600;
    st.add_resend(now - 5, "obs", &[("mics".into(), c(3, 3))])
        .unwrap();
    st.add_resend(now - 5, "mics", &[("mics".into(), c(1, 0))])
        .unwrap();
    // Counts already under the new name at the same time add up.
    st.add_resend(now - 5, "obs", &[("wireless".into(), c(2, 1))])
        .unwrap();
    let moved = st.follow_name("mics", "wireless").unwrap();
    assert!(moved.resend > 0);
    let w = st.resend_windows(now).unwrap();
    let got: Vec<(&str, &str, u64, u64)> = w
        .iter()
        .map(|w| (w.rx.as_str(), w.tx.as_str(), w.recovered[0], w.missing[0]))
        .collect();
    assert_eq!(
        got,
        [("obs", "wireless", 4, 1), ("wireless", "wireless", 0, 1)]
    );
    // A case-only rename changes the spelling only.
    st.follow_name("wireless", "Wireless").unwrap();
    let w = st.resend_windows(now).unwrap();
    assert_eq!(w[0].tx, "Wireless");
    assert_eq!((w[0].recovered[0], w[0].missing[0]), (4, 1));
}

/// A receiver's links for a switch: its reads in turn, the switch's answer.
struct Stand {
    reads: VecDeque<Result<ResendState, String>>,
    answer: Result<Switched, String>,
    asked: Vec<bool>,
}

impl Link for Stand {
    fn read(&mut self) -> Result<ResendState, String> {
        self.reads.pop_front().unwrap_or(Err("no answer".into()))
    }
    fn switch(&mut self, on: bool) -> Result<Switched, String> {
        self.asked.push(on);
        self.answer.clone()
    }
}

fn answered(outcome: Outcome, linked: bool) -> Result<Switched, String> {
    Ok(Switched {
        outcome,
        on: 1,
        sequence: 1,
        tag: 1,
        linked,
        links_total: u16::from(linked),
        source: Name::new("mbc-snv"),
    })
}

fn stand(before: bool, after: Option<bool>, answer: Result<Switched, String>) -> Stand {
    let s = |on: bool| read(1, if on { &["mbc-snv"] } else { &[] }, Vec::new());
    let mut reads = VecDeque::from([Ok(s(before))]);
    reads.push_back(after.map(s).ok_or_else(|| "no answer".to_owned()));
    Stand {
        reads,
        answer,
        asked: Vec::new(),
    }
}

#[test]
fn a_switch_reads_before_and_after_and_says_what_it_came_to() {
    let mut s = stand(false, Some(true), answered(Outcome::Done, true));
    let d = switch_with(&mut s, "mbc-snv", true, false);
    assert_eq!(s.asked, [true]);
    assert_eq!(
        (d.before, d.after, d.ok, d.message.as_str()),
        (Some(false), Some(true), true, "switched on")
    );
    assert!(d.read.is_some());
    // Already so.
    let d = switch_with(
        &mut stand(true, Some(true), answered(Outcome::Unchanged, true)),
        "MBC-SNV",
        true,
        false,
    );
    assert_eq!((d.ok, d.message.as_str()), (true, "already on"));
    // Refused: the reason, nothing changed.
    let d = switch_with(
        &mut stand(false, Some(false), answered(Outcome::LowLatency, false)),
        "mbc-snv",
        true,
        false,
    );
    assert!(!d.ok);
    assert!(
        d.message.starts_with("refused: low_latency"),
        "{}",
        d.message
    );
    assert_eq!(d.after, Some(false));
    for (o, word) in [
        (Outcome::NoEndpoint, "no_endpoint"),
        (Outcome::TooMany, "too_many"),
        (Outcome::NotSaved, "not_saved"),
        (Outcome::BadRequest, "bad_request"),
    ] {
        let (ok, m) = outcome(o, true);
        assert!(!ok && m.starts_with(&format!("refused: {word}")), "{m}");
    }
    // Taken, but the fresh read says otherwise (a late copy set it back).
    let d = switch_with(
        &mut stand(false, Some(false), answered(Outcome::Done, true)),
        "mbc-snv",
        true,
        false,
    );
    assert_eq!(
        (d.ok, d.message.as_str(), d.after),
        (false, "switched on, but it reads back off", Some(false))
    );
    // No fresh read: what the switch's answer read back.
    let d = switch_with(
        &mut stand(true, None, answered(Outcome::Done, false)),
        "mbc-snv",
        false,
        false,
    );
    assert_eq!((d.ok, d.after, d.read.is_none()), (true, Some(false), true));
    // No answer to the switch, but it was taken: shown as read.
    let d = switch_with(
        &mut stand(false, Some(true), Err("no reply".into())),
        "mbc-snv",
        true,
        false,
    );
    assert_eq!((d.ok, d.after), (false, Some(true)));
    assert!(d.message.starts_with("no answer to the switch"));
}

#[test]
fn a_receiver_that_does_not_answer_its_state_is_not_switched() {
    let mut s = Stand {
        reads: VecDeque::new(),
        answer: answered(Outcome::Done, true),
        asked: Vec::new(),
    };
    let d = switch_with(&mut s, "mbc-snv", true, false);
    assert!(s.asked.is_empty());
    assert_eq!((d.before, d.after, d.ok), (None, None, false));
    assert!(d.message.contains("does not answer its resend state"));
}

#[test]
fn reads_left_unrolled_before_a_restart_are_rolled_up_at_the_start() {
    let st = Store::memory().unwrap();
    let now = 1_800_003_600;
    // Read 5 h ago, never rolled up (the server was stopped).
    st.add_resend(now - 5 * 3600, "obs", &[("mics".into(), c(6, 4))])
        .unwrap();
    st.catch_up_resend(now).unwrap();
    let rows: i64 = st
        .conn()
        .query_row(
            "SELECT SUM(recovered) FROM resend_minute WHERE rx = 'obs'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 4);
    let hours: i64 = st
        .conn()
        .query_row(
            "SELECT SUM(missing) FROM resend_hour WHERE rx = 'obs'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(hours, 2);
}

#[test]
fn a_read_asked_before_a_newer_kept_one_does_not_replace_it() {
    let latest = Latest::default();
    let on = read(1, &["mbc-snv"], Vec::new());
    let off = read(1, &[], Vec::new());
    // The reader asks; meanwhile a switch keeps its fresh read (link on).
    let asked = Instant::now();
    std::thread::sleep(Duration::from_millis(5));
    keep(&latest, "stream-obs", on.clone(), false, Instant::now());
    // The reader's older read (link still off) comes back: not kept.
    keep(&latest, "stream-obs", off.clone(), false, asked);
    let kept = |l: &Latest| l.read().unwrap()["stream-obs"].state.links_total;
    assert_eq!(kept(&latest), 1);
    // A read asked after it is kept.
    std::thread::sleep(Duration::from_millis(5));
    keep(&latest, "Stream-OBS", off, false, Instant::now());
    assert_eq!(kept(&latest), 0);
    assert_eq!(latest.read().unwrap()["stream-obs"].device, "Stream-OBS");
}

#[test]
fn only_a_dstack_device_that_answers_the_resend_state_is_asked() {
    let dev = |txt: &[(&str, &str)]| Device {
        name: "x".into(),
        arc: "10.0.0.1:4440".parse().unwrap(),
        dbc: None,
        cmc: None,
        device_id: Some([0; 8]),
        txt: txt
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    };
    assert!(answers_resend(&dev(&[(VERSION_KEY, "0.6.271")])));
    assert!(answers_resend(&dev(&[(VERSION_KEY, "0.6.267")])));
    assert!(answers_resend(&dev(&[(VERSION_KEY, "1.0.0")])));
    // An older dstack, Dante hardware, a version that does not read.
    assert!(!answers_resend(&dev(&[(VERSION_KEY, "0.6.264")])));
    assert!(!answers_resend(&dev(&[("mf", "Audinate")])));
    assert!(!answers_resend(&dev(&[(VERSION_KEY, "new")])));
    // From v0.6.313 its links are automatic.
    assert!(automatic_links(&dev(&[(VERSION_KEY, "0.6.313")])));
    assert!(automatic_links(&dev(&[(VERSION_KEY, "0.7.0")])));
    assert!(automatic_links(&dev(&[(VERSION_KEY, "1.0.0")])));
    assert!(!automatic_links(&dev(&[(VERSION_KEY, "0.6.312")])));
    assert!(!automatic_links(&dev(&[("mf", "Audinate")])));
}

/// A version-2 read (dstack v0.6.278): each slot carries `given_up`.
fn read2(started: u64, links: &[&str], slots: Vec<SlotEntry>) -> ResendState {
    ResendState {
        version: 2,
        ..read(started, links, slots)
    }
}

fn given(lost: u64, recovered: u64, given_up: u64) -> AskCounts {
    AskCounts {
        given_up,
        ..counts(lost, recovered)
    }
}

#[test]
fn a_version_2_read_counts_still_missing_as_its_given_up_and_what_the_originals_filled() {
    let r = |lost, recovered, given_up| {
        read2(
            1000,
            &["a"],
            vec![slot(
                1,
                "a",
                SlotState::Granted,
                given(lost, recovered, given_up),
            )],
        )
    };
    let (rows, base) = step(None, &r(100, 90, 4));
    assert!(rows.is_empty(), "the first read is a baseline");
    // 20 lost: 14 recovered, 4 given up, 2 the late originals filled.
    let (rows, base) = step(Some(&base), &r(120, 104, 8));
    let want = Counts {
        asked: 20,
        lost: 20,
        recovered: 14,
        missing: 4,
        filled: 2,
        ..Counts::default()
    };
    assert_eq!(rows, [("a".to_owned(), want)]);
    // A hole open at one read is no missing packet: only what the device
    // gave up is (no two-reads estimate on a version-2 read).
    let (rows, base) = step(Some(&base), &r(125, 104, 8));
    assert_eq!(rows[0].1.missing, 0);
    assert_eq!(rows[0].1.filled, 5);
    // Given up at the next read: missing once, and what looked filled
    // counts back (a range's sum is exact).
    let (rows, base) = step(Some(&base), &r(125, 104, 13));
    assert_eq!((rows[0].1.missing, rows[0].1.filled), (5, -5));
    let (rows, base) = step(Some(&base), &r(125, 104, 13));
    assert!(rows.is_empty());
    // A given_up that fell: the counters started again, counted whole.
    let (rows, base) = step(Some(&base), &r(125, 104, 2));
    assert_eq!((rows[0].1.lost, rows[0].1.missing), (125, 2));
    // Another start of the device: from zero.
    let (rows, _) = step(
        Some(&base),
        &read2(
            2000,
            &["a"],
            vec![slot(1, "a", SlotState::Granted, given(3, 1, 1))],
        ),
    );
    assert_eq!(
        (rows[0].1.lost, rows[0].1.missing, rows[0].1.filled),
        (3, 1, 1)
    );
}

#[test]
fn a_version_1_read_keeps_the_estimate_and_fills_nothing() {
    let r = |lost, recovered| {
        read(
            1000,
            &["a"],
            vec![slot(1, "a", SlotState::Granted, counts(lost, recovered))],
        )
    };
    let (_, base) = step(None, &r(10, 10));
    let (rows, base) = step(Some(&base), &r(14, 11));
    assert_eq!((rows[0].1.missing, rows[0].1.filled), (0, 0));
    let (rows, _) = step(Some(&base), &r(14, 11));
    assert_eq!((rows[0].1.missing, rows[0].1.filled), (3, 0));
}

#[test]
fn a_line_says_whether_its_receiver_counts_still_missing_exactly_and_what_was_filled() {
    let reads = vec![
        by_hand(
            "new-rx",
            read2(
                1,
                &["src"],
                vec![slot(1, "src", SlotState::Granted, given(0, 0, 0))],
            ),
        ),
        by_hand(
            "old-rx",
            read(
                1,
                &["src"],
                vec![slot(1, "src", SlotState::Granted, counts(0, 0))],
            ),
        ),
    ];
    let windows = vec![
        store::Window {
            filled: [1, 2, 3, 4],
            ..win("new-rx", "src", [5; 4], [1; 4])
        },
        // Counts from a source it no longer lists, into a version-2 reader.
        win("new-rx", "gone", [0, 0, 0, 7], [0; 4]),
    ];
    let (lines, _) = lines(&reads, &windows, str::to_owned, no_hardware);
    let line = |to: &str, from: &str| {
        lines
            .iter()
            .find(|l| l.to == to && l.from == from)
            .unwrap()
            .clone()
    };
    assert!(line("new-rx", "src").exact);
    assert_eq!(line("new-rx", "src").filled_late, [1, 2, 3, 4]);
    assert!(line("new-rx", "gone").exact);
    assert!(!line("old-rx", "src").exact);
    assert_eq!(line("old-rx", "src").filled_late, [0; 4]);
}

#[test]
fn the_store_keeps_what_was_filled_signed_per_read_and_shows_its_sums_clamped() {
    let st = Store::memory().unwrap();
    let now = 1_800_003_600;
    let f = |filled: i64| Counts {
        lost: 1,
        filled,
        ..Counts::default()
    };
    st.add_resend(now - 400, "rx", &[("tx".into(), f(4))])
        .unwrap();
    st.add_resend(now - 100, "rx", &[("tx".into(), f(-1))])
        .unwrap();
    st.add_resend(now - 50, "rx", &[("tx".into(), f(-2))])
        .unwrap();
    let w = st.resend_windows(now).unwrap();
    // The last 5 minutes: -3, shown as 0; the hour: 1.
    assert_eq!(w[0].filled, [0, 1, 1, 1]);
    let series = |st: &Store| {
        let mut h = dcontroller_api::History {
            device: "rx".into(),
            step_s: 60,
            tier_s: 60,
            t: (0..60).map(|k| now - 3600 + k * 60).collect(),
            ..dcontroller_api::History::default()
        };
        st.resend_series(&mut h).unwrap();
        h.resend
    };
    let before = series(&st);
    assert_eq!(before[0].filled_late.iter().sum::<i64>(), 1);
    // Each read in its minute, signed.
    let k = |t: i64| usize::try_from((t - (now - 3600)).div_euclid(60)).unwrap();
    let fl = &before[0].filled_late;
    assert_eq!(
        (fl[k(now - 400)], fl[k(now - 100)], fl[k(now - 50)]),
        (4, -1, -2)
    );
    // Rolled up and renamed, the sum holds.
    st.roll_resend(now, 5 * 3600).unwrap();
    assert_eq!(series(&st), before);
    st.follow_name("tx", "tx2").unwrap();
    assert_eq!(st.resend_windows(now).unwrap()[0].filled, [0, 1, 1, 1]);
}

#[test]
fn a_switch_asked_by_a_re_route_says_so_in_the_log() {
    assert_eq!(switch::logged("switched on", ""), "switched on");
    assert_eq!(
        switch::logged("switched off", "with the re-route of a to b"),
        "switched off (with the re-route of a to b)"
    );
}

/// What a dstack from v0.6.313 lists: a slot only of a dstack source, or
/// of one with counts left; its links are the sources linked now.
#[test]
fn an_automatic_receivers_line_is_known_only_while_it_lists_the_source() {
    let s = read2(
        1,
        &["mics"],
        vec![
            slot(1, "Mics", SlotState::Granted, given(0, 0, 0)),
            slot(2, "desk", SlotState::Off, given(0, 0, 0)),
            // The ninth link and later are not named (8 names a page).
            slot(3, "ninth", SlotState::Silent, given(0, 0, 0)),
        ],
    );
    assert_eq!(line_state(&s, "mics", true), (true, "granted"));
    assert_eq!(line_state(&s, "desk", true), (false, "off"));
    assert_eq!(line_state(&s, "ninth", true), (true, "silent"));
    // Dante hardware, a multicast of another maker, no flow now: not said.
    assert_eq!(line_state(&s, "console", true), (false, ""));
}

#[test]
fn an_automatic_receiver_says_nothing_of_a_hardware_source() {
    let reads = vec![automatic(
        "obs",
        read2(
            1,
            &["mics"],
            vec![
                slot(1, "mics", SlotState::Granted, given(0, 0, 0)),
                slot(2, "desk", SlotState::Off, given(0, 0, 0)),
                // A slot keeps its counts when a hardware flow takes it:
                // listed `off`, though nobody switched it off.
                slot(3, "console", SlotState::Off, given(5, 5, 0)),
            ],
        ),
    )];
    // Counts of a source it has no flow from now.
    let windows = vec![win("obs", "gone", [0, 3, 3, 3], [0; 4])];
    let (lines, devices) = lines(&reads, &windows, str::to_owned, |n| n == "console");
    let got: Vec<(&str, bool, &str, bool)> = lines
        .iter()
        .map(|l| (l.from.as_str(), l.on, l.state.as_str(), l.automatic))
        .collect();
    assert_eq!(
        got,
        [
            ("console", false, "", true),
            ("desk", false, "off", true),
            ("gone", false, "", true),
            ("mics", true, "granted", true),
        ]
    );
    assert!(devices[0].automatic);
}

#[test]
fn a_switch_of_an_automatic_link_is_read_back_from_what_the_receiver_says() {
    let lists = |state: Option<SlotState>| {
        let on = state.is_some_and(|s| s != SlotState::Off);
        read2(
            1,
            if on { &["mbc-snv"] } else { &[] },
            state
                .into_iter()
                .map(|s| slot(1, "mbc-snv", s, given(0, 0, 0)))
                .collect(),
        )
    };
    let stand = |before, after, answer| Stand {
        reads: VecDeque::from([Ok(lists(before)), Ok(lists(after))]),
        answer,
        asked: Vec::new(),
    };
    let run = |before, after, answer, on| {
        let d = switch_with(&mut stand(before, after, answer), "mbc-snv", on, true);
        (d.before, d.after, d.ok, d.message)
    };
    assert_eq!(
        run(
            Some(SlotState::Granted),
            Some(SlotState::Off),
            answered(Outcome::Done, false),
            false
        ),
        (Some(true), Some(false), true, "switched off".to_owned())
    );
    // No flow from the source now, so the receiver lists nothing: its own
    // answer says what the link was and is.
    assert_eq!(
        run(None, None, answered(Outcome::Done, true), true),
        (Some(false), Some(true), true, "switched on".to_owned())
    );
    assert_eq!(
        run(None, None, answered(Outcome::Unchanged, true), true),
        (Some(true), Some(true), true, "already on".to_owned())
    );
    // Not switched off, and still listed off: a slot with counts left, now
    // of a source that is no dstack device.
    let (_, after, ok, message) = run(
        Some(SlotState::Off),
        Some(SlotState::Off),
        answered(Outcome::Unchanged, true),
        true,
    );
    assert_eq!((after, ok), (Some(false), false));
    assert_eq!(message, "refused: no dstack source (it serves no resends)");
}

#[test]
fn too_many_names_what_is_full() {
    // Up to dstack v0.6.312 a receiver holds 8 links on; from v0.6.313 it
    // keeps at most 64 switched off.
    assert_eq!(
        outcome(Outcome::TooMany, true).1,
        "refused: too_many (8 links are on already)"
    );
    assert_eq!(
        outcome(Outcome::TooMany, false).1,
        "refused: too_many (64 links are switched off already)"
    );
}
