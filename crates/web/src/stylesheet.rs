//! `public/style.css` goes out as it is written: no build step reads it, and
//! a browser drops a rule it cannot parse without a word. One `}` too many
//! took the rule after it, every panel's frame, from 21.11.2026 to
//! 20.12.2026 (#259).

#[cfg(test)]
mod tests {
    const CSS: &str = include_str!("../public/style.css");

    /// The first line whose `}` closes nothing, else the line of a `{` never
    /// closed; comments and quoted text aside.
    fn unbalanced(css: &str) -> Option<usize> {
        let mut open: Vec<usize> = Vec::new();
        let mut line = 1;
        let mut quote = None;
        let mut rest = css.chars().peekable();
        while let Some(c) = rest.next() {
            match (c, quote) {
                ('\n', _) => line += 1,
                ('\\', Some(_)) => {
                    rest.next();
                }
                (c, Some(q)) if c == q => quote = None,
                (_, Some(_)) => {}
                ('"' | '\'', None) => quote = Some(c),
                ('/', None) if rest.peek() == Some(&'*') => {
                    rest.next();
                    let mut last = ' ';
                    for c in rest.by_ref() {
                        line += usize::from(c == '\n');
                        if (last, c) == ('*', '/') {
                            break;
                        }
                        last = c;
                    }
                }
                ('{', None) => open.push(line),
                ('}', None) if open.pop().is_none() => return Some(line),
                _ => {}
            }
        }
        open.pop()
    }

    #[test]
    fn the_stylesheets_braces_balance_at_every_point() {
        assert_eq!(unbalanced(CSS), None, "style.css: the line of the brace");
    }

    #[test]
    fn a_brace_too_many_or_too_few_is_found_at_its_line() {
        assert_eq!(unbalanced("a { b: c; }\n@media x { a { b: c; } }"), None);
        assert_eq!(unbalanced("a { b: c; }\n}\nd { e: f; }"), Some(2));
        assert_eq!(unbalanced("a { b: c; }\n@media x {\na { b: c; }"), Some(2));
        // One too many in one place and one too few in another add up.
        assert_eq!(unbalanced("a { b: c; }\n}\nd {"), Some(2));
        assert_eq!(unbalanced("/* }\n{ */ a { content: \"}\\\"}\"; }"), None);
    }
}
