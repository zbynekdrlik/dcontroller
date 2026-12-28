//! Who works in a set of the venue (#406): each lock of `GET /api/locks`
//! on the Events page, with who has it, since when, and the sound
//! engineer's press that takes it or gives it back. Who comes before whom
//! is worked out in `dcontroller_api::locks`, on the server.
//!
//! The state is [`LockCtl`] (a context), read every [`POLL`] while the page
//! shows. A venue with no lock shows nothing.

use dcontroller_api::{Lock, LockHold, LockPerson, LockState, Locks, clock};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::pages;

/// How often the locks are read while the page shows.
pub const POLL: std::time::Duration = std::time::Duration::from_secs(5);

/// Who presses on this page, and where that is.
const ENGINEER: &str = "sound engineer";
const HERE: &str = "dcontroller";

const LOCKS_HOVER: &str =
    "While a person has it no program works there. A program gives it back by itself.";

#[derive(Clone, Copy)]
pub struct LockCtl {
    data: RwSignal<Option<Result<Locks, String>>>,
    /// Why the last press was not stored.
    note: RwSignal<Option<String>>,
    busy: RwSignal<bool>,
    turns: StoredValue<pages::Turns>,
}

impl LockCtl {
    /// A press is being stored: the page is not loaded again.
    pub fn busy(&self) -> bool {
        self.busy.get_untracked()
    }
}

/// `12:21`, and its day when that is not today's.
fn at_words(unix: i64, now: i64) -> String {
    let (Some(t), Some(today)) = (clock::local(unix), clock::local(now)) else {
        return String::new();
    };
    let time = format!("{:02}:{:02}", t.hour(), t.minute());
    if t.date() == today.date() {
        time
    } else {
        format!("{}.{}. {time}", t.day(), u8::from(t.month()))
    }
}

/// `since 12:21, until 12:51`.
fn times_words(h: &LockHold, now: i64) -> String {
    let since = h.since.map(|t| format!("since {}", at_words(t, now)));
    let until = h.until.map(|t| format!("until {}", at_words(t, now)));
    [since, until]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

/// A lock's chip, who has it, and the rest in small.
fn words(l: &Lock, now: i64) -> (&'static str, String, String) {
    let class = match l.state {
        LockState::Free => "chip ok",
        LockState::Person | LockState::Event => "chip warn",
        LockState::Program => "chip info",
    };
    let Some(h) = &l.holder else {
        return (class, "free".to_owned(), String::new());
    };
    let mut small = vec![times_words(h, now)];
    // A person's reason is where it was pressed: that is in Changes.
    if l.state != LockState::Person {
        small.insert(0, h.reason.clone());
    }
    if let Some(p) = &l.leaving {
        small.push(format!("{} still there", p.who));
    }
    small.retain(|s| !s.is_empty());
    (class, h.who.clone(), small.join(" · "))
}

/// The confirm's question for a press.
fn question(l: &Lock, held: bool) -> String {
    match (held, &l.holder) {
        (true, Some(h)) if l.state == LockState::Program => {
            format!("{}: take it from {} ({})?", l.spec.name, h.who, h.reason)
        }
        (true, _) => format!("{}: the {ENGINEER} works here?", l.spec.name),
        (false, h) => format!(
            "{}: give it back ({})?",
            l.spec.name,
            h.as_ref().map_or("", |h| h.who.as_str())
        ),
    }
}

/// The page's state, read every [`POLL`] while `shown`.
pub fn provide(shown: impl Fn() -> bool + 'static) -> LockCtl {
    let c = LockCtl {
        data: RwSignal::new(None),
        note: RwSignal::new(None),
        busy: RwSignal::new(false),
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

/// Reads the locks now; an answer older than the one shown is dropped.
pub fn load(c: LockCtl) {
    let Some(n) = c.turns.try_update_value(pages::Turns::start) else {
        return;
    };
    spawn_local(async move {
        let r = pages::get_json::<Locks>("/api/locks").await;
        if let Err(e) = &r {
            leptos::logging::log!("locks: {e}");
        }
        if c.turns.try_update_value(|x| x.take(n)).unwrap_or(false) {
            c.data.set(Some(r));
        }
    });
}

/// Asks, then takes the lock for the sound engineer or gives it back.
fn press(c: LockCtl, l: &Lock, held: bool) {
    if !window()
        .confirm_with_message(&question(l, held))
        .unwrap_or(false)
    {
        return;
    }
    let who = match &l.holder {
        Some(h) if !held => h.who.clone(),
        _ => ENGINEER.to_owned(),
    };
    let req = LockPerson {
        lock: l.spec.id.clone(),
        held,
        who,
        by: HERE.to_owned(),
    };
    c.busy.set(true);
    c.note.set(None);
    spawn_local(async move {
        let r = crate::scenes::post_json::<LockPerson, Locks>("/api/locks/person", &req).await;
        c.busy.set(false);
        match r {
            Ok(locks) => {
                // Newer than any read still under way.
                let newest = |x: &mut pages::Turns| {
                    let n = x.start();
                    x.take(n)
                };
                if c.turns.try_update_value(newest).is_some() {
                    c.data.set(Some(Ok(locks)));
                }
            }
            Err(e) => c.note.set(Some(format!("not stored: {e}"))),
        }
    });
}

/// The locks' part of the Events page.
#[component]
pub fn LocksPanel() -> impl IntoView {
    let c = expect_context::<LockCtl>();
    // By lock, so a button is built again only when its own lock changed,
    // never by the time that runs in every answer.
    let locks = Memo::new(move |_| {
        c.data
            .with(|d| d.as_ref()?.as_ref().ok().map(|l| l.locks.clone()))
    });
    let now = move || {
        c.data
            .with_untracked(|d| d.as_ref()?.as_ref().ok().map(|l| l.now))
            .unwrap_or_default()
    };
    let unread = move || {
        c.data.with(|d| match d {
            Some(Err(e)) => Some(format!("Not read: {e}")),
            _ => None,
        })
    };
    // Its own memo: the panel is not built again by an answer that changed
    // nothing of it.
    let shown = Memo::new(move |_| {
        unread().is_some() || locks.with(|l| l.as_ref().is_some_and(|l| !l.is_empty()))
    });
    view! {
        <Show when=move || shown.get()>
            <section class="panel" data-testid="locks">
                <div class="panel-head">
                    <h2 title=LOCKS_HOVER>"Who works where"</h2>
                    {move || c.note.get().map(|w| view! { <span class="status err" data-testid="locks-note">{w}</span> })}
                </div>
                {move || unread().map(|w| view! { <p class="status error" data-testid="locks-unread">{w}</p> })}
                {move || locks.get().map(|all| all.into_iter().map(|l| row(c, l, now())).collect_view())}
            </section>
        </Show>
    }
}

fn row(c: LockCtl, l: Lock, now: i64) -> impl IntoView {
    let (class, who, small) = words(&l, now);
    let held = l.state == LockState::Person;
    let state = match l.state {
        LockState::Free => "free",
        LockState::Person => "person",
        LockState::Program => "program",
        LockState::Event => "event",
    };
    let id = l.spec.id.clone();
    let name = l.spec.name.clone();
    let machine = l.spec.machine.clone();
    view! {
        <div class="ev-row" data-testid="lock" data-lock=id data-state=state>
            <span class="strong ev-slot" title=machine>{name}</span>
            <span class=class data-testid="lock-who">{who}</span>
            <span class="muted ev-times" data-testid="lock-times">{small}</span>
            <span class="ev-acts">
                <button class="act" data-testid=if held { "lock-give" } else { "lock-take" }
                    disabled=move || c.busy.get() on:click=move |_| press(c, &l, !held)>
                    {if held { "Give back…" } else { "Sound engineer works here…" }}
                </button>
            </span>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::LockSpec;

    /// 28.12.2026 12:21 CET.
    const NOON: i64 = 1_798_456_860;

    fn hold(who: &str, reason: &str, since: i64, until: Option<i64>) -> LockHold {
        LockHold {
            who: who.into(),
            reason: reason.into(),
            since: Some(since),
            until,
        }
    }

    fn lock(state: LockState, holder: Option<LockHold>, leaving: Option<LockHold>) -> Lock {
        Lock {
            spec: LockSpec {
                id: "band-live".into(),
                name: "Band Ableton".into(),
                machine: Some("foh-snv".into()),
            },
            state,
            holder,
            leaving,
        }
    }

    fn dasio() -> LockHold {
        hold(
            "zbynekdrlik/dasio",
            "driver 1.0.23",
            NOON,
            Some(NOON + 1800),
        )
    }

    #[test]
    fn a_lock_says_who_has_it_and_until_when() {
        assert_eq!(at_words(NOON, NOON + 60), "12:21");
        assert_eq!(at_words(NOON, NOON + 86_400), "28.12. 12:21");
        let said = |l: &Lock| {
            let (_, who, small) = words(l, NOON);
            (who, small)
        };
        let two = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(said(&lock(LockState::Free, None, None)), two("free", ""));
        assert_eq!(
            said(&lock(LockState::Program, Some(dasio()), None)),
            two(
                "zbynekdrlik/dasio",
                "driver 1.0.23 · since 12:21, until 12:51"
            )
        );
        let me = hold(ENGINEER, "fohmixer tablet", NOON, None);
        assert_eq!(
            said(&lock(LockState::Person, Some(me), Some(dasio()))),
            two(ENGINEER, "since 12:21 · zbynekdrlik/dasio still there")
        );
        let late = LockHold {
            since: None,
            until: None,
            ..hold("event", "production runs", 0, None)
        };
        assert_eq!(
            said(&lock(LockState::Event, Some(late), None)),
            two("event", "production runs")
        );
    }

    #[test]
    fn the_confirm_names_whom_it_is_taken_from() {
        let free = lock(LockState::Free, None, None);
        assert_eq!(
            question(&free, true),
            "Band Ableton: the sound engineer works here?"
        );
        let held = lock(LockState::Program, Some(dasio()), None);
        assert_eq!(
            question(&held, true),
            "Band Ableton: take it from zbynekdrlik/dasio (driver 1.0.23)?"
        );
        let mine = lock(
            LockState::Person,
            Some(hold("owner", "x", NOON, None)),
            None,
        );
        assert_eq!(
            question(&mine, false),
            "Band Ableton: give it back (owner)?"
        );
    }
}
