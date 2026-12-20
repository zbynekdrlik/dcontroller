//! A TX channel rename carried along (#164): the plan's rows and the run's
//! answer as the rename dialog says them (pure).

use dcontroller_api::{ChangeResult, ChannelPlan, RenameReply, RenameResult, chan};

/// The plan's title: `Rename TX 3 “Talkback” of desk to “TB”?`.
pub fn title(p: &ChannelPlan) -> String {
    if p.reset {
        return format!(
            "Reset TX {} \u{201c}{}\u{201d} of {} to its default?",
            p.channel, p.label, p.device
        );
    }
    format!(
        "Rename TX {} \u{201c}{}\u{201d} of {} to \u{201c}{}\u{201d}?",
        p.channel, p.label, p.device, p.name
    )
}

/// The label the rows will name: the new one, or for a reset (#164) the
/// device's default, known once it is read back.
fn new_label(p: &ChannelPlan) -> &str {
    if p.reset { DEFAULT } else { &p.name }
}

/// How a reset's plan says the label it does not know yet.
pub const DEFAULT: &str = "(its default)";

/// Each receiver channel as the dialog lists it, with the source it will
/// have: `band 6 · Vocal ← rack 1 · LEAD`.
pub fn rows(p: &ChannelPlan) -> Vec<String> {
    let to = chan::on(&p.device, p.channel, new_label(p));
    p.subscriptions
        .iter()
        .map(|r| {
            format!(
                "{} \u{2190} {to}{}",
                chan::on(&r.rx_device, r.rx_channel, &r.rx_label),
                super::state_now(r)
            )
        })
        .collect()
}

/// The head of the receivers on the new label already: `Already on
/// “LEAD” (2)`.
pub fn joining_head(p: &ChannelPlan) -> String {
    format!(
        "Already on \u{201c}{}\u{201d} ({})",
        p.name,
        p.joining.len()
    )
}

/// Each receiver channel on the new label already, with its source:
/// `zvukar 1 · Solo ← rack 1 · LEAD (pending now)`. Nothing is sent to it.
pub fn joining_rows(p: &ChannelPlan) -> Vec<String> {
    let to = chan::on(&p.device, p.channel, &p.name);
    p.joining
        .iter()
        .map(|r| {
            format!(
                "{} \u{2190} {to}{}",
                chan::on(&r.rx_device, r.rx_channel, &r.rx_label),
                super::state_now(r)
            )
        })
        .collect()
}

/// A run's answer as the result line says it.
pub fn outcome(p: &ChannelPlan, r: Result<RenameReply<RenameResult>, String>) -> ChangeResult {
    super::outcome_with(r, "label", |res| {
        // A reset to the default it had already (#164): nothing moved.
        if p.reset && res.name.eq_ignore_ascii_case(&p.label) {
            return format!(
                "{} is its default already: nothing to carry",
                chan::on(&p.device, p.channel, &p.label)
            );
        }
        format!(
            "{} is {} now: {} subscription(s) read back, scene rows {}",
            chan::on(&p.device, p.channel, &p.label),
            res.name,
            res.rows.len(),
            super::refs_text(&p.scenes)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::{ApplyRow, Carried, RenameStep, SceneRefs};

    fn plan() -> ChannelPlan {
        let row = |rx: &str, n: u16, label: &str, state: Option<&str>| Carried {
            rx_device: rx.into(),
            rx_channel: n,
            rx_label: label.into(),
            channel: "Vocal mic".into(),
            state: state.map(Into::into),
        };
        ChannelPlan {
            device: "rack".into(),
            channel: 1,
            label: "Vocal mic".into(),
            name: "LEAD".into(),
            subscriptions: vec![
                row("band", 6, "Vocal", Some("connected")),
                row("iem", 3, "Vox", Some("pending")),
            ],
            scenes: vec![
                SceneRefs {
                    name: "snv".into(),
                    refs: 2,
                },
                SceneRefs {
                    name: "mixed".into(),
                    refs: 1,
                },
            ],
            ..ChannelPlan::default()
        }
    }

    #[test]
    fn a_reset_to_the_default_it_had_says_nothing_was_carried() {
        let p = ChannelPlan {
            reset: true,
            name: String::new(),
            ..plan()
        };
        let res = |name: &str| {
            Ok(RenameReply::from(Ok(RenameResult {
                name: name.into(),
                ok: true,
                ..RenameResult::default()
            })))
        };
        assert_eq!(
            outcome(&p, res("Vocal mic")).message,
            "rack 1 · Vocal mic is its default already: nothing to carry"
        );
        assert!(
            outcome(&p, res("01"))
                .message
                .starts_with("rack 1 · Vocal mic is 01 now: ")
        );
    }

    #[test]
    fn a_reset_plan_says_the_default_it_does_not_know_yet() {
        let p = ChannelPlan {
            reset: true,
            name: String::new(),
            ..plan()
        };
        assert_eq!(title(&p), "Reset TX 1 “Vocal mic” of rack to its default?");
        assert_eq!(
            rows(&p)[0],
            "band 6 · Vocal ← rack 1 · (its default)".to_string()
        );
    }

    #[test]
    fn the_plan_lists_each_receiver_with_the_label_it_will_have() {
        assert_eq!(title(&plan()), "Rename TX 1 “Vocal mic” of rack to “LEAD”?");
        assert_eq!(
            rows(&plan()),
            vec![
                "band 6 · Vocal ← rack 1 · LEAD".to_string(),
                "iem 3 · Vox ← rack 1 · LEAD (pending now)".to_string(),
            ]
        );
        assert_eq!(
            super::super::refs_text(&plan().scenes),
            "snv (2), mixed (1)"
        );
        // Nothing on the new label already: no rows.
        assert_eq!(joining_rows(&plan()), Vec::<String>::new());
    }

    #[test]
    fn the_receivers_on_the_new_label_already_are_listed_apart() {
        let mut p = plan();
        p.joining = vec![Carried {
            rx_device: "zvukar".into(),
            rx_channel: 1,
            rx_label: "Solo".into(),
            channel: "lead".into(),
            state: Some("pending".into()),
        }];
        assert_eq!(joining_head(&p), "Already on “LEAD” (1)");
        assert_eq!(
            joining_rows(&p),
            vec!["zvukar 1 · Solo ← rack 1 · LEAD (pending now)".to_string()]
        );
    }

    #[test]
    fn a_channel_runs_answer_reads_done_or_put_back() {
        let reply = |value: RenameResult| {
            Ok(RenameReply {
                ok: true,
                message: String::new(),
                value: Some(value),
            })
        };
        let done = RenameResult {
            name: "LEAD".into(),
            ok: true,
            rows: vec![ApplyRow::default(), ApplyRow::default()],
            ..RenameResult::default()
        };
        let r = outcome(&plan(), reply(done));
        assert!(r.ok);
        assert_eq!(
            r.message,
            "rack 1 · Vocal mic is LEAD now: 2 subscription(s) read back, scene rows snv (2), mixed (1)"
        );
        let step = |what: &str, ok: bool, m: &str| RenameStep {
            what: what.into(),
            ok,
            message: m.into(),
        };
        // An input somebody re-patched meanwhile is said, also here.
        let left = "foh 1 · Lead: re-patched meanwhile (now Click at player), left as it is";
        let done = RenameResult {
            name: "LEAD".into(),
            ok: true,
            steps: vec![step("rename", true, "done"), step("left", true, left)],
            rows: vec![ApplyRow::default()],
            ..RenameResult::default()
        };
        assert_eq!(
            outcome(&plan(), reply(done)).message,
            format!(
                "rack 1 · Vocal mic is LEAD now: 1 subscription(s) read back, scene rows snv (2), mixed (1); {left}"
            )
        );
        let back = RenameResult {
            name: "Vocal mic".into(),
            restored: true,
            steps: vec![
                step("rename", true, "done"),
                step("subscription", false, "iem 3 · Vox: device refused: busy"),
                step("restore name", true, "done"),
                step(
                    "restore read back",
                    true,
                    "1 subscription(s) back at rack 1 · Vocal mic",
                ),
            ],
            ..RenameResult::default()
        };
        assert_eq!(
            outcome(&plan(), reply(back)).message,
            "stopped at subscription: iem 3 · Vox: device refused: busy; put back, the label is Vocal mic"
        );
        let kept = RenameResult {
            name: "LEAD".into(),
            restored: true,
            kept_new: true,
            steps: vec![
                step("rename", true, "done"),
                step("subscription", false, "iem 3 · Vox: device refused: busy"),
                step("restore name", false, "device refused: no"),
                step("restore store", true, "scene rows snv 2"),
            ],
            ..RenameResult::default()
        };
        assert_eq!(
            outcome(&plan(), reply(kept)).message,
            "stopped at subscription: iem 3 · Vox: device refused: busy; not put back, the label stays LEAD: device refused: no; scene rows snv 2"
        );
        assert_eq!(
            outcome(&plan(), Err("server answered 500".into())).message,
            "server answered 500"
        );
    }
}
