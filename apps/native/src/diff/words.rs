//! Which words of a changed line changed: each removed line of a hunk compared with the added line in its place, or with
//! the first close to it further down the same change.

use std::ops::Range;

use super::{
    patch::{DiffLine, DiffLineKind},
    rows::split_lines,
};

/// The most word pairs compared in one line, and in one file: past them only what two lines start and end with alike is
/// taken as unchanged. A patch is plugin input, and a file of long lines would take minutes.
const LINE_PAIRS: usize = 250_000;
pub const FILE_PAIRS: usize = 20_000_000;
/// Two lines with less than this much of them alike are different lines, not one line changed: more of it for a line that
/// isn't in the other's place, which is looked for this far.
const ALIKE: f32 = 0.35;
const MOVED_ALIKE: f32 = 0.6;
const REACH: usize = 8;

/// The changed byte ranges of each line of each hunk, empty for a line that is unchanged or all new.
pub fn changed(hunks: &[super::patch::DiffHunk]) -> Vec<Vec<Vec<Range<usize>>>> {
    let mut left = FILE_PAIRS;
    hunks.iter().map(|hunk| hunk_words(&hunk.lines, &mut left)).collect()
}

fn hunk_words(lines: &[DiffLine], budget: &mut usize) -> Vec<Vec<Range<usize>>> {
    let mut marks = vec![Vec::new(); lines.len()];
    let mut run: (Vec<usize>, Vec<usize>) = Default::default();
    for (old, new) in split_lines(lines) {
        let same = old.or(new).is_some_and(|line| lines[line].kind == DiffLineKind::Context);
        // A run of changes ends at an unchanged line, or where lines are removed again after added ones.
        if same || run.0.len() < run.1.len() && old.is_some() {
            run_words(lines, &std::mem::take(&mut run), &mut marks, budget);
        }
        if !same {
            run.0.extend(old);
            run.1.extend(new);
        }
    }
    run_words(lines, &run, &mut marks, budget);
    marks
}

/// The words of one run of removed lines and the added ones after it.
fn run_words(lines: &[DiffLine], (removed, added): &(Vec<usize>, Vec<usize>), marks: &mut [Vec<Range<usize>>], budget: &mut usize) {
    let text = |at: &Vec<usize>| at.iter().map(|&line| lines[line].text.as_str()).collect::<Vec<_>>();
    for (old, new, a, b) in run_pairs(&text(removed), &text(added), budget) {
        (marks[removed[old]], marks[added[new]]) = (a, b);
    }
}

/// The changed byte ranges of each of `removed` lines and of each of the `added` lines after them, as a hunk's are: for
/// two runs of a diff's lines a page sends as two bands. `budget` is the word pairs left to compare, `FILE_PAIRS` for a
/// page's whole tree.
pub fn runs(removed: &[&str], added: &[&str], budget: &mut usize) -> (Vec<Vec<Range<usize>>>, Vec<Vec<Range<usize>>>) {
    let mut marks = (vec![Vec::new(); removed.len()], vec![Vec::new(); added.len()]);
    for (old, new, a, b) in run_pairs(removed, added, budget) {
        (marks.0[old], marks.1[new]) = (a, b);
    }
    marks
}

/// Which removed line pairs with which added one, by their places in the two runs, and the changed ranges of each.
type Paired = (usize, usize, Vec<Range<usize>>, Vec<Range<usize>>);

fn run_pairs(removed: &[&str], added: &[&str], budget: &mut usize) -> Vec<Paired> {
    let (mut next, mut out) = (0, Vec::new());
    for (at, old) in removed.iter().enumerate() {
        for (place, new) in added.iter().enumerate().skip(next).take(REACH) {
            let alike = if place == at { ALIKE } else { MOVED_ALIKE };
            if let Some((a, b)) = pair(old, new, alike, budget) {
                out.push((at, place, a, b));
                next = place + 1;
                break;
            }
        }
    }
    out
}

/// The line's words, its runs of space, and its other characters one by one, as byte ranges.
fn tokens(text: &str) -> Vec<Range<usize>> {
    let kind = |c: char| match c {
        c if c.is_alphanumeric() || c == '_' => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut tokens: Vec<Range<usize>> = Vec::new();
    let mut last = 2;
    for (at, c) in text.char_indices() {
        let (now, end) = (kind(c), at + c.len_utf8());
        match tokens.last_mut() {
            Some(token) if now == last && now != 2 => token.end = end,
            _ => tokens.push(at..end),
        }
        last = now;
    }
    tokens
}

/// The changed ranges of `old` and of `new`, none when less than `least` of the two is alike.
fn pair(old: &str, new: &str, least: f32, budget: &mut usize) -> Option<(Vec<Range<usize>>, Vec<Range<usize>>)> {
    let (a, b) = (tokens(old), tokens(new));
    let same = |i: usize, j: usize| old[a[i].clone()] == new[b[j].clone()];
    let start = (0..a.len().min(b.len())).take_while(|&i| same(i, i)).count();
    let room = a.len().min(b.len()) - start;
    let end = (0..room).take_while(|&i| same(a.len() - 1 - i, b.len() - 1 - i)).count();
    let (rows, columns) = (a.len() - start - end, b.len() - start - end);
    let (mut kept_a, mut kept_b) = (vec![false; a.len()], vec![false; b.len()]);
    kept_a[..start].fill(true);
    kept_b[..start].fill(true);
    kept_a[a.len() - end..].fill(true);
    kept_b[b.len() - end..].fill(true);
    let pairs = rows * columns;
    if pairs <= LINE_PAIRS.min(*budget) {
        *budget -= pairs;
        // How many bytes the rests of the two lines have alike, longest first, so one long word outweighs a few spaces.
        let width = columns + 1;
        let mut alike = vec![0u32; (rows + 1) * width];
        for i in (0..rows).rev() {
            for j in (0..columns).rev() {
                let skip = alike[(i + 1) * width + j].max(alike[i * width + j + 1]);
                alike[i * width + j] = match same(start + i, start + j) {
                    true => skip.max(alike[(i + 1) * width + j + 1] + a[start + i].len() as u32),
                    false => skip,
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < rows && j < columns {
            if same(start + i, start + j) && alike[i * width + j] == alike[(i + 1) * width + j + 1] + a[start + i].len() as u32 {
                (kept_a[start + i], kept_b[start + j]) = (true, true);
                (i, j) = (i + 1, j + 1);
            } else if alike[(i + 1) * width + j] >= alike[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    let solid = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
    let kept: usize = a.iter().zip(&kept_a).filter(|(_, kept)| **kept).map(|(token, _)| solid(&old[token.clone()])).sum();
    if (kept as f32) < least * solid(old).min(solid(new)).max(1) as f32 {
        return None;
    }
    Some((ranges(old, &a, &kept_a), ranges(new, &b, &kept_b)))
}

/// The tokens not `kept`, joined across space between two of them.
fn ranges(text: &str, tokens: &[Range<usize>], kept: &[bool]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (token, _) in tokens.iter().zip(kept).filter(|(_, kept)| !**kept) {
        match ranges.last_mut() {
            Some(last) if text[last.end..token.start].trim().is_empty() => last.end = token.end,
            _ => ranges.push(token.clone()),
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
        let (a, b) = pair(old, new, ALIKE, &mut FILE_PAIRS.clone()).unwrap_or_default();
        (a.into_iter().map(|range| old[range].to_owned()).collect(), b.into_iter().map(|range| new[range].to_owned()).collect())
    }

    #[test]
    fn the_words_that_changed_are_marked_on_both_lines() {
        assert_eq!(words("let a = first(x);", "let a = second(x);"), (vec!["first".into()], vec!["second".into()]));
        // Words added in a row are one stretch, with the spaces between them.
        assert_eq!(words("survive a refresh, dialogs stay", "survive a refresh, or opening another page, dialogs stay").1, ["or opening another page, "]);
        assert_eq!(words("čša b", "čša c"), (vec!["b".into()], vec!["c".into()]));
    }

    #[test]
    fn lines_with_little_alike_are_not_marked() {
        assert_eq!(words("import { a } from 'b';", "return total.round(2)"), (vec![], vec![]));
        assert_eq!(words("", "x"), (vec![], vec![]));
    }

    /// A line too long to compare word by word is marked between what the two start and end with alike.
    #[test]
    fn a_long_line_is_marked_between_its_ends() {
        let (alike, long) = ("same ".repeat(4_000), |word: &str| (0..2_000).map(|n| format!("{word}{n}")).collect::<Vec<_>>().join(" "));
        let (old, new) = (format!("{alike}{} end", long("a")), format!("{alike}{} end", long("b")));
        let mut budget = FILE_PAIRS;
        let (a, b) = pair(&old, &new, ALIKE, &mut budget).unwrap();
        assert_eq!(budget, FILE_PAIRS, "not compared word by word");
        assert_eq!((a, b), (vec![alike.len()..old.len() - 4], vec![alike.len()..new.len() - 4]));
    }

    #[test]
    fn each_removed_line_is_compared_with_the_added_one_in_its_place() {
        let moved = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1,3 @@\n-let timeout = 10;\n+// A slow network gets room.\n+let timeout = 30;\n+validate(timeout);\n";
        let diff = crate::diff::patch::parse_patch(moved).unwrap();
        assert_eq!(changed(&diff.files[0].hunks)[0], [vec![14..16], vec![], vec![14..16], vec![]]);
        let patch = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,4 +1,5 @@\n same\n-one two three\n-four five six\n+one 2 three\n+four five 6\n+new\n same\n";
        let diff = crate::diff::patch::parse_patch(patch).unwrap();
        assert_eq!(changed(&diff.files[0].hunks)[0], [vec![], vec![4..7], vec![10..13], vec![4..5], vec![10..11], vec![], vec![]]);
    }
}
