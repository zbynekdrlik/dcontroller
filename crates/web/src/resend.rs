//! Resend on the Map line (#219, mockup v2 approved 9.12.2026): a dstack
//! receiver asks its source device again for the packets the network
//! lost. Everything is on the line receiver ← source and in its panel:
//! the label "13 ms · ↻ 1 280" while it is on, the state words, two tiles,
//! two bar series in the line's chart, and one confirmed, logged switch.
//! A receiver older than dstack v0.6.313 asks only on a link switched on
//! here; a newer one links every dstack source by itself (`automatic`,
//! #164) and is switched off here. While a source gives it no resends its
//! own box says why ([`missing`]).

use super::*;
use crate::mappage::{MapCtl, fetch_links};
use mcontrol_api::losses::short;
use mcontrol_api::resend::{ResendDevice, ResendLine, ResendReply, ResendSeries, ResendSwitch};
use mcontrol_api::{History, Links};

/// The line `from` → `to` in `links` (case aside).
pub fn line_of<'a>(links: Option<&'a Links>, from: &str, to: &str) -> Option<&'a ResendLine> {
    links?
        .resend
        .iter()
        .find(|l| l.from.eq_ignore_ascii_case(from) && l.to.eq_ignore_ascii_case(to))
}

/// The receiver `to` when it answers its resend state now: its lines can
/// be switched.
pub fn device_of<'a>(links: Option<&'a Links>, to: &str) -> Option<&'a ResendDevice> {
    links?
        .resend_devices
        .iter()
        .find(|d| d.device.eq_ignore_ascii_case(to))
}

/// Whether the line `from` → `to` has a switch: its receiver answers, and
/// an automatic one lists the source (Dante hardware serves no resends, a
/// `low_latency` receiver asks for none: a switch would do nothing).
pub fn switchable(links: Option<&Links>, from: &str, to: &str) -> bool {
    device_of(links, to).is_some_and(|d| {
        !d.automatic || line_of(links, from, to).is_some_and(|l| !l.state.is_empty())
    })
}

/// Why a receiver's lost packets are not asked again, on its box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub words: String,
    /// The sources, for its hover.
    pub hover: String,
}

/// What the receiver `to` says of its links (`/api/devices`
/// `resend_missing`, the worst of them once it lasted 60 s), with the
/// sources whose link does not work now.
pub fn missing(word: Option<&str>, links: Option<&Links>, to: &str) -> Option<Missing> {
    let word = word?;
    let words = match word {
        "silent" => "resend: no answer".to_owned(),
        "no_flow" => "resend: no flow".to_owned(),
        "too_wide" => "resend: flow too wide".to_owned(),
        "no_record" => "resend: source not found".to_owned(),
        "not_asked" => "resend: not asking".to_owned(),
        other => format!("resend: {other}"),
    };
    let failing = |state: &str| match state {
        "silent" | "no_flow" | "too_wide" | "no_dstack" => true,
        "asking" => word == "not_asked",
        _ => false,
    };
    let from: Vec<&str> = links
        .map_or(&[][..], |l| &l.resend)
        .iter()
        .filter(|l| l.on && l.to.eq_ignore_ascii_case(to) && failing(&l.state))
        .map(|l| l.from.as_str())
        .collect();
    let hover = "lost packets are not asked again".to_owned();
    Some(Missing {
        words,
        hover: if from.is_empty() {
            hover
        } else {
            format!("{hover} from {}", from.join(", "))
        },
    })
}

/// A box's hover `base` with what its missing resends mean after it.
pub fn with_hover(n: &map::Node, base: String) -> String {
    match &n.resend_missing {
        Some(m) => format!("{base} ({})", m.hover),
        None => base,
    }
}

/// What a resend link did not recover, on the line: its last word there.
pub const MISSING: &str = "missing";

/// Recovered and still missing in the Map's window `span`.
pub fn in_window(l: &ResendLine, span: map::Span) -> (u64, u64) {
    let k = window_of(span);
    (l.recovered[k], l.missing[k])
}

/// The place of the Map's window `span` in a line's counts.
pub fn window_of(span: map::Span) -> usize {
    map::Span::ALL.iter().position(|s| *s == span).unwrap_or(1)
}

/// What the link does, after the line's state (dstack#524's slot table):
/// `None` while it is off, unless somebody switched an automatic one off.
pub fn state_words(l: &ResendLine) -> Option<String> {
    if !l.on {
        return (l.automatic && l.state == "off").then(|| "resend off".to_owned());
    }
    let why = match l.state.as_str() {
        "granted" => return Some("resend on".to_owned()),
        "asking" | "off" => "not working yet: no answer from the source yet",
        "silent" => "not working: the source does not answer",
        "multicast" => "not supported: a multicast flow",
        "no_dstack" if l.automatic => "source not found",
        "no_dstack" => "not supported: the source is no dstack device",
        "no_flow" => "not supported: the source sends no flow here",
        "too_wide" => "not supported: the flow is too wide",
        "no_slot" => "no flow from the source now",
        other => other,
    };
    Some(format!("resend on · {why}"))
}

/// A link somebody switched on that does not work: trouble. An automatic
/// one is said on its receiver's box once it lasts ([`missing`]).
pub fn not_working(l: &ResendLine) -> bool {
    l.on && !l.automatic && l.state == "silent"
}

/// What the Map's line takes from its resend link in `span`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnLine {
    /// After the latency while the link is on: `↻ 1 280` (an automatic
    /// one's only when it recovered anything).
    pub label: Option<String>,
    /// What is wrong: `4 missing`.
    pub missing: Option<String>,
    /// Still missing in the window or not working: the line is in trouble.
    pub trouble: bool,
    /// After the line's other state words: "resend on" or why it does not
    /// work, and what stayed missing.
    pub words: Vec<String>,
    /// After its hover.
    pub title: String,
}

/// The line's resend part (`None` when the link is off and counted
/// nothing in the window).
pub fn on_line(l: Option<&ResendLine>, span: map::Span) -> Option<OnLine> {
    let l = l?;
    let (rec, miss) = in_window(l, span);
    let state = state_words(l);
    if state.is_none() && rec + miss == 0 {
        return None;
    }
    let mut words: Vec<String> = Vec::new();
    if miss > 0 {
        words.push(format!(
            "{} still missing in the last {}",
            map::num(miss),
            span.words()
        ));
    }
    words.extend(state);
    Some(OnLine {
        label: (l.on && (rec > 0 || !l.automatic)).then(|| format!("\u{21bb} {}", map::num(rec))),
        missing: (miss > 0).then(|| format!("{} {MISSING}", short(miss))),
        trouble: miss > 0 || not_working(l),
        title: format!(
            " · resend {} · recovered {}, still missing {} in the last {}",
            if l.on { "on" } else { "off" },
            map::num(rec),
            map::num(miss),
            span.words()
        ),
        words,
    })
}

/// A Dante line's label, what is wrong on it, whether it is in trouble
/// and its state's words, with its resend part (`rs`) in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dressed {
    pub label: String,
    pub lost: Option<String>,
    pub trouble: bool,
    /// `None`: the line's kind says its state (no resend part, or a
    /// channel no flow carries, which says it on the line).
    pub words: Option<String>,
}

/// The line's text from its `latency` label, its late packets in the
/// window and whether they are enough to colour it (`measured`: it has
/// figures), its `uncarried` channels in words (`carriage::count_words`,
/// #163, which win over the rest) and its resend part; `window` in words
/// (`map::Span::late_words`).
pub fn dress(
    rs: Option<&OnLine>,
    latency: String,
    (late, coloured): (u64, bool),
    measured: bool,
    uncarried: Option<String>,
    window: &str,
) -> Dressed {
    let label = [Some(latency), rs.and_then(|r| r.label.clone())]
        .into_iter()
        .flatten()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    if uncarried.is_some() {
        return Dressed {
            label,
            lost: uncarried,
            trouble: true,
            words: None,
        };
    }
    let lost = [
        coloured.then(|| format!("{} late", short(late))),
        rs.and_then(|r| r.missing.clone()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    // Too few late ones to colour the line are said all the same (#345).
    let few = late > 0 && !coloured;
    let words = (rs.is_some() || few).then(|| {
        let first = if late > 0 {
            format!("{} late {window}", map::num(late))
        } else if measured {
            "no late packets".to_owned()
        } else {
            "not measured".to_owned()
        };
        std::iter::once(first)
            .chain(rs.into_iter().flat_map(|r| r.words.iter().cloned()))
            .collect::<Vec<_>>()
            .join(" · ")
    });
    Dressed {
        label,
        lost: (!lost.is_empty()).then(|| lost.join(" · ")),
        trouble: rs.is_some_and(|r| r.trouble),
        words,
    }
}

/// A switch's answer at the button: its first words (a refusal's key) as
/// text, all of it in the hover (#192).
pub fn note_parts(message: &str) -> (String, String) {
    let short = message.split(" (").next().unwrap_or(message).to_owned();
    (short, message.to_owned())
}

/// The series of `from` in a receiver's history.
pub fn series_of<'a>(h: &'a History, from: &str) -> Option<&'a ResendSeries> {
    h.resend
        .iter()
        .find(|s| s.source.eq_ignore_ascii_case(from))
}

/// Recovered and still missing over the whole range of `h`, from `from`.
pub fn range_sums(h: &History, from: &str) -> (u64, u64) {
    series_of(h, from).map_or((0, 0), |s| {
        (s.recovered.iter().sum(), s.missing.iter().sum())
    })
}

/// What the late originals filled over the whole range of `h`, from
/// `from` (dstack v0.6.278: lost - recovered - given_up; its buckets are
/// signed, the range's sum is clamped at 0).
pub fn range_filled(h: &History, from: &str) -> u64 {
    series_of(h, from).map_or(0, |s| {
        u64::try_from(s.filled_late.iter().sum::<i64>()).unwrap_or(0)
    })
}

/// The confirmation question of a switch.
pub fn question(from: &str, to: &str, on: bool) -> String {
    if on {
        format!(
            "Switch resend on: {to} \u{2190} {from}?\nLost packets from {from} are asked again."
        )
    } else {
        format!(
            "Switch resend off: {to} \u{2190} {from}?\nLost packets from {from} are no longer asked again."
        )
    }
}

/// The switch's state kept past the panel's rebuilds (every links poll):
/// the last answer per line (its hash, the words, taken) and whether one
/// runs (one at a time).
#[derive(Clone, Copy)]
pub struct Last {
    pub note: RwSignal<Option<(String, String, bool)>>,
    pub busy: RwSignal<bool>,
}

impl Last {
    pub fn new() -> Last {
        Last {
            note: RwSignal::new(None),
            busy: RwSignal::new(false),
        }
    }
}

async fn send(req: &ResendSwitch) -> Result<bool, String> {
    let res = gloo_net::http::Request::post("/api/resend")
        .json(req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("server answered {}", res.status()));
    }
    let reply: ResendReply = res.json().await.map_err(|e| e.to_string())?;
    reply.into_result()
}

/// The line's one action (#219): "Resend: on/off", on a line that is
/// [`switchable`]. Confirmed, posted, then the links
/// are read again before the button shows the new state; the answer (a
/// refusal's reason) stays at the button. `named`: on the receiver's own
/// panel, for a link on from a source it has no line from now (the
/// button names the source).
#[component]
pub fn Switch(from: String, to: String, #[prop(optional)] named: bool) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let Last { note, busy } = expect_context::<Last>();
    let hash = map::Sel::Link {
        from: from.clone(),
        to: to.clone(),
    }
    .hash();
    let ends = StoredValue::new((from.clone(), to.clone(), hash.clone()));
    let on = move || {
        let (from, to, _) = ends.get_value();
        m.links.with(|l| {
            line_of(l.as_ref().and_then(|r| r.as_ref().ok()), &from, &to).is_some_and(|x| x.on)
        })
    };
    let ability = m.links.with_untracked(|l| {
        device_of(l.as_ref().and_then(|r| r.as_ref().ok()), &to).map(|d| d.ability.clone())
    });
    let hover = match ability.as_deref() {
        Some("asks") | None => format!("Lost packets from {from} are asked again."),
        Some(a) => format!("{to} is {a}: a switch on is refused."),
    };
    let go = move |_| {
        if busy.get_untracked() {
            return;
        }
        let (from, to, hash) = ends.get_value();
        let want = !on();
        if !window()
            .confirm_with_message(&question(&from, &to, want))
            .unwrap_or(false)
        {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let req = ResendSwitch {
                receiver: to.clone(),
                source: from.clone(),
                on: want,
            };
            let res = send(&req).await;
            let (text, ok) = match &res {
                Ok(now) => (format!("Resend {}", if *now { "on" } else { "off" }), true),
                Err(why) => (why.clone(), false),
            };
            // The links read again before the button may be pressed again:
            // it shows the state the server read after the switch.
            fetch_links(m).await;
            note.set(Some((hash, text, ok)));
            busy.set(false);
        });
    };
    let shown = move || {
        let (_, _, hash) = ends.get_value();
        note.get()
            .filter(|(of, ..)| *of == hash)
            .map(|(_, text, ok)| {
                let (short, all) = note_parts(&text);
                view! { <span class=if ok { "muted small" } else { "bad small" } data-testid="map-resend-note" title=all>{short}</span> }
            })
    };
    let words = move |on: bool| {
        let (from, ..) = ends.get_value();
        match (named, on) {
            (true, true) => format!("Resend from {from}: on"),
            (true, false) => format!("Resend from {from}: off"),
            (false, true) => "Resend: on".to_owned(),
            (false, false) => "Resend: off".to_owned(),
        }
    };
    view! {
        <button class="act" data-testid="map-resend" title=hover
            aria-pressed=move || if on() { "true" } else { "false" }
            prop:disabled=move || busy.get() on:click=go>
            {move || words(on())}
        </button>
        {shown}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(on: bool, state: &str, recovered: [u64; 4], missing: [u64; 4]) -> ResendLine {
        ResendLine {
            from: "mbc-snv".into(),
            to: "stream-obs".into(),
            on,
            state: state.into(),
            recovered,
            missing,
            ..ResendLine::default()
        }
    }

    #[test]
    fn a_line_with_resend_on_says_so_and_counts_its_recovered_in_the_window() {
        let l = line(true, "granted", [5, 1280, 1300, 1400], [0; 4]);
        let o = on_line(Some(&l), map::Span::H1).unwrap();
        assert_eq!(o.label.as_deref(), Some("\u{21bb} 1 280"));
        assert_eq!(o.missing, None);
        assert!(!o.trouble);
        assert_eq!(o.words, ["resend on"]);
        assert_eq!(
            o.title,
            " · resend on · recovered 1 280, still missing 0 in the last hour"
        );
        // The window chosen on the Map.
        let o = on_line(Some(&l), map::Span::M5).unwrap();
        assert_eq!(o.label.as_deref(), Some("\u{21bb} 5"));
        // On with nothing recovered: still said, the link is on.
        let o = on_line(Some(&line(true, "granted", [0; 4], [0; 4])), map::Span::H1).unwrap();
        assert_eq!(o.label.as_deref(), Some("\u{21bb} 0"));
    }

    #[test]
    fn still_missing_or_not_working_is_trouble_and_off_says_nothing_but_its_counts() {
        let l = line(true, "granted", [0, 10, 10, 10], [0, 4, 4, 4]);
        let o = on_line(Some(&l), map::Span::H1).unwrap();
        assert!(o.trouble);
        assert_eq!(o.missing.as_deref(), Some("4 missing"));
        assert_eq!(o.words, ["4 still missing in the last hour", "resend on"]);
        // Not working: trouble with nothing missing.
        let o = on_line(Some(&line(true, "silent", [0; 4], [0; 4])), map::Span::H1).unwrap();
        assert!(o.trouble);
        assert_eq!(
            o.words,
            ["resend on · not working: the source does not answer"]
        );
        // Not supported: said, no trouble.
        let o = on_line(
            Some(&line(true, "multicast", [0; 4], [0; 4])),
            map::Span::H1,
        )
        .unwrap();
        assert!(!o.trouble);
        assert_eq!(o.words, ["resend on · not supported: a multicast flow"]);
        // Off: no label, no state words; counts from before are still said.
        let off = line(false, "off", [0, 3, 3, 3], [0, 1, 1, 1]);
        let o = on_line(Some(&off), map::Span::H1).unwrap();
        assert_eq!(o.label, None);
        assert_eq!(o.words, ["1 still missing in the last hour"]);
        assert!(o.trouble);
        // Off and nothing in the window: nothing on the line.
        assert_eq!(on_line(Some(&off), map::Span::M5), None);
        assert_eq!(on_line(None, map::Span::H1), None);
    }

    #[test]
    fn a_lines_text_takes_its_resend_part_and_a_channel_not_carried_wins() {
        let on = on_line(
            Some(&line(true, "granted", [0, 1280, 1280, 1280], [0, 4, 4, 4])),
            map::Span::H1,
        );
        let d = dress(
            on.as_ref(),
            "13 ms".into(),
            (2, true),
            true,
            None,
            "in the last hour",
        );
        assert_eq!(d.label, "13 ms · \u{21bb} 1 280");
        assert_eq!(d.lost.as_deref(), Some("2 late · 4 missing"));
        assert!(d.trouble);
        assert_eq!(
            d.words.as_deref(),
            Some("2 late in the last hour · 4 still missing in the last hour · resend on")
        );
        // No latency known: only the resend part.
        let d = dress(
            on.as_ref(),
            String::new(),
            (0, false),
            false,
            None,
            "in the last hour",
        );
        assert_eq!(d.label, "\u{21bb} 1 280");
        assert!(d.words.unwrap().starts_with("not measured · "));
        // No resend part: the line as before.
        let d = dress(
            None,
            "13 ms".into(),
            (0, false),
            true,
            None,
            "in the last hour",
        );
        assert_eq!(
            (d.label.as_str(), d.lost, d.trouble, d.words),
            ("13 ms", None, false, None)
        );
        // A channel no flow carries says so; its kind's words stay.
        let d = dress(
            on.as_ref(),
            "13 ms".into(),
            (0, false),
            true,
            Some("1 not carried".into()),
            "in the last hour",
        );
        assert_eq!(
            (d.lost.as_deref(), d.trouble, d.words),
            (Some("1 not carried"), true, None)
        );
    }

    #[test]
    fn a_refusal_shows_its_key_and_its_words_in_the_hover() {
        let (short, all) =
            note_parts("refused: low_latency (a low-latency device never asks again)");
        assert_eq!(short, "refused: low_latency");
        assert!(all.ends_with("never asks again)"));
        assert_eq!(note_parts("Resend on").0, "Resend on");
    }

    #[test]
    fn every_slot_state_has_its_words() {
        for (state, words) in [
            (
                "asking",
                "resend on · not working yet: no answer from the source yet",
            ),
            (
                "no_dstack",
                "resend on · not supported: the source is no dstack device",
            ),
            (
                "no_flow",
                "resend on · not supported: the source sends no flow here",
            ),
            (
                "too_wide",
                "resend on · not supported: the flow is too wide",
            ),
            ("no_slot", "resend on · no flow from the source now"),
        ] {
            assert_eq!(
                state_words(&line(true, state, [0; 4], [0; 4])).as_deref(),
                Some(words)
            );
        }
        assert_eq!(state_words(&line(false, "granted", [0; 4], [0; 4])), None);
        // An automatic link lists only dstack sources: one it has not
        // looked up yet, or whose record is gone.
        let auto = ResendLine {
            automatic: true,
            ..line(true, "no_dstack", [0; 4], [0; 4])
        };
        assert_eq!(
            state_words(&auto).as_deref(),
            Some("resend on · source not found")
        );
    }

    #[test]
    fn the_lines_chart_carries_its_bars_and_the_range_its_sums() {
        let h = History {
            device: "stream-obs".into(),
            t: vec![0, 60, 120],
            step_s: 60,
            tier_s: 60,
            resend: vec![ResendSeries {
                source: "MBC-SNV".into(),
                recovered: vec![0, 120, 5],
                missing: vec![0, 4, 0],
                ..ResendSeries::default()
            }],
            ..History::default()
        };
        assert_eq!(range_sums(&h, "mbc-snv"), (125, 4));
        assert_eq!(range_sums(&h, "dsg"), (0, 0));
        assert_eq!(range_filled(&h, "mbc-snv"), 0);
        // The line's chart carries its own source's bars only.
        let v: serde_json::Value =
            serde_json::from_str(&hist::link_chart_json(&h, "mbc-snv", 300)).unwrap();
        assert_eq!(v["resend"]["recovered"], serde_json::json!([0, 120, 5]));
        assert_eq!(v["resend"]["missing"], serde_json::json!([0, 4, 0]));
        let v: serde_json::Value =
            serde_json::from_str(&hist::link_chart_json(&h, "dsg", 300)).unwrap();
        assert!(v.get("resend").is_none());
        // A device's chart (every source) draws none.
        let v: serde_json::Value = serde_json::from_str(&hist::chart_json(&h, 300)).unwrap();
        assert!(v.get("resend").is_none());
    }

    #[test]
    fn what_the_late_originals_filled_is_the_ranges_signed_sum_clamped() {
        let h = |filled: Vec<i64>| History {
            t: vec![0, 60, 120],
            resend: vec![ResendSeries {
                source: "a".into(),
                recovered: vec![0; 3],
                missing: vec![0, 1, 0],
                filled_late: filled,
            }],
            ..History::default()
        };
        // Lost in one bucket, given up in the next: +1 then -1.
        assert_eq!(range_filled(&h(vec![3, -1, 0]), "a"), 2);
        assert_eq!(range_filled(&h(vec![0, -2, 1]), "a"), 0);
        assert_eq!(range_filled(&h(vec![]), "b"), 0);
    }

    #[test]
    fn the_confirm_names_the_line_and_what_changes() {
        assert_eq!(
            question("mbc-snv", "stream-obs", true),
            "Switch resend on: stream-obs \u{2190} mbc-snv?\nLost packets from mbc-snv are asked again."
        );
        assert!(question("mbc-snv", "stream-obs", false).starts_with("Switch resend off: "));
    }

    #[test]
    fn a_line_and_its_receiver_are_found_case_aside() {
        let links = Links {
            resend: vec![line(true, "granted", [0; 4], [0; 4])],
            resend_devices: vec![ResendDevice {
                device: "Stream-OBS".into(),
                ability: "asks".into(),
                serves: true,
                links_on: 1,
                automatic: false,
            }],
            ..Links::default()
        };
        assert!(line_of(Some(&links), "MBC-SNV", "stream-obs").is_some());
        assert!(line_of(Some(&links), "dsg", "stream-obs").is_none());
        assert!(device_of(Some(&links), "stream-obs").is_some());
        assert!(device_of(Some(&links), "dsg").is_none());
    }

    /// A line into a receiver whose links are automatic (dstack v0.6.313).
    fn auto(on: bool, state: &str, recovered: [u64; 4], missing: [u64; 4]) -> ResendLine {
        ResendLine {
            automatic: true,
            ..line(on, state, recovered, missing)
        }
    }

    #[test]
    fn an_automatic_link_is_on_its_line_only_for_what_it_did_or_when_switched_off() {
        // On by itself and nothing lost: the label stays as it is, the
        // panel's words say it.
        let o = on_line(Some(&auto(true, "granted", [0; 4], [0; 4])), map::Span::H1).unwrap();
        assert_eq!((o.label, o.trouble), (None, false));
        assert_eq!(o.words, ["resend on"]);
        let o = on_line(
            Some(&auto(true, "granted", [0, 7, 7, 7], [0; 4])),
            map::Span::H1,
        )
        .unwrap();
        assert_eq!(o.label.as_deref(), Some("\u{21bb} 7"));
        // Switched off is somebody's choice: said.
        let o = on_line(Some(&auto(false, "off", [0; 4], [0; 4])), map::Span::H1).unwrap();
        assert_eq!((o.label, o.trouble), (None, false));
        assert_eq!(o.words, ["resend off"]);
        // Not listed (a hardware source): nothing.
        assert_eq!(
            on_line(Some(&auto(false, "", [0; 4], [0; 4])), map::Span::H1),
            None
        );
    }

    #[test]
    fn a_silent_source_of_an_automatic_link_leaves_its_line_its_own_colour() {
        // Nobody asked for that link; its receiver's box says it (amber)
        // once it lasts. What is missing is trouble as ever.
        let o = on_line(Some(&auto(true, "silent", [0; 4], [0; 4])), map::Span::H1).unwrap();
        assert!(!o.trouble);
        assert_eq!(
            o.words,
            ["resend on · not working: the source does not answer"]
        );
        let o = on_line(
            Some(&auto(true, "silent", [0; 4], [0, 2, 2, 2])),
            map::Span::H1,
        )
        .unwrap();
        assert!(o.trouble);
    }

    #[test]
    fn a_line_is_switched_only_where_a_switch_does_something() {
        let links = |automatic: bool, l: Option<ResendLine>| Links {
            resend: l.into_iter().collect(),
            resend_devices: vec![ResendDevice {
                device: "stream-obs".into(),
                ability: "asks".into(),
                automatic,
                ..ResendDevice::default()
            }],
            ..Links::default()
        };
        let can = |l: &Links| switchable(Some(l), "mbc-snv", "stream-obs");
        // Older than v0.6.313: every line, a link is made by its switch.
        assert!(can(&links(false, None)));
        // Automatic: a source the receiver lists, on or off; a hardware
        // source or a low_latency receiver has nothing to switch.
        assert!(can(&links(
            true,
            Some(auto(true, "granted", [0; 4], [0; 4]))
        )));
        assert!(can(&links(true, Some(auto(false, "off", [0; 4], [0; 4])))));
        assert!(!can(&links(true, None)));
        assert!(!can(&links(
            true,
            Some(auto(false, "", [0, 1, 1, 1], [0; 4]))
        )));
        // A receiver that does not answer.
        assert!(!switchable(
            Some(&Links::default()),
            "mbc-snv",
            "stream-obs"
        ));
    }

    #[test]
    fn why_a_receivers_lost_packets_are_not_asked_again_is_short_and_names_the_sources() {
        for (word, said) in [
            ("silent", "resend: no answer"),
            ("no_flow", "resend: no flow"),
            ("too_wide", "resend: flow too wide"),
            ("no_record", "resend: source not found"),
            ("not_asked", "resend: not asking"),
        ] {
            let m = missing(Some(word), None, "stream-obs").unwrap();
            assert_eq!(m.words, said);
            assert!(m.words.chars().count() <= 32);
        }
        assert_eq!(missing(None, None, "stream-obs"), None);
        // A word of a newer dstack this page does not know: still said.
        assert_eq!(
            missing(Some("other"), None, "x").unwrap().words,
            "resend: other"
        );
        let from = |name: &str, state: &str| ResendLine {
            from: name.into(),
            ..auto(true, state, [0; 4], [0; 4])
        };
        let links = Links {
            resend: vec![
                from("desk", "silent"),
                from("fine", "granted"),
                from("many", "multicast"),
                from("starting", "asking"),
                from("mics", "no_flow"),
            ],
            ..Links::default()
        };
        assert_eq!(
            missing(Some("silent"), Some(&links), "Stream-OBS")
                .unwrap()
                .hover,
            "lost packets are not asked again from desk, mics"
        );
        assert_eq!(
            missing(Some("silent"), None, "stream-obs").unwrap().hover,
            "lost packets are not asked again"
        );
        // Its own endpoint does not run: every link only asks.
        assert_eq!(
            missing(Some("not_asked"), Some(&links), "stream-obs")
                .unwrap()
                .hover,
            "lost packets are not asked again from desk, starting, mics"
        );
    }

    #[test]
    fn a_receiver_without_its_resends_is_amber_on_its_box_and_its_row() {
        use map::testkit;
        let mut rx = testkit::dev("stream-obs", 0, &[Some("mbc-snv")]);
        rx.resend_missing = Some("silent".into());
        let d = mcontrol_api::Devices {
            devices: vec![testkit::dev("mbc-snv", 2, &[]), rx],
            ..Default::default()
        };
        let links = Links {
            resend: vec![auto(true, "silent", [0; 4], [0; 4])],
            ..Links::default()
        };
        let g = map::build(&d, Some(&links), map::Span::H1);
        let at = |n: &str| map::node_of(&g, n).unwrap();
        assert_eq!(
            map::node_state(&g, at("stream-obs")),
            (map::State::Warn, "resend: no answer".to_owned())
        );
        assert_eq!(map::node_state(&g, at("mbc-snv")).0, map::State::Ok);
        let s = map::svg(&g, &map::layout(&g), None);
        assert!(
            s.contains(r#"data-testid="map-node-resend""#)
                && testkit::says(&s, "resend: no answer"),
            "{s}"
        );
        let hover = "lost packets are not asked again from mbc-snv";
        assert!(s.contains(&format!("({hover})</title>")), "{s}");
        // In a PC box: the amber line under its row, the row's hover whole.
        let mut m = testkit::machine_rig();
        let row = map::node_of(&m, "bridge").unwrap();
        m.nodes[row].resend_missing = missing(Some("silent"), Some(&links), "stream-obs");
        let a = map::only(&m, map::Layer::Audio);
        let s = map::svg(&a, &map::layout(&a), None);
        assert!(
            s.contains(r#"<text class="why warn" data-testid="map-row-why""#),
            "{s}"
        );
        assert!(
            s.contains(&format!("resend: no answer ({hover})</title>")),
            "{s}"
        );
    }
}
