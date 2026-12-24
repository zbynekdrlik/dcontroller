//! A seeded random test of the lives of the services a machine service
//! lists (#259): whatever its services and their machine do, a service
//! that died never loses its voice, nothing is red that was switched off
//! on purpose, and a service that answers keeps its row. Four reviews each
//! found a rarer case by hand; this one makes them up.
//!
//! [`Rig`] is one machine service (cam2's, as mediabox-status answers:
//! camera-box `status.rs`) and the services it lists, each with its main
//! unit and maybe a side unit. Read by read, a service runs, says it is
//! off by its own state, runs outside its disabled unit, dies, crash-loops
//! or is switched off on purpose (its main unit disabled or masked); a
//! side unit goes down and up; the machine service lists, lists nothing
//! (its list unreadable) or is silent, now and then cannot read a
//! service's own status, and now and then words a problem as another
//! machine service might (a side unit's with no unit named, a main unit's
//! that is switched off). The reader is played as [`Services::read_all`]
//! asks (in a random order, as the askers answer), on a clock of its own.
//! Every run is made from its seed alone. A failure gives the seeds;
//! `DC_FUZZ_SEED=<seed> cargo test -p dcontroller --lib services::found::fuzz`
//! plays one again, read by read; `DC_FUZZ_RUNS=12000` makes more runs.

use std::collections::BTreeMap;

use super::*;

/// How many runs the test makes (about 2 s in a debug build);
/// `DC_FUZZ_RUNS=<n>` makes more.
const RUNS: u64 = 150;
/// Reads per run.
const READS: usize = 90;
/// The machine service.
const MACHINE: &str = "10.77.9.62:8893";

/// Small and good enough (splitmix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// 0 to `n` - 1.
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }

    /// One in `n`.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

/// What a service does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    /// Its unit runs and it answers.
    Runs,
    /// It answers `state: off` (switched off by its own state, §3).
    SaysOff,
    /// It answers while its main unit is inactive and disabled (started
    /// by hand); it says no state.
    Outside,
    /// Its process is gone, its main unit failed or inactive.
    Dead,
    /// Its unit keeps failing: starting, failed, now and then running.
    CrashLoop,
    /// Switched off on purpose: inactive, its main unit disabled or masked.
    Off,
    /// Held back by its own start condition (#353): inactive, its main unit
    /// starts at boot, its machine names it in no problem.
    Aside,
}

#[derive(Debug, Clone)]
struct Svc {
    /// Its id in the list, its unit's name, and the id it reads at.
    name: String,
    at: String,
    /// Its status says a `state` (contract v2).
    v2: bool,
    /// Its main unit's `enabled` while it is not switched off.
    enabled: &'static str,
    /// The `enabled` of its main unit while switched off on purpose.
    off_as: &'static str,
    /// Its side unit (`<name>-mdns.service`), whether it is up.
    side: Option<bool>,
    does: Does,
    /// What it is this read: answers, its main unit's `active`.
    answers: bool,
    active: &'static str,
    /// Its machine's entry of it this read says it is switched off by hand,
    /// nothing read. One held back by its condition is not: that word
    /// counts only while its machine says it.
    said_off: bool,
}

impl Svc {
    fn main_unit(&self) -> String {
        format!("{}.service", self.name)
    }

    fn main_enabled(&self) -> &'static str {
        match self.does {
            Does::Off => self.off_as,
            Does::Outside => "disabled",
            _ => self.enabled,
        }
    }

    /// Switched off on purpose now: its process gone, its main unit
    /// inactive and disabled or masked, or held back by its condition.
    fn off(&self) -> bool {
        let meant =
            matches!(self.main_enabled(), "disabled" | "masked") || self.does == Does::Aside;
        !self.answers && self.active == "inactive" && meant
    }
}

/// What the machine service does this read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    Lists,
    /// It answers with an empty list (`Some`) or none, its list unreadable.
    Nothing(bool),
    Silent,
}

/// What a service was last seen as by the test, between reads.
#[derive(Debug, Clone, Default)]
struct Seen {
    /// Reads in a row it was dead with nobody saying so.
    quiet: u32,
    /// The machine listed since it was switched off.
    off_listed: bool,
    /// Its row's state at the last read, if it had one.
    row: Option<&'static str>,
    /// It answered at the last read.
    answered: bool,
    /// The machine's newest list said it is switched off on purpose (so
    /// it said of one running outside its disabled unit whose status it
    /// could not read).
    listed_off: bool,
    /// Whether it said then that it stands aside.
    listed_aside: bool,
}

struct Rig {
    rng: Rng,
    services: Services,
    clock: Instant,
    svcs: Vec<Svc>,
    says: Says,
    seen: Vec<Seen>,
    /// The machine listed at least once.
    listed_once: bool,
    wrong: Vec<String>,
    aloud: bool,
}

/// systemd's words as mediabox-status reads them.
fn running(active: &str) -> bool {
    matches!(active, "active" | "activating" | "reloading")
}

fn starts_at_boot(enabled: &str) -> bool {
    matches!(enabled, "enabled" | "enabled-runtime")
}

impl Rig {
    fn new(seed: u64) -> Rig {
        let mut rng = Rng(seed);
        let n = 1 + rng.below(3);
        let svcs = (0..n)
            .map(|k| Svc {
                name: format!("svc{k}"),
                at: format!("10.77.9.62:{}", 8790 + k),
                v2: rng.one_in(2),
                enabled: rng.pick(&["enabled", "enabled", "static", "unknown"]),
                off_as: rng.pick(&["disabled", "masked"]),
                side: rng.one_in(2).then_some(true),
                does: Does::Runs,
                answers: true,
                active: "active",
                said_off: false,
            })
            .collect();
        Rig {
            rng,
            services: Services::new(&[MACHINE.to_owned()]),
            clock: Instant::now(),
            svcs,
            says: Says::Lists,
            seen: vec![Seen::default(); n],
            listed_once: false,
            wrong: Vec::new(),
            aloud: false,
        }
    }

    /// Whatever changes before this read.
    fn change(&mut self) {
        if self.rng.one_in(9) {
            self.says = match self.rng.below(7) {
                0 => Says::Silent,
                1 => Says::Nothing(self.rng.one_in(2)),
                _ => Says::Lists,
            };
        }
        for k in 0..self.svcs.len() {
            if self.rng.one_in(8) {
                let s = &self.svcs[k];
                let does = match self.rng.below(8) {
                    0 | 1 => Does::Runs,
                    2 if s.v2 => Does::SaysOff,
                    2 => Does::Runs,
                    3 => Does::Outside,
                    4 => Does::Dead,
                    5 => Does::CrashLoop,
                    // Only one that starts at boot can be told from a dead one.
                    6 if starts_at_boot(s.enabled) => Does::Aside,
                    _ => Does::Off,
                };
                self.svcs[k].does = does;
            }
            if self.svcs[k].side.is_some() && self.rng.one_in(6) {
                self.svcs[k].side = Some(!self.svcs[k].side.unwrap_or(true));
            }
            let s = &self.svcs[k];
            let (answers, active) = match s.does {
                Does::Runs | Does::SaysOff => (true, "active"),
                Does::Outside => (true, "inactive"),
                Does::Dead if s.enabled == "unknown" => (false, "inactive"),
                Does::Dead => (false, self.rng.pick(&["failed", "inactive"])),
                Does::CrashLoop => match self.rng.below(4) {
                    0 => (true, "active"),
                    1 => (false, "activating"),
                    _ => (false, "failed"),
                },
                Does::Off | Does::Aside => (false, "inactive"),
            };
            (self.svcs[k].answers, self.svcs[k].active) = (answers, active);
        }
    }

    /// The machine service's status now, as mediabox-status gives it.
    fn machine_status(&mut self) -> String {
        let mut problems: Vec<String> = Vec::new();
        let mut list = Vec::new();
        for s in &mut self.svcs {
            let mut units = vec![(s.main_unit(), s.main_enabled(), s.active)];
            if let Some(up) = s.side {
                let active = if up { "active" } else { "inactive" };
                units.push((format!("{}-mdns.service", s.name), "enabled", active));
            }
            for (k, (unit, enabled, active)) in units.iter().enumerate() {
                let aside = k == 0 && s.does == Does::Aside;
                if starts_at_boot(enabled) && !running(active) && !aside {
                    // Another machine service's own words now and then: a
                    // side unit's trouble with no unit named (one that knows
                    // of a unit's condition names the unit).
                    let other = k > 0 && s.does != Does::Aside && self.rng.one_in(2);
                    problems.push(if other {
                        format!("{}: its mDNS name is not announced", s.name)
                    } else {
                        format!(
                            "{}: {unit} is {active} although it starts at boot ({enabled})",
                            s.name
                        )
                    });
                }
            }
            // And one that names a main unit switched off on purpose.
            if s.off() && s.does == Does::Off && self.rng.one_in(3) {
                problems.push(format!("{}: {} is switched off", s.name, s.main_unit()));
            }
            // Its own status, read by the machine: now and then not.
            let read = s.answers && !self.rng.one_in(6);
            let meant = matches!(s.main_enabled(), "disabled" | "masked");
            s.said_off = !read && s.active == "inactive" && meant;
            if running(s.active) && !read {
                problems.push(format!(
                    "{}: its status http://{}/api/status is unreadable: timed out",
                    s.name, s.at
                ));
            }
            // Written out as text: a JSON value built field by field costs
            // much of a debug build's run.
            let (state, health) = match (read, s.does) {
                (false, _) => ("null", "null"),
                (true, Does::SaysOff) => (r#""off""#, r#""ok""#),
                (true, _) if s.v2 => (r#""on""#, r#""ok""#),
                (true, _) => ("null", r#""ok""#),
            };
            let units: Vec<String> = units
                .iter()
                .map(|(name, enabled, active)| {
                    format!(
                        r#"{{"name":"{name}","load":"loaded","enabled":"{enabled}","active":"{active}"}}"#
                    )
                })
                .collect();
            list.push(format!(
                r#"{{"id":"{0}","app":"{0}","status_url":"http://{1}/api/status","active":"{2}","state":{state},"health":{health},"units":[{3}]}}"#,
                s.name,
                s.at,
                s.active,
                units.join(",")
            ));
        }
        list.push(format!(
            r#"{{"id":"mediabox-status","app":"machine","status_url":"http://{MACHINE}/api/status","active":"active","state":null,"health":null,"units":[{{"name":"mediabox-status.service","load":"loaded","enabled":"enabled","active":"active"}}]}}"#
        ));
        let services = match self.says {
            Says::Nothing(empty) => {
                problems = vec![
                    "/etc/mediabox/services.json: Permission denied; this machine's services cannot be listed"
                        .to_owned(),
                ];
                if empty { r#","services":[]"# } else { "" }.to_owned()
            }
            _ => format!(r#","services":[{}]"#, list.join(",")),
        };
        let health = if problems.is_empty() { "ok" } else { "warn" };
        let problems: Vec<String> = problems.iter().map(|p| format!(r#""{p}""#)).collect();
        format!(
            r#"{{"app":"machine","version":"0.4.1","contract":2,"machine":{{"name":"cam2","addresses":["10.77.9.62"]}},"state":"on","switchable":false,"health":"{health}","problems":[{}]{services}}}"#,
            problems.join(",")
        )
    }

    /// One round of the reader, then what the page shows checked.
    fn read(&mut self, r: usize) {
        self.change();
        self.clock += READ_EVERY;
        let mut due = self.services.due(self.clock);
        for k in (1..due.len()).rev() {
            due.swap(k, self.rng.below(k + 1));
        }
        for id in due {
            let body = if id == MACHINE {
                (self.says != Says::Silent).then(|| self.machine_status())
            } else {
                let s = self.svcs.iter().find(|s| s.at == id).unwrap();
                s.answers.then(|| {
                    let state = match s.does {
                        Does::SaysOff => r#","state":"off""#,
                        _ if s.v2 => r#","state":"on""#,
                        _ => "",
                    };
                    format!(
                        r#"{{"app":"{}","version":"1.0","health":"ok"{state}}}"#,
                        s.name
                    )
                })
            };
            let read = body
                .ok_or_else(|| "Connection refused".to_owned())
                .and_then(|b| parse(&id, &b));
            self.services.take_in(&id, self.clock, read);
        }
        self.services.find_listed();
        self.check(r);
    }

    fn check(&mut self, r: usize) {
        let all = self.services.snapshot(Instant::now());
        let machine = all.iter().find(|s| s.id == MACHINE).unwrap();
        let listed = self.says == Says::Lists;
        let heard = machine.error.is_none();
        self.listed_once |= listed;
        for k in 0..self.svcs.len() {
            let s = self.svcs[k].clone();
            let row = all.iter().find(|x| x.id == s.at).map(|x| x.state().0);
            let named = heard && {
                let line = format!("{}: {} ", s.name, s.main_unit());
                machine.problems.iter().any(|p| p.starts_with(&line))
            };
            let seen = &mut self.seen[k];
            if listed {
                seen.listed_off = s.said_off;
                seen.listed_aside = s.does == Does::Aside;
            }
            let at = format!(
                "read {r}: {} {:?} {} {:?}, row {row:?}",
                s.name, s.does, s.active, self.says
            );
            if self.aloud {
                println!("{at}, named {named}");
            }
            let mut wrong = Vec::new();
            // A service that died has a voice: its own row, or its
            // machine's word; while its machine says nothing now, the
            // machine's last word that it is switched off holds.
            let excused = !listed && seen.listed_off;
            if self.listed_once && !s.answers && !s.off() && !excused {
                let voice = row == Some("bad") || named;
                seen.quiet = if voice { 0 } else { seen.quiet + 1 };
                // One its machine last said stands aside has no slot any
                // more: made once the machine is silent, asked a read later.
                let due = MISSES + u32::from(!listed && seen.listed_aside);
                if seen.quiet >= due {
                    wrong.push("a dead service has no voice");
                }
            } else {
                seen.quiet = 0;
            }
            // Nothing is red that was switched off on purpose, once its
            // machine listed it so.
            if s.off() {
                seen.off_listed |= listed;
                let said = listed || seen.listed_off;
                if seen.off_listed && said && row == Some("bad") {
                    wrong.push("switched off on purpose, red");
                }
            } else {
                seen.off_listed = false;
            }
            // A service that answers keeps its row: one that answered at
            // the last read too, its row not in trouble then.
            let kept = seen.answered && matches!(seen.row, Some("ok" | "warn"));
            if s.answers && row.is_none() && kept {
                wrong.push("a service that answers lost its row");
            }
            seen.row = row;
            seen.answered = s.answers;
            for w in wrong {
                self.wrong.push(format!("{w} ({at})"));
            }
        }
    }
}

/// The run of `seed`: what is wrong in it.
fn one(seed: u64, aloud: bool) -> Vec<String> {
    let mut rig = Rig::new(seed);
    rig.aloud = aloud;
    for r in 0..READS {
        rig.read(r);
    }
    rig.wrong
}

#[test]
fn a_service_keeps_its_voice_and_is_never_red_when_off_whatever_happens() {
    if let Ok(seed) = std::env::var("DC_FUZZ_SEED") {
        let wrong = one(seed.parse().unwrap(), true);
        panic!("seed {seed}: {wrong:#?}");
    }
    // What is wrong, by its kind: the seeds.
    let mut wrong: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let runs = std::env::var("DC_FUZZ_RUNS").map_or(RUNS, |n| n.parse().unwrap());
    for seed in 0..runs {
        for w in one(seed, false) {
            let kind = w.split(" (").next().unwrap_or(&w).to_owned();
            let seeds = wrong.entry(kind).or_default();
            if seeds.last() != Some(&seed) {
                seeds.push(seed);
            }
        }
    }
    let said: Vec<String> = wrong
        .iter()
        .map(|(kind, seeds)| {
            let first = &seeds[..seeds.len().min(5)];
            format!("{kind}: {} run(s), seeds {first:?}", seeds.len())
        })
        .collect();
    assert!(wrong.is_empty(), "\n{}", said.join("\n"));
}
