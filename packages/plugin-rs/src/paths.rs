//! Paths as the computer the app runs on writes them. A plugin is one module on every system, so a path says which it
//! is by itself: one with a drive (`C:\`, or `C:/` as git prints it) or a `\\server` in front is Windows', where both
//! slashes separate and case doesn't tell two folders apart. What comes back is written as what came in.

use std::borrow::Cow;

/// Whether `path` is a full path of Windows'.
pub fn is_windows(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':'] | [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic()) || path.starts_with(r"\\")
}

/// Whether `path` starts at a root: `/`, a drive or a server.
pub fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || is_windows(path)
}

/// What separates the parts of `path`: a backslash is a letter of a name everywhere but Windows.
fn separators(path: &str) -> &'static [char] {
    if is_windows(path) { &['/', '\\'] } else { &['/'] }
}

/// The last part of a path, like `repo` for `/Users/me/repo/` or `C:\code\repo`. A path with no parts, like `/`, comes
/// back as it is.
pub fn name(path: &str) -> &str {
    path.split(separators(path)).rfind(|part| !part.is_empty()).unwrap_or(path)
}

/// `path` without the separators at its end, unless they are its root.
pub fn trim(path: &str) -> &str {
    let trimmed = path.trim_end_matches(separators(path));
    let root = trimmed.is_empty() || (is_windows(path) && trimmed.ends_with(':'));
    if root { &path[..path.len().min(trimmed.len() + 1)] } else { trimmed }
}

/// The folder `path` is in, none for a root and for a name alone.
pub fn parent(path: &str) -> Option<&str> {
    let path = trim(path);
    let at = path.rfind(separators(path))?;
    let folder = trim(&path[..=at]);
    (folder != path).then_some(folder)
}

/// A Windows path with `/` between its parts, as git writes one; any other path as it is.
pub fn slashed(path: &str) -> Cow<'_, str> {
    if is_windows(path) && path.contains('\\') { Cow::Owned(path.replace('\\', "/")) } else { Cow::Borrowed(path) }
}

/// The part of `path` under the folder `root`, "" for the folder itself, none for a path outside it.
pub fn rest<'a>(root: &str, path: &'a str) -> Option<&'a str> {
    if root.is_empty() {
        return None;
    }
    let windows = is_windows(root);
    let (root, path) = (trim(root), trim(path));
    let separator = |byte: u8| byte == b'/' || (windows && byte == b'\\');
    let alike = |(a, b): (u8, u8)| a == b || (windows && (a.eq_ignore_ascii_case(&b) || (separator(a) && separator(b))));
    let head = path.as_bytes().get(..root.len())?;
    if !head.iter().copied().zip(root.bytes()).all(alike) {
        return None;
    }
    let after = &path[root.len()..];
    match after.bytes().next() {
        None => Some(after),
        Some(_) if root.bytes().last().is_some_and(separator) => Some(after),
        Some(next) if separator(next) => Some(&after[1..]),
        Some(_) => None,
    }
}

/// `rest` with `/` between its parts on either system, as git lists a repo's files.
pub fn rest_as_git<'a>(root: &str, path: &'a str) -> Option<Cow<'a, str>> {
    let under = rest(root, path)?;
    Some(if is_windows(root) && under.contains('\\') { Cow::Owned(under.replace('\\', "/")) } else { Cow::Borrowed(under) })
}

/// Whether `path` is the folder `root` or inside it.
pub fn within(root: &str, path: &str) -> bool {
    rest(root, path).is_some()
}

/// Whether two paths name one place, however each writes it.
pub fn same(a: &str, b: &str) -> bool {
    a == b || rest(a, b) == Some("")
}

/// `relative` (written with `/`, or as `root` writes paths) under the folder `root`.
pub fn join(root: &str, relative: &str) -> String {
    let separator = if is_windows(root) && root.contains('\\') { "\\" } else { "/" };
    let root = root.trim_end_matches(separators(root));
    let relative = if separator == "\\" { Cow::Owned(relative.replace('/', "\\")) } else { Cow::Borrowed(relative) };
    format!("{root}{separator}{relative}")
}

/// The full path `path` with its `.` and `..` parts worked out, and whether a `..` went above the root.
fn worked_out(path: &str) -> (String, bool) {
    let separator = if is_windows(path) && path.contains('\\') { "\\" } else { "/" };
    // The drive, or the server and its share, which no `..` leaves.
    let (head, kept) = match () {
        () if path.starts_with(r"\\") => (r"\\", 2),
        () if is_windows(path) => ("", 1),
        () => (separator, 0),
    };
    let mut parts: Vec<&str> = Vec::new();
    let mut above = false;
    for part in path.split(separators(path)).filter(|part| !part.is_empty() && *part != ".") {
        match part {
            ".." if parts.len() > kept => drop(parts.pop()),
            ".." => above = true,
            part => parts.push(part),
        }
    }
    let drive_root = is_windows(path) && kept == 1 && parts.len() == 1;
    (format!("{head}{}{}", parts.join(separator), if drive_root { separator } else { "" }), above)
}

/// The full path `path` without `.` and `..` parts, none when `..` would go above the root.
pub fn normal(path: &str) -> Option<String> {
    let (path, above) = worked_out(path);
    (!above).then_some(path)
}

/// `normal`, where a `..` above the root stays at the root.
pub fn normalized(path: &str) -> String {
    worked_out(path).0
}

/// `path` with the home folder it is under as `~`. A plugin can't ask for the home folder, so it is the first two parts
/// of a path under `/Users`, `/home` or a drive's `Users`, and `/root`.
pub fn tilde(path: &str) -> String {
    let separators = separators(path);
    let under = if is_windows(path) {
        path.get(2..).and_then(|rest| rest.strip_prefix(separators)).filter(|rest| rest.get(..5).is_some_and(|users| users.eq_ignore_ascii_case("Users"))).and_then(|rest| rest[5..].strip_prefix(separators))
    } else {
        path.strip_prefix("/Users/").or_else(|| path.strip_prefix("/home/"))
    };
    if let Some(under) = under.filter(|under| !under.is_empty() && !under.starts_with(separators)) {
        return format!("~{}", under.find(separators).map_or("", |at| &under[at..]));
    }
    match path.strip_prefix("/root") {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// What the system that wrote `path` calls its file manager.
pub fn file_manager(path: &str) -> &'static str {
    if is_windows(path) { "File Explorer" } else { "Finder" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_or_a_server_says_a_path_is_windows_and_both_slashes_then_separate() {
        assert!([r"C:\Users\me\shop", "c:/Users/me/shop", "C:", r"\\server\share\x"].into_iter().all(|path| is_windows(path) && is_absolute(path)));
        assert!(!["/Users/me/shop", "src/a.rs", "https://x.test", "a:b", r"src\a.rs"].into_iter().any(is_windows));
        assert_eq!((name(r"C:\code\shop\"), name("C:/code/shop"), name("/code/a\\b"), name("/")), ("shop", "shop", "a\\b", "/"));
        assert_eq!((trim(r"C:\"), trim(r"C:\shop\"), trim("/"), trim("/a//")), (r"C:\", r"C:\shop", "/", "/a"));
        assert_eq!((parent(r"C:\code\shop"), parent(r"C:\code"), parent(r"C:\"), parent("/a"), parent("/"), parent("a")), (Some(r"C:\code"), Some(r"C:\"), None, Some("/"), None, None));
        assert_eq!((slashed(r"C:\a\b"), slashed(r"/a\b")), ("C:/a/b".into(), r"/a\b".into()));
    }

    #[test]
    fn one_windows_folder_written_two_ways_holds_the_same_paths() {
        let root = r"C:\Users\me\shop";
        assert_eq!(rest(root, r"C:\Users\me\shop\src\a.rs"), Some(r"src\a.rs"));
        assert_eq!(rest("c:/users/me/SHOP/", r"C:\Users\me\shop\src\a.rs"), Some(r"src\a.rs"));
        assert_eq!(rest_as_git("C:/Users/me/shop", r"C:\Users\me\shop\src\a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(rest(root, "C:/Users/me/shop"), Some(""));
        assert_eq!(rest(root, r"C:\Users\me\shop-two\a"), None);
        assert_eq!(rest(r"C:\", r"C:\shop"), Some("shop"));
        assert!(same(root, "c:/Users/me/shop/") && !same("/code/Shop", "/code/shop") && same("/code/shop/", "/code/shop"));
        assert_eq!((rest("/", "/a/b"), rest("/a", "/ab"), rest("", "/a")), (Some("a/b"), None, None));
    }

    #[test]
    fn joining_and_working_out_a_path_keep_the_systems_separator() {
        assert_eq!(join(r"C:\shop\", "src/a.rs"), r"C:\shop\src\a.rs");
        assert_eq!((join("C:/shop", "a"), join("/shop/", "a/b"), join("/", "a")), ("C:/shop/a".into(), "/shop/a/b".into(), "/a".into()));
        assert_eq!(normal(r"C:\shop\.\src\..\a.rs").as_deref(), Some(r"C:\shop\a.rs"));
        assert_eq!(normal("/shop/src/../a.rs").as_deref(), Some("/shop/a.rs"));
        assert_eq!((normal(r"C:\.."), normal("/.."), normal(r"\\server\share\..")), (None, None, None));
        assert_eq!((normalized(r"C:\shop\..\.."), normalized("/a/../.."), normalized(r"\\server\share\a")), (r"C:\".into(), "/".into(), r"\\server\share\a".into()));
    }

    #[test]
    fn the_home_folder_is_shortened_and_the_file_manager_named_by_system() {
        assert_eq!(tilde(r"C:\Users\me\code\shop"), r"~\code\shop");
        assert_eq!((tilde("C:/users/me"), tilde(r"D:\code")), ("~".into(), r"D:\code".into()));
        assert_eq!((tilde("/Users/me/dev"), tilde("/home/me"), tilde("/root/x"), tilde("/rooted")), ("~/dev".into(), "~".into(), "~/x".into(), "/rooted".into()));
        assert_eq!((file_manager(r"C:\a"), file_manager("/a")), ("File Explorer", "Finder"));
    }
}
