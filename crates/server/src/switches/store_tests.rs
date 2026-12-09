use super::*;
use crate::switches::plugs;

const T0: i64 = 1_800_000_000;

fn st() -> Store {
    Store::memory().unwrap()
}

fn sample(switch: &str, port: &str, t: i64, inn: u64, out: u64, fcs: u64) -> Sample {
    Sample {
        switch: switch.into(),
        port: port.into(),
        t,
        in_bps: inn,
        out_bps: out,
        speed_mbit: 1000,
        fcs,
        drops: 0,
        errors: fcs,
    }
}

fn key(s: &str, p: &str) -> PortKey {
    (s.to_owned(), p.to_owned())
}

#[test]
fn a_ports_figures_are_the_busier_ways_mean_and_peak_and_its_counts() {
    let s = st();
    s.add_port_samples(&[
        sample("sw", "ether1", T0, 100, 300, 0),
        sample("sw", "ether1", T0 + 10, 500, 100, 2),
        sample("sw", "ether1", T0 + 20, 200, 100, 1),
        sample("sw", "ether2", T0, 7, 7, 0),
    ])
    .unwrap();
    let f = s
        .port_figures(
            &[key("SW", "Ether1"), key("sw", "ether9")],
            T0 - 300,
            T0 + 30,
        )
        .unwrap();
    let e1 = f[&key("SW", "Ether1")];
    // Busier way per read: 300, 500, 200.
    assert_eq!(e1.peak_bps, Some(500));
    assert_eq!(e1.typical_bps, Some(333));
    assert_eq!((e1.fcs, e1.errors, e1.speed_mbit), (3, 3, Some(1000)));
    // A port never stored has no figures.
    assert!(!f.contains_key(&key("sw", "ether9")));
    // Only the range counts.
    let f = s
        .port_figures(&[key("sw", "ether1")], T0 + 15, T0 + 30)
        .unwrap();
    assert_eq!(f[&key("sw", "ether1")].fcs, 1);
}

#[test]
fn reads_roll_into_minutes_and_hours_and_old_ones_are_dropped() {
    let s = st();
    let reads: Vec<Sample> = (0..360)
        .map(|i| {
            sample(
                "sw",
                "sfp1",
                T0 + i * 10,
                1_000 + u64::try_from(i).unwrap(),
                5,
                u64::from(i == 100),
            )
        })
        .collect();
    s.add_port_samples(&reads).unwrap();
    s.roll_ports(T0 + 3600 + 30, 3600).unwrap();
    let n = |table: &str| -> i64 {
        s.conn()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(n("port_minute"), 60);
    let (peak, fcs, rows): (i64, i64, i64) = s
        .conn()
        .query_row("SELECT top_max, fcs, n FROM port_hour", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!((peak, fcs, rows), (1_359, 1, 360));
    // A day on, the 10 s reads are gone, the minutes and hours stay.
    s.roll_ports(T0 + KEEP_SECONDS + 3600 + 60, 600).unwrap();
    assert_eq!(n("port_sample"), 0);
    assert_eq!(n("port_minute"), 60);
    let f = s
        .port_figures(
            &[key("sw", "sfp1")],
            T0 + KEEP_SECONDS + 3600 - 7 * 24 * 3600,
            T0 + KEEP_SECONDS + 3600 + 60,
        )
        .unwrap();
    assert_eq!(f[&key("sw", "sfp1")].peak_bps, Some(1_359));
    assert_eq!(f[&key("sw", "sfp1")].fcs, 1);
}

#[test]
fn a_long_range_reads_the_minutes_with_the_reads_not_rolled_up_yet() {
    let s = st();
    s.add_port_samples(&[sample("sw", "e1", T0, 10, 20, 0)])
        .unwrap();
    s.roll_ports(T0 + 120, 600).unwrap();
    // Read after the rollup: in no minute yet.
    s.add_port_samples(&[sample("sw", "e1", T0 + 125, 900, 20, 4)])
        .unwrap();
    let h = s
        .port_history("sw", "e1", T0 + 130 - 24 * 3600 * 3, T0 + 130, T0 + 130)
        .unwrap();
    assert_eq!(h.step_s % 60, 0);
    assert_eq!(h.in_bps.iter().flatten().max(), Some(&900));
    assert_eq!(h.fcs.iter().sum::<u64>(), 4);
    assert_eq!(h.peak_bps, Some(900));
    assert_eq!(h.peak_7d_bps, Some(900));
    assert!(h.t.len() as i64 <= dcontroller_api::HISTORY_POINTS);
}

#[test]
fn a_short_range_reads_each_10_s_and_leaves_unread_buckets_empty() {
    let s = st();
    s.add_port_samples(&[
        sample("sw", "e1", T0, 10, 20, 0),
        sample("sw", "e1", T0 + 30, 40, 20, 3),
    ])
    .unwrap();
    // Buckets on whole steps up to and with `to`, as the latency history's.
    let h = s
        .port_history("sw", "e1", T0 + 5, T0 + 60, T0 + 60)
        .unwrap();
    assert_eq!(h.step_s, 10);
    assert_eq!(
        h.t,
        [T0, T0 + 10, T0 + 20, T0 + 30, T0 + 40, T0 + 50, T0 + 60]
    );
    // The read at T0 is in the first bucket, though before `from`.
    assert_eq!(h.in_bps, [Some(10), None, None, Some(40), None, None, None]);
    assert_eq!(h.fcs, [0, 0, 0, 3, 0, 0, 0]);
    assert_eq!(h.speed_mbit[0], Some(1000));
    // A port never stored: empty buckets, no error.
    let none = s.port_history("sw", "nope", T0, T0 + 60, T0 + 60).unwrap();
    assert_eq!(none.in_bps, vec![None; 7]);
}

#[test]
fn the_chart_plan_keeps_the_buckets_few_and_the_tier_that_holds_the_range() {
    assert_eq!(plan(300, 300), (Tier::Ten, 10));
    assert_eq!(plan(6 * 3600, 6 * 3600), (Tier::Ten, 20));
    assert_eq!(plan(7 * 24 * 3600, 7 * 24 * 3600).0, Tier::Minute);
    assert_eq!(plan(3600, 2 * 24 * 3600).0, Tier::Minute);
    assert_eq!(plan(30 * 24 * 3600, 30 * 24 * 3600).0, Tier::Hour);
    for span in [60, 3600, 6 * 3600, 7 * 24 * 3600, KEEP_HOURS] {
        let (tier, step) = plan(span, span);
        assert_eq!(step % tier.unit_s(), 0);
        assert!(span / step <= dcontroller_api::HISTORY_POINTS, "{span}");
    }
    assert_eq!(clamp(T0 - 10, T0 + 5, T0), (T0 - 60, T0));
}

#[test]
fn a_device_moved_between_events_keeps_both_stretches_and_each_ports_figures() {
    let s = st();
    let mics = |n: &str| dcontroller_api::switch::PortMac {
        mac: "00:1b:66:43:f9:ea".into(),
        name: n.into(),
        ..Default::default()
    };
    // First event on the stage switch, its port busy, an FCS error.
    s.take_plugs(
        T0,
        &[Act::Start {
            mac: "00:1b:66:43:f9:ea".into(),
            at: key("stage", "ether8"),
        }],
        &[mics("wireless-mics")],
    )
    .unwrap();
    s.add_port_samples(&[sample("stage", "ether8", T0 + 10, 70_000_000, 1, 1)])
        .unwrap();
    s.take_plugs(
        T0 + 600,
        &[Act::Extend {
            mac: "00:1b:66:43:f9:ea".into(),
            first: T0,
        }],
        &[],
    )
    .unwrap();
    // Next event, two days on, on the FOH switch.
    let next = T0 + 2 * 24 * 3600;
    s.take_plugs(
        next,
        &[Act::Move {
            mac: "00:1b:66:43:f9:ea".into(),
            from: key("stage", "ether8"),
            to: key("foh1", "ether5"),
        }],
        &[],
    )
    .unwrap();
    s.add_port_samples(&[sample("foh1", "ether5", next + 10, 40_000_000, 2, 0)])
        .unwrap();
    s.add_port_samples(&[sample("foh1", "ether5", next + 20, 45_000_000, 2, 0)])
        .unwrap();
    s.take_plugs(
        next + 30,
        &[Act::Extend {
            mac: "00:1b:66:43:f9:ea".into(),
            first: next,
        }],
        &[],
    )
    .unwrap();

    let open = s.open_plugs().unwrap();
    assert_eq!(
        open["00:1b:66:43:f9:ea"],
        Open {
            at: key("foh1", "ether5"),
            first: next,
            last: next + 30
        }
    );

    let cache = StintCache::default();
    // Over a week: both stretches, the newest first, each with its port's
    // figures while the device was there; its peak over both.
    let now = next + 40;
    let all = s.net_devices(now - 7 * 24 * 3600, now, 90, &cache).unwrap();
    assert_eq!(all.len(), 1);
    let d = &all[0];
    assert_eq!(d.name, "wireless-mics");
    let now_on = d.now.as_ref().unwrap();
    assert_eq!(
        (now_on.switch.as_str(), now_on.port.as_str()),
        ("foh1", "ether5")
    );
    let at: Vec<(&str, &str, bool)> = d
        .stints
        .iter()
        .map(|x| (x.switch.as_str(), x.port.as_str(), x.now))
        .collect();
    assert_eq!(at, [("foh1", "ether5", true), ("stage", "ether8", false)]);
    assert_eq!(d.stints[0].peak_bps, Some(45_000_000));
    assert_eq!(d.stints[1].peak_bps, Some(70_000_000));
    assert_eq!(
        (d.stints[1].from, d.stints[1].last, d.stints[1].fcs),
        (T0, T0 + 600, 1)
    );
    assert_eq!(d.peak_bps, Some(70_000_000));
    assert_eq!(d.peak_speed_mbit, Some(1000));
    assert_eq!(d.fcs, 1);
    // Over the last 5 minutes: only the FOH port counts.
    let recent = s.net_devices(now - 300, now, 90, &cache).unwrap();
    assert_eq!(recent[0].peak_bps, Some(45_000_000));
    assert_eq!(recent[0].fcs, 0);
    // Long gone: not listed for a short range, nor "now".
    let later = s
        .net_devices(now + 3600 - 300, now + 3600, 90, &cache)
        .unwrap();
    assert!(later.is_empty());
}

#[test]
fn a_closed_stretchs_figures_are_read_once_and_kept() {
    let s = st();
    let mac = "00:1d:c1:00:00:42";
    s.take_plugs(
        T0,
        &[Act::Start {
            mac: mac.into(),
            at: key("a", "ether1"),
        }],
        &[],
    )
    .unwrap();
    s.add_port_samples(&[sample("a", "ether1", T0 + 10, 5_000_000, 1, 2)])
        .unwrap();
    s.take_plugs(
        T0 + 60,
        &[Act::Extend {
            mac: mac.into(),
            first: T0,
        }],
        &[],
    )
    .unwrap();
    let cache = StintCache::default();
    let now = T0 + 3600;
    let first = s.net_devices(now - 7200, now, 90, &cache).unwrap();
    assert_eq!(first[0].stints[0].peak_bps, Some(5_000_000));
    assert_eq!(cache.lock().unwrap().len(), 1);
    // Its reads gone from the store: the kept figures still answer.
    s.conn().execute("DELETE FROM port_sample", []).unwrap();
    let again = s.net_devices(now - 7200, now, 90, &cache).unwrap();
    assert_eq!(again[0].stints[0].peak_bps, Some(5_000_000));
    assert_eq!(again[0].stints[0].fcs, 2);
    assert_eq!(again[0].peak_bps, Some(5_000_000));
    // Another viewer's range keeps it: only what no list used for a while
    // goes.
    assert!(s.net_devices(now - 60, now, 90, &cache).unwrap().is_empty());
    assert_eq!(cache.lock().unwrap().len(), 1);
    s.net_devices(now - 60 + CACHE_KEEP_S, now + CACHE_KEEP_S, 90, &cache)
        .unwrap();
    assert!(cache.lock().unwrap().is_empty());
}

#[test]
fn an_open_stretchs_figures_are_read_again_on_every_list() {
    let s = st();
    let mac = "00:1d:c1:00:00:43";
    s.take_plugs(
        T0,
        &[Act::Start {
            mac: mac.into(),
            at: key("a", "ether2"),
        }],
        &[],
    )
    .unwrap();
    s.add_port_samples(&[sample("a", "ether2", T0 + 10, 1_000_000, 1, 0)])
        .unwrap();
    let cache = StintCache::default();
    let now = T0 + 20;
    let first = s.net_devices(now - 300, now, 90, &cache).unwrap();
    assert_eq!(first[0].stints[0].peak_bps, Some(1_000_000));
    assert!(first[0].stints[0].now);
    // Still plugged in: nothing kept, the next read counts.
    assert!(cache.lock().unwrap().is_empty());
    s.add_port_samples(&[sample("a", "ether2", T0 + 20, 9_000_000, 1, 1)])
        .unwrap();
    let again = s.net_devices(now - 300, now + 5, 90, &cache).unwrap();
    assert_eq!(again[0].stints[0].peak_bps, Some(9_000_000));
    assert_eq!(again[0].fcs, 1);
}

#[test]
fn a_catch_up_rolls_the_hours_left_from_before_a_long_stop() {
    let s = st();
    let reads: Vec<Sample> = (0..5 * 360)
        .map(|i| sample("sw", "e1", T0 + i * 10, 100, 50, 0))
        .collect();
    s.add_port_samples(&reads).unwrap();
    let now = T0 + 5 * 3600 + 120;
    s.catch_up_ports(now).unwrap();
    let (minutes, hours, n): (i64, i64, i64) = s
        .conn()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM port_minute), (SELECT COUNT(*) FROM port_hour),
                 (SELECT SUM(n) FROM port_hour)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((minutes, hours, n), (300, 5, 1800));
    // A name with no stretch left goes with the prune.
    s.take_plugs(
        T0,
        &[],
        &[dcontroller_api::switch::PortMac {
            mac: "aa".into(),
            name: "x".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    s.roll_ports(now, 600).unwrap();
    let names: i64 = s
        .conn()
        .query_row("SELECT COUNT(*) FROM net_name", [], |r| r.get(0))
        .unwrap();
    assert_eq!(names, 0);
}

#[test]
fn a_renamed_switchs_ports_keep_their_history() {
    let s = st();
    s.add_port_samples(&[sample("stage", "ether8", T0, 7, 7, 1)])
        .unwrap();
    assert_eq!(
        s.rename_switch("Stage", "stage_av_switch", T0).unwrap(),
        Renamed::Ports
    );
    let f = s
        .port_figures(&[key("stage_av_switch", "ether8")], T0 - 60, T0 + 60)
        .unwrap();
    assert_eq!(f[&key("stage_av_switch", "ether8")].fcs, 1);
    // A name that has ports already: the old rows and their reads stay,
    // a device on it now starts a stretch on the new name's port.
    s.add_port_samples(&[sample("other", "ether1", T0, 7, 7, 3)])
        .unwrap();
    s.take_plugs(
        T0,
        &[Act::Start {
            mac: "m".into(),
            at: key("other", "ether1"),
        }],
        &[],
    )
    .unwrap();
    // Gone longer than a stretch's gap: stays. Its latest stretch on
    // another switch (an older one on the old port): stays.
    s.take_plugs(
        T0 - 3 * plugs::GAP_S,
        &[Act::Start {
            mac: "gone".into(),
            at: key("other", "ether1"),
        }],
        &[],
    )
    .unwrap();
    s.take_plugs(
        T0 - 3 * plugs::GAP_S,
        &[Act::Start {
            mac: "moved".into(),
            at: key("other", "ether1"),
        }],
        &[],
    )
    .unwrap();
    s.take_plugs(
        T0,
        &[Act::Start {
            mac: "moved".into(),
            at: key("foh1", "ether3"),
        }],
        &[],
    )
    .unwrap();
    assert_eq!(
        s.rename_switch("other", "stage_av_switch", T0 + 30)
            .unwrap(),
        Renamed::Stretches(1)
    );
    let open = s.open_plugs().unwrap();
    assert_eq!(open["gone"].at, key("other", "ether1"));
    assert_eq!(open["moved"].at, key("foh1", "ether3"));
    assert_eq!(
        s.open_plugs().unwrap()["m"],
        Open {
            at: key("stage_av_switch", "ether1"),
            first: T0 + 30,
            last: T0 + 30
        }
    );
    // The closed stretch on the old port still reads its own reads.
    let d = s
        .net_devices(T0 - 60, T0 + 40, 90, &StintCache::default())
        .unwrap();
    assert_eq!(d[0].stints[1].fcs, 3);
    // A name with no ports: nothing to move.
    assert_eq!(
        s.rename_switch("never-read", "x", T0).unwrap(),
        Renamed::Nothing
    );
}

#[test]
fn the_reads_go_through_the_files_read_connection() {
    // A store on a file has a second, reading connection: every switch
    // reading must work through it (a write there would fail).
    let dir = std::env::temp_dir().join(format!("dc-switch-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = Store::open(&dir.join("h.db")).unwrap();
    s.add_port_samples(&[sample("sw", "e1", T0, 10, 20, 2)])
        .unwrap();
    s.take_plugs(
        T0,
        &[Act::Start {
            mac: "m".into(),
            at: key("sw", "e1"),
        }],
        &[],
    )
    .unwrap();
    let f = s
        .port_figures(&[key("sw", "e1")], T0 - 60, T0 + 60)
        .unwrap();
    assert_eq!(f[&key("sw", "e1")].fcs, 2);
    let h = s
        .port_history("sw", "e1", T0 - 60, T0 + 60, T0 + 60)
        .unwrap();
    assert_eq!(h.fcs.iter().sum::<u64>(), 2);
    let d = s
        .net_devices(T0 - 60, T0 + 60, 90, &StintCache::default())
        .unwrap();
    assert_eq!(d[0].stints[0].fcs, 2);
    std::fs::remove_dir_all(&dir).unwrap();
}
