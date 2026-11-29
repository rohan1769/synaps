//! Note templates with variables (FR-24). Pure: no I/O.
//!
//! Placeholders (compatible with Obsidian's core Templates plugin):
//! * `{{title}}`, `{{date}}` (YYYY-MM-DD), `{{time}}` (HH:mm), `{{weekday}}`
//! * `{{date:FORMAT}}` / `{{time:FORMAT}}` with moment-style tokens: `YYYY YY MMMM MMM MM M DD D
//!   dddd ddd HH H mm`; text in `[brackets]` is literal (`{{date:[Week of] D MMM}}`).
//! * `{{prompt:Question}}` or `{{prompt:Question|default}}`: asked once per distinct question
//!   before the note is created.
//!
//! Anything else in `{{ }}` is left untouched, so other plugins' syntax survives.
//! Values placed in the frontmatter are YAML-escaped, and the result is checked: a template
//! never produces a note with broken properties.

use synapse_core::Date;

use crate::frontmatter;

/// The values every template can use.
#[derive(Debug, Clone)]
pub struct TemplateVars {
    pub title: String,
    pub date: Date,
    /// `HH:MM` (local).
    pub time: String,
    /// Localised weekday name for `{{weekday}}`.
    pub weekday: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub question: String,
    pub default: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    #[error(
        "the template's properties are not valid YAML after filling in the values ({0}); check the quotes around placeholders in its frontmatter"
    )]
    InvalidFrontmatter(String),
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Every `{{…}}` placeholder: (byte start, byte end, inner text trimmed).
fn placeholders(text: &str) -> Vec<(usize, usize, &str)> {
    let mut out = vec![];
    let mut i = 0;
    while let Some(open) = text[i..].find("{{") {
        let start = i + open;
        let Some(close) = text[start + 2..].find("}}") else { break };
        let end = start + 2 + close + 2;
        let inner = &text[start + 2..end - 2];
        if !inner.contains('\n') {
            out.push((start, end, inner.trim()));
        }
        i = end;
    }
    out
}

fn parse_prompt(inner: &str) -> Option<Prompt> {
    let rest = inner.strip_prefix("prompt:")?;
    let (q, d) = match rest.split_once('|') {
        Some((q, d)) => (q.trim(), Some(d.trim().to_owned())),
        None => (rest.trim(), None),
    };
    (!q.is_empty()).then(|| Prompt { question: q.to_owned(), default: d })
}

/// The questions a template asks, in order of first appearance (each once).
pub fn prompts(template: &str) -> Vec<Prompt> {
    let mut out: Vec<Prompt> = vec![];
    for (_, _, inner) in placeholders(template) {
        if let Some(p) = parse_prompt(inner)
            && !out.iter().any(|o| o.question == p.question)
        {
            out.push(p);
        }
    }
    out
}

/// Format a date/time with moment-style tokens.
pub fn format_date(fmt: &str, date: Date, time: &str) -> String {
    let (hh, mm) = time.split_once(':').unwrap_or(("00", "00"));
    let h: u32 = hh.parse().unwrap_or(0);
    const TOKENS: [&str; 13] = ["YYYY", "YY", "MMMM", "MMM", "MM", "M", "DD", "D", "dddd", "ddd", "HH", "H", "mm"];
    let mut out = String::new();
    let mut rest = fmt;
    while !rest.is_empty() {
        if let Some(lit) = rest.strip_prefix('[') {
            let end = lit.find(']').unwrap_or(lit.len());
            out.push_str(&lit[..end]);
            rest = lit.get(end + 1..).unwrap_or("");
            continue;
        }
        if let Some(tok) = TOKENS.iter().find(|t| rest.starts_with(**t)) {
            let month = MONTHS[(date.month - 1) as usize];
            let day = DAYS[date.weekday() as usize];
            out.push_str(&match *tok {
                "YYYY" => format!("{:04}", date.year),
                "YY" => format!("{:02}", date.year.rem_euclid(100)),
                "MMMM" => month.to_owned(),
                "MMM" => month[..3].to_owned(),
                "MM" => format!("{:02}", date.month),
                "M" => date.month.to_string(),
                "DD" => format!("{:02}", date.day),
                "D" => date.day.to_string(),
                "dddd" => day.to_owned(),
                "ddd" => day[..3].to_owned(),
                "HH" => format!("{h:02}"),
                "H" => h.to_string(),
                _ => format!("{:0>2}", mm), // "mm"
            });
            rest = &rest[tok.len()..];
            continue;
        }
        let c = rest.chars().next().expect("non-empty");
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// YAML-safe form of `value` for a placeholder in the frontmatter, given the quote character
/// (if any) that directly precedes the placeholder in the template.
fn yaml_value(value: &str, quote: Option<char>) -> String {
    let v = value.replace(['\n', '\r'], " ");
    match quote {
        Some('"') => v.replace('\\', "\\\\").replace('"', "\\\""),
        Some('\'') => v.replace('\'', "''"),
        _ => {
            let needs = v.is_empty()
                || v.contains(": ")
                || v.contains(" #")
                || v.ends_with(':')
                || v.starts_with(|c: char| "-?:,[]{}#&*!|>'\"%@`".contains(c))
                || v != v.trim();
            if needs && !v.is_empty() { format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"")) } else { v }
        }
    }
}

/// Fill a template. `answers` are (question, value) pairs for its prompts; a missing answer
/// falls back to the prompt's default, else empty.
pub fn render(template: &str, vars: &TemplateVars, answers: &[(String, String)]) -> Result<String, TemplateError> {
    let body_start = template.len() - frontmatter::split(template).body.len();
    let has_fm = body_start > 0;
    let mut out = String::with_capacity(template.len() + 64);
    let mut last = 0;
    for (start, end, inner) in placeholders(template) {
        let value = if inner == "title" {
            Some(vars.title.clone())
        } else if inner == "date" {
            Some(vars.date.to_string())
        } else if inner == "time" {
            Some(vars.time.clone())
        } else if inner == "weekday" {
            Some(vars.weekday.clone())
        } else if let Some(fmt) = inner.strip_prefix("date:").or_else(|| inner.strip_prefix("time:")) {
            Some(format_date(fmt.trim(), vars.date, &vars.time))
        } else if let Some(p) = parse_prompt(inner) {
            let answer = answers.iter().find(|(q, _)| *q == p.question).map(|(_, a)| a.clone());
            Some(answer.or(p.default).unwrap_or_default())
        } else {
            None // not ours: keep as written
        };
        out.push_str(&template[last..start]);
        match value {
            Some(v) if has_fm && start < body_start => {
                let quote = template[..start].chars().next_back().filter(|c| *c == '"' || *c == '\'');
                out.push_str(&yaml_value(&v, quote));
            }
            Some(v) => out.push_str(&v),
            None => out.push_str(&template[start..end]),
        }
        last = end;
    }
    out.push_str(&template[last..]);
    if has_fm
        && let Some(fm) = frontmatter::split(&out).frontmatter
        && let Some(e) = fm.error
    {
        return Err(TemplateError::InvalidFrontmatter(e));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> TemplateVars {
        TemplateVars {
            title: "Kick-off: Synapse".into(),
            date: Date::parse("2026-03-07").unwrap(),
            time: "09:05".into(),
            weekday: "Saturday".into(),
        }
    }

    #[test]
    fn variables_and_formats() {
        let t = "# {{title}}\n{{date}} {{time}} {{weekday}}\n{{date:dddd, D MMMM YYYY}} · {{date:[Week of] DD/MM/YY}} · {{time:H:mm}}\n{{ date:MMM }}";
        assert_eq!(
            render(t, &vars(), &[]).unwrap(),
            "# Kick-off: Synapse\n2026-03-07 09:05 Saturday\nSaturday, 7 March 2026 · Week of 07/03/26 · 9:05\nMar"
        );
    }

    #[test]
    fn prompts_are_listed_once_and_filled_with_answers_or_defaults() {
        let t = "Goal: {{prompt:Objective}}\nStatus {{prompt:Status|active}}\nAgain {{prompt:Objective}}\n{{prompt:Owner}}.";
        assert_eq!(
            prompts(t),
            [
                Prompt { question: "Objective".into(), default: None },
                Prompt { question: "Status".into(), default: Some("active".into()) },
                Prompt { question: "Owner".into(), default: None },
            ]
        );
        let out = render(t, &vars(), &[("Objective".into(), "Ship M2".into())]).unwrap();
        assert_eq!(out, "Goal: Ship M2\nStatus active\nAgain Ship M2\n.");
    }

    #[test]
    fn unknown_placeholders_survive() {
        let t = "{{tp.file.title}} {{unknown}} {{ broken\n}}";
        assert_eq!(render(t, &vars(), &[]).unwrap(), t);
    }

    #[test]
    fn frontmatter_values_are_yaml_escaped() {
        let t = "---\ntitle: {{title}}\nquoted: \"{{prompt:Q}}\"\nsingle: '{{prompt:S}}'\ntags: [meeting]\n---\n# {{title}}\n";
        let answers = [("Q".to_owned(), "say \"hi\"\nnow".to_owned()), ("S".to_owned(), "it's".to_owned())];
        let out = render(t, &vars(), &answers).unwrap();
        let fm = frontmatter::split(&out).frontmatter.unwrap();
        let v = fm.values.unwrap();
        assert_eq!(v["title"], "Kick-off: Synapse");
        assert_eq!(v["quoted"], "say \"hi\" now");
        assert_eq!(v["single"], "it's");
        assert!(out.ends_with("# Kick-off: Synapse\n"), "body keeps the raw title");
    }

    #[test]
    fn a_template_with_broken_yaml_is_refused() {
        let t = "---\nlist: [{{prompt:Items}}\n---\nbody\n";
        assert!(matches!(render(t, &vars(), &[]), Err(TemplateError::InvalidFrontmatter(_))));
    }
}
