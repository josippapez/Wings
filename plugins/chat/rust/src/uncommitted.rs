//! What the repo has uncommitted, from git: every file the working tree changed against the last commit, with git's line
//! counts, and the new files git doesn't track yet. The Changes button counts these and opens them in the diff viewer, so
//! the numbers are the repo's, as a git panel shows them, and not only what Claude edited in this chat.

use std::collections::HashSet;

use wings_plugin::{git, task::join};

use crate::edits::Changed;

/// Git's empty tree, what a repo with no commit yet is compared with.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// New files whose lines are counted (and read for the viewer) through `git grep`, which takes their paths as arguments.
const MAX_UNTRACKED_READ: usize = 200;
/// Files and changed lines past which the viewer isn't given the patch, the limits the Changes plugin has.
const MAX_PATCH_FILES: usize = 1_500;
const MAX_PATCH_LINES: usize = 200_000;
/// The most patch the viewer takes in all (8 MB) and the most of it one file has: a bigger file shows as "Too large to show".
const MAX_PATCH_BYTES: usize = 8 * 1024 * 1024;
const MAX_FILE_BYTES: usize = 1024 * 1024;
/// Files per `git diff`, and what Wings rejects a command with that printed more than 8 MB.
const BATCH_FILES: usize = 40;
const OUTPUT_TOO_LARGE: &str = "Output is larger than 8 MB";

/// The repo's uncommitted changes: its top folder, what each changed file is, each by its full path, in path order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Uncommitted {
    pub root: String,
    pub files: Vec<Changed>,
    /// What the files are compared with: HEAD, or the empty tree in a repo with no commit.
    base: String,
    /// The files git doesn't track yet, by full path.
    untracked: HashSet<String>,
}

/// Pathspecs that match these exact paths, not as globs.
fn literal<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    paths.into_iter().map(|path| format!(":(literal){path}")).collect()
}

fn with_paths<'a>(fixed: &[&'a str], paths: &'a [String]) -> Vec<&'a str> {
    fixed.iter().copied().chain(["--"]).chain(paths.iter().map(String::as_str)).collect()
}

/// Asks git for the uncommitted changes of the repo `cwd` is in: tracked files against the last commit and new files that
/// aren't ignored, with line counts. None outside a repo or when git fails: the chat then counts its own edits. Counts only:
/// the patch is read when it is opened (`Uncommitted::patch`).
pub async fn read(cwd: &str) -> Option<Uncommitted> {
    read_against(cwd, None).await
}

/// `read`, with the working tree compared against `base` (a commit, like a branch's merge base) instead of the last commit.
pub async fn read_against(cwd: &str, base: Option<&str>) -> Option<Uncommitted> {
    let root = git::repo_root(cwd).await?;
    let base = match base {
        Some(base) => base.to_owned(),
        None => git::ok(&root, &["rev-parse", "--verify", "--quiet", "HEAD"]).await.filter(|head| !head.is_empty()).unwrap_or_else(|| EMPTY_TREE.to_owned()),
    };
    let flags = ["--no-color", "--no-ext-diff", "--no-textconv", "--no-renames"];
    let numstat = [&["diff", base.as_str(), "--numstat", "-z"][..], &flags].concat();
    let names = [&["diff", base.as_str(), "--name-status", "-z"][..], &flags].concat();
    let ((counts, names), others) = join(join(git::raw(&root, &numstat), git::raw(&root, &names)), git::raw(&root, &["ls-files", "--others", "--exclude-standard", "-z"])).await;
    let (counts, names, others) = (counts.ok()?, names.ok()?, others.ok()?);
    let full = |under: &str| format!("{}/{under}", root.trim_end_matches('/'));
    let deleted: HashSet<String> = names.split('\0').collect::<Vec<_>>().chunks(2).filter(|pair| pair[0] == "D").filter_map(|pair| pair.get(1)).map(|path| full(path)).collect();
    let mut files: Vec<Changed> = counts
        .split('\0')
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let mut fields = record.splitn(3, '\t');
            // A binary file counts `-` for both.
            let mut count = || fields.next().map(|n| n.parse().unwrap_or(0));
            let (added, removed) = (count()?, count()?);
            let path = full(fields.next()?);
            Some(Changed { deleted: deleted.contains(&path), path, added, removed })
        })
        .collect();
    let new: Vec<&str> = others.split('\0').filter(|name| !name.is_empty()).collect();
    let lines = untracked_counts(&root, &new[..new.len().min(MAX_UNTRACKED_READ)]).await.ok()?;
    let untracked: HashSet<String> = new.iter().map(|name| full(name)).collect();
    files.extend(new.iter().map(|name| Changed { path: full(name), added: lines.get(*name).copied().unwrap_or(0), removed: 0, deleted: false }));
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Some(Uncommitted { root, files, base, untracked })
}

/// Line counts of new text files, from `git grep --count`: binary and empty files, and past `MAX_UNTRACKED_READ`, count none.
async fn untracked_counts(root: &str, paths: &[&str]) -> Result<std::collections::HashMap<String, usize>, String> {
    let mut counts = std::collections::HashMap::new();
    if paths.is_empty() {
        return Ok(counts);
    }
    let specs = literal(paths.iter().copied());
    let output = git::run(root, &with_paths(&["grep", "--untracked", "-I", "-z", "--count", "--no-color", "-e", ""], &specs)).await?;
    // 1 is "no match": every file was empty or binary.
    if output.code > 1 {
        return Err(output.stderr.trim().to_owned());
    }
    for line in output.stdout.split('\n') {
        if let Some((path, count)) = line.rsplit_once('\0').filter(|(path, _)| !path.is_empty()) {
            counts.insert(path.to_owned(), count.parse().unwrap_or(0));
        }
    }
    Ok(counts)
}

impl Uncommitted {
    /// The files and the lines they changed, for the Changes button.
    pub fn totals(&self) -> (usize, usize) {
        self.files.iter().fold((0, 0), |(added, removed), file| (added + file.added, removed + file.removed))
    }

    fn under<'a>(&self, path: &'a str) -> &'a str {
        crate::edits::relative(&self.root, path)
    }

    /// The patch of every file, the working tree against the last commit and a new file as all added, for the diff viewer. A
    /// file whose own patch is too big is a "Too large to show" entry; a change of more files or lines than the viewer takes is
    /// an error.
    pub async fn patch(&self) -> Result<String, String> {
        let size: usize = self.files.iter().map(|file| file.added + file.removed).sum();
        if self.files.len() > MAX_PATCH_FILES || size > MAX_PATCH_LINES {
            return Err(format!("Too large to show: {} files, {size} changed lines. Open files one at a time from the Changes sidebar.", self.files.len()));
        }
        let (new, tracked): (Vec<&Changed>, Vec<&Changed>) = self.files.iter().partition(|file| self.untracked.contains(&file.path));
        let tracked: Vec<String> = tracked.iter().map(|file| self.under(&file.path).to_owned()).collect();
        let new: Vec<String> = new.iter().take(MAX_UNTRACKED_READ).map(|file| self.under(&file.path).to_owned()).collect();
        let flags = ["--no-color", "--no-ext-diff", "--no-textconv", "--no-renames"];
        let diff = batched(tracked, async |part: Vec<String>| {
            let specs = literal(part.iter().map(String::as_str));
            git::raw(&self.root, &with_paths(&[&["diff", self.base.as_str()][..], &flags].concat(), &specs)).await
        })
        .await?;
        let added = batched(new, async |part: Vec<String>| untracked_patch(&self.root, &part).await).await?;
        Ok(fit_patch(&format!("{diff}{added}"), MAX_PATCH_BYTES))
    }
}

/// A file entry in git's own format that says why there is no diff.
fn placeholder(head: &str, text: &str) -> String {
    format!("{head}@@ -1 +1 @@\n {text}\n")
}

/// The patch of `paths` from `run`, 40 files a call. A call that comes back too large is split in half and tried again, and
/// one file too large on its own becomes a "Too large to show" entry.
async fn batched(paths: Vec<String>, run: impl AsyncFn(Vec<String>) -> Result<String, String>) -> Result<String, String> {
    let mut out = String::new();
    for chunk in paths.chunks(BATCH_FILES) {
        // The parts still to fetch, the next one last.
        let mut parts = vec![chunk.to_vec()];
        while let Some(part) = parts.pop() {
            match run(part.clone()).await {
                Ok(patch) => out.push_str(&patch),
                Err(error) if !error.contains(OUTPUT_TOO_LARGE) => return Err(error),
                Err(_) if part.len() == 1 => out.push_str(&placeholder(&format!("diff --git a/{0} b/{0}\n--- a/{0}\n+++ b/{0}\n", part[0]), "Too large to show (over 8 MB)")),
                Err(_) => {
                    let half = part.len().div_ceil(2);
                    parts.push(part[half..].to_vec());
                    parts.push(part[..half].to_vec());
                }
            }
        }
    }
    Ok(out)
}

/// A patch for files git doesn't track yet, each all added, read with `git grep`, since Wings refuses `git diff --no-index`.
async fn untracked_patch(root: &str, files: &[String]) -> Result<String, String> {
    if files.is_empty() {
        return Ok(String::new());
    }
    let specs = literal(files.iter().map(String::as_str));
    let output = git::run(root, &with_paths(&["grep", "--untracked", "-I", "-z", "--no-color", "--no-line-number", "--no-column", "-e", ""], &specs)).await?;
    if output.code > 1 {
        return Err(output.stderr.trim().to_owned());
    }
    let mut text: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
    for line in output.stdout.split('\n') {
        if let Some((path, rest)) = line.split_once('\0') {
            text.entry(path).or_default().push(rest);
        }
    }
    // Files with no text lines are empty or binary. Counting without -I tells them apart.
    let rest: Vec<&str> = files.iter().map(String::as_str).filter(|path| !text.contains_key(path)).collect();
    let mut binary: HashSet<String> = HashSet::new();
    if !rest.is_empty() {
        let specs = literal(rest);
        let all = git::run(root, &with_paths(&["grep", "--untracked", "-z", "--count", "--no-color", "-e", ""], &specs)).await?;
        binary.extend(all.stdout.split('\n').filter_map(|line| line.rsplit_once('\0')).map(|(path, _)| path.to_owned()));
    }
    Ok(files
        .iter()
        .map(|path| {
            let head = format!("diff --git a/{path} b/{path}\nnew file mode 100644\n");
            if binary.contains(path) {
                return format!("{head}Binary files /dev/null and b/{path} differ\n");
            }
            match text.get(path.as_str()) {
                Some(body) => format!("{head}--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n{}", body.len(), body.iter().map(|line| format!("+{line}\n")).collect::<String>()),
                None => head,
            }
        })
        .collect())
}

/// Keeps each file's patch under 1 MB and the whole under `total` bytes, by turning the biggest files into "Too large to
/// show" entries.
fn fit_patch(patch: &str, total: usize) -> String {
    let mut cuts: Vec<usize> = patch.match_indices("diff --git ").map(|(at, _)| at).filter(|&at| at > 0 && patch.as_bytes()[at - 1] == b'\n').collect();
    cuts.push(patch.len());
    let mut from = 0;
    let mut chunks: Vec<String> = Vec::new();
    for cut in cuts {
        chunks.push(patch[from..cut].to_owned());
        from = cut;
    }
    let shrink = |chunk: &mut String| {
        let head_end = chunk.find("\n@@ ").map_or(chunk.len(), |at| at + 1);
        let size = chunk.len() as f64 / 1024.0 / 1024.0;
        *chunk = placeholder(&chunk[..head_end], &format!("Too large to show ({size:.1} MB)"));
    };
    let mut shrunk = vec![false; chunks.len()];
    for (n, chunk) in chunks.iter_mut().enumerate() {
        if chunk.len() > MAX_FILE_BYTES {
            shrink(chunk);
            shrunk[n] = true;
        }
    }
    let mut sum: usize = chunks.iter().map(String::len).sum();
    let mut biggest: Vec<usize> = (0..chunks.len()).collect();
    biggest.sort_by_key(|n| std::cmp::Reverse(chunks[*n].len()));
    for n in biggest {
        if sum <= total {
            break;
        }
        let before = chunks[n].len();
        if !shrunk[n] {
            shrink(&mut chunks[n]);
        }
        sum -= before - chunks[n].len();
    }
    chunks.concat()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};
    use wings_plugin::{host, task::block_on};

    /// The repo a fake git answers for: `src/cart.ts` changed, `src/old.ts` deleted and `src/new.ts` new, three lines.
    /// Every call the plugin makes is kept, and a call that isn't a command answers with an id, as a viewer opening does.
    pub fn fake_repo() -> std::rc::Rc<std::cell::RefCell<Vec<(String, Value)>>> {
        git::forget_repo_roots();
        let asked: std::rc::Rc<std::cell::RefCell<Vec<(String, Value)>>> = std::rc::Rc::default();
        let seen = asked.clone();
        host::testing::answer(move |method, params| {
            seen.borrow_mut().push((method.to_owned(), params.clone()));
            if method != "exec" {
                return Ok(json!({ "id": "chat:1" }));
            }
            let args: Vec<&str> = params["args"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            let has = |flag: &str| args.contains(&flag);
            let stdout = match args[0] {
                "rev-parse" if has("--show-toplevel") => "/shop\n",
                "rev-parse" => "abc123\n",
                "diff" if has("--numstat") => "2\t1\tsrc/cart.ts\00\t4\tsrc/old.ts\0",
                "diff" if has("--name-status") => "M\0src/cart.ts\0D\0src/old.ts\0",
                "diff" => "diff --git a/src/cart.ts b/src/cart.ts\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -1 +1,2 @@\n-a\n+b\n+c\ndiff --git a/src/old.ts b/src/old.ts\ndeleted file mode 100644\n--- a/src/old.ts\n+++ /dev/null\n@@ -1,4 +0,0 @@\n-1\n-2\n-3\n-4\n",
                "ls-files" => "src/new.ts\0",
                "grep" if has("--count") => "src/new.ts\03\n",
                "grep" => "src/new.ts\0one\nsrc/new.ts\0two\nsrc/new.ts\0three\n",
                _ => "",
            };
            Ok(json!({ "code": 0, "stdout": stdout, "stderr": "" }))
        });
        asked
    }

    #[test]
    fn the_repos_changes_are_every_changed_and_new_file_with_gits_counts_and_a_new_file_reads_as_all_added() {
        let asked = fake_repo();
        let found = block_on(async { read("/shop/src").await }).expect("a repo");
        assert_eq!(found.root, "/shop");
        let counts: Vec<(&str, usize, usize, bool)> = found.files.iter().map(|file| (file.path.as_str(), file.added, file.removed, file.deleted)).collect();
        assert_eq!(counts, [("/shop/src/cart.ts", 2, 1, false), ("/shop/src/new.ts", 3, 0, false), ("/shop/src/old.ts", 0, 4, true)]);
        assert_eq!(found.totals(), (5, 5));
        assert!(asked.borrow().iter().all(|(_, params)| !params["args"].to_string().contains("--relative")), "the whole repo, not the folder: {:?}", asked.borrow());
        let again = found.clone();
        let patch = block_on(async move { again.patch().await }).expect("a patch");
        assert!(patch.contains("diff --git a/src/cart.ts") && patch.contains("deleted file mode"), "{patch}");
        assert!(patch.contains("diff --git a/src/new.ts b/src/new.ts\nnew file mode 100644\n--- /dev/null\n+++ b/src/new.ts\n@@ -0,0 +1,3 @@\n+one\n+two\n+three\n"), "{patch}");
    }

    #[test]
    fn outside_a_repo_git_says_nothing() {
        git::forget_repo_roots();
        host::testing::answer(|_, _| Ok(json!({ "code": 128, "stdout": "", "stderr": "fatal: not a git repository" })));
        assert_eq!(block_on(async { read("/shop").await }), None);
    }

    #[test]
    fn a_file_over_a_megabyte_of_patch_is_a_placeholder_and_the_rest_stays() {
        let big = format!("diff --git a/big.js b/big.js\n--- a/big.js\n+++ b/big.js\n@@ -0,0 +1 @@\n+{}\n", "x".repeat(MAX_FILE_BYTES));
        let patch = fit_patch(&format!("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\n{big}"), MAX_PATCH_BYTES);
        assert!(patch.contains("+b") && patch.contains("Too large to show (1.0 MB)") && !patch.contains("xxxx"), "{patch}");
    }
}
