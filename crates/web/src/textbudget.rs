//! The pages show state, values and actions, not standing explanations
//! (#192, owner 6.12.2026: "extremne vela informacii ktore isto nikto
//! nebude nikdy citat"). An explanation that helps is a hover (`title`) on
//! the element it explains. This test counts the long sentences the page
//! code can put on screen (outside a `title`, a comment or a test) and
//! fails when there are more than the confirm dialogs and warnings that
//! need them. A hover passed on to a `title` elsewhere (a tile's, a
//! label's) is a `const …_HOVER: &str`: its line and the next are skipped.

#[cfg(test)]
mod tests {
    /// The page code, as compiled.
    const SOURCES: &[(&str, &str)] = &[
        ("carriage.rs", include_str!("carriage.rs")),
        ("changes.rs", include_str!("changes.rs")),
        ("clock.rs", include_str!("clock.rs")),
        ("devlist.rs", include_str!("devlist.rs")),
        ("far.rs", include_str!("far.rs")),
        ("flows.rs", include_str!("flows.rs")),
        ("hist.rs", include_str!("hist.rs")),
        ("lat.rs", include_str!("lat.rs")),
        ("main.rs", include_str!("main.rs")),
        ("map.rs", include_str!("map.rs")),
        ("mapdetail.rs", include_str!("mapdetail.rs")),
        ("mapdetail/actions.rs", include_str!("mapdetail/actions.rs")),
        ("mapdetail/figures.rs", include_str!("mapdetail/figures.rs")),
        ("mapdetail/rows.rs", include_str!("mapdetail/rows.rs")),
        ("mapdetail/tables.rs", include_str!("mapdetail/tables.rs")),
        ("mapdetail/words.rs", include_str!("mapdetail/words.rs")),
        ("mappage.rs", include_str!("mappage.rs")),
        ("matrix.rs", include_str!("matrix.rs")),
        ("mdns.rs", include_str!("mdns.rs")),
        ("menu.rs", include_str!("menu.rs")),
        ("mtr.rs", include_str!("mtr.rs")),
        ("net.rs", include_str!("net.rs")),
        ("netcfg.rs", include_str!("netcfg.rs")),
        ("pages.rs", include_str!("pages.rs")),
        ("panelmeters.rs", include_str!("panelmeters.rs")),
        ("parts.rs", include_str!("parts.rs")),
        ("rename.rs", include_str!("rename.rs")),
        ("renamed.rs", include_str!("renamed.rs")),
        ("resend.rs", include_str!("resend.rs")),
        ("samename.rs", include_str!("samename.rs")),
        ("scenes.rs", include_str!("scenes.rs")),
        ("services.rs", include_str!("services.rs")),
        ("settings.rs", include_str!("settings.rs")),
        ("svcform.rs", include_str!("svcform.rs")),
        ("svcpanel.rs", include_str!("svcpanel.rs")),
        ("switches.rs", include_str!("switches.rs")),
        ("swpage.rs", include_str!("swpage.rs")),
    ];

    /// Confirm dialogs (what will change) and warnings about a change
    /// (the Map panel's files are read too since #224: its "Forget" and
    /// "Leave out" confirms count).
    const BUDGET: usize = 13;

    /// The string literals of `line` that read as a sentence of 60
    /// characters or more.
    fn long(line: &str) -> Vec<String> {
        line.split('"')
            .skip(1)
            .step_by(2)
            .filter(|lit| {
                lit.starts_with(|c: char| c.is_ascii_uppercase())
                    && lit.chars().count() >= 60
                    && lit
                        .split(' ')
                        .filter(|w| w.len() >= 3 && w.chars().all(|c| c.is_ascii_alphabetic()))
                        .count()
                        >= 5
            })
            .map(str::to_owned)
            .collect()
    }

    fn standing() -> Vec<String> {
        let mut out = Vec::new();
        for (file, text) in SOURCES {
            let code = text.split("#[cfg(test)]").next().unwrap_or("");
            let mut hover = false;
            for line in code.lines() {
                let t = line.trim_start();
                // A hover's const: its text may stand on the next line.
                let was = std::mem::replace(&mut hover, t.contains("_HOVER: &str"));
                if t.starts_with("//") || t.contains("title=") || hover || was {
                    continue;
                }
                out.extend(long(line).into_iter().map(|l| format!("{file}: {l}")));
            }
        }
        out
    }

    #[test]
    fn the_pages_carry_no_more_long_sentences_than_their_confirms_need() {
        let found = standing();
        assert!(
            found.len() <= BUDGET,
            "{} long sentences on the pages (budget {BUDGET}); make it a hover (`title`) or a few words:\n{}",
            found.len(),
            found.join("\n")
        );
    }

    #[test]
    fn a_long_sentence_is_counted_and_a_short_one_is_not() {
        assert_eq!(
            long(
                r#"<p>"Every device. A click shows its detail below, with its chart and more."</p>"#
            )
            .len(),
            1
        );
        assert!(long(r#"<p>"No changes yet."</p>"#).is_empty());
        assert!(
            long(r#"x = "M3 4h6v5H3zM15 4h6v5h-6zM9 15h6v5H9zM9 6.5h6M6 9v3.5a2 2 0 0 0 2 2h1";"#)
                .is_empty()
        );
    }
}
