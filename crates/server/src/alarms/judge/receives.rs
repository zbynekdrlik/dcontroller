//! A dstack device that loses what it receives (#395, `iem-snv` lost 4 % of
//! its packets for an hour, SNV 27.12.2026): the Map's red of
//! `losses::Recent`, no threshold of its own.

use dcontroller_api::{State, losses};

use super::{LOST, Look, OURS, Reads, STUCK, Verdict, same, wrong};

/// A device whose newest gap is older than this lost nothing now, ms: the
/// window still holds what came before the production began.
const NOW_MS: u64 = 30_000;

/// The alarm's key of a device.
pub fn key(device: &str) -> String {
    format!("losing:{device}")
}

/// Every device with a window that the Dante list has now: whether it loses
/// packets. One that left, or a list that stands still, is another alarm's. Who can act is
/// not known from the count (its sender, the network, the device itself), so
/// it is ours to find out.
pub(super) fn receives(r: &Reads, look: &mut Look) {
    let d = &r.dante;
    if d.silent > STUCK {
        return;
    }
    let listed = |name: &str| d.devices.devices.iter().any(|x| same(&x.name, name));
    for n in r.receives.iter().filter(|n| listed(&n.device)) {
        let Some(recent) = &n.recent else {
            continue; // one read tells no loss
        };
        let now =
            n.rx.last_lost_unix_ms
                .is_some_and(|at| n.read_unix_ms.saturating_sub(at) <= NOW_MS);
        let v = if now && recent.state() == State::Bad {
            Verdict::Wrong(wrong(words(n, recent), OURS, LOST))
        } else {
            Verdict::Over("")
        };
        look.insert(key(&n.device), v);
    }
}

/// With the transmitters whose flows lose, when the device says them.
fn words(n: &losses::LossNode, r: &losses::Recent) -> String {
    let min = r.secs.div_ceil(60).max(1);
    let what = match n.losing_from().join(", ") {
        from if from.is_empty() => "what it receives".to_owned(),
        from => format!("what comes from {from}"),
    };
    format!(
        "{} loses {what}: {} dropouts in {min} min",
        n.device, r.gaps
    )
}
