//! A bug, drafted from a failed row.

use crate::error::{Error, Result};

/// OpenProject limits a work package subject to 1-255 characters.
pub const SUBJECT_MAX: usize = 255;
/// Longest block of tester text (steps, expected, actual) kept in the description.
const BLOCK_MAX: usize = 10_000;

/// Everything Quack knows about a failed row. All text fields may be empty
/// except `row_id`; empty ones are left out of the description.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BugDraft {
    /// The row's ID (`TC-12`). Starts the subject, so duplicates can be found.
    pub row_id: String,
    /// The row's scenario or title.
    pub scenario: String,
    pub steps: String,
    pub expected: String,
    /// What actually happened: the tester's notes.
    pub actual: String,
    /// The recorded result; "Fail" when empty.
    pub result: String,
    pub environment: String,
    pub build: String,
    pub run_id: String,
    pub tester: String,
    /// Sheet file name, and worksheet (tab) name.
    pub sheet: String,
    pub tab: String,
    /// Path of a screenshot (or other file) to attach once the bug exists.
    pub attachment: Option<String>,
}

/// The subject prefix every bug from a row starts with: `"<row id>:"`.
pub fn subject_prefix(row_id: &str) -> String {
    format!("{}:", one_line(row_id))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cap(s: String, max: usize) -> String {
    if s.chars().count() <= max {
        return s;
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

/// Tester text as a markdown block: trimmed, `\n` line ends, and a hard line
/// break after each line so single newlines survive rendering.
fn block(s: &str) -> String {
    let text = s.replace("\r\n", "\n").replace('\r', "\n");
    let text = cap(text.trim().to_string(), BLOCK_MAX);
    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len().saturating_sub(1);
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let l = l.trim_end();
            if i == last || l.is_empty() || lines[i + 1].trim().is_empty() { l.to_string() } else { format!("{l}  ") }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl BugDraft {
    pub fn validate(&self) -> Result<()> {
        if one_line(&self.row_id).is_empty() {
            return Err(Error::Config("A bug needs the row's ID (for example TC-12) to start its title.".into()));
        }
        Ok(())
    }

    /// `"<row id>: <scenario>"`, on one line, at most [`SUBJECT_MAX`] characters.
    pub fn subject(&self) -> String {
        let scenario = one_line(&self.scenario);
        let scenario = if scenario.is_empty() { "failed test case".to_string() } else { scenario };
        cap(format!("{} {scenario}", subject_prefix(&self.row_id)), SUBJECT_MAX)
    }

    /// The description, in markdown: Steps, Expected, Actual, Result, then where it happened.
    pub fn description(&self) -> String {
        let mut out = String::new();
        for (title, text) in [("Steps", &self.steps), ("Expected", &self.expected), ("Actual", &self.actual)] {
            let b = block(text);
            if !b.is_empty() {
                out.push_str(&format!("## {title}\n\n{b}\n\n"));
            }
        }
        let result = one_line(&self.result);
        out.push_str(&format!("## Result\n\n{}\n\n", if result.is_empty() { "Fail" } else { &result }));
        let sheet = match (one_line(&self.sheet), one_line(&self.tab)) {
            (s, t) if s.is_empty() && t.is_empty() => String::new(),
            (s, t) if t.is_empty() => s,
            (s, t) if s.is_empty() => format!("tab {t}"),
            (s, t) => format!("{s}, tab {t}"),
        };
        let details = [
            ("Test case", one_line(&self.row_id)),
            ("Sheet", sheet),
            ("Environment", one_line(&self.environment)),
            ("Build", one_line(&self.build)),
            ("Run", one_line(&self.run_id)),
            ("Tester", one_line(&self.tester)),
        ];
        out.push_str("## Where it happened\n\n");
        for (k, v) in details.iter().filter(|(_, v)| !v.is_empty()) {
            out.push_str(&format!("- **{k}:** {v}\n"));
        }
        out.push_str("\n_Filed from Quack._\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> BugDraft {
        BugDraft {
            row_id: "TC-12".into(),
            scenario: "Pay with an expired card".into(),
            steps: "1. Add item\r\n2. Pay with 4000 0000 0000 0069".into(),
            expected: "A clear error".into(),
            actual: "Spinner forever".into(),
            result: "Fail".into(),
            environment: "staging".into(),
            build: "a1b2c3d".into(),
            run_id: "2026-12-15-staging-1".into(),
            tester: "sam".into(),
            sheet: "checkout.xlsx".into(),
            tab: "Payments".into(),
            attachment: None,
        }
    }

    #[test]
    fn subject_is_row_id_colon_scenario() {
        assert_eq!(draft().subject(), "TC-12: Pay with an expired card");
        assert_eq!(subject_prefix(" TC-12 "), "TC-12:");
    }

    #[test]
    fn subject_collapses_lines_and_trims_to_the_limit() {
        let mut d = draft();
        d.scenario = "a\n  b\t c".into();
        assert_eq!(d.subject(), "TC-12: a b c");
        d.scenario = "x".repeat(1000);
        let s = d.subject();
        assert_eq!(s.chars().count(), SUBJECT_MAX);
        assert!(s.starts_with("TC-12: xxx") && s.ends_with('\u{2026}'));
        d.scenario = "\u{e9}".repeat(1000); // multi-byte: counted in characters, never cut mid-character
        assert_eq!(d.subject().chars().count(), SUBJECT_MAX);
        d.scenario = String::new();
        assert_eq!(d.subject(), "TC-12: failed test case");
    }

    #[test]
    fn description_has_every_part_in_order() {
        let text = draft().description();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("missing {s:?} in {text}"));
        assert!(at("## Steps") < at("## Expected"));
        assert!(at("## Expected") < at("## Actual"));
        assert!(at("## Actual") < at("## Result"));
        assert!(at("## Result") < at("## Where it happened"));
        assert!(text.contains("1. Add item  \n2. Pay with"), "{text}");
        assert!(text.contains("- **Sheet:** checkout.xlsx, tab Payments"));
        assert!(text.contains("- **Run:** 2026-12-15-staging-1"));
        assert!(text.contains("- **Tester:** sam"));
        assert!(text.contains("- **Build:** a1b2c3d"));
        assert!(text.contains("- **Environment:** staging"));
        assert!(!text.contains('\r'));
    }

    #[test]
    fn empty_parts_are_left_out() {
        let d = BugDraft { row_id: "R1".into(), ..Default::default() };
        let text = d.description();
        assert!(!text.contains("## Steps") && !text.contains("- **Build"));
        assert!(text.contains("## Result\n\nFail"));
        assert!(d.validate().is_ok());
        assert!(BugDraft::default().validate().is_err());
    }

    #[test]
    fn huge_blocks_are_capped() {
        let mut d = draft();
        d.actual = "z".repeat(50_000);
        assert!(d.description().chars().count() < 12_000);
    }
}
