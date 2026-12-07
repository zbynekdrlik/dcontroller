//! Every control is counted (#200): `usage.rs` records a use by the
//! control's `data-testid`, so an interactive element without one would go
//! uncounted. This test reads the page code and fails on an interactive
//! element (a standard control, or any element with an event handler) that
//! has no `data-testid`, and on an element whose own click handler makes it
//! a control (a row, a cell, a schema) without `data-use`, the mark the
//! recorder looks for.

#[cfg(test)]
mod tests {
    /// Tags that are controls by themselves.
    const CONTROLS: &[&str] = &[
        "button", "a", "input", "select", "textarea", "summary", "details",
    ];
    /// Handlers that make any element a control.
    const HANDLERS: &[&str] = &[
        "on:click",
        "on:change",
        "on:input",
        "on:submit",
        "on:dblclick",
        "on:keydown",
    ];

    /// Each `<tag …>` opening in `code`: its tag, the text up to its `>`
    /// (Rust braces and strings inside it skipped) and its line.
    fn openings(code: &str) -> Vec<(String, String, usize)> {
        let b = code.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i + 1 < b.len() {
            if b[i] == b'<' && b[i + 1].is_ascii_lowercase() {
                let mut j = i + 1;
                while j < b.len() && b[j].is_ascii_alphanumeric() {
                    j += 1;
                }
                if j < b.len() && matches!(b[j], b' ' | b'\n' | b'>' | b'/') {
                    let tag = &code[i + 1..j];
                    let (mut depth, mut quoted) = (0i32, false);
                    let mut k = j;
                    while k < b.len() {
                        let c = b[k];
                        if quoted {
                            if c == b'\\' {
                                k += 1;
                            } else if c == b'"' {
                                quoted = false;
                            }
                        } else if c == b'"' {
                            quoted = true;
                        } else if c == b'{' || c == b'(' {
                            depth += 1;
                        } else if c == b'}' || c == b')' {
                            depth -= 1;
                        } else if c == b'>' && depth <= 0 {
                            break;
                        }
                        k += 1;
                    }
                    let end = k.min(b.len() - 1);
                    let line = code[..i].matches('\n').count() + 1;
                    out.push((tag.to_owned(), code[i..=end].to_owned(), line));
                    i = j;
                    continue;
                }
            }
            i += 1;
        }
        out
    }

    /// What is wrong with the page code `code` of `file`.
    fn uncounted(file: &str, code: &str) -> Vec<String> {
        let code = code.split("#[cfg(test)]").next().unwrap_or("");
        let mut out = Vec::new();
        for (tag, body, line) in openings(code) {
            let handled = HANDLERS.iter().any(|h| body.contains(h));
            let control = CONTROLS.contains(&tag.as_str());
            if !(control || handled) {
                continue;
            }
            let short: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = short.chars().take(90).collect();
            if !body.contains("data-testid") {
                out.push(format!("{file}:{line}: no data-testid: {short}"));
            } else if handled && !control && !body.contains("data-use") {
                out.push(format!("{file}:{line}: no data-use: {short}"));
            }
        }
        out
    }

    #[test]
    fn every_control_on_the_pages_has_a_testid_so_its_use_is_counted() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let mut found = Vec::new();
        let mut files = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "rs") {
                files += 1;
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                found.extend(uncounted(&name, &std::fs::read_to_string(&p).unwrap()));
            }
        }
        assert!(files > 20, "{files} files read from {dir}");
        assert!(
            found.is_empty(),
            "{} controls the usage record cannot name (#200):\n{}",
            found.len(),
            found.join("\n")
        );
    }

    #[test]
    fn the_check_finds_a_control_without_a_testid() {
        let code = r##"
            view! {
                <p class="x">"text"</p>
                <button data-testid="ok" on:click=move |_| a.set(1)>"Ok"</button>
                <button class=move || if b { "seg" } else { "x" } on:click=go>"No"</button>
                <a href=format!("#{}", x)>"link"</a>
                <tr class="click" data-testid="row" on:click=go>
                <div class="scrim" on:click=close>
                <td data-testid="cell" data-use="1" on:click=go>
            }
            #[cfg(test)]
            <button>"in a test"</button>
        "##;
        let got = uncounted("x.rs", code);
        assert_eq!(got.len(), 4, "{got:#?}");
        assert!(
            got[0].starts_with("x.rs:5: no data-testid: <button class="),
            "{}",
            got[0]
        );
        assert!(
            got[1].starts_with("x.rs:6: no data-testid: <a href"),
            "{}",
            got[1]
        );
        assert!(got[2].starts_with("x.rs:7: no data-use: <tr"), "{}", got[2]);
        assert!(
            got[3].starts_with("x.rs:8: no data-testid: <div"),
            "{}",
            got[3]
        );
    }
}
