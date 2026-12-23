use dstack::info::client::ClockStatus;

use super::*;

const CARD: [u8; 6] = [0x00, 0x1d, 0xc1, 0x1a, 0x44, 0x30];

const ID: &str = "00:1d:c1:1a:44:30";

/// A card's clock status with its preferred leader setting; leading.
fn status(preferred_leader: Option<bool>) -> ClockStatus {
    ClockStatus {
        clock_state: 2,
        servo_state: 6,
        stratum: 121,
        preferred_leader,
        frequency_ppb: 0,
        device: CARD,
        master: CARD,
        grandmaster: CARD,
        ports: vec![6],
        capabilities: 0x02b4,
        max_drift_ppb: 100_000,
        word_clock: Some(1),
    }
}

/// A device that answers `reads` in order and `set` to a write.
struct Stand {
    reads: Vec<Result<ClockStatus, String>>,
    set: Result<ClockStatus, String>,
    sets: Vec<([u8; 6], bool)>,
}

impl Stand {
    fn of(reads: Vec<Result<ClockStatus, String>>, set: Result<ClockStatus, String>) -> Stand {
        Stand {
            reads,
            set,
            sets: Vec::new(),
        }
    }
}

impl ClockDevice for Stand {
    fn clock(&mut self) -> Result<ClockStatus, String> {
        self.reads.remove(0)
    }
    fn set_leader(&mut self, clock: [u8; 6], on: bool) -> Result<ClockStatus, String> {
        self.sets.push((clock, on));
        self.set.clone()
    }
}

#[test]
fn a_set_names_the_clock_read_first_and_says_what_was_and_is() {
    let mut dev = Stand::of(vec![Ok(status(Some(true)))], Ok(status(Some(false))));
    let (d, now) = set_with(&mut dev, ID, false);
    assert_eq!(dev.sets, [(CARD, false)]);
    assert_eq!((d.ok, now), (true, Some(false)));
    assert_eq!(d.message, "set: preferred leader off");
    assert_eq!(d.asked.as_deref(), Some("preferred leader off"));
    assert_eq!(
        d.before.as_deref(),
        Some(
            "preferred leader on, leads, grandmaster 00:1d:c1:1a:44:30, clock id 00:1d:c1:1a:44:30"
        )
    );
    assert_eq!(
        d.after.as_deref(),
        Some(
            "preferred leader off, leads, grandmaster 00:1d:c1:1a:44:30, clock id 00:1d:c1:1a:44:30"
        )
    );
}

#[test]
fn nothing_is_sent_to_a_device_without_the_setting_silent_or_set_so_already() {
    let never = || Err("not to be asked".to_owned());
    let mut dev = Stand::of(vec![Ok(status(None))], never());
    let (d, now) = set_with(&mut dev, ID, true);
    assert_eq!((d.ok, now, dev.sets.len()), (false, None, 0));
    assert_eq!(
        d.message,
        "refused: the device has no preferred leader setting: nothing sent"
    );

    let mut dev = Stand::of(vec![Err("no reply".to_owned())], never());
    let (d, now) = set_with(&mut dev, ID, true);
    assert_eq!((d.ok, now, dev.sets.len()), (false, None, 0));
    assert_eq!(
        d.message,
        "refused: the device does not answer its clock status (no reply): nothing sent"
    );

    let mut dev = Stand::of(vec![Ok(status(Some(true)))], never());
    let (d, now) = set_with(&mut dev, ID, true);
    assert_eq!((d.ok, now, dev.sets.len()), (true, Some(true), 0));
    assert_eq!(
        d.message,
        "preferred leader on: set so already, nothing sent"
    );
}

#[test]
fn a_write_not_confirmed_is_not_ok_and_the_device_is_read_again() {
    let e = "sent, but the device does not show it (not confirmed)".to_owned();
    let mut dev = Stand::of(
        vec![Ok(status(Some(false))), Ok(status(Some(false)))],
        Err(e.clone()),
    );
    let (d, now) = set_with(&mut dev, ID, true);
    assert_eq!((d.ok, now), (false, Some(false)));
    assert_eq!(d.message, e);
    assert_eq!(d.after, d.before);
    assert_eq!(dev.sets, [(CARD, true)]);
}

#[test]
fn a_write_that_shows_late_is_set_and_another_device_s_word_does_not_count() {
    let e = || Err("sent, but the device does not show it (not confirmed)".to_owned());
    let mut dev = Stand::of(vec![Ok(status(Some(false))), Ok(status(Some(true)))], e());
    let (d, now) = set_with(&mut dev, ID, true);
    assert_eq!((d.ok, now), (true, Some(true)));
    assert_eq!(d.message, "set: preferred leader on");
    let mut other = status(Some(true));
    other.device[5] += 1;
    let mut dev = Stand::of(vec![Ok(status(Some(false))), Ok(other)], e());
    let (d, _) = set_with(&mut dev, ID, true);
    assert_eq!((d.ok, d.after), (false, None));
}

#[test]
fn another_device_under_the_confirmed_name_gets_no_write() {
    let mut dev = Stand::of(vec![Ok(status(Some(false)))], Err("not to be asked".into()));
    let (d, _) = set_with(&mut dev, "00:1d:c1:00:00:01", true);
    assert_eq!((d.ok, dev.sets.len()), (false, 0));
    assert_eq!(
        d.message,
        "refused: another device has this name now (clock id 00:1d:c1:1a:44:30, not 00:1d:c1:00:00:01): nothing sent"
    );
}

#[test]
fn a_set_of_a_device_rebooting_is_refused_and_logged() {
    let cfg = std::sync::Arc::new(NetCfg::default());
    let dante: dante::Shared =
        std::sync::Arc::new(std::sync::RwLock::new(dante::State::off(None, None)));
    let log = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let changes = Changes::new(log.to_path_buf());
    let _held = super::super::Following::new(cfg.clone(), "RACK");
    let req = napi::SetLeader {
        device: "rack".into(),
        clock: ID.into(),
        on: true,
    };
    let r = cfg.set_leader(&dante, &changes, "u", &req);
    assert_eq!(
        (r.ok, r.message.as_str()),
        (
            false,
            "refused: rack is rebooting (its return is followed): nothing sent"
        )
    );
    let logged = changes.list().unwrap();
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].name_asked.as_deref(), Some("preferred leader on"));
}
