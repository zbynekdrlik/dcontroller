//! The pages show state, values and actions, not standing explanations
//! (#192, owner 6.12.2026: "extremne vela informacii ktore isto nikto
//! nebude nikdy citat"). An explanation that helps is a hover (`title`) on
//! the element it explains. This test counts the long sentences the page
//! code can put on screen (outside a `title`, a comment or a test) and
//! fails when there are more than the confirm dialogs and warnings that
//! need them. A hover passed on to a `title` elsewhere (a tile's, a
//! label's) is a `const` (or `static`) `…_HOVER: &str`: its text is skipped (on its line,
//! or on the next when it stands there), and a second test fails when such
//! a const is shown as standing text (`{…_HOVER}` in a view).

#[cfg(test)]
mod tests {
    /// The page code, as compiled.
    const SOURCES: &[(&str, &str)] = &[
        ("alarms.rs", include_str!("alarms.rs")),
        ("carriage.rs", include_str!("carriage.rs")),
        ("changelog.rs", include_str!("changelog.rs")),
        ("changes.rs", include_str!("changes.rs")),
        ("clock.rs", include_str!("clock.rs")),
        ("devlist.rs", include_str!("devlist.rs")),
        ("events.rs", include_str!("events.rs")),
        ("far.rs", include_str!("far.rs")),
        ("flows.rs", include_str!("flows.rs")),
        ("hist.rs", include_str!("hist.rs")),
        ("lamps.rs", include_str!("lamps.rs")),
        ("lat.rs", include_str!("lat.rs")),
        ("lipsync.rs", include_str!("lipsync.rs")),
        ("locks.rs", include_str!("locks.rs")),
        ("machine.rs", include_str!("machine.rs")),
        ("main.rs", include_str!("main.rs")),
        ("map.rs", include_str!("map.rs")),
        ("map/problems.rs", include_str!("map/problems.rs")),
        ("mapdetail.rs", include_str!("mapdetail.rs")),
        ("mapdetail/actions.rs", include_str!("mapdetail/actions.rs")),
        ("mapdetail/figures.rs", include_str!("mapdetail/figures.rs")),
        ("mapdetail/rows.rs", include_str!("mapdetail/rows.rs")),
        ("mapdetail/tables.rs", include_str!("mapdetail/tables.rs")),
        ("mapdetail/words.rs", include_str!("mapdetail/words.rs")),
        ("mappage.rs", include_str!("mappage.rs")),
        ("mapshow.rs", include_str!("mapshow.rs")),
        ("mapstrip.rs", include_str!("mapstrip.rs")),
        ("matrix.rs", include_str!("matrix.rs")),
        ("mdns.rs", include_str!("mdns.rs")),
        ("mdnshub.rs", include_str!("mdnshub.rs")),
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
        ("rigtest.rs", include_str!("rigtest.rs")),
        ("samename.rs", include_str!("samename.rs")),
        ("scenes.rs", include_str!("scenes.rs")),
        ("scenes/settings.rs", include_str!("scenes/settings.rs")),
        ("services.rs", include_str!("services.rs")),
        ("settings.rs", include_str!("settings.rs")),
        ("svcform.rs", include_str!("svcform.rs")),
        ("svcpanel.rs", include_str!("svcpanel.rs")),
        ("svcswitch.rs", include_str!("svcswitch.rs")),
        ("switches.rs", include_str!("switches.rs")),
        ("swpage.rs", include_str!("swpage.rs")),
        ("tally.rs", include_str!("tally.rs")),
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

    /// The long sentences of one file's page code (`file` names them).
    fn standing_in(file: &str, text: &str) -> Vec<String> {
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        let mut out = Vec::new();
        let mut next = false;
        for line in code.lines() {
            let t = line.trim_start();
            // A hover's const; its text on the next line when this one
            // does not hold it.
            let hover = t.contains("_HOVER: &str");
            let was = std::mem::replace(&mut next, hover && !t.contains("\";"));
            if t.starts_with("//") || t.contains("title=") || hover || was {
                continue;
            }
            out.extend(long(line).into_iter().map(|l| format!("{file}: {l}")));
        }
        out
    }

    fn standing() -> Vec<String> {
        SOURCES
            .iter()
            .flat_map(|(file, text)| standing_in(file, text))
            .collect()
    }

    /// The names of the hover consts and statics of `code`: the
    /// identifier ending in `_HOVER` before `: &str` (the lines
    /// `standing_in` skips).
    fn hover_names(code: &str) -> Vec<&str> {
        code.lines()
            .filter(|l| l.contains(": &str"))
            .filter_map(|l| l.split(": &str").next())
            .filter_map(|head| head.split_whitespace().last())
            .filter(|n| n.ends_with("_HOVER"))
            .collect()
    }

    /// The bodies of `code`'s `view! { … }` calls (braces balanced, string
    /// literals skipped).
    fn views(code: &str) -> Vec<&str> {
        let b = code.as_bytes();
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(at) = code[from..].find("view! {") {
            let start = from + at + "view! {".len();
            let (mut depth, mut quoted, mut end) = (1usize, false, b.len());
            let mut k = start;
            while k < b.len() {
                match b[k] {
                    b'\\' if quoted => k += 1,
                    b'"' => quoted = !quoted,
                    b'{' if !quoted => depth += 1,
                    b'}' if !quoted => {
                        depth -= 1;
                        if depth == 0 {
                            end = k;
                            break;
                        }
                    }
                    _ => {}
                }
                k += 1;
            }
            out.push(&code[start..end]);
            from = end;
        }
        out
    }

    /// The hover consts that `text` shows as standing text: a `{…}` child
    /// of a `view!` holding the name (`{X_HOVER}`, `{ X_HOVER.to_owned() }`,
    /// `{move || X_HOVER}`); never `title={X_HOVER}`, nor a Rust block
    /// outside a view.
    fn hover_shown(text: &str) -> Vec<String> {
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        let bodies = views(code);
        hover_names(code)
            .into_iter()
            .filter(|n| {
                bodies.iter().any(|v| {
                    v.match_indices('{').any(|(i, _)| {
                        if v[..i].trim_end().ends_with('=') {
                            return false;
                        }
                        let rest = v[i + 1..].trim_start();
                        let rest = rest.strip_prefix("move ||").map_or(rest, str::trim_start);
                        rest.strip_prefix(n).is_some_and(|r| {
                            !r.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                        })
                    })
                })
            })
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn a_hover_const_is_never_shown_as_standing_text() {
        for (file, text) in SOURCES {
            assert_eq!(
                hover_shown(text),
                Vec::<String>::new(),
                "{file}: a hover shown as text"
            );
        }
    }

    #[test]
    fn a_hover_const_is_skipped_and_only_it() {
        let one = "const A_HOVER: &str = \"Lost on the wire, asked again from its source and played in time.\";\n\
                   <p>\"Every device. A click shows its detail below, with its chart and more.\"</p>";
        // The line after a one-line hover is counted.
        assert_eq!(standing_in("f", one).len(), 1);
        let two = "pub(crate) const B_HOVER: &str =\n    \"Lost on the wire at first, then the late original came in time and was played.\";";
        assert!(standing_in("f", two).is_empty());
        // Shown as text in a view in any of its shapes.
        for shape in [
            "<p>{A_HOVER}</p>",
            "<p>{ A_HOVER.to_owned() }</p>",
            "<p>{move || A_HOVER}</p>",
        ] {
            let code = format!("{one}\nview! {{ {shape} }}");
            assert_eq!(hover_shown(&code), ["A_HOVER"], "{shape}");
        }
        assert_eq!(
            hover_shown(&format!("{two}\nview! {{ <p>{{B_HOVER}}</p> }}")),
            ["B_HOVER"]
        );
        // A title, another name and a Rust block outside a view are no text.
        let quiet = format!(
            "{one}\nfn f(c: bool) -> &'static str {{ if c {{ A_HOVER }} else {{ A_HOVER }} }}\n\
             view! {{ <b title={{A_HOVER}}>{{A_HOVERS}}</b> <i title=A_HOVER>\"x\"</i> }}"
        );
        assert!(hover_shown(&quiet).is_empty(), "{quiet}");
        // A view's body ends at its own closing brace: a brace in a string,
        // an escaped quote, a nested block do not end it; past it, a Rust
        // block is no text.
        for body in [
            r#"<p>"}"</p> <p>{A_HOVER}</p>"#,
            r#"<p>"\"}"</p> <p>{A_HOVER}</p>"#,
            r#"<p class={c}>"x"</p> <p>{A_HOVER}</p>"#,
        ] {
            let code = format!("{one}\nview! {{ {body} }}");
            assert_eq!(hover_shown(&code), ["A_HOVER"], "{body}");
        }
        let after = format!(
            "{one}\nview! {{ <p class={{c}}>\"x\"</p> }} fn g(c: bool) -> &'static str {{ if c {{ A_HOVER }} else {{ A_HOVER }} }}"
        );
        assert!(hover_shown(&after).is_empty(), "{after}");
        // A static hover is skipped and checked as a const is.
        let st = "static C_HOVER: &str = \"Lost on the wire, asked again from its source and played in time.\";";
        assert!(standing_in("f", st).is_empty());
        assert_eq!(
            hover_shown(&format!("{st}\nview! {{ <p>{{C_HOVER}}</p> }}")),
            ["C_HOVER"]
        );
    }

    #[test]
    fn every_page_module_is_read() {
        let src = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        let (mut dirs, mut files) = (vec![src.clone()], Vec::new());
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    files.push(p);
                }
            }
        }
        for p in files {
            let name = p
                .strip_prefix(&src)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let code = std::fs::read_to_string(&p).unwrap();
            let page = code
                .split("#[cfg(test)]")
                .next()
                .unwrap_or("")
                .contains("view!");
            assert!(
                !page || SOURCES.iter().any(|(f, _)| *f == name),
                "{name} draws a page part: add it to SOURCES"
            );
        }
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
