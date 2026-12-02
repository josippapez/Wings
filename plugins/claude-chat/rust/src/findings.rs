//! What /code-review reports: Claude Code's `ReportFindings` tool call (2.1.334), which Claude Code answers itself ("N
//! finding(s) reported."). Its input is `{ level?, findings: [{ file, line?, summary, short_summary?, failure_scenario,
//! category?, severity?, verdict?, outcome? }] }`, at most 32, most severe first. The card is in `findings_view.rs`.

use serde_json::Value;

/// The tool call that carries a review's findings.
pub const TOOL: &str = "ReportFindings";
/// The most findings Claude Code sends in one call.
const MOST: usize = 32;
/// How long a finding's one-line title is, as Claude Code's `short_summary` is.
const TITLE: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Severity {
    Important,
    PreExisting,
    Nit,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Important => "Important",
            Severity::PreExisting => "Pre-existing",
            Severity::Nit => "Nit",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            Severity::Important => "danger",
            Severity::PreExisting => "warn",
            Severity::Nit => "muted",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub file: String,
    pub line: Option<u32>,
    pub summary: String,
    /// The one-line title: Claude Code's `short_summary`, else the start of the summary.
    pub title: String,
    pub scenario: String,
    pub category: String,
    pub severity: Option<Severity>,
    /// `CONFIRMED` or `PLAUSIBLE`, as written.
    pub verdict: Option<String>,
    /// What a review that fixes findings did with it: `fixed`, `skipped` or `no_change_needed`.
    pub outcome: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Findings {
    pub level: Option<String>,
    pub items: Vec<Finding>,
}

impl Finding {
    /// `src/a.rs:42` or `src/a.rs`.
    pub fn place(&self) -> String {
        match self.line {
            Some(line) => format!("{}:{line}", self.file),
            None => self.file.clone(),
        }
    }

    /// Whether the review already dealt with it (fixed it, or found nothing to change), so no fix is asked for.
    pub fn settled(&self) -> bool {
        matches!(self.outcome.as_deref(), Some("fixed" | "no_change_needed"))
    }

    /// The words of the outcome.
    pub fn outcome_label(&self) -> Option<&'static str> {
        match self.outcome.as_deref()? {
            "fixed" => Some("Fixed"),
            "skipped" => Some("Skipped"),
            "no_change_needed" => Some("No change needed"),
            _ => None,
        }
    }
}

impl Findings {
    /// The findings of a `ReportFindings` input. Entries with no summary are left out.
    pub fn parse(input: &Value) -> Findings {
        let text = |value: &Value, key: &str| value[key].as_str().map(str::trim).unwrap_or_default().to_owned();
        let items = input["findings"].as_array().into_iter().flatten().take(MOST).filter_map(|found| {
            let summary = text(found, "summary");
            let short = text(found, "short_summary");
            let title = if !short.is_empty() { short } else { first_sentence(&summary) };
            if title.is_empty() {
                return None;
            }
            let summary = if summary.is_empty() { title.clone() } else { summary };
            Some(Finding {
                file: text(found, "file"),
                line: found["line"].as_u64().and_then(|line| u32::try_from(line).ok()).filter(|line| *line > 0),
                summary,
                title,
                scenario: text(found, "failure_scenario"),
                category: text(found, "category"),
                severity: match found["severity"].as_str() {
                    Some("important") => Some(Severity::Important),
                    Some("pre_existing") => Some(Severity::PreExisting),
                    Some("nit") => Some(Severity::Nit),
                    _ => None,
                },
                verdict: found["verdict"].as_str().filter(|verdict| matches!(*verdict, "CONFIRMED" | "PLAUSIBLE")).map(str::to_owned),
                outcome: found["outcome"].as_str().map(str::to_owned),
            })
        });
        Findings { level: input["level"].as_str().map(str::to_owned), items: items.collect() }
    }

    /// The findings a fix is still wanted for, in order.
    pub fn open(&self) -> Vec<&Finding> {
        self.items.iter().filter(|found| !found.settled()).collect()
    }

    /// The findings grouped by file, files and findings in the order they first come, with each one's position.
    pub fn by_file(&self) -> Vec<(&str, Vec<(usize, &Finding)>)> {
        let mut files: Vec<(&str, Vec<(usize, &Finding)>)> = Vec::new();
        for (at, found) in self.items.iter().enumerate() {
            match files.iter_mut().find(|(file, _)| *file == found.file) {
                Some((_, list)) => list.push((at, found)),
                None => files.push((found.file.as_str(), vec![(at, found)])),
            }
        }
        files
    }
}

/// The start of `text` up to its first sentence end or line break, cut at the title's length.
fn first_sentence(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    let end = line.find(". ").map_or(line.len(), |at| at + 1);
    let line = line[..end].trim();
    if line.chars().count() <= TITLE {
        return line.to_owned();
    }
    let cut: String = line.chars().take(TITLE - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The message that asks Claude to fix `found`: where each is, what is wrong and how it fails.
pub fn fix_prompt(found: &[&Finding]) -> String {
    let list = |found: &Finding| {
        let mut said = format!("{} — {}", found.place(), found.summary);
        if !found.scenario.is_empty() {
            said.push_str(&format!("\n   Failure scenario: {}", found.scenario));
        }
        said
    };
    match found {
        [one] => format!("Fix this finding from the code review:\n\n{}\n\nMake the smallest change that fixes it, and say what you changed.", list(one)),
        many => {
            let numbered: Vec<String> = many.iter().enumerate().map(|(at, found)| format!("{}. {}", at + 1, list(found))).collect();
            format!("Fix these {} findings from the code review:\n\n{}\n\nMake the smallest change that fixes each one, and say what you changed.", many.len(), numbered.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample() -> Value {
        json!({
            "level": "high",
            "findings": [
                { "file": "src/a.py", "line": 5, "summary": "Divides by len(xs) - 1. The average is wrong.", "short_summary": "Off by one in avg", "failure_scenario": "avg([2, 4]) returns 6.0", "category": "logic", "severity": "important", "verdict": "CONFIRMED" },
                { "file": "src/a.py", "line": 8, "summary": "first() reads index 1 of a list that may have one item", "failure_scenario": "first([1]) raises IndexError", "severity": "nit", "verdict": "PLAUSIBLE", "outcome": "fixed" },
                { "file": "src/b.py", "summary": "Unused import", "failure_scenario": "", "outcome": "skipped" },
                { "file": "src/c.py", "summary": "  " }
            ]
        })
    }

    #[test]
    fn a_report_is_read_with_its_levels_and_what_it_says_of_each_finding() {
        let found = Findings::parse(&sample());
        assert_eq!(found.level.as_deref(), Some("high"));
        // The one with no summary is left out.
        assert_eq!(found.items.len(), 3);
        let first = &found.items[0];
        assert_eq!((first.title.as_str(), first.line, first.severity, first.verdict.as_deref()), ("Off by one in avg", Some(5), Some(Severity::Important), Some("CONFIRMED")));
        assert_eq!(first.place(), "src/a.py:5");
        assert_eq!(found.items[1].title, "first() reads index 1 of a list that may have one item");
        assert_eq!(found.items[2].place(), "src/b.py");
        assert_eq!(found.items[2].severity, None);
    }

    #[test]
    fn a_long_summary_makes_a_title_cut_at_sixty_characters() {
        let found = Findings::parse(&json!({ "findings": [{ "file": "a", "summary": "x".repeat(100), "failure_scenario": "" }] }));
        assert_eq!(found.items[0].title.chars().count(), 60);
        assert!(found.items[0].title.ends_with('…'));
    }

    #[test]
    fn an_empty_or_missing_list_is_no_findings_and_at_most_thirty_two_are_kept() {
        assert!(Findings::parse(&json!({ "findings": [] })).items.is_empty());
        assert!(Findings::parse(&json!({})).items.is_empty());
        let many: Vec<Value> = (0..40).map(|n| json!({ "file": "a", "summary": format!("s{n}") })).collect();
        assert_eq!(Findings::parse(&json!({ "findings": many })).items.len(), 32);
    }

    #[test]
    fn findings_group_by_file_in_the_order_they_come() {
        let found = Findings::parse(&sample());
        let files = found.by_file();
        assert_eq!(files.iter().map(|(file, list)| (*file, list.iter().map(|(at, _)| *at).collect::<Vec<_>>())).collect::<Vec<_>>(), vec![("src/a.py", vec![0, 1]), ("src/b.py", vec![2])]);
    }

    #[test]
    fn a_fix_is_asked_only_for_findings_the_review_has_not_settled() {
        let found = Findings::parse(&sample());
        let open: Vec<&str> = found.open().iter().map(|found| found.file.as_str()).collect();
        // The second is fixed; the skipped one stays.
        assert_eq!(open, ["src/a.py", "src/b.py"]);
    }

    #[test]
    fn the_prompt_names_the_place_the_summary_and_how_it_fails() {
        let found = Findings::parse(&sample());
        let one = fix_prompt(&[&found.items[0]]);
        assert!(one.starts_with("Fix this finding from the code review:"), "{one}");
        assert!(one.contains("src/a.py:5 — Divides by len(xs) - 1. The average is wrong."), "{one}");
        assert!(one.contains("Failure scenario: avg([2, 4]) returns 6.0"), "{one}");
        let all = fix_prompt(&found.open());
        assert!(all.starts_with("Fix these 2 findings from the code review:"), "{all}");
        assert!(all.contains("1. src/a.py:5") && all.contains("2. src/b.py — Unused import"), "{all}");
        assert!(!all.contains("Failure scenario: \n"), "{all}");
    }
}
