//! The far senders' bridges on the Network page (#190): pure helpers for
//! the part's state, each row's figures and the confirm question.

use dcontroller_api::{Far, FarBridge};

/// The part's state: the worst bridge's (`idle` counts as `ok`: a bridge
/// waiting for its sender is no trouble); `none` before the first read.
pub fn state(far: Option<&Far>) -> &'static str {
    let Some(f) = far else { return "none" };
    if f.bridges.iter().any(|b| b.state == "bad") {
        "bad"
    } else if f.bridges.iter().any(|b| b.state == "warn") {
        "warn"
    } else {
        "ok"
    }
}

/// The row's state word.
pub fn word(b: &FarBridge) -> String {
    match b.state.as_str() {
        "ok" => "playing".to_owned(),
        "idle" => "waiting for the sender".to_owned(),
        _ => b.note.clone(),
    }
}

/// The buffer cell: fill of buffer, ms; nothing without a stream.
pub fn buffer(b: &FarBridge) -> String {
    if b.playing {
        format!("{:.0} / {:.0} ms", b.fill_ms, b.buffer_ms)
    } else {
        "–".to_owned()
    }
}

/// The last minute's losses: recovered, too late, concealed, underruns,
/// then the holds when there were any (#249).
pub fn minute(b: &FarBridge) -> String {
    let m = &b.minute;
    let counts = format!(
        "{} / {} / {} / {}",
        m.recovered, m.too_late, m.concealed, m.underruns
    );
    if m.holds > 0 {
        format!("{counts} · {} held", m.holds)
    } else {
        counts
    }
}

/// The actions a row offers: Start when it does not run, else Restart and
/// Stop.
pub fn actions(b: &FarBridge) -> &'static [&'static str] {
    if b.running {
        &["restart", "stop"]
    } else {
        &["start"]
    }
}

/// The confirm question for `action` on `b`.
pub fn question(b: &FarBridge, action: &str) -> String {
    let cut = if b.playing && action != "start" {
        " Its audio stops for a moment."
    } else {
        ""
    };
    format!("{} {}?{cut}", title(action), b.device)
}

/// `start` → `Start`.
pub fn title(action: &str) -> String {
    let mut c = action.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::FarCounts;

    fn b(state: &str, running: bool, playing: bool) -> FarBridge {
        FarBridge {
            device: "nb-bridge".into(),
            state: state.into(),
            note: "not running".into(),
            running,
            playing,
            buffer_ms: 300.0,
            fill_ms: 287.4,
            minute: FarCounts {
                recovered: 4,
                too_late: 1,
                concealed: 2,
                underruns: 0,
                ..FarCounts::default()
            },
            ..FarBridge::default()
        }
    }

    #[test]
    fn a_row_names_its_holds_only_when_there_were_any() {
        let mut held = b("warn", true, true);
        held.minute.holds = 1;
        assert_eq!(minute(&held), "4 / 1 / 2 / 0 · 1 held");
        assert_eq!(minute(&b("ok", true, true)), "4 / 1 / 2 / 0");
    }

    #[test]
    fn the_part_takes_the_worst_bridge() {
        assert_eq!(state(None), "none");
        let far = |s: &[&str]| Far {
            bridges: s.iter().map(|x| b(x, true, true)).collect(),
        };
        assert_eq!(state(Some(&far(&[]))), "ok");
        assert_eq!(state(Some(&far(&["ok", "idle"]))), "ok");
        assert_eq!(state(Some(&far(&["ok", "warn"]))), "warn");
        assert_eq!(state(Some(&far(&["warn", "bad"]))), "bad");
    }

    #[test]
    fn a_row_says_what_the_bridge_does() {
        assert_eq!(word(&b("ok", true, true)), "playing");
        assert_eq!(word(&b("idle", true, false)), "waiting for the sender");
        assert_eq!(word(&b("bad", false, false)), "not running");
        assert_eq!(buffer(&b("ok", true, true)), "287 / 300 ms");
        assert_eq!(buffer(&b("idle", true, false)), "–");
        assert_eq!(minute(&b("ok", true, true)), "4 / 1 / 2 / 0");
        assert_eq!(actions(&b("ok", true, true)), ["restart", "stop"]);
        assert_eq!(actions(&b("bad", false, false)), ["start"]);
    }

    #[test]
    fn the_question_says_when_audio_stops() {
        assert_eq!(
            question(&b("ok", true, true), "stop"),
            "Stop nb-bridge? Its audio stops for a moment."
        );
        assert_eq!(
            question(&b("idle", true, false), "restart"),
            "Restart nb-bridge?"
        );
        assert_eq!(
            question(&b("bad", false, false), "start"),
            "Start nb-bridge?"
        );
    }
}
