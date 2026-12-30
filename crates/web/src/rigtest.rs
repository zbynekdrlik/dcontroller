//! The Rig test page (#259 step 3, owner 18.12.2026: "vzdy vsetko
//! pozapiname a dam test, a na poziadanie dostanem report ci je vsetko pod
//! zatazou ok alebo je nejaky problem a aky"): Start with a minutes choice
//! (confirmed, logged by the server in Changes), who holds the venue's
//! lease, the test running now, and this box's venue's last reports, newest first: the verdict big (pass
//! green, fail red, error amber), each step with its lines, a failed step
//! first. Check (step 4) beside Start is its sibling that changes nothing:
//! no minutes, no confirm (logged all the same), its report beside the
//! tests'. "Put the cameras back…" (confirmed) shows only while the newest
//! check found an input of the strih wrong ([`to_put_back`]).
//! The test runs on dev1's rig server; this box's server forwards
//! the start and reads the runs (`POST /api/rigtest/start`, `GET
//! /api/rigtest`, every answer a 200).
//!
//! The state is [`RtCtl`] (a context), read from the App every [`POLL`]
//! while the page shows; the page is mounted outside the device poll, and
//! a report is keyed by its id, so a poll never rebuilds one. A read that
//! fails (the box's own, or the box's of the rig server) keeps the panels
//! and the last good reports with its error above.

use leptos::prelude::*;
use leptos::task::spawn_local;
use mcontrol_api::rigtest::{Holder, Kind, Planned, Reply, Report, Start, Step, Tests, WrongInput};

use crate::{changes, pages};

/// How often the runs are read while the page shows.
pub const POLL: std::time::Duration = std::time::Duration::from_secs(10);
/// The test's lengths offered, minutes.
pub const MINUTES: [u32; 4] = [5, 10, 20, 30];
/// The length chosen when the page opens.
pub const DEFAULT_MINUTES: u32 = 10;

const START_HOVER: &str = "Starts the venue's rig test on the rig server: it takes the venue's lease, checks that every machine of the event is on, puts the event's load on, turns stream and record on, grades every link for the minutes chosen, puts it all back and gives one report.";
const CHECK_HOVER: &str = "Reads the venue in about a minute and changes nothing: every machine of the event on, versions, camera inputs, the strih's inputs on their cameras, no test marker, intercoms and shading relays.";
const MINUTES_HOVER: &str = "How long the links are graded under the event's load.";
const LEASE_HOVER: &str = "Who holds the venue's machines on the rig server, and who comes next.";
const NEXT_HOVER: &str = "Booked by dcontroller";
const RUNNING_HOVER: &str = "Read again every 10 s; its report comes below when it ends.";

/// The page's state: the newest answer; the box's venue as its newest
/// answer said it (a failed read of the box keeps it, so the panels stay);
/// the newest answer the rig server gave (its reports stay through a
/// failed read); the minutes chosen, the last start's answer and whether
/// one is under way. An answer older than the one shown is dropped
/// ([`pages::Turns`]: a poll and the read after a start can cross).
#[derive(Clone, Copy)]
pub struct RtCtl {
    pub data: RwSignal<Option<Result<Tests, String>>>,
    pub venue: RwSignal<Option<String>>,
    pub good: RwSignal<Option<Tests>>,
    pub minutes: RwSignal<u32>,
    pub note: RwSignal<Option<(bool, String)>>,
    pub busy: RwSignal<bool>,
    /// The time of the newest read, unix seconds: a check's age by it.
    pub now: RwSignal<i64>,
    turns: StoredValue<pages::Turns>,
}

/// The newest answer the rig server gave in `r`, if it did.
pub fn good_of(r: &Result<Tests, String>) -> Option<&Tests> {
    r.as_ref().ok().filter(|t| t.error.is_none())
}

/// The box's venue `r` says, `None` when the box did not answer (the venue
/// known stays then).
pub fn venue_of(r: &Result<Tests, String>) -> Option<Option<String>> {
    r.as_ref().ok().map(|t| t.venue.clone())
}

/// The line above the panels: its class, testid and words. Reading at
/// first; a box with no rig test says so plainly; a read that failed (the
/// box's own, or the rig server's) in red; nothing while all reads.
pub fn line_of(d: &Option<Result<Tests, String>>) -> Option<(&'static str, &'static str, String)> {
    match d {
        None => Some(("status", "rigtest-reading", "Reading…".to_owned())),
        Some(Err(e)) => Some(("status error", "rigtest-error", format!("Not read: {e}"))),
        Some(Ok(t)) => t.error.clone().map(|e| match t.venue {
            None => ("status", "rigtest-none", e),
            Some(_) => ("status error", "rigtest-error", e),
        }),
    }
}

/// The venue's lease as its panel says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lease {
    Free,
    Held(Vec<Holder>),
    /// Not read, with why when the rig server answered (else the line above
    /// the panels says it): never shown as free.
    Unread(Option<String>),
}

impl Lease {
    fn state(&self) -> &'static str {
        match self {
            Lease::Free => "free",
            Lease::Held(h) => ["overdue", "silent"]
                .into_iter()
                .find(|s| h.iter().any(|h| stands(h) == *s))
                .unwrap_or("held"),
            Lease::Unread(_) => "unread",
        }
    }
}

/// The lease of the newest answer alone: an earlier one says nothing about
/// who holds the venue now.
pub fn lease_of(d: &Option<Result<Tests, String>>) -> Lease {
    let now = d.as_ref().and_then(|r| r.as_ref().ok());
    match now.and_then(|t| t.lease.as_ref()) {
        Some(h) if h.is_empty() => Lease::Free,
        Some(h) => Lease::Held(h.clone()),
        None => Lease::Unread(now.and_then(|t| t.lease_error.clone())),
    }
}

/// Who comes next, of the newest answer alone.
pub fn next_of(d: &Option<Result<Tests, String>>) -> Vec<Planned> {
    let now = d.as_ref().and_then(|r| r.as_ref().ok());
    now.map(|t| t.next.clone()).unwrap_or_default()
}

/// How a holder stands: `silent` once it no longer beats (one that gave no
/// end is past its moving time only because its beats stopped), else
/// `overdue` past the end it declared, else `held`.
pub fn stands(h: &Holder) -> &'static str {
    if h.stale || (h.overdue && h.declared_hold_s.is_none()) {
        "silent"
    } else if h.overdue {
        "overdue"
    } else {
        "held"
    }
}

/// A holder's name: its project, without the account.
pub fn who(h: &Holder) -> &str {
    project(&h.repo)
}

fn project(repo: &Option<String>) -> &str {
    let repo = repo.as_deref().filter(|r| !r.is_empty());
    repo.map_or("holder not known", |r| r.rsplit('/').next().unwrap_or(r))
}

/// Why it holds the venue, as it said; else its job.
pub fn why(h: &Holder) -> &str {
    said(&h.reason, &h.job)
}

fn said<'a>(reason: &'a Option<String>, job: &'a Option<String>) -> &'a str {
    let said = reason.as_deref().or(job.as_deref());
    said.filter(|w| !w.is_empty()).unwrap_or("no reason said")
}

/// The confirm's question (under 60 characters: a venue has at most 16).
pub fn question(venue: &str, minutes: u32) -> String {
    format!("Start the rig test at {venue} for {minutes} min?")
}

/// The same before the cameras are put back: each input from where to where.
pub fn back_question(venue: &str, inputs: &[WrongInput]) -> String {
    let each: String = inputs.iter().map(|w| format!("\n{w}")).collect();
    format!("Put the cameras back at {venue}?{each}")
}

/// How long after it ended a check offers what it found, seconds.
const OFFERED_S: i64 = 600;

/// The strih's inputs to put back on their cameras: those the newest check,
/// or a camera put-back since, found wrong. Of `runs` newest first; a
/// put-back that says nothing of them was refused and changed nothing.
/// Nothing once that run ended more than [`OFFERED_S`] before `now`.
pub fn to_put_back(runs: &[Report], now: i64) -> Vec<WrongInput> {
    runs.iter()
        .find(|r| match r.kind {
            Kind::Test | Kind::Other => false,
            Kind::Check => true,
            Kind::Cameras => r.wrong_inputs.is_some(),
        })
        .filter(|r| r.ended.is_some_and(|e| now - e <= OFFERED_S))
        .and_then(|r| r.wrong_inputs.clone())
        .unwrap_or_default()
}

/// The answer to a start, as its note says it: ok and the words.
pub fn note_of(reply: &Result<Reply, String>) -> (bool, String) {
    match reply {
        Ok(r) => (r.ok, r.message.clone()),
        Err(e) => (false, format!("not sent: {e}")),
    }
}

/// A verdict's colour class: pass green, fail red, anything else amber.
pub fn verdict_class(verdict: &str) -> &'static str {
    match verdict {
        "pass" => "ok",
        "fail" => "bad",
        _ => "warn",
    }
}

/// A verdict as the report's headline.
pub fn verdict_word(verdict: &str) -> String {
    if verdict.is_empty() {
        "NO VERDICT".to_owned()
    } else {
        verdict.to_uppercase()
    }
}

/// A run's length as shown: a test's minutes, another kind by its name, one
/// not known here by the rig server's word.
pub fn length(kind: Kind, other: Option<&str>, minutes: u32) -> String {
    match kind {
        Kind::Test => format!("{minutes} min"),
        Kind::Check => "check".to_owned(),
        Kind::Cameras => "cameras back".to_owned(),
        Kind::Other => other.unwrap_or("?").to_owned(),
    }
}

/// What a report says under its verdict: all OK (under load after a test),
/// that every step passed (a kind not known here), else where the problems
/// are (the steps that failed, in their order).
pub fn summary(r: &Report) -> String {
    let failed: Vec<&str> = r
        .steps
        .iter()
        .filter(|s| !s.ok)
        .map(|s| s.step.as_str())
        .collect();
    match (r.verdict.as_str(), failed.as_slice()) {
        // Such a run may pass with things that are off: a release test
        // only says them.
        ("pass", []) if r.kind == Kind::Other => "every step passed".to_owned(),
        ("pass", []) if r.kind != Kind::Test => "all OK".to_owned(),
        ("pass", []) => "all OK under load".to_owned(),
        (_, []) => "no step failed".to_owned(),
        (_, [one]) => format!("problem in {one}"),
        (_, many) => format!("problems in {}", many.join(", ")),
    }
}

/// A report's steps as shown: the failed ones first, each group in the
/// order the test ran them.
pub fn in_order(steps: &[Step]) -> Vec<&Step> {
    let mut v: Vec<&Step> = steps.iter().collect();
    v.sort_by_key(|s| s.ok);
    v
}

/// How long a run took, in words; `None` when a time did not read.
pub fn took(r: &Report) -> Option<String> {
    let (s, e) = (r.started?, r.ended?);
    u64::try_from(e - s).ok().map(changes::span)
}

fn now_s() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

/// A time of the rig server, local; `?` when it did not read.
fn when(t: Option<i64>) -> String {
    t.map_or_else(|| "?".to_owned(), pages::time_text)
}

/// Puts the context in place and reads every [`POLL`] while `shown` says
/// the page is open.
pub fn provide(shown: impl Fn() -> bool + Copy + Send + Sync + 'static) -> RtCtl {
    let c = RtCtl {
        data: RwSignal::new(None),
        venue: RwSignal::new(None),
        good: RwSignal::new(None),
        minutes: RwSignal::new(DEFAULT_MINUTES),
        note: RwSignal::new(None),
        busy: RwSignal::new(false),
        now: RwSignal::new(now_s()),
        turns: StoredValue::new(pages::Turns::default()),
    };
    provide_context(c);
    let _ = set_interval_with_handle(
        move || {
            if shown() {
                load(c);
            }
        },
        POLL,
    );
    c
}

/// Reads the runs now; an answer older than the one shown is dropped.
pub fn load(c: RtCtl) {
    let Some(n) = c.turns.try_update_value(pages::Turns::start) else {
        return;
    };
    spawn_local(async move {
        let r = pages::get_json::<Tests>("/api/rigtest").await;
        if let Err(e) = &r {
            leptos::logging::log!("rig test: {e}");
        }
        c.now.set(now_s());
        if !c.turns.try_update_value(|x| x.take(n)).unwrap_or(false) {
            return;
        }
        if let Some(v) = venue_of(&r)
            && c.venue.with_untracked(|o| *o != v)
        {
            c.venue.set(v);
        }
        if let Some(g) = good_of(&r)
            && c.good.with_untracked(|o| o.as_ref() != Some(g))
        {
            c.good.set(Some(g.clone()));
        }
        let new = Some(r);
        if c.data.with_untracked(|o| *o != new) {
            c.data.set(new);
        }
    });
}

/// A start that changes the rig: asks `question` first.
fn start(c: RtCtl, question: &str, what: Start) {
    if window().confirm_with_message(question).unwrap_or(false) {
        send(c, what);
    }
}

/// `POST /api/rigtest/start`; its answer is the note, and the runs are read
/// again.
fn send(c: RtCtl, what: Start) {
    c.busy.set(true);
    c.note.set(None);
    spawn_local(async move {
        let reply = crate::scenes::post_json::<Start, Reply>("/api/rigtest/start", &what).await;
        c.note.set(Some(note_of(&reply)));
        c.busy.set(false);
        load(c);
    });
}

/// The Rig test page.
#[component]
pub fn RigTestPage() -> impl IntoView {
    let c = expect_context::<RtCtl>();
    view! {
        <div class="rigtest" data-testid="rigtest-page">
            {move || c.data.with(line_of).map(|(class, id, words)| view! { <p class=class data-testid=id>{words}</p> })}
            {move || c.venue.get().map(|v| view! {
                <StartPanel venue=v/>
                <LeasePanel/>
                <RunningPanel/>
                <ReportsPanel/>
            })}
        </div>
    }
}

#[component]
fn StartPanel(venue: String) -> impl IntoView {
    let c = expect_context::<RtCtl>();
    let venue = StoredValue::new(venue);
    let minutes = MINUTES
        .iter()
        .map(|&m| {
            view! {
                <button data-testid="rigtest-minutes" data-value=m.to_string() title=MINUTES_HOVER
                    class=move || if c.minutes.get() == m { "seg on" } else { "seg" }
                    on:click=move |_| c.minutes.set(m)>{format!("{m} min")}</button>
            }
        })
        .collect_view();
    let wrong = Memo::new(move |_| {
        let now = c.now.get();
        let runs = c
            .good
            .with(|g| g.as_ref().map(|t| to_put_back(&t.runs, now)));
        runs.unwrap_or_default()
    });
    let cameras = move || {
        let wrong = wrong.get();
        (!wrong.is_empty()).then(|| {
            let names: Vec<&str> = wrong.iter().map(|w| w.input.as_str()).collect();
            let names = names.join(", ");
            let what = Start {
                kind: Kind::Cameras,
                minutes: 0,
                inputs: wrong,
            };
            view! {
                <button data-testid="rigtest-cameras" title=names
                    disabled=move || c.busy.get()
                    on:click=move |_| start(c, &back_question(&venue.get_value(), &what.inputs), what.clone())>
                    "Put the cameras back…"</button>
            }
        })
    };
    let note = move || {
        c.note.get().map(|(ok, words)| {
            view! {
                <span class={if ok { "status ok" } else { "status err" }} data-testid="rigtest-note"
                    data-ok=ok.to_string()>{words}</span>
            }
        })
    };
    view! {
        <section class="panel" data-testid="rigtest-start-panel">
            <div class="panel-head">
                <h2>"Start"</h2>
                <span class="strong" data-testid="rigtest-venue">{venue.get_value()}</span>
            </div>
            <div class="rt-start">
                <div class="seg-group">{minutes}</div>
                <button class="primary" data-testid="rigtest-start" title=START_HOVER
                    disabled=move || c.busy.get()
                    on:click=move |_| {
                        let minutes = c.minutes.get_untracked();
                        start(c, &question(&venue.get_value(), minutes), Start { kind: Kind::Test, minutes, inputs: vec![] });
                    }>"Start…"</button>
                <button data-testid="rigtest-check" title=CHECK_HOVER
                    disabled=move || c.busy.get()
                    on:click=move |_| send(c, Start { kind: Kind::Check, minutes: 0, inputs: vec![] })>"Check"</button>
                {cameras}
                {note}
            </div>
        </section>
    }
}

#[component]
fn LeasePanel() -> impl IntoView {
    let c = expect_context::<RtCtl>();
    let lease = Memo::new(move |_| c.data.with(lease_of));
    let next = Memo::new(move |_| c.data.with(next_of));
    let body = move || match lease.get() {
        Lease::Free => view! { <p class="rt-free">"free"</p> }.into_any(),
        Lease::Held(all) => all.into_iter().map(holder_view).collect_view().into_any(),
        Lease::Unread(why) => {
            let words = why.map_or_else(|| "not read".to_owned(), |w| format!("not read: {w}"));
            view! { <p class="status">{words}</p> }.into_any()
        }
    };
    view! {
        <section class="panel" data-testid="rigtest-lease" data-state=move || lease.with(Lease::state)>
            <div class="panel-head"><h2 title=LEASE_HOVER>"Lease"</h2></div>
            {body}
            {move || next.get().into_iter().map(next_view).collect_view()}
        </section>
    }
}

fn next_view(p: Planned) -> impl IntoView {
    view! {
        <div class="rt-running" data-testid="rigtest-lease-next" title=NEXT_HOVER>
            <span class="chip">"next"</span>
            <span class="strong">{project(&p.repo).to_owned()}</span>
            <span>{said(&p.reason, &None).to_owned()}</span>
            <span>{format!("{} – {}", when(p.from), when(p.until))}</span>
            <span class="muted mono">{p.resources.join(" · ")}</span>
        </div>
    }
}

fn holder_view(h: Holder) -> impl IntoView {
    let stands = stands(&h);
    let end = (stands != "silent").then(|| {
        let until = match h.declared_hold_s {
            Some(_) => format!("until {}", when(h.until)),
            None => "no end given".to_owned(),
        };
        view! {
            <span class=(stands == "overdue").then_some("status warn")
                data-testid="rigtest-lease-until">{until}</span>
        }
    });
    let sign = match stands {
        "silent" => Some("no sign of life"),
        "overdue" => Some("overdue"),
        _ => None,
    };
    let mut about: Vec<String> = [&h.repo, &h.job, &h.run_id]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    about.push(format!("since {}", when(h.since)));
    view! {
        <div class="rt-running" data-testid="rigtest-lease-holder" data-state=stands
            title=about.join(" · ")>
            <span class="strong">{who(&h).to_owned()}</span>
            <span>{why(&h).to_owned()}</span>
            {end}
            {sign.map(|s| view! { <span class="chip warn">{s}</span> })}
            <span class="muted mono">{h.resources.join(" · ")}</span>
        </div>
    }
}

#[component]
fn RunningPanel() -> impl IntoView {
    let c = expect_context::<RtCtl>();
    let running = Memo::new(move |_| {
        c.data.with(|d| {
            d.as_ref()
                .and_then(|r| r.as_ref().ok())
                .map(|t| t.running.clone())
                .unwrap_or_default()
        })
    });
    move || {
        let all = running.get();
        (!all.is_empty()).then(|| {
            view! {
                <section class="panel" data-testid="rigtest-running-panel">
                    <div class="panel-head">
                        <h2>"Running"</h2>
                        <span class="live" title=RUNNING_HOVER>"live"</span>
                    </div>
                    {all.into_iter().map(|r| view! {
                        <div class="rt-running" data-testid="rigtest-running" data-id=r.id.clone()>
                            <span class="strong">{r.venue.clone()}</span>
                            <span>{format!("started {}", when(r.started))}</span>
                            <span>{length(r.kind, r.other_kind.as_deref(), r.minutes)}</span>
                            <span class="muted mono">{r.id.clone()}</span>
                        </div>
                    }).collect_view()}
                </section>
            }
        })
    }
}

#[component]
fn ReportsPanel() -> impl IntoView {
    let c = expect_context::<RtCtl>();
    let runs = Memo::new(move |_| c.good.with(|g| g.as_ref().map(|t| t.runs.clone())));
    let none = move || runs.with(|r| r.as_ref().is_some_and(Vec::is_empty));
    view! {
        <section class="panel" data-testid="rigtest-reports">
            <div class="panel-head"><h2>"Reports"</h2></div>
            {move || none().then(|| view! { <p class="status" data-testid="rigtest-no-report">"No report yet"</p> })}
            <For each=move || runs.get().unwrap_or_default() key=|r| r.id.clone() let:r>
                {report_view(r)}
            </For>
        </section>
    }
}

fn report_view(r: Report) -> impl IntoView {
    let class = format!("rt-verdict {}", verdict_class(&r.verdict));
    let mut about = vec![r.venue.clone(), format!("started {}", when(r.started))];
    about.push(length(r.kind, r.other_kind.as_deref(), r.minutes));
    if let Some(t) = took(&r) {
        about.push(format!("took {t}"));
    }
    let steps = in_order(&r.steps)
        .into_iter()
        .map(|s| step_view(s.clone()))
        .collect_view();
    view! {
        <article class="rt-report" data-testid="rigtest-report" data-id=r.id.clone()
            data-verdict=r.verdict.clone()>
            <div class="rt-head">
                <span class=class data-testid="rigtest-verdict">{verdict_word(&r.verdict)}</span>
                <span class="rt-sum" data-testid="rigtest-summary">{summary(&r)}</span>
                <span class="muted small">{about.join(" · ")}</span>
            </div>
            <ol class="rt-steps">{steps}</ol>
        </article>
    }
}

fn step_view(s: Step) -> impl IntoView {
    let lines = s
        .lines
        .into_iter()
        .map(|l| view! { <li data-testid="rigtest-line">{l}</li> })
        .collect_view();
    view! {
        <li class={if s.ok { "rt-step ok" } else { "rt-step bad" }} data-testid="rigtest-step"
            data-step=s.step.clone() data-ok=s.ok.to_string()>
            <div class="rt-step-head">
                <span class="strong">{s.step.clone()}</span>
                <span class={if s.ok { "chip ok" } else { "chip bad" }}>{if s.ok { "ok" } else { "FAIL" }}</span>
            </div>
            <ul class="rt-lines">{lines}</ul>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str, ok: bool) -> Step {
        Step {
            step: name.into(),
            ok,
            lines: vec![format!("{name} line")],
        }
    }

    fn report(verdict: &str, steps: Vec<Step>) -> Report {
        Report {
            id: "pp-1".into(),
            venue: "pp".into(),
            kind: Kind::Test,
            minutes: 10,
            started: Some(1_797_613_200),
            ended: Some(1_797_613_830),
            verdict: verdict.into(),
            steps,
            wrong_inputs: None,
            other_kind: None,
        }
    }

    #[test]
    fn a_verdict_is_big_in_its_colour_and_says_where_the_problems_are() {
        assert_eq!(verdict_class("pass"), "ok");
        assert_eq!(verdict_class("fail"), "bad");
        assert_eq!(verdict_class("error"), "warn");
        assert_eq!(verdict_class("later"), "warn", "a word of a newer runner");
        assert_eq!(verdict_word("fail"), "FAIL");
        assert_eq!(verdict_word(""), "NO VERDICT");
        let all = vec![step("lease", true), step("grade", true)];
        assert_eq!(summary(&report("pass", all)), "all OK under load");
        let mut check = report("pass", vec![step("cameras", true)]);
        check.kind = Kind::Check;
        assert_eq!(summary(&check), "all OK", "a check puts no load on");
        assert_eq!(length(Kind::Check, None, 0), "check");
        assert_eq!(length(Kind::Test, None, 10), "10 min");
        let one = vec![step("lease", true), step("readiness", false)];
        assert_eq!(summary(&report("fail", one)), "problem in readiness");
        let two = vec![
            step("readiness", false),
            step("load", true),
            step("grade", false),
        ];
        assert_eq!(
            summary(&report("fail", two)),
            "problems in readiness, grade"
        );
        assert_eq!(summary(&report("error", vec![])), "no step failed");
        assert_eq!(
            took(&report("pass", vec![])).as_deref(),
            Some("10 min 30 s")
        );
        let mut open = report("error", vec![]);
        open.ended = None;
        assert_eq!(took(&open), None);
    }

    #[test]
    fn the_inputs_to_put_back_are_the_newest_checks_or_what_a_put_back_left() {
        let input = |name: &str| WrongInput {
            input: name.to_owned(),
            from: "cam7, port 7007, cam7's sender".to_owned(),
            to: "cam4, port 7004, cam4's sender".to_owned(),
            ..WrongInput::default()
        };
        let run = |kind, wrong: Option<&[&str]>| {
            let mut r = report("fail", vec![]);
            r.kind = kind;
            r.wrong_inputs = wrong.map(|w| w.iter().map(|s| input(s)).collect());
            r
        };
        let ended = report("fail", vec![]).ended.unwrap();
        let to_put_back = |runs: &[Report]| -> Vec<String> {
            super::to_put_back(runs, ended + 600)
                .into_iter()
                .map(|w| w.input)
                .collect()
        };
        let bad = || run(Kind::Check, Some(&["JXS cam4 src"]));
        // Newest first.
        assert_eq!(to_put_back(&[bad()]), ["JXS cam4 src"]);
        assert_eq!(
            to_put_back(&[run(Kind::Test, None), bad()]),
            ["JXS cam4 src"]
        );
        assert!(to_put_back(&[run(Kind::Check, Some(&[])), bad()]).is_empty());
        assert!(
            to_put_back(&[run(Kind::Check, None), bad()]).is_empty(),
            "the newest check did not read it"
        );
        // A put-back says what it left; one refused says nothing.
        assert!(to_put_back(&[run(Kind::Cameras, Some(&[])), bad()]).is_empty());
        assert_eq!(
            to_put_back(&[run(Kind::Cameras, None), bad()]),
            ["JXS cam4 src"]
        );
        assert!(to_put_back(&[]).is_empty());
        let mut ok = run(Kind::Cameras, Some(&[]));
        ok.verdict = "pass".into();
        assert_eq!(summary(&ok), "all OK", "no load on");
        assert_eq!(length(Kind::Cameras, None, 0), "cameras back");
        // Ten minutes after it ended a check offers nothing; nor one whose
        // end did not read.
        assert!(super::to_put_back(&[bad()], ended + 601).is_empty());
        let mut open = bad();
        open.ended = None;
        assert!(super::to_put_back(&[open], ended).is_empty());
        assert_eq!(
            back_question("pp", &[input("JXS cam4 src"), input("JXS cam6 src")]),
            "Put the cameras back at pp?\n\
             JXS cam4 src: cam7, port 7007, cam7's sender \u{2192} cam4, port 7004, cam4's sender\n\
             JXS cam6 src: cam7, port 7007, cam7's sender \u{2192} cam4, port 7004, cam4's sender"
        );
    }

    #[test]
    fn a_run_of_a_kind_not_known_here_is_its_own_word_never_a_passed_test() {
        let mut soak = report("pass", vec![step("grade", true)]);
        soak.kind = Kind::Other;
        soak.other_kind = Some("soak".into());
        // A release test passes with stage TVs that are off, which its
        // readiness only says (28.12.2026): never "all OK".
        assert_eq!(summary(&soak), "every step passed");
        assert_eq!(length(soak.kind, soak.other_kind.as_deref(), 10), "soak");
    }

    #[test]
    fn a_failed_steps_lines_come_first_each_group_in_the_tests_order() {
        let steps = vec![
            step("lease", true),
            step("readiness", false),
            step("load", true),
            step("grade", false),
            step("clean-up", true),
        ];
        let names: Vec<&str> = in_order(&steps).iter().map(|s| s.step.as_str()).collect();
        assert_eq!(names, ["readiness", "grade", "lease", "load", "clean-up"]);
    }

    #[test]
    fn the_confirm_is_short_and_a_starts_answer_is_its_note() {
        let q = question("pp", 10);
        assert_eq!(q, "Start the rig test at pp for 10 min?");
        // The longest venue the server's config takes (16), the longest
        // test (120 min).
        assert!(question(&"v".repeat(16), 120).chars().count() < 60);
        assert_eq!(
            note_of(&Ok(Reply {
                ok: true,
                id: Some("pp-1".into()),
                message: "started pp-1".into(),
            })),
            (true, "started pp-1".to_owned())
        );
        assert_eq!(
            note_of(&Ok(Reply {
                message: "refused by the rig server: HTTP 409: a pp rig test runs already".into(),
                ..Reply::default()
            })),
            (
                false,
                "refused by the rig server: HTTP 409: a pp rig test runs already".to_owned()
            )
        );
        assert_eq!(
            note_of(&Err("server answered 502".into())),
            (false, "not sent: server answered 502".to_owned())
        );
        assert!(MINUTES.contains(&DEFAULT_MINUTES));
    }

    #[test]
    fn the_lease_is_the_newest_answers_and_one_not_read_is_never_free() {
        let said = |lease, why: Option<&str>| {
            Some(Ok(Tests {
                venue: Some("pp".into()),
                lease,
                lease_error: why.map(str::to_owned),
                ..Tests::default()
            }))
        };
        let holder = |repo: Option<&str>, overdue| Holder {
            repo: repo.map(str::to_owned),
            declared_hold_s: Some(600),
            overdue,
            ..Holder::default()
        };
        let state = |d: &Option<Result<Tests, String>>| lease_of(d).state();
        assert_eq!(state(&said(Some(vec![]), None)), "free");
        let one = holder(Some("o/restream"), false);
        assert_eq!(state(&said(Some(vec![one.clone()]), None)), "held");
        let late = vec![one, holder(None, true)];
        assert_eq!(lease_of(&said(Some(late.clone()), None)), Lease::Held(late));
        assert_eq!(
            state(&said(Some(vec![holder(None, true)]), None)),
            "overdue"
        );
        // An older rig server, one that could not read it, and no answer.
        let why = "the rig server does not say it";
        assert_eq!(
            lease_of(&said(None, Some(why))),
            Lease::Unread(Some(why.into()))
        );
        for unread in [
            None,
            Some(Err("server answered 502".into())),
            said(None, None),
        ] {
            assert_eq!(lease_of(&unread), Lease::Unread(None));
            assert_eq!(state(&unread), "unread");
        }
    }

    #[test]
    fn a_holder_that_no_longer_beats_is_silent_whatever_end_it_gave() {
        let holder = |declared_hold_s, overdue, stale| Holder {
            declared_hold_s,
            overdue,
            stale,
            ..Holder::default()
        };
        for (h, how) in [
            (holder(Some(600), false, false), "held"),
            (holder(Some(600), true, false), "overdue"),
            (holder(Some(600), false, true), "silent"),
            (holder(Some(600), true, true), "silent"),
            // It gave no end: past its moving time, its beats stopped.
            (holder(None, false, false), "held"),
            (holder(None, true, false), "silent"),
        ] {
            assert_eq!(stands(&h), how, "{h:?}");
            assert_eq!(Lease::Held(vec![h]).state(), how);
        }
        let both = [holder(None, false, true), holder(Some(1), true, false)];
        assert_eq!(Lease::Held(both.to_vec()).state(), "overdue");
    }

    #[test]
    fn a_holder_is_its_project_and_its_reason_and_says_what_it_left_out() {
        let mut h = Holder {
            repo: Some("o/restream".into()),
            job: Some("e2e".into()),
            reason: Some("a soak".into()),
            ..Holder::default()
        };
        assert_eq!((who(&h), why(&h)), ("restream", "a soak"));
        h.reason = None;
        assert_eq!(why(&h), "e2e");
        let none = Holder::default();
        assert_eq!(
            (who(&none), why(&none)),
            ("holder not known", "no reason said")
        );
    }

    #[test]
    fn a_failed_read_keeps_the_venue_and_the_good_reports_and_says_why() {
        let ok = Ok(Tests {
            venue: Some("pp".into()),
            ..Tests::default()
        });
        assert!(good_of(&ok).is_some());
        let unread = Ok(Tests {
            venue: Some("pp".into()),
            error: Some("the rig server did not answer: timed out".into()),
            ..Tests::default()
        });
        assert!(good_of(&unread).is_none());
        let down: Result<Tests, String> = Err("server answered 502".into());
        assert!(good_of(&down).is_none());
        // The box's own read failing keeps the venue known (the panels
        // stay); the rig server not answering still names it.
        assert_eq!(venue_of(&down), None);
        assert_eq!(venue_of(&unread), Some(Some("pp".into())));
        assert_eq!(venue_of(&Ok(Tests::default())), Some(None));
        // The line above the panels.
        assert_eq!(line_of(&None).map(|l| l.1), Some("rigtest-reading"));
        assert_eq!(line_of(&Some(ok)), None);
        assert_eq!(
            line_of(&Some(down)),
            Some((
                "status error",
                "rigtest-error",
                "Not read: server answered 502".to_owned()
            ))
        );
        assert_eq!(
            line_of(&Some(unread)),
            Some((
                "status error",
                "rigtest-error",
                "the rig server did not answer: timed out".to_owned()
            ))
        );
        let none = Ok(Tests {
            error: Some("no rig test on this box".into()),
            ..Tests::default()
        });
        assert_eq!(
            line_of(&Some(none)),
            Some((
                "status",
                "rigtest-none",
                "no rig test on this box".to_owned()
            ))
        );
    }
}
