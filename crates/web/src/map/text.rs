//! Words on the Map (#345, owner 24.12.2026: "texty su urezane"): nothing
//! is cut. A box is as high as its words, and words that do not fit its
//! width go on in a next line. The page draws one unit as one pixel or
//! more, so these are the sizes a person reads. Pure.

/// A letter of a box's name (15 px, bold), its line's height.
pub const NAME_PX: f64 = 8.6;
pub const NAME_H: f64 = 20.0;
/// A letter of everything else (13 px), its line's height.
pub const SMALL_PX: f64 = 7.2;
pub const SMALL_H: f64 = 17.0;

/// How wide `text` is at `char_px` a letter.
pub fn width(text: &str, char_px: f64) -> f64 {
    text.chars().count() as f64 * char_px
}

/// `text` in lines of at most `room`, whole: a line ends at a space, else
/// after a sign inside a long word (a name's `-`, an address's `.` or
/// `/`), else where the room ends. Always at least one line.
pub fn wrap(text: &str, room: f64, char_px: f64) -> Vec<String> {
    let max = ((room / char_px) as usize).max(4);
    let mut out = Vec::new();
    let mut rest: Vec<char> = text.trim().chars().collect();
    while rest.len() > max {
        let after = |found: &dyn Fn(char) -> bool| (1..=max).rev().find(|&k| found(rest[k - 1]));
        // A space may stand right after the last letter that fits.
        let space = (max / 3..=max).rev().find(|&k| rest[k] == ' ');
        let cut = space
            .or_else(|| after(&|c| "-/_.,:".contains(c)).filter(|&k| k > max / 3))
            .unwrap_or(max);
        out.push(rest[..cut].iter().collect::<String>().trim_end().to_owned());
        rest = rest[cut..]
            .iter()
            .collect::<String>()
            .trim_start()
            .chars()
            .collect();
    }
    if !rest.is_empty() || out.is_empty() {
        out.push(rest.into_iter().collect());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_as_wide_as_its_letters() {
        // Each text's width at 15 px bold, in px: the wider of Noto Sans
        // and Liberation Sans (Arial's widths), measured 24.12.2026.
        for (t, px) in [
            ("YAMAHA-DM7-COMPACT-FOH-A", 232.5),
            ("stage-rack-tascam", 138.2),
            ("strih-snv-vswitcher", 143.9),
            ("engineer-snv", 97.9),
            ("MGXU MOBILE", 109.1),
            ("intercom-hub", 102.1),
            ("mwmwm WWW", 117.3),
            ("ilillliii.local", 80.7),
            ("10.77.9.24:8910", 111.5),
            ("presenter-snv-stage-display", 208.1),
        ] {
            let est = width(t, NAME_PX);
            assert!(est >= px && est <= px * 1.2, "{t}: {est} for {px}");
        }
    }

    #[test]
    fn words_go_on_in_the_next_line_and_none_is_lost() {
        // Room for `max` digits.
        let lines = |t: &str, max: usize| wrap(t, max as f64 * 7.0 + 1.0, 7.0);
        assert_eq!(lines("12345", 10), ["12345"]);
        assert_eq!(lines("", 10), [""]);
        assert_eq!(
            lines("strih PC: not on the Dante network", 20),
            ["strih PC: not on the", "Dante network"]
        );
        // A long name breaks after its sign, never inside a word it can keep.
        assert_eq!(
            lines("foh-abl-yamaha-accelerator", 20),
            ["foh-abl-yamaha-", "accelerator"]
        );
        // No sign at all: where the room ends.
        assert_eq!(lines("123456789012345", 10), ["1234567890", "12345"]);
        for t in [
            "cam2 shading control: /camera/cam2/shading is not answering since 12:01",
            "intercom-cambox: intercom-cambox.service is inactive although it starts at boot",
            "a b c d e f g h i j k l m n o p q r s t u v w x y z",
        ] {
            for max in 5..40 {
                let all = lines(t, max);
                assert!(
                    all.iter()
                        .all(|l| width(l, 7.0) <= max as f64 * 7.0 + 1.0 || l.chars().count() <= 4),
                    "{max}: {all:?}"
                );
                let bare = |s: &str| s.replace(' ', "");
                assert_eq!(bare(&all.concat()), bare(t), "{max}");
            }
        }
    }
}
