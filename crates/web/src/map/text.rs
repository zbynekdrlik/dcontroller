//! Words on the Map (#345, owner 24.12.2026: "texty su urezane"): nothing
//! is cut. A box is as high as its words, and words that do not fit its
//! width go on in a next line. The page draws one unit as one pixel or
//! more, so these are the sizes a person reads. Pure.

/// A digit of a box's name (16 px, bold), its line's height.
pub const NAME_PX: f64 = 9.2;
pub const NAME_H: f64 = 20.0;
/// A digit of a row's name in a PC's frame (13 px).
pub const ROW_PX: f64 = 7.45;
/// A digit of everything else (12 px, a trouble's words semibold), its
/// line's height.
pub const SMALL_PX: f64 = 6.9;
pub const SMALL_H: f64 = 15.5;

/// How wide a letter is, in digits: the page's fonts are not one width, and
/// a name in capitals ran out of its box (24.12.2026). By class, each the
/// widest of its letters in Noto Sans and Arial, bold.
fn digits(c: char) -> f64 {
    match c {
        'i' | 'j' | 'l' | '.' | ',' | '\'' | ' ' => 0.55,
        ':' | ';' | '!' => 0.6,
        'f' | 't' | 'r' | 'I' | '-' | '(' | ')' | '/' | '[' | ']' | '\u{b7}' => 0.8,
        '"' | '|' => 0.97,
        'm' | 'w' | 'M' | 'W' | '%' | '@' | '\u{2192}' | '\u{21bb}' | '\u{2026}' => 1.8,
        'N' | 'O' | 'G' | 'Q' => 1.43,
        '&' | '\u{10f}' => 1.32,
        c if c.is_uppercase() => 1.34,
        c if c.is_ascii_digit() => 1.0,
        _ => 1.15,
    }
}

/// How wide `text` is, a digit being `digit_px`: never less than drawn.
pub fn width(text: &str, digit_px: f64) -> f64 {
    text.chars().map(digits).sum::<f64>() * digit_px
}

/// The same for small text in the regular weight (an address, a page): its
/// letters are narrower than bold ones, its digits as wide.
pub fn plain_width(text: &str) -> f64 {
    let one = |c: char| digits(c) * if c.is_alphabetic() { 0.9 } else { 1.0 };
    text.chars().map(one).sum::<f64>() * SMALL_PX
}

/// `text` in lines of at most `room`, whole: a line ends at a space, else
/// after a sign inside a long word (a name's `-`, an address's `.` or
/// `/`), else where the room ends. Always at least one line.
pub fn wrap(text: &str, room: f64, digit_px: f64) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest: Vec<char> = text.trim().chars().collect();
    loop {
        // How many letters fit, four at least.
        let mut w = 0.0;
        let max = rest
            .iter()
            .take_while(|&&c| {
                w += digits(c) * digit_px;
                w <= room
            })
            .count()
            .max(4);
        if rest.len() <= max {
            break;
        }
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
            // By the letters' own widths (a digit is 8.58).
            ("NOGQ", 48.2),
            ("huňú", 39.4),
            ("R&D…", 48.2),
            ("a: b; c!", 53.4),
        ] {
            let est = width(t, NAME_PX * 15.0 / 16.0);
            assert!(est >= px && est <= px * 1.2, "{t}: {est} for {px}");
        }
    }

    #[test]
    fn a_small_plain_text_is_as_wide_as_its_letters() {
        // Drawn at 12 px in the regular weight, in px (25.12.2026).
        for (t, px) in [
            ("fohmixer · fohmixer.newlevel.media", 199.9),
            ("Companion · companion-snv.lan:8000", 212.0),
            ("AbleSet · fohabl.lan", 108.5),
            ("stage-rack-tascam-snv.lan · 10.77.7.16", 212.9),
            ("0000000000", 68.6),
        ] {
            let est = plain_width(t);
            assert!(est >= px && est <= px * 1.15, "{t}: {est} for {px}");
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
