//! Card text: a small Markdown subset. `# ` starts a heading line, other lines
//! are body text, a blank line leaves a gap, `**bold**` works inline. Anything
//! else is shown as written. Lines containing Arabic are drawn as one plain run
//! (the Arabic font has one weight), so their `**` markers are just dropped.

#[derive(Debug, PartialEq)]
pub struct Line {
    pub heading: bool,
    /// A blank line came before this one.
    pub gap: bool,
    /// (text, bold)
    pub runs: Vec<(String, bool)>,
}

pub fn parse(s: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut gap = false;
    for l in s.lines() {
        let l = l.trim_end();
        if l.trim().is_empty() {
            gap = !out.is_empty();
            continue;
        }
        let (heading, text) = match l.strip_prefix("# ") {
            Some(t) => (true, t.trim_start()),
            None => (false, l),
        };
        let runs = if text.chars().any(crate::arabic::is_arabic) {
            vec![(text.replace("**", ""), false)]
        } else {
            bold_runs(text)
        };
        out.push(Line { heading, gap, runs });
        gap = false;
    }
    out
}

fn bold_runs(s: &str) -> Vec<(String, bool)> {
    let parts: Vec<&str> = s.split("**").collect();
    let markers = parts.len() - 1;
    let mut runs: Vec<(String, bool)> = Vec::new();
    let mut bold = false;
    let mut push = |t: &str, bold: bool| match runs.last_mut() {
        _ if t.is_empty() => {}
        Some(last) if last.1 == bold => last.0.push_str(t),
        _ => runs.push((t.to_string(), bold)),
    };
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            if markers % 2 == 1 && i == markers {
                push("**", bold); // the last marker has no partner: literal
            } else {
                bold = !bold;
            }
        }
        push(p, bold);
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(t: &str, b: bool) -> (String, bool) {
        (t.to_string(), b)
    }

    #[test]
    fn lines_headings_gaps() {
        let l = parse("\n# 你好\nnǐ hǎo\n\n\nexample\n");
        assert_eq!(l.len(), 3);
        assert!(l[0].heading && !l[0].gap && l[0].runs == vec![r("你好", false)]);
        assert!(!l[1].heading && !l[1].gap);
        assert!(!l[2].heading && l[2].gap);
        assert!(!parse("#nospace")[0].heading);
        assert!(!parse("## two")[0].heading);
    }

    #[test]
    fn bold() {
        assert_eq!(parse("**new** word")[0].runs, vec![r("new", true), r(" word", false)]);
        assert_eq!(parse("a **b** c **d")[0].runs, vec![r("a ", false), r("b", true), r(" c **d", false)]);
        assert_eq!(parse("**")[0].runs, vec![r("**", false)]);
        assert_eq!(parse("x **y**")[0].runs, vec![r("x ", false), r("y", true)]);
    }

    #[test]
    fn arabic_is_plain() {
        assert_eq!(parse("# **مرحبا** hi")[0].runs, vec![r("مرحبا hi", false)]);
    }
}
