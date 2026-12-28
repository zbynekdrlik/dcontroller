//! The Events page (#386, owner 26.12.2026: "ty mas udrizavat info pre
//! projekty kedy su eventy"): what runs or comes next, the days of the next
//! weeks with their events, and the weekly plan. A day is changed, taken
//! off, or given back to its weekday; each change is confirmed, logged by
//! the server in Changes, and told to every project of the rig by the
//! rig's event watch. What a day has is worked out in
//! `dcontroller_api::events`, on the server.
//!
//! The state is [`EvCtl`] (a context), read every [`POLL`] while the page
//! shows; the page is mounted outside the device poll, and the editor keeps
//! its own draft, so a read never takes away what is being typed.

use dcontroller_api::{
    Event, EventDay, EventSet, EventSlot, EventTimes, Events, date_of, event_words, slot_events,
    weekday_words,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::pages;

/// How often the plan is read while the page shows.
pub const POLL: std::time::Duration = std::time::Duration::from_secs(30);

const STOP_HOVER: &str = "From the start of an event to its end no project develops on the rig or installs a new version.";
const DAYS_HOVER: &str = "The next eight weeks, and every later day with a change of its own.";
const WEEKLY_HOVER: &str = "What is on every such weekday unless the day has a change of its own.";
const BACK_HOVER: &str = "Takes this day's own change away: the weekly plan holds again.";

/// What is being edited: a slot of the plan and its events as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Draft {
    slot: String,
    events: Vec<EventTimes>,
    /// Which opening of the editor it is: one opened again shows its own
    /// times, never those typed before.
    opened: u32,
}

#[derive(Clone, Copy)]
pub struct EvCtl {
    data: RwSignal<Option<Result<Events, String>>>,
    draft: RwSignal<Option<Draft>>,
    /// The last change's answer: stored or not, in words.
    note: RwSignal<Option<(bool, String)>>,
    busy: RwSignal<bool>,
    turns: StoredValue<pages::Turns>,
    opened: StoredValue<u32>,
}

impl EvCtl {
    /// Something is being edited or stored: the page is not loaded again.
    pub fn editing(&self) -> bool {
        self.busy.get_untracked() || self.draft.with_untracked(Option::is_some)
    }

    /// Opens the editor on `slot` with its events, one blank when it has none.
    fn open(&self, slot: String, mut events: Vec<EventTimes>) {
        if events.is_empty() {
            events.push(blank());
        }
        self.opened.update_value(|n| *n += 1);
        self.note.set(None);
        self.draft.set(Some(Draft {
            slot,
            events,
            opened: self.opened.get_value(),
        }));
    }
}

/// `2026-12-27` as `Sun 27.12.2026`; a weekday's word as `Every Sunday`.
fn slot_words(slot: &str) -> String {
    match date_of(slot) {
        Some(d) => {
            let day = d.weekday().to_string();
            let short: String = day.chars().take(3).collect();
            format!("{short} {}.{}.{}", d.day(), u8::from(d.month()), d.year())
        }
        None => {
            let mut c = slot.chars();
            let first = c.next().map(|x| x.to_uppercase().to_string());
            format!("Every {}{}", first.unwrap_or_default(), c.as_str())
        }
    }
}

/// `in 2 d 3 h`, `in 45 min`.
fn wait_words(s: i64) -> String {
    let min = (s.max(0) + 59) / 60;
    let (d, h, m) = (min / 1440, min / 60 % 24, min % 60);
    match (d, h) {
        (0, 0) => format!("in {m} min"),
        (0, _) => format!("in {h} h {m} min"),
        _ => format!("in {d} d {h} h"),
    }
}

/// What the head says: the event that runs, a production that runs past
/// its event, or the next event; whether the work is stopped.
fn head_words(e: &Events) -> (String, String) {
    let says = |e: &Event| format!("{} {}", slot_words(&e.day), e.times.words());
    match (&e.running, e.stop, &e.next) {
        (Some(r), ..) => (format!("Runs until {}", r.times.to), says(r)),
        (None, true, _) => ("Production runs".to_owned(), String::new()),
        (None, false, Some(n)) => (says(n), wait_words(n.start - e.now)),
        (None, false, None) => ("No event planned".to_owned(), String::new()),
    }
}

/// The confirm's question for a request.
fn question(req: &EventSet) -> String {
    let slot = slot_words(&req.slot);
    match (&req.events, date_of(&req.slot).is_some()) {
        (Some(e), _) => format!("{slot}: {}?", event_words(e)),
        (None, true) => format!("{slot}: as every week?"),
        (None, false) => format!("{slot}: no event?"),
    }
}

/// The editor's first line for a slot that has none.
fn blank() -> EventTimes {
    EventTimes {
        from: "08:00".into(),
        to: "13:00".into(),
        name: String::new(),
    }
}

/// The page's state, read every [`POLL`] while `shown`.
pub fn provide(shown: impl Fn() -> bool + 'static) -> EvCtl {
    let c = EvCtl {
        data: RwSignal::new(None),
        draft: RwSignal::new(None),
        note: RwSignal::new(None),
        busy: RwSignal::new(false),
        turns: StoredValue::new(pages::Turns::default()),
        opened: StoredValue::new(0),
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

/// Reads the plan now; an answer older than the one shown is dropped.
pub fn load(c: EvCtl) {
    let Some(n) = c.turns.try_update_value(pages::Turns::start) else {
        return;
    };
    spawn_local(async move {
        let r = pages::get_json::<Events>("/api/events").await;
        if let Err(e) = &r {
            leptos::logging::log!("events: {e}");
        }
        if c.turns.try_update_value(|x| x.take(n)).unwrap_or(false) {
            c.data.set(Some(r));
        }
    });
}

/// Asks, then sets a slot; the answer is the plan as it stands after.
fn set(c: EvCtl, req: EventSet) {
    if !window()
        .confirm_with_message(&question(&req))
        .unwrap_or(false)
    {
        return;
    }
    c.busy.set(true);
    c.note.set(None);
    spawn_local(async move {
        let r = crate::scenes::post_json::<EventSet, Events>("/api/events", &req).await;
        c.busy.set(false);
        match r {
            Ok(plan) => {
                let said = question(&req);
                c.note
                    .set(Some((true, said.trim_end_matches('?').to_owned())));
                // Another day that is being edited stays open.
                if (c.draft).with_untracked(|d| d.as_ref().is_some_and(|d| d.slot == req.slot)) {
                    c.draft.set(None);
                }
                // Newer than any read still under way, which may be of the
                // plan before it.
                let newest = |x: &mut pages::Turns| {
                    let n = x.start();
                    x.take(n)
                };
                if c.turns.try_update_value(newest).is_some() {
                    c.data.set(Some(Ok(plan)));
                }
            }
            Err(e) => c.note.set(Some((false, format!("not stored: {e}")))),
        }
    });
}

/// The Events page.
#[component]
pub fn EventsPage() -> impl IntoView {
    let c = expect_context::<EvCtl>();
    // Each part its own memo: the time runs in every answer, and a button
    // built again under the pointer takes no click.
    let part = move |d: &Option<Result<Events, String>>| d.as_ref().and_then(|r| r.clone().ok());
    let now = Memo::new(move |_| c.data.with(part));
    let days = Memo::new(move |_| now.with(|e| e.as_ref().map(|e| e.upcoming.clone())));
    let weekly = Memo::new(move |_| now.with(|e| e.as_ref().map(|e| e.plan.clone())));
    let line = move || {
        c.data.with(|d| match d {
            None => Some(("status", "Reading…".to_owned())),
            Some(Err(e)) => Some(("status error", format!("Not read: {e}"))),
            Some(Ok(_)) => None,
        })
    };
    let note = move || {
        c.note.get().map(|(ok, words)| {
            view! {
                <span class={if ok { "status ok" } else { "status err" }} data-testid="events-note"
                    data-ok=ok.to_string()>{words}</span>
            }
        })
    };
    view! {
        <div class="events" data-testid="events-page">
            {move || line().map(|(class, words)| view! { <p class=class data-testid="events-line">{words}</p> })}
            {move || now.get().map(|e| head(&e))}
            <crate::locks::LocksPanel/>
            <section class="panel" data-testid="events-days">
                <div class="panel-head">
                    <h2 title=DAYS_HOVER>"Days"</h2>
                    <AddDay/>
                    {note}
                </div>
                <Editor on_dates=true/>
                {move || days.get().map(|all| all.into_iter().map(|d| day_view(c, d)).collect_view())}
            </section>
            <section class="panel" data-testid="events-weekly">
                <div class="panel-head">
                    <h2 title=WEEKLY_HOVER>"Every week"</h2>
                    <AddWeekday/>
                </div>
                <Editor on_dates=false/>
                {move || weekly.get().map(|p| weekly_view(c, &p))}
            </section>
        </div>
    }
}

fn head(e: &Events) -> impl IntoView + use<> {
    let (big, small) = head_words(e);
    view! {
        <section class="panel" data-testid="events-head" data-stop=e.stop.to_string()>
            <div class="ev-head">
                <span class="ev-next" data-testid="events-next">{big}</span>
                <span class="muted">{small}</span>
                {e.stop.then(|| view! { <span class="chip warn" title=STOP_HOVER data-testid="events-stop">"development stopped"</span> })}
            </div>
        </section>
    }
}

/// The controls of a slot that has events, or an entry, now.
fn day_view(c: EvCtl, d: EventDay) -> impl IntoView {
    let times: Vec<EventTimes> = d.events.iter().map(|e| e.times.clone()).collect();
    let (own, none) = (d.own, times.is_empty());
    let chip = match (own, none) {
        (true, true) => Some(("chip none", "taken off")),
        (true, false) => Some(("chip info", "changed")),
        _ => None,
    };
    let slot = StoredValue::new(d.day.clone());
    let edit = {
        let times = times.clone();
        move |_| c.open(slot.get_value(), times.clone())
    };
    let ask = move |events| {
        set(
            c,
            EventSet {
                slot: slot.get_value(),
                events,
            },
        );
    };
    view! {
        <div class="ev-row" data-testid="events-day" data-day=d.day.clone() data-own=own.to_string()>
            <span class="strong ev-slot">{slot_words(&d.day)}</span>
            <span class={if none { "ev-times muted" } else { "ev-times" }} data-testid="events-times">{event_words(&times)}</span>
            {chip.map(|(class, words)| view! { <span class=class>{words}</span> })}
            <span class="ev-acts">
                <button class="act" data-testid="events-change" on:click=edit>"Change…"</button>
                {(!none).then(|| view! {
                    <button class="act" data-testid="events-off" disabled=move || c.busy.get()
                        on:click=move |_| ask(Some(vec![]))>"No event…"</button>
                })}
                {own.then(|| view! {
                    <button class="act" data-testid="events-back" title=BACK_HOVER disabled=move || c.busy.get()
                        on:click=move |_| ask(None)>"As every week…"</button>
                })}
            </span>
        </div>
    }
}

fn weekly_view(c: EvCtl, plan: &[EventSlot]) -> impl IntoView + use<> {
    let rows: Vec<(String, Vec<EventTimes>)> = weekday_words()
        .into_iter()
        .filter_map(|w| Some((w.to_owned(), slot_events(plan, w)?.to_vec())))
        .collect();
    let empty = rows.is_empty();
    let rows = rows
        .into_iter()
        .map(|(slot, times)| {
            let (words, name) = (event_words(&times), slot_words(&slot));
            let draft = (slot.clone(), times);
            let off = EventSet {
                slot: slot.clone(),
                events: None,
            };
            view! {
                <div class="ev-row" data-testid="events-week" data-day=slot>
                    <span class="strong ev-slot">{name}</span>
                    <span class="ev-times" data-testid="events-times">{words}</span>
                    <span class="ev-acts">
                        <button class="act" data-testid="events-change"
                            on:click=move |_| c.open(draft.0.clone(), draft.1.clone())>"Change…"</button>
                        <button class="act" data-testid="events-off" disabled=move || c.busy.get()
                            on:click=move |_| set(c, off.clone())>"No event…"</button>
                    </span>
                </div>
            }
        })
        .collect_view();
    view! {
        {rows}
        {empty.then(|| view! { <p class="status" data-testid="events-none">"No event every week"</p> })}
    }
}

/// Another date: picked, then its editor opens.
#[component]
fn AddDay() -> impl IntoView {
    let c = expect_context::<EvCtl>();
    let pick = move |ev| {
        let day = event_target_value(&ev);
        // A year being typed goes through 0002, 0020 and 0202.
        if date_of(&day).is_none_or(|d| d.year() < 2000) {
            return;
        }
        // Empty again, so that the same day can be picked once more.
        event_target::<web_sys::HtmlInputElement>(&ev).set_value("");
        // A day that has events opens with them.
        let events = c.data.with_untracked(|d| {
            let plan = d.as_ref().and_then(|r| r.as_ref().ok())?;
            let day = plan.upcoming.iter().find(|d| d.day == day)?;
            Some(day.events.iter().map(|e| e.times.clone()).collect())
        });
        c.open(day, events.unwrap_or_default());
    };
    view! {
        <label class="ev-add">"Another day"
            <input type="date" data-testid="events-date" on:change=pick/>
        </label>
    }
}

#[component]
fn AddWeekday() -> impl IntoView {
    let c = expect_context::<EvCtl>();
    view! {
        <span class="seg-group">
            {weekday_words().into_iter().map(|w| view! {
                <button class="seg" data-testid="events-weekday" data-value=w
                    disabled=move || c.data.with(|d| matches!(d, Some(Ok(e)) if slot_events(&e.plan, w).is_some()))
                    on:click=move |_| c.open(w.to_owned(), Vec::new())>{w[..3].to_owned()}</button>
            }).collect_view()}
        </span>
    }
}

/// The slot being changed: its events' times and names. It is built again
/// only when the editor is opened or its number of events changes, never by
/// typing.
#[component]
fn Editor(on_dates: bool) -> impl IntoView {
    let c = expect_context::<EvCtl>();
    let shape = Memo::new(move |_| {
        c.draft.with(|d| {
            let d = d.as_ref()?;
            (date_of(&d.slot).is_some() == on_dates)
                .then(|| (d.slot.clone(), d.events.len(), d.opened))
        })
    });
    let put = move |i: usize, f: &dyn Fn(&mut EventTimes)| {
        c.draft.update(|d| {
            if let Some(e) = d.as_mut().and_then(|d| d.events.get_mut(i)) {
                f(e);
            }
        });
    };
    let now = move |i: usize, f: fn(&EventTimes) -> String| {
        c.draft.with_untracked(|d| {
            let e = d.as_ref().and_then(|d| d.events.get(i));
            e.map(f).unwrap_or_default()
        })
    };
    move || {
        shape.get().map(|(slot, n, _)| {
            let lines = (0..n)
                .map(|i| {
                    view! {
                        <div class="ev-edit-line" data-testid="events-edit-line">
                            <input type="time" aria-label="From" data-testid="events-from" prop:value=now(i, |e| e.from.clone())
                                on:input=move |ev| { let v = event_target_value(&ev); put(i, &|e| e.from.clone_from(&v)); }/>
                            <span class="muted">"–"</span>
                            <input type="time" aria-label="To" data-testid="events-to" prop:value=now(i, |e| e.to.clone())
                                on:input=move |ev| { let v = event_target_value(&ev); put(i, &|e| e.to.clone_from(&v)); }/>
                            <input type="text" aria-label="Name" placeholder="name" maxlength="60" data-testid="events-name"
                                prop:value=now(i, |e| e.name.clone())
                                on:input=move |ev| { let v = event_target_value(&ev); put(i, &|e| v.trim().clone_into(&mut e.name)); }/>
                            {(n > 1).then(|| view! {
                                <button class="act" data-testid="events-less"
                                    on:click=move |_| c.draft.update(|d| if let Some(d) = d { d.events.remove(i); })>"Remove"</button>
                            })}
                        </div>
                    }
                })
                .collect_view();
            let save = move |_| {
                if let Some(d) = c.draft.get_untracked() {
                    set(c, EventSet { slot: d.slot, events: Some(d.events) });
                }
            };
            view! {
                <div class="ev-edit" data-testid="events-edit" data-day=slot.clone()>
                    <span class="strong">{slot_words(&slot)}</span>
                    {lines}
                    <span class="ev-acts">
                        <button class="act" data-testid="events-more"
                            on:click=move |_| c.draft.update(|d| if let Some(d) = d { d.events.push(blank()); })>"Another event"</button>
                        <button class="primary" data-testid="events-save" disabled=move || c.busy.get() on:click=save>"Save…"</button>
                        <button class="act" data-testid="events-cancel" on:click=move |_| c.draft.set(None)>"Cancel"</button>
                    </span>
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::events_at;

    fn eight() -> EventTimes {
        EventTimes {
            name: "Sunday service".into(),
            ..blank()
        }
    }

    #[test]
    fn a_slot_a_wait_and_a_question_in_words() {
        assert_eq!(slot_words("2026-12-27"), "Sun 27.12.2026");
        assert_eq!(slot_words("sunday"), "Every Sunday");
        assert_eq!(wait_words(1), "in 1 min");
        assert_eq!(wait_words(9 * 3600 + 33 * 60), "in 9 h 33 min");
        assert_eq!(wait_words(3 * 86_400 + 3600), "in 3 d 1 h");
        let ask = |slot: &str, events: Option<Vec<EventTimes>>| {
            question(&EventSet {
                slot: slot.into(),
                events,
            })
        };
        assert_eq!(
            ask("2026-12-27", Some(vec![eight()])),
            "Sun 27.12.2026: 08:00\u{2013}13:00 Sunday service?"
        );
        assert_eq!(ask("2026-12-27", Some(vec![])), "Sun 27.12.2026: no event?");
        assert_eq!(ask("2026-12-27", None), "Sun 27.12.2026: as every week?");
        assert_eq!(ask("sunday", None), "Every Sunday: no event?");
    }

    #[test]
    fn the_head_says_what_runs_or_what_comes_next() {
        let plan = || {
            vec![EventSlot {
                slot: "sunday".into(),
                events: vec![eight()],
            }]
        };
        // 26.12.2026 22:27 CET, then in the event, then past it.
        let at = |plan, now, production| head_words(&events_at(plan, now, production));
        let next = "Sun 27.12.2026 08:00\u{2013}13:00 Sunday service";
        assert_eq!(
            at(plan(), 1_798_320_420, false),
            (next.to_owned(), "in 9 h 33 min".to_owned())
        );
        assert_eq!(
            at(plan(), 1_798_354_800, false),
            ("Runs until 13:00".to_owned(), next.to_owned())
        );
        assert_eq!(at(plan(), 1_798_372_800, true).0, "Production runs");
        assert_eq!(at(vec![], 1_798_320_420, false).0, "No event planned");
    }
}
