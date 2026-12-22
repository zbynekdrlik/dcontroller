//! #258: the read-back's loop (`settle`) and its rows' results
//! (`read_rows`), through counting readers: no network, no sleep.
use std::cell::Cell;
use std::collections::BTreeMap;

use super::*;
use crate::scenes::settle::{read_rows, settling};

#[test]
fn a_changed_or_kept_row_waits_only_while_pending_from_a_listed_source() {
    let d = site();
    let sent = vec![(
        row("rx-a", 2, "R", src("Out 2", "tx-a")),
        "changed".to_owned(),
    )];
    let read = |st: &str| {
        BTreeMap::from([(
            "rx-a".to_owned(),
            Ok(vec![rx(2, "R", src("Out 2", "tx-a"), Some(st))]),
        )])
    };
    assert!(!settling(&sent, &d, &read("pending")).is_empty());
    assert!(settling(&sent, &d, &read("connected")).is_empty());
    // A receiver that just came online holds the scene's subscription in
    // its own memory, so its rows are kept, and it still resolves them
    // (#258): a kept row waits like a sent one.
    let kept = vec![(sent[0].0.clone(), "kept".to_owned())];
    let pending = read("pending");
    let waits = settling(&kept, &d, &pending);
    assert_eq!(waits.len(), 1);
    assert_eq!((waits[0].0.rx_channel, waits[0].1), (2, "kept"));
    assert_eq!(waits[0].2.status.as_deref(), Some("status pending"));
    assert!(settling(&kept, &d, &read("connected")).is_empty());
    // A failed row's send did not take and a held one is never sent:
    // neither holds the read-back.
    for action in ["failed", "held"] {
        let never = vec![(sent[0].0.clone(), action.to_owned())];
        assert!(
            settling(&never, &d, &read("pending")).is_empty(),
            "{action}"
        );
    }
    // A source that is not on the network never resolves: no wait for it.
    for action in ["changed", "kept"] {
        let gone = vec![(
            row("rx-a", 2, "R", src("Out 2", "tx-gone")),
            action.to_owned(),
        )];
        assert!(settling(&gone, &d, &read("pending")).is_empty(), "{action}");
    }
}

/// A reader of the receiver `rx-a` whose channel 2 reads `states` in turn
/// (the last one again after them) and counts its reads in `reads`.
fn reader<'a>(
    states: &'a [&'a str],
    reads: &'a Cell<usize>,
) -> impl FnMut(&str) -> Result<Vec<api::RxChannel>, String> + 'a {
    move |_| {
        let st = states[reads.get().min(states.len() - 1)];
        reads.set(reads.get() + 1);
        Ok(vec![rx(2, "R", src("Out 2", "tx-a"), Some(st))])
    }
}

/// The real read-back (`read_rows`: the loop and each row's result) over
/// one row of `rx-a` channel 2 with `action` from `source`, read as
/// `states`: the reads made, the waits between them and the row's result.
fn settled(action: &str, source: &str, states: &[&str]) -> (usize, usize, api::ApplyRow) {
    let d = site();
    let done = vec![(
        row("rx-a", 2, "R", src("Out 2", source)),
        action.to_owned(),
        "already as the scene".to_owned(),
    )];
    let (reads, waits) = (Cell::new(0), Cell::new(0));
    let mut rows = read_rows(
        "snv",
        &["rx-a".to_owned()],
        &done,
        SETTLE_READS,
        reader(states, &reads),
        || d.clone(),
        || waits.set(waits.get() + 1),
    );
    assert_eq!(rows.len(), 1);
    (reads.get(), waits.get(), rows.remove(0))
}

#[test]
fn the_read_back_waits_for_a_kept_row_until_it_connects() {
    // strih-snv-obs on 14.12.2026 (#258): just booted, both rows kept,
    // still `Unresolved` at the first read, subscribed a second later.
    let (reads, waits, out) = settled("kept", "tx-a", &["pending", "pending", "connected"]);
    assert_eq!((reads, waits), (3, 2));
    assert!(out.ok, "{out:?}");
    assert_eq!(out.state.as_deref(), Some("connected"));
}

#[test]
fn a_kept_row_that_stays_pending_is_read_to_the_bound_and_is_not_as_the_scene() {
    let (reads, waits, out) = settled("kept", "tx-a", &["pending"]);
    assert_eq!((reads, waits), (SETTLE_READS, SETTLE_READS - 1));
    assert!(!out.ok, "{out:?}");
    assert_eq!(out.state.as_deref(), Some("pending"));
}

#[test]
fn a_row_never_sent_or_from_a_source_not_listed_is_read_back_once() {
    for (action, source) in [("failed", "tx-a"), ("held", "tx-a"), ("kept", "tx-gone")] {
        let (reads, waits, out) = settled(action, source, &["pending"]);
        assert_eq!((reads, waits), (1, 0), "{action} from {source}");
        assert!(!out.ok, "{action} from {source}");
    }
}

/// The real read-back of one row, channel 2 of `rx_device` asking `Out 2`
/// of `tx-a`, its receiver named `listed` in the scene and its n-th read
/// (from 0) answered by `answer`, at most `reads` times: the reads made,
/// the waits between them and the row's result.
fn read_back_of(
    listed: &str,
    rx_device: &str,
    action: &str,
    reads: usize,
    answer: impl Fn(usize) -> Result<Vec<api::RxChannel>, String>,
) -> (usize, usize, api::ApplyRow) {
    let d = site();
    let done = vec![(
        row(rx_device, 2, "R", src("Out 2", "tx-a")),
        action.to_owned(),
        "done".to_owned(),
    )];
    let (n, waits) = (Cell::new(0), Cell::new(0));
    let mut rows = read_rows(
        "snv",
        &[listed.to_owned()],
        &done,
        reads,
        |name| {
            assert_eq!(name, listed);
            let r = answer(n.get());
            n.set(n.get() + 1);
            r
        },
        || d.clone(),
        || waits.set(waits.get() + 1),
    );
    assert_eq!(rows.len(), 1);
    (n.get(), waits.get(), rows.remove(0))
}

/// Channel 2 read as `state` from `channel` of `device`.
fn read_as(channel: &str, device: &str, state: &str) -> Result<Vec<api::RxChannel>, String> {
    Ok(vec![rx(2, "R", src(channel, device), Some(state))])
}

#[test]
fn a_row_pending_from_another_source_than_asked_is_not_waited_for() {
    // Re-patched by hand, or restored by an app that just started: it
    // cannot end as the scene, so no read waits for it (review of #258).
    for action in ["changed", "kept"] {
        let (reads, waits, out) = read_back_of("rx-a", "rx-a", action, SETTLE_READS, |_| {
            read_as("Out 1", "tx-a", "pending")
        });
        assert_eq!((reads, waits), (1, 0), "{action}");
        assert!(!out.ok, "{action}");
        assert_eq!(out.after, src("Out 1", "tx-a"), "{action}");
    }
    // The asked source in another case is the asked source: waited for.
    let (reads, waits, out) = read_back_of("rx-a", "rx-a", "kept", SETTLE_READS, |n| {
        read_as(
            "out 2",
            "TX-A",
            if n == 0 { "pending" } else { "connected" },
        )
    });
    assert_eq!((reads, waits), (2, 1));
    assert!(out.ok, "{out:?}");
}

#[test]
fn a_receiver_is_read_back_by_its_name_case_aside() {
    let (reads, waits, out) = read_back_of("RX-A", "Rx-a", "kept", SETTLE_READS, |n| {
        read_as(
            "Out 2",
            "tx-a",
            if n == 0 { "pending" } else { "connected" },
        )
    });
    assert_eq!((reads, waits), (2, 1));
    assert!(out.ok, "{out:?}");
}

#[test]
fn a_read_back_that_fails_is_not_waited_for_and_the_row_says_so() {
    let (reads, waits, out) = read_back_of("rx-a", "rx-a", "kept", SETTLE_READS, |_| {
        Err("timeout".to_owned())
    });
    assert_eq!((reads, waits), (1, 0));
    assert!(!out.ok);
    assert_eq!(out.message, "done; not read back: timeout");
}

#[test]
fn a_read_back_reads_at_least_once() {
    let (reads, waits, out) = read_back_of("rx-a", "rx-a", "kept", 0, |_| {
        read_as("Out 2", "tx-a", "pending")
    });
    assert_eq!((reads, waits), (1, 0));
    assert!(!out.ok);
    assert_eq!(out.state.as_deref(), Some("pending"));
}

/// An answer that fails, as a lost ARC reply.
fn lost() -> Result<Vec<api::RxChannel>, String> {
    Err("timeout".to_owned())
}

#[test]
fn a_failed_re_read_keeps_the_earlier_read_and_ends_the_wait() {
    // One lost reply during the wait (#258): the row is judged on the
    // receiver's earlier read, not "not read back", and the receiver is
    // read no more, so one that died costs one failed read, not the bound.
    let (reads, waits, out) = read_back_of("rx-a", "rx-a", "kept", SETTLE_READS, |n| {
        if n == 0 {
            read_as("Out 2", "tx-a", "pending")
        } else {
            lost()
        }
    });
    assert_eq!((reads, waits), (2, 1));
    assert_eq!(out.message, "done");
    assert_eq!(out.after, src("Out 2", "tx-a"));
    assert_eq!(out.state.as_deref(), Some("pending"));
    assert!(!out.ok, "{out:?}");
}

#[test]
fn a_receiver_named_in_another_case_than_its_rows_ends_its_wait_too() {
    // The scene lists `RX-A`, its row names `Rx-a`: the receiver whose
    // re-read failed is the row's receiver, so the row no longer waits.
    let (reads, waits, out) = read_back_of("RX-A", "Rx-a", "kept", SETTLE_READS, |n| {
        if n == 0 {
            read_as("Out 2", "tx-a", "pending")
        } else {
            lost()
        }
    });
    assert_eq!((reads, waits), (2, 1));
    assert_eq!(out.message, "done");
    assert_eq!(out.state.as_deref(), Some("pending"));
}

/// The real read-back of channel 2 of `rx-a` and of `rx-b`, both kept and
/// asking `Out 2` of `tx-a`, each receiver's n-th read (from 0) answered
/// by `a` and `b`: the reads of each, the waits and the two rows' results.
fn read_back_two(
    a: impl Fn(usize) -> Result<Vec<api::RxChannel>, String>,
    b: impl Fn(usize) -> Result<Vec<api::RxChannel>, String>,
) -> (usize, usize, usize, Vec<api::ApplyRow>) {
    let d = site();
    let done: Vec<_> = ["rx-a", "rx-b"]
        .into_iter()
        .map(|rx| {
            let r = row(rx, 2, "R", src("Out 2", "tx-a"));
            (r, "kept".to_owned(), "done".to_owned())
        })
        .collect();
    let (na, nb, waits) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let rows = read_rows(
        "snv",
        &["rx-a".to_owned(), "rx-b".to_owned()],
        &done,
        SETTLE_READS,
        |name| {
            let n = if name == "rx-a" { &na } else { &nb };
            let i = n.get();
            n.set(i + 1);
            match name {
                "rx-a" => a(i),
                "rx-b" => b(i),
                other => panic!("read of {other}"),
            }
        },
        || d.clone(),
        || waits.set(waits.get() + 1),
    );
    assert_eq!(rows.len(), 2);
    (na.get(), nb.get(), waits.get(), rows)
}

/// `rx-b`'s answers: pending at its first `pending` reads, then connected.
fn connects_after(pending: usize) -> impl Fn(usize) -> Result<Vec<api::RxChannel>, String> {
    move |n| {
        read_as(
            "Out 2",
            "tx-a",
            if n < pending { "pending" } else { "connected" },
        )
    }
}

#[test]
fn a_receiver_whose_re_read_fails_is_read_no_more_while_another_waits() {
    // rx-b resolves at its third read; rx-a answers once, then fails.
    for (first, ok) in [("connected", true), ("pending", false)] {
        let (a, b, waits, rows) = read_back_two(
            |n| {
                if n == 0 {
                    read_as("Out 2", "tx-a", first)
                } else {
                    lost()
                }
            },
            connects_after(2),
        );
        assert_eq!((a, b, waits), (2, 3, 2), "{first}");
        assert_eq!(rows[0].message, "done", "{first}");
        assert_eq!(rows[0].state.as_deref(), Some(first));
        assert_eq!(rows[0].ok, ok, "{rows:?}");
        assert!(rows[1].ok, "{rows:?}");
    }
}

#[test]
fn a_receiver_whose_first_read_fails_is_read_again_while_another_waits() {
    // No good read to keep: a later answer is its read back, and with
    // none it stays "not read back", as before #258's re-read rule.
    let (a, b, waits, rows) = read_back_two(
        |n| {
            if n == 0 {
                lost()
            } else {
                read_as("Out 2", "tx-a", "connected")
            }
        },
        connects_after(1),
    );
    assert_eq!((a, b, waits), (2, 2, 1));
    assert!(rows[0].ok && rows[1].ok, "{rows:?}");
    let (a, b, waits, rows) = read_back_two(|_| lost(), connects_after(2));
    assert_eq!((a, b, waits), (3, 3, 2));
    assert_eq!(rows[0].message, "done; not read back: timeout");
    assert!(!rows[0].ok && rows[1].ok, "{rows:?}");
}
