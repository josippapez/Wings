//! What Claude's tools answer, as short plain text: a header line with the totals, then one line per file or commit, the
//! way `git status --short` and `git log --oneline` read.

use crate::{changes::Changes, log::Commit};
use std::collections::BTreeMap;
use wings_plugin::format::iso_of;

/// The most file lines one answer lists; the rest are counted.
const FILE_LINES: usize = 300;
/// Untracked files under a folder with no tracked change show as that folder once there are this many.
const FOLD_AT: usize = 4;
/// A commit hash as short as git takes it and still unique in a big repo.
const HASH: usize = 9;

/// `+12 -3`, or nothing for a file git can't count, like a binary one.
fn counts(added: Option<u64>, removed: Option<u64>) -> String {
    match (added, removed) {
        (Some(a), Some(r)) => format!(" +{a} -{r}"),
        (Some(a), None) => format!(" +{a}"),
        _ => " binary".into(),
    }
}

/// The folders `path` is in, outermost first, each ending in `/`.
fn folders(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(at, _)| &path[..=at])
}

/// The deepest folder every path in `paths` is in (ending in `/`), or "" for the repo root.
fn common_folder<'a>(paths: &[&'a str]) -> &'a str {
    let first = paths[0];
    folders(first).filter(|folder| paths.iter().all(|path| path.starts_with(folder))).last().unwrap_or("")
}

/// The changed files: a header with the branch, what they are against and the totals, then `status path +added -removed`.
/// Untracked files in a folder with no tracked change fold into one line for that folder once there are `FOLD_AT` of them,
/// as `git status` shows an untracked folder. `all` lists every file instead, with no folding and no limit.
pub fn files_text(c: &Changes, all: bool) -> String {
    let tracked: Vec<&str> = c.files.iter().filter(|f| !f.untracked).map(|f| f.path.as_str()).collect();
    // Each untracked file's outermost folder that holds no tracked change; none when every folder it is in has one.
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, file) in c.files.iter().enumerate().filter(|(_, f)| f.untracked) {
        if let Some(folder) = folders(&file.path).find(|folder| !tracked.iter().any(|t| t.starts_with(folder))) {
            groups.entry(folder).or_default().push(i);
        }
    }
    let mut folded = vec![false; c.files.len()];
    // Lines by the path they sort at, so a folded folder stands where its files would.
    let mut lines: Vec<(String, String)> = Vec::new();
    for members in groups.values().filter(|m| !all && m.len() >= FOLD_AT) {
        let paths: Vec<&str> = members.iter().map(|&i| c.files[i].path.as_str()).collect();
        let folder = common_folder(&paths);
        let added: u64 = members.iter().filter_map(|&i| c.files[i].added).sum();
        members.iter().for_each(|&i| folded[i] = true);
        lines.push((folder.to_owned(), format!("? {folder} ({} untracked files, +{added})", members.len())));
    }
    for (_, f) in c.files.iter().enumerate().filter(|(i, _)| !folded[*i]) {
        let from = f.old_path.as_ref().map_or(String::new(), |old| format!(" (from {old})"));
        // An untracked file removes nothing, and has no count when it is binary or empty.
        let counts = if f.untracked { f.added.map_or(String::new(), |a| format!(" +{a}")) } else { counts(f.added, f.removed) };
        lines.push((f.path.clone(), format!("{} {}{from}{counts}", f.status, f.path)));
    }
    lines.sort_by(|a, b| a.0.cmp(&b.0));
    let total = c.files.len();
    let mut out = vec![match total {
        0 => format!("{} on {}, {}: no changes", c.root, c.branch, c.against),
        _ => format!("{} on {}, {}: {total} {}, +{} -{}", c.root, c.branch, c.against, if total == 1 { "file" } else { "files" }, c.added, c.removed),
    }];
    let shown = if all { lines.len() } else { lines.len().min(FILE_LINES) };
    out.extend(lines.iter().take(shown).map(|(_, line)| line.clone()));
    if lines.len() > shown {
        out.push(format!("{} more lines left out.", lines.len() - shown));
    }
    if lines.len() > shown || folded.contains(&true) {
        out.push("all=true lists every file.".into());
    }
    if c.partial {
        out.push("Too many untracked files to count all their lines.".into());
    }
    out.join("\n")
}

/// A commit's time to the minute, in UTC, from git's Unix seconds.
fn minute(at: f64) -> String {
    format!("{}Z", &iso_of(at.floor() * 1000.0)[..16])
}

/// The commits, newest first, one line each: short hash, time, author (only when they aren't all one person's), subject,
/// refs and whether it is a merge. `refs` are already readable, like `HEAD -> main`.
pub fn commits_text(root: &str, branch: &str, commits: &[(Commit, Vec<String>)]) -> String {
    if commits.is_empty() {
        return format!("{root} on {branch}: no commits yet");
    }
    let one = commits.iter().all(|(c, _)| c.author == commits[0].0.author);
    let by = if one { format!(", all by {}", commits[0].0.author) } else { String::new() };
    let mut out = vec![format!("{root} on {branch}, newest {} {}{by}:", commits.len(), if commits.len() == 1 { "commit" } else { "commits" })];
    out.extend(commits.iter().map(|(c, refs)| {
        let author = if one { String::new() } else { format!(" {}:", c.author) };
        let refs = if refs.is_empty() { String::new() } else { format!(" ({})", refs.join(", ")) };
        let merge = if c.parents.len() > 1 { " [merge]" } else { "" };
        format!("{} {}{author} {}{refs}{merge}", &c.hash[..c.hash.len().min(HASH)], minute(c.at), c.subject)
    }));
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::{FileChange, Mode};

    fn file(path: &str, status: &str, added: Option<u64>) -> FileChange {
        FileChange { path: path.into(), old_path: None, status: status.into(), added, removed: Some(0), untracked: status == "?" }
    }

    fn changes(files: Vec<FileChange>) -> Changes {
        Changes {
            root: "/work/app".into(),
            name: "app".into(),
            branch: "main".into(),
            mode: Mode::Uncommitted,
            base: "abc".into(),
            against: "Working tree against HEAD".into(),
            added: files.iter().filter_map(|f| f.added).sum(),
            removed: 0,
            files,
            partial: false,
        }
    }

    #[test]
    fn an_untracked_folder_is_one_line_and_tracked_files_and_a_few_new_ones_are_listed() {
        let mut files = vec![file("src/lib.rs", "M", Some(5)), file("src/new.rs", "?", Some(9))];
        files.extend((0..200).map(|i| file(&format!("shots/run/{i:03}.png"), "?", None)));
        files.extend((0..3).map(|i| file(&format!("notes/{i}.md"), "?", Some(1))));
        let mut renamed = file("src/b.rs", "R", Some(1));
        renamed.old_path = Some("src/a.rs".into());
        files.push(renamed);
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let c = changes(files);
        let text = files_text(&c, false);
        assert_eq!(
            text,
            "/work/app on main, Working tree against HEAD: 206 files, +18 -0\n\
             ? notes/0.md +1\n? notes/1.md +1\n? notes/2.md +1\n\
             ? shots/run/ (200 untracked files, +0)\n\
             R src/b.rs (from src/a.rs) +1 -0\nM src/lib.rs +5 -0\n? src/new.rs +9\n\
             all=true lists every file."
        );
        let every = files_text(&c, true);
        assert!(every.contains("? shots/run/199.png") && !every.contains("untracked files") && !every.contains("all=true"), "{every}");
    }

    #[test]
    fn commits_are_one_line_each_with_a_short_hash_and_the_author_named_once() {
        let commit = |hash: &str, author: &str, parents: usize| Commit { hash: hash.repeat(40), parents: vec!["p".into(); parents], author: author.into(), at: 1_794_477_780.4, ct: 0.0, refs: vec![], subject: "Fix it".into() };
        let one = commits_text("/r", "main", &[(commit("a", "Ada", 1), vec!["HEAD -> main".into(), "origin/main".into()]), (commit("b", "Ada", 2), vec![])]);
        assert_eq!(one, "/r on main, newest 2 commits, all by Ada:\naaaaaaaaa 2026-11-12T10:03Z Fix it (HEAD -> main, origin/main)\nbbbbbbbbb 2026-11-12T10:03Z Fix it [merge]");
        let two = commits_text("/r", "main", &[(commit("a", "Ada", 1), vec![]), (commit("b", "Bo", 1), vec![])]);
        assert!(two.ends_with("\nbbbbbbbbb 2026-11-12T10:03Z Bo: Fix it"), "{two}");
        assert_eq!(commits_text("/r", "main", &[]), "/r on main: no commits yet");
    }
}
