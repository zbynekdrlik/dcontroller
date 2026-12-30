//! Whether the broadcast's sound fits its picture (#457), one tile in the
//! Map's head beside "On air": how many ms it is late or early, and while
//! that is sure the button that puts it right. The button asks first, then
//! `POST /api/lipsync/fix` sends the change that was shown; the server
//! refuses it once it is another one, and logs it in Changes.

use leptos::prelude::*;
use leptos::task::spawn_local;
use mcontrol_api::{LipFix, LipFixed, LipState, Lipsync, Readiness};

use crate::mappage::{self, MapCtl};

/// The last fix's answer and whether one runs: kept beside the tile, which
/// is drawn again with every read.
#[derive(Clone, Copy)]
pub struct LipCtl {
    pub note: RwSignal<Option<String>>,
    pub busy: RwSignal<bool>,
}

impl LipCtl {
    /// The note goes once the sound was measured anew, or nothing is
    /// broadcast any more: it is no word on the next one.
    pub fn new(m: MapCtl) -> Self {
        let note = RwSignal::new(None);
        let state = Memo::new(move |_| m.lipsync.with(|l| l.state));
        Effect::new(move |_| {
            if !matches!(state.get(), LipState::Off | LipState::Measuring) {
                note.set(None);
            }
        });
        LipCtl {
            note,
            busy: RwSignal::new(false),
        }
    }
}

/// The tile's words and its colour; `None`: nothing is broadcast.
pub fn words(l: &Lipsync) -> Option<(String, &'static str)> {
    let late = l.late_ms.unwrap_or(0);
    let by = if late < 0 {
        format!("sound {} ms early", -late)
    } else {
        format!("sound {late} ms late")
    };
    Some(match l.state {
        LipState::Quiet => return None,
        LipState::Measuring => ("being measured".to_owned(), "idle"),
        LipState::Unmeasured => ("not measured".to_owned(), "idle"),
        LipState::Fits => ("ok".to_owned(), "ok"),
        LipState::Maybe => (format!("{by}, being checked"), "warn"),
        LipState::Off => (by, "bad"),
    })
}

/// The confirm's question; `read`: the clock of the reading it comes from,
/// which may be long ago (only a speaking face can be measured).
pub fn question(f: &LipFix, read: &str) -> String {
    format!(
        "{} the broadcast's sound on {}: {} ms → {} ms? Measured at {read}.",
        if f.back { "Put back" } else { "Move" },
        f.program,
        f.before_ms,
        f.after_ms
    )
}

/// `r` without the entries that only repeat what the tile says better.
pub fn without_repeats(r: &Readiness, l: &Lipsync) -> Readiness {
    let mut r = r.clone();
    r.items.retain(|i| !l.says(i));
    r
}

async fn send(f: &LipFix) -> Result<LipFixed, String> {
    let res = gloo_net::http::Request::post("/api/lipsync/fix")
        .json(f)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("server answered {}", res.status()));
    }
    res.json().await.map_err(|e| e.to_string())
}

/// The tile, its button and what the last press said.
pub fn tile() -> Option<AnyView> {
    let m = expect_context::<MapCtl>();
    let c = expect_context::<LipCtl>();
    // Two failed reads in a row and nothing is known of now (as of the event
    // set, which is read in the same go).
    m.ready.with(|r| r.shown().map(|_| ()))?;
    let l = m.lipsync.get();
    let (words, class) = words(&l)?;
    let read = l.at;
    let button = l.fix.map(|f| {
        let click = {
            let f = f.clone();
            let clock = read.map_or_else(String::new, |t| crate::swpage::day_clock(t).1);
            move |_| {
                let ok = window().confirm_with_message(&question(&f, &clock));
                if !ok.unwrap_or(false) {
                    return;
                }
                let f = f.clone();
                c.busy.set(true);
                c.note.set(None);
                spawn_local(async move {
                    let said = match send(&f).await {
                        Ok(r) => r.message,
                        Err(e) => format!("its answer did not come: {e}"),
                    };
                    c.note.set(Some(said));
                    // The offer is the one after the press before the button
                    // can be pressed again.
                    mappage::fetch_links(m).await;
                    c.busy.set(false);
                });
            }
        };
        view! {
            <button class="act" data-testid="lipsync-fix" disabled=move || c.busy.get() on:click=click>
                {if f.back { "Put back…" } else { "Fix it…" }}
            </button>
        }
    });
    let note = move || {
        (c.note.get())
            .map(|n| view! { <span class="muted small" data-testid="lipsync-note">{n}</span> })
    };
    let why_not = (l.why_not)
        .map(|w| view! { <span class="muted small" data-testid="lipsync-why-not">{w}</span> });
    Some(
        view! {
            <span class=format!("tile {class}") data-testid="tile-lipsync">
                <span class="tile-title">"Lip sync"</span>
                <span class="tile-value">{words}</span>
            </span>
            {button}
            {why_not}
            {note}
        }
        .into_any(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcontrol_api::{ReadyItem, ReadyRead};

    fn at(state: LipState, late: i64) -> Lipsync {
        Lipsync {
            state,
            late_ms: Some(late),
            readings: 2,
            ..Lipsync::default()
        }
    }

    #[test]
    fn the_tile_says_how_late_or_early_and_nothing_without_a_broadcast() {
        let w = |l: &Lipsync| words(l).map(|(w, c)| format!("{c}: {w}"));
        assert_eq!(w(&Lipsync::default()), None);
        let measuring = Lipsync {
            state: LipState::Measuring,
            ..Lipsync::default()
        };
        assert_eq!(w(&measuring).unwrap(), "idle: being measured");
        let stopped = Lipsync {
            state: LipState::Unmeasured,
            ..Lipsync::default()
        };
        assert_eq!(w(&stopped).unwrap(), "idle: not measured");
        assert_eq!(w(&at(LipState::Fits, 0)).unwrap(), "ok: ok");
        assert_eq!(w(&at(LipState::Fits, 20)).unwrap(), "ok: ok");
        assert_eq!(
            w(&at(LipState::Maybe, 80)).unwrap(),
            "warn: sound 80 ms late, being checked"
        );
        assert_eq!(w(&at(LipState::Off, 80)).unwrap(), "bad: sound 80 ms late");
        assert_eq!(
            w(&at(LipState::Off, -40)).unwrap(),
            "bad: sound 40 ms early"
        );
    }

    #[test]
    fn the_confirm_names_the_program_and_both_values() {
        let mut f = LipFix {
            service: "10.0.0.24:8899".into(),
            program: "obs · stream-pp".into(),
            before_ms: 364,
            after_ms: 284,
            back: false,
        };
        assert_eq!(
            question(&f, "18:32"),
            "Move the broadcast's sound on obs · stream-pp: 364 ms → 284 ms? Measured at 18:32."
        );
        f.back = true;
        assert!(question(&f, "").starts_with("Put back the broadcast's sound"));
    }

    #[test]
    fn the_measuring_services_own_entry_is_not_said_beside_the_tile() {
        let item = |name: &str, target: &str| ReadyItem {
            name: name.into(),
            read: ReadyRead {
                target: target.into(),
                pointer: Some("/venues/pp/health".into()),
                ..ReadyRead::default()
            },
            ..ReadyItem::default()
        };
        let r = Readiness {
            items: vec![
                item("lip-sync", "10.0.0.12:9898"),
                item("cam1", "10.0.0.2:8780"),
            ],
            due: true,
        };
        let l = Lipsync {
            covers: Some("10.0.0.12:9898".into()),
            ..at(LipState::Off, 80)
        };
        let names = |l: &Lipsync| -> Vec<String> {
            let left = without_repeats(&r, l).items;
            left.into_iter().map(|i| i.name).collect()
        };
        assert_eq!(names(&l), ["cam1"]);
        assert_eq!(names(&Lipsync::default()), ["lip-sync", "cam1"]);
    }
}
