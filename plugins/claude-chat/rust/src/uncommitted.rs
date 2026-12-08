//! Which of Claude's edits in a chat aren't committed yet, from git. The Changes button, the session panel's row and the
//! Changes pane show only these, so a chat whose changes are all committed shows none, and a file committed and changed
//! again counts only what came after, as git's diff against the last commit has it.

use std::collections::{HashMap, HashSet};

use wings_plugin::git;

use crate::edits::{Changed, relative};

/// A file git shows changed against the last commit: the lines it added and took out, whether it is gone, and its patch.
#[derive(Debug, Clone, PartialEq)]
struct File {
    added: usize,
    removed: usize,
    deleted: bool,
    patch: String,
}

/// What git said of the files a chat changed, each by its full path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Uncommitted {
    /// The files git was asked about. One Claude changed since keeps the session's own counts until git is asked again.
    asked: HashSet<String>,
    tracked: HashMap<String, File>,
    /// New files git doesn't track yet.
    untracked: HashSet<String>,
}

impl Uncommitted {
    /// Of `files`, the session's own under the chat's folder, those not committed: a tracked one with git's counts, a new
    /// one as the session counted it.
    pub fn only(&self, files: Vec<Changed>) -> Vec<Changed> {
        files
            .into_iter()
            .filter_map(|file| match self.tracked.get(&file.path) {
                Some(git) => Some(Changed { added: git.added, removed: git.removed, deleted: git.deleted, ..file }),
                None => (!self.asked.contains(&file.path) || self.untracked.contains(&file.path)).then_some(file),
            })
            .collect()
    }

    /// Git's patch of `path` against the last commit, when git shows it changed.
    pub fn patch(&self, path: &str) -> Option<&str> {
        self.tracked.get(path).map(|file| file.patch.as_str())
    }
}

/// Asks git which of `paths`, the full paths of the files a chat changed, differ from the last commit in `cwd`. None
/// outside a repo, in one with no commit yet, or when git fails: the chat then counts its own edits.
pub async fn read(cwd: &str, paths: &[String]) -> Option<Uncommitted> {
    let inside: Vec<(&str, &str)> = paths.iter().map(|path| (path.as_str(), relative(cwd, path))).filter(|(path, under)| under != path).collect();
    let asked = inside.iter().map(|(path, _)| (*path).to_owned()).collect();
    if inside.is_empty() {
        return Some(Uncommitted { asked, ..Uncommitted::default() });
    }
    let with_paths = |args: &[&'static str]| args.iter().copied().chain(["--"]).chain(inside.iter().map(|(_, under)| *under)).collect::<Vec<_>>();
    let counts = git::raw(cwd, &with_paths(&["diff", "HEAD", "--numstat", "-z", "--relative", "--no-renames"])).await.ok()?;
    let patch = git::raw(cwd, &with_paths(&["diff", "HEAD", "--relative", "--no-color", "--no-ext-diff", "--no-renames"])).await.ok()?;
    let others = git::raw(cwd, &with_paths(&["ls-files", "--others", "--exclude-standard", "-z"])).await.ok()?;
    let full = |under: &str| format!("{}/{under}", cwd.trim_end_matches('/'));
    Some(Uncommitted { asked, tracked: tracked(&counts, &patch, full)?, untracked: others.split('\0').filter(|name| !name.is_empty()).map(full).collect() })
}

/// Git's `--numstat -z` and the patch of the same diff, as each file's counts and patch. Both list the files in one order,
/// and only the counts give a path as it is: the patch quotes one with letters outside ASCII.
fn tracked(counts: &str, patch: &str, full: impl Fn(&str) -> String) -> Option<HashMap<String, File>> {
    let records: Vec<&str> = counts.split('\0').filter(|record| !record.is_empty()).collect();
    let chunks = chunks(patch);
    if records.len() != chunks.len() {
        return None;
    }
    records
        .into_iter()
        .zip(chunks)
        .map(|(record, patch)| {
            let mut fields = record.splitn(3, '\t');
            // A binary file counts `-` for both.
            let mut count = || fields.next().map(|n| n.parse().unwrap_or(0));
            let (added, removed) = (count()?, count()?);
            let path = fields.next()?;
            let deleted = patch.lines().nth(1).is_some_and(|line| line.starts_with("deleted file mode"));
            Some((full(path), File { added, removed, deleted, patch: patch.to_owned() }))
        })
        .collect()
}

/// A patch of several files, a part each, each from its `diff --git` line.
fn chunks(patch: &str) -> Vec<&str> {
    let starts: Vec<usize> = patch.match_indices("diff --git ").map(|(at, _)| at).filter(|&at| at == 0 || patch.as_bytes()[at - 1] == b'\n').collect();
    starts.iter().enumerate().map(|(n, &at)| &patch[at..starts.get(n + 1).copied().unwrap_or(patch.len())]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use wings_plugin::{host, task::block_on};

    const PATCH: &str = "diff --git a/src/cart.ts b/src/cart.ts\nindex 1..2 100644\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -1 +1,2 @@\n-a\n+b\n+c\ndiff --git a/src/old.ts b/src/old.ts\ndeleted file mode 100644\n--- a/src/old.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";

    fn changed(path: &str, added: usize, removed: usize) -> Changed {
        Changed { path: path.into(), added, removed, deleted: false }
    }

    /// Git answers the three commands `read` runs as a repo with `src/cart.ts` changed, `src/old.ts` deleted and
    /// `src/new.ts` new, and the asked command lines are kept.
    fn fake_git() -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
        let asked: std::rc::Rc<std::cell::RefCell<Vec<String>>> = std::rc::Rc::default();
        let seen = asked.clone();
        host::testing::answer(move |_, params| {
            let args: Vec<&str> = params["args"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            seen.borrow_mut().push(args.join(" "));
            let stdout = match (args[0], args.contains(&"--numstat")) {
                ("diff", true) => "2\t1\tsrc/cart.ts\00\t1\tsrc/old.ts\0",
                ("diff", false) => PATCH,
                _ => "src/new.ts\0",
            };
            Ok(json!({ "code": 0, "stdout": stdout, "stderr": "" }))
        });
        asked
    }

    #[test]
    fn a_committed_file_drops_out_and_a_changed_one_counts_what_git_shows() {
        let asked = fake_git();
        let paths: Vec<String> = ["/shop/src/cart.ts", "/shop/src/old.ts", "/shop/src/new.ts", "/shop/src/done.ts", "/elsewhere/x.ts"].map(String::from).into();
        let git = block_on(async move { read("/shop", &paths).await }).expect("a repo");
        assert!(asked.borrow().iter().all(|line| line.ends_with("-- src/cart.ts src/old.ts src/new.ts src/done.ts")), "only the folder's files, as git names them there: {:?}", asked.borrow());
        let files = vec![changed("/shop/src/cart.ts", 9, 9), changed("/shop/src/old.ts", 0, 0), changed("/shop/src/new.ts", 3, 0), changed("/shop/src/done.ts", 4, 0), changed("/shop/src/later.ts", 1, 0)];
        let kept = git.only(files);
        assert_eq!(
            kept,
            [
                changed("/shop/src/cart.ts", 2, 1),
                Changed { deleted: true, ..changed("/shop/src/old.ts", 0, 1) },
                changed("/shop/src/new.ts", 3, 0),
                // Changed after git was asked: as the session counted it, until git is asked again.
                changed("/shop/src/later.ts", 1, 0),
            ],
            "the committed file is gone, and the others count what isn't committed"
        );
        assert!(git.patch("/shop/src/cart.ts").is_some_and(|patch| patch.starts_with("diff --git a/src/cart.ts") && !patch.contains("old.ts")));
    }

    #[test]
    fn outside_a_repo_git_says_nothing() {
        host::testing::answer(|_, _| Ok(json!({ "code": 128, "stdout": "", "stderr": "fatal: not a git repository" })));
        assert_eq!(block_on(async { read("/shop", &["/shop/a.ts".into()]).await }), None);
    }
}
