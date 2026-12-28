//! One tracker for every alarm (#259 step 5): what is wrong has to hold
//! for its confirm time before it is an alarm, and to be over for its
//! clear time before it ends, so a fault that comes and goes is one alarm,
//! never a row per flap. Pure: the judge's verdicts and the times are
//! given in, the starts and ends come out.

use std::collections::BTreeMap;
use std::time::Duration;

use dcontroller_api as api;

/// One thing wrong, as the judge says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrong {
    pub words: String,
    /// The project that can act.
    pub project: String,
    /// Where it is on the page.
    pub read: Option<api::ReadyRead>,
    /// How long it has to hold, and to be over.
    pub confirm: Duration,
    pub clear: Duration,
}

/// What a look says of one key. A key it says nothing of could not be
/// judged: an open alarm stays, one on its way neither gains nor loses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Wrong(Wrong),
    /// Not wrong: with why when it is no longer there to judge, else empty.
    Over(&'static str),
    /// Whatever it is, it comes from the wrong under this key.
    Part(String),
}

pub type Look = BTreeMap<String, Verdict>;

/// When a look was: since the judge started (monotonic, all the waiting
/// goes by it), and the wall clock's unix seconds (what the rows say).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At {
    pub up: Duration,
    pub unix: i64,
}

/// An alarm that started or ended at a look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Started(api::Alarm),
    Ended(api::Alarm),
}

/// Why an alarm ended, when nothing more is known.
pub const OVER: &str = "over";
/// Why one ended that was open when the server stopped and is over at the
/// first look that could judge it: its end is when the server before last
/// looked at it (that look's time when it never said).
pub const OVER_WHILE_DOWN: &str = "over while dcontroller was not running";

#[derive(Debug)]
struct Held {
    alarm: api::Alarm,
    open: bool,
    /// Open since before the server started, not judged since.
    restored: bool,
    confirm: Duration,
    clear: Duration,
    /// How long it was seen wrong in all, and the look before when that
    /// one said wrong too.
    held: Duration,
    wrong_at: Option<Duration>,
    /// The first look in a row that said over.
    over: Option<At>,
}

#[derive(Debug, Default)]
pub struct Tracker {
    held: BTreeMap<String, Held>,
    /// When the server before this one last judged the alarms it left
    /// open.
    judged: Option<i64>,
    /// Nothing new starts (a production ending).
    held_back: bool,
}

impl Tracker {
    /// The alarms left open by the server before this one.
    pub fn restored(open: Vec<api::Alarm>) -> Self {
        let held = open
            .into_iter()
            .map(|alarm| {
                let h = Held {
                    open: true,
                    restored: true,
                    confirm: Duration::ZERO,
                    clear: Duration::ZERO,
                    held: Duration::ZERO,
                    wrong_at: None,
                    over: None,
                    alarm,
                };
                (h.alarm.key.clone(), h)
            })
            .collect();
        Self {
            held,
            ..Self::default()
        }
    }

    /// When the server before last judged its open alarms (unix).
    pub fn judged(self, at: Option<i64>) -> Self {
        Self { judged: at, ..self }
    }

    /// Whether anything new may start; while not, what is on its way
    /// waits and what is open goes on.
    pub fn set_starts(&mut self, starts: bool) {
        self.held_back = !starts;
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.held.get(key).is_some_and(|h| h.open)
    }

    /// The open alarms, newest first.
    pub fn open(&self) -> Vec<api::Alarm> {
        let mut out: Vec<api::Alarm> = self
            .held
            .values()
            .filter(|h| h.open)
            .map(|h| h.alarm.clone())
            .collect();
        out.sort_by(|a, b| b.start.cmp(&a.start).then_with(|| a.key.cmp(&b.key)));
        out
    }

    /// Takes one look in. An alarm on its way counts the time between two
    /// looks in a row that both said wrong; a gap shorter than its clear
    /// time does not start it over.
    pub fn look(&mut self, look: &Look, at: At, production: api::Production) -> Vec<Step> {
        let mut steps = Vec::new();
        for h in self.held.values_mut() {
            if !matches!(look.get(&h.alarm.key), Some(Verdict::Wrong(_))) {
                h.wrong_at = None;
            }
        }
        // What is wrong first: a part ends under what this look opens.
        for (key, v) in look {
            if let Verdict::Wrong(w) = v {
                steps.extend(self.wrong(key, w, at, production));
            }
        }
        for (key, v) in look {
            let reason = match v {
                Verdict::Wrong(_) => None,
                Verdict::Part(of) => self.part(key, of),
                Verdict::Over(why) => self.over(key, why, at),
            };
            if let Some((reason, unix)) = reason {
                steps.extend(self.end(key, reason, unix.unwrap_or(at.unix)));
            }
        }
        steps
    }

    /// The production is over: ends every open alarm of it for `reason` and
    /// forgets those on their way.
    pub fn end_production(&mut self, reason: &str, unix: i64) -> Vec<Step> {
        let of_it = |h: &&Held| h.alarm.production == api::Production::On;
        let keys: Vec<String> = self
            .held
            .values()
            .filter(of_it)
            .map(|h| h.alarm.key.clone())
            .collect();
        keys.iter()
            .filter_map(|k| self.end(k, reason.to_owned(), unix))
            .collect()
    }

    fn wrong(&mut self, key: &str, w: &Wrong, at: At, production: api::Production) -> Option<Step> {
        if self.held_back && !self.held.get(key).is_some_and(|h| h.open) {
            // Nothing new starts: what is on its way waits.
            if let Some(h) = self.held.get_mut(key) {
                h.wrong_at = None;
            }
            return None;
        }
        // On its way since before the production began or ended: that one
        // waited by other times.
        if self
            .held
            .get(key)
            .is_some_and(|h| !h.open && h.alarm.production != production)
        {
            self.held.remove(key);
        }
        let h = self.held.entry(key.to_owned()).or_insert_with(|| Held {
            alarm: api::Alarm {
                key: key.to_owned(),
                words: String::new(),
                last: String::new(),
                project: w.project.clone(),
                start: at.unix,
                end: None,
                reason: None,
                production,
                read: None,
            },
            open: false,
            restored: false,
            confirm: w.confirm,
            clear: w.clear,
            held: Duration::ZERO,
            wrong_at: None,
            over: None,
        });
        if let Some(before) = h.wrong_at.replace(at.up) {
            h.held += at.up.saturating_sub(before);
        }
        h.over = None;
        h.restored = false;
        (h.confirm, h.clear) = (w.confirm, w.clear);
        h.alarm.last.clone_from(&w.words);
        h.alarm.read.clone_from(&w.read);
        if h.open || h.held < h.confirm {
            return None;
        }
        h.open = true;
        h.alarm.words.clone_from(&w.words);
        h.alarm.project.clone_from(&w.project);
        h.alarm.production = production;
        Some(Step::Started(h.alarm.clone()))
    }

    /// A part of another wrong is no alarm of its own: one on its way is
    /// forgotten, an open one ends once the other is an alarm.
    fn part(&mut self, key: &str, of: &str) -> Option<(String, Option<i64>)> {
        let reason = self
            .held
            .get(of)
            .filter(|c| c.open)
            .map(|c| format!("part of: {}", c.alarm.words));
        if self.held.get(key).is_some_and(|h| !h.open) {
            self.held.remove(key);
        }
        reason.map(|r| (r, None))
    }

    /// Over since the first look in a row that said so: ended once that
    /// lasted its clear time; at once when it was open across a restart.
    fn over(&mut self, key: &str, why: &str, at: At) -> Option<(String, Option<i64>)> {
        let judged = self.judged;
        let h = self.held.get_mut(key)?;
        let since = *h.over.get_or_insert(at);
        if h.restored {
            // Its end: when the server before last looked at it.
            return Some((OVER_WHILE_DOWN.to_owned(), judged));
        }
        if at.up.saturating_sub(since.up) < h.clear {
            return None;
        }
        let why = if why.is_empty() { OVER } else { why };
        Some((why.to_owned(), Some(since.unix)))
    }

    /// Lets `key` go; an open one's end, never before its start (a clock
    /// set back).
    fn end(&mut self, key: &str, reason: String, unix: i64) -> Option<Step> {
        let h = self.held.remove(key)?;
        h.open.then(|| {
            Step::Ended(api::Alarm {
                end: Some(unix.max(h.alarm.start)),
                reason: Some(reason),
                read: None,
                ..h.alarm
            })
        })
    }
}

#[cfg(test)]
mod tests;
