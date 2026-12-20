//! A channel label renamed to itself in another case (#164). The hardware
//! cards compare labels case aside: they answer OK to `PETKA MIC` over
//! `PETKA mic` and keep the old one (SNV, 20.12.2026). So a label the
//! device keeps that way goes through a temporary one it does not have; a
//! device that takes the new case at once is sent it once.

use tracing::{info, warn};

use super::Sent;

/// The longest label Dante takes, in bytes.
const MAX: usize = 31;

/// A rename that may have gone through a temporary label.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recased {
    pub sent: Sent,
    /// The temporary label the channel had in between: whatever names the
    /// label lost it for that time.
    pub through: Option<String>,
}

/// A label for `to`'s channel in between: `to` and `X1`, `X2`, ..., the
/// first that is none of `taken` (case aside), cut to fit.
pub fn temporary(to: &str, taken: &[String]) -> String {
    let mut n = 1u32;
    loop {
        let end = format!(" X{n}");
        let mut label = to.to_owned();
        while label.len() + end.len() > MAX {
            label.pop();
        }
        label.push_str(&end);
        if !taken.iter().any(|t| t.eq_ignore_ascii_case(&label)) {
            return label;
        }
        n += 1;
    }
}

/// Whether the device answered OK to `to` and kept the label it had, which
/// is `to` but for the case: that label.
fn kept(sent: &Sent, to: &str) -> Option<String> {
    let old = sent.back.as_ref()?;
    (sent.answered
        && sent.before.as_ref() == Some(old)
        && old != to
        && old.eq_ignore_ascii_case(to))
    .then(|| old.clone())
}

/// `sent` is done when its label reads as asked, whatever became of the
/// answer (a lost reply).
fn read_as(to: &str, mut sent: Sent) -> Sent {
    if !sent.result.ok && sent.back.as_deref() == Some(to) {
        sent.result.ok = true;
        sent.result.message = format!("reads {to:?} ({})", sent.result.message);
    }
    sent
}

/// The new label is there, `sent` read it: from `old` by way of `by`.
fn done(mut sent: Sent, old: String, by: String) -> Recased {
    sent.before = Some(old);
    sent.result.message = format!(
        "{} (through the temporary label {by:?})",
        sent.result.message
    );
    Recased {
        sent,
        through: Some(by),
    }
}

/// Renames a channel to `to` by `send` (one rename, read back). A label the
/// device keeps for a change of its case only goes through a temporary one,
/// free among the device's `labels`; when the new one is not there after
/// that (asked twice when nothing was read back), the old one is put back.
pub fn rename<D>(
    d: &mut D,
    to: &str,
    mut send: impl FnMut(&mut D, &str) -> Sent,
    labels: impl FnOnce(&mut D) -> Result<Vec<String>, String>,
) -> Recased {
    let mut send = |d: &mut D, label: &str| read_as(label, send(d, label));
    let mut first = send(d, to);
    let Some(old) = kept(&first, to) else {
        return Recased {
            sent: first,
            through: None,
        };
    };
    let taken = match labels(d) {
        Ok(l) => l,
        Err(e) => {
            warn!(%old, %to, error = %e, "rename: no temporary label, the old one stays");
            first.result.message = format!("{}; its labels not read: {e}", first.result.message);
            return Recased {
                sent: first,
                through: None,
            };
        }
    };
    let by = temporary(to, &taken);
    info!(%old, %to, %by, "rename: only the case changes and the device kept it, through a temporary label");
    let between = send(d, &by);
    if between.back.as_ref() == Some(&old) {
        // Never left the old one.
        first.result.message = format!(
            "{}; the temporary label {by:?}: {}",
            first.result.message, between.result.message
        );
        return Recased {
            sent: first,
            through: None,
        };
    }
    let failed = if between.result.ok {
        let mut last = send(d, to);
        if last.back.is_none() {
            warn!(%to, message = %last.result.message, "rename: not read back, asked again");
            last = send(d, to);
        }
        if last.result.ok {
            return done(last, old, by);
        }
        last.result.message
    } else {
        between.result.message
    };
    let mut home = send(d, &old);
    if home.back.as_deref() == Some(to) {
        // The answers were lost, not the rename: the device has the new one
        // and keeps it, as it kept the old one.
        home.result.ok = true;
        home.result.message = format!("reads {to:?} ({failed})");
        return done(home, old, by);
    }
    home.result.message = if home.result.ok {
        format!("{failed}; {old:?} put back from the temporary label {by:?}")
    } else {
        format!(
            "{failed}; {old:?} not put back from the temporary label {by:?}: {}",
            home.result.message
        )
    };
    home.result.ok = false;
    warn!(%old, %to, %by, now = ?home.back, message = %home.result.message, "rename: the new case did not go through");
    Recased {
        sent: Sent {
            before: Some(old),
            ..home
        },
        through: Some(by),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::ChangeResult;

    /// A case-blind channel: its label, what it was sent, and which of
    /// those (from 1) it refuses, takes without its answer arriving, or
    /// takes with neither the answer nor the read-back arriving.
    struct Channel {
        label: String,
        sent: Vec<String>,
        refuses: Vec<usize>,
        unanswered: Vec<usize>,
        unread: Vec<usize>,
    }

    impl Channel {
        fn new(refuses: &[usize]) -> Self {
            Channel {
                label: "Vox".into(),
                sent: Vec::new(),
                refuses: refuses.to_vec(),
                unanswered: Vec::new(),
                unread: Vec::new(),
            }
        }

        fn send(&mut self, to: &str) -> Sent {
            self.sent.push(to.to_owned());
            let before = self.label.clone();
            let nth = self.sent.len();
            let takes = !self.refuses.contains(&nth);
            if takes && !self.label.eq_ignore_ascii_case(to) {
                to.clone_into(&mut self.label);
            }
            let lost = ChangeResult {
                ok: false,
                message: "no reply".into(),
                channel: None,
            };
            if self.unread.contains(&nth) {
                return Sent {
                    result: lost,
                    ..Sent::default()
                };
            }
            if self.unanswered.contains(&nth) {
                return Sent {
                    result: lost,
                    before: Some(before),
                    back: Some(self.label.clone()),
                    answered: false,
                };
            }
            let answered = takes;
            Sent {
                result: ChangeResult {
                    ok: answered && self.label == to,
                    message: if answered { "answered" } else { "refused" }.into(),
                    channel: None,
                },
                before: Some(before),
                back: Some(self.label.clone()),
                answered,
            }
        }

        fn rename(&mut self, to: &str) -> Recased {
            rename(self, to, Channel::send, |c| {
                Ok(vec![c.label.clone(), "vox x1".into()])
            })
        }
    }

    #[test]
    fn a_temporary_label_is_free_on_the_device_and_fits() {
        let taken = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(temporary("PETKA MIC", &[]), "PETKA MIC X1");
        // Case aside, as the device compares them.
        assert_eq!(
            temporary("PETKA MIC", &taken(&["petka mic x1", "PETKA MIC X2"])),
            "PETKA MIC X3"
        );
        let long = "ABCDEFGHIJKLMNOPQRSTUVWXYZ12345";
        assert_eq!(long.len(), MAX);
        let by = temporary(long, &taken(&["ABCDEFGHIJKLMNOPQRSTUVWXYZ12 X1"]));
        assert_eq!(
            (by.as_str(), by.len()),
            ("ABCDEFGHIJKLMNOPQRSTUVWXYZ12 X2", MAX)
        );
        assert!(dstack::device::valid_channel_name(&by));
    }

    #[test]
    fn only_a_label_kept_for_its_case_goes_through_a_temporary_one() {
        let mut c = Channel::new(&[]);
        let r = c.rename("VOX");
        assert!(r.sent.result.ok, "{r:?}");
        assert_eq!(c.sent, ["VOX", "VOX X2", "VOX"]);
        assert_eq!(
            (r.sent.before.as_deref(), r.sent.back.as_deref()),
            (Some("Vox"), Some("VOX"))
        );
        assert_eq!(r.through.as_deref(), Some("VOX X2"));
        // Another label, a refused one and one it has already: sent once.
        for (to, refuses) in [("LEAD", vec![]), ("VOX", vec![1]), ("Vox", vec![])] {
            let mut c = Channel::new(&refuses);
            let r = c.rename(to);
            assert_eq!(c.sent, [to]);
            assert_eq!(r.through, None, "{to}");
        }
    }

    #[test]
    fn a_new_case_that_fails_is_said_with_the_label_the_channel_has_then() {
        // The temporary label refused: it never left the old one.
        let mut c = Channel::new(&[2]);
        let r = c.rename("VOX");
        assert!(!r.sent.result.ok && r.through.is_none());
        assert_eq!(c.sent.len(), 2);
        assert_eq!(
            r.sent.result.message,
            "answered; the temporary label \"VOX X2\": refused"
        );
        // The new one refused: the old one put back.
        let mut c = Channel::new(&[3]);
        let r = c.rename("VOX");
        assert!(!r.sent.result.ok);
        assert_eq!(c.sent, ["VOX", "VOX X2", "VOX", "Vox"]);
        assert_eq!(c.label, "Vox");
        assert_eq!(r.sent.back.as_deref(), Some("Vox"));
        assert_eq!(
            r.sent.result.message,
            "refused; \"Vox\" put back from the temporary label \"VOX X2\""
        );
        // That refused too: said, with what it reads now.
        let mut c = Channel::new(&[3, 4]);
        let r = c.rename("VOX");
        assert!(!r.sent.result.ok);
        assert_eq!(r.sent.back.as_deref(), Some("VOX X2"));
        assert_eq!(
            r.sent.result.message,
            "refused; \"Vox\" not put back from the temporary label \"VOX X2\": refused"
        );
    }

    #[test]
    fn a_label_that_reads_as_asked_is_renamed_also_after_a_lost_reply() {
        // The last answer is lost, its label read back.
        let mut c = Channel::new(&[]);
        c.unanswered = vec![3];
        let r = c.rename("VOX");
        assert!(r.sent.result.ok, "{r:?}");
        assert_eq!(c.sent, ["VOX", "VOX X2", "VOX"]);
        assert_eq!(
            r.sent.result.message,
            "reads \"VOX\" (no reply) (through the temporary label \"VOX X2\")"
        );
        // Not read back either: asked once more, not put back.
        let mut c = Channel::new(&[]);
        c.unread = vec![3];
        let r = c.rename("VOX");
        assert!(r.sent.result.ok, "{r:?}");
        assert_eq!(c.sent, ["VOX", "VOX X2", "VOX", "VOX"]);
        assert_eq!(r.sent.back.as_deref(), Some("VOX"));
        assert_eq!(r.through.as_deref(), Some("VOX X2"));
        // Twice: the old label is sent, and what reads then is the new one.
        let mut c = Channel::new(&[]);
        c.unread = vec![3, 4];
        let r = c.rename("VOX");
        assert!(r.sent.result.ok, "{r:?}");
        assert_eq!(c.sent.last().unwrap(), "Vox");
        assert_eq!(
            (r.sent.back.as_deref(), c.label.as_str()),
            (Some("VOX"), "VOX")
        );
        // Another label, sent once.
        let mut c = Channel::new(&[]);
        c.unanswered = vec![1];
        let r = c.rename("LEAD");
        assert!(r.sent.result.ok && r.through.is_none(), "{r:?}");
        assert_eq!(c.sent, ["LEAD"]);
    }

    #[test]
    fn labels_that_do_not_read_leave_the_old_one() {
        let mut c = Channel::new(&[]);
        let r = rename(&mut c, "VOX", Channel::send, |_| Err("no answer".into()));
        assert!(!r.sent.result.ok && r.through.is_none());
        assert_eq!((c.label.as_str(), c.sent.len()), ("Vox", 1));
        assert_eq!(
            r.sent.result.message,
            "answered; its labels not read: no answer"
        );
    }
}
