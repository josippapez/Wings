//! Windows' saved PATH. A program keeps the PATH it started with, and an installer changes only the saved one, so without
//! this Wings, and every terminal it opens, would find a new tool only once Wings is started again.

/// `path` and after it the folders of `more` it doesn't have. Windows ignores case and a `\` at the end.
#[cfg_attr(not(windows), allow(dead_code))]
fn with_folders(path: &str, more: &[String]) -> String {
    let plain = |folder: &str| folder.trim().trim_matches('"').trim_end_matches('\\').to_lowercase();
    let mut has: Vec<String> = path.split(';').map(plain).collect();
    let mut all = path.trim_end_matches(';').to_owned();
    for folder in more.iter().flat_map(|path| path.split(';')) {
        let name = plain(folder);
        if !name.is_empty() && !has.contains(&name) {
            if !all.is_empty() {
                all.push(';');
            }
            all.push_str(folder);
            has.push(name);
        }
    }
    all
}

#[cfg(windows)]
pub use windows_only::refresh;

#[cfg(windows)]
mod windows_only {
    use windows::{
        Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        core::{HSTRING, PCWSTR, w},
    };

    /// Adds what the saved PATH has by now to this process's own, which the programs and terminals it starts get, and the
    /// folder of Claude Code, whose installer leaves adding it to you.
    pub fn refresh() {
        let now = std::env::var("PATH").unwrap_or_default();
        let machine = read(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment");
        let user = read(HKEY_CURRENT_USER, "Environment");
        let claude = std::env::var("USERPROFILE").ok().map(|home| home + r"\.local\bin").filter(|folder| std::path::Path::new(folder).is_dir());
        let path = super::with_folders(&now, &[machine, user, claude].into_iter().flatten().collect::<Vec<_>>());
        if path != now {
            // SAFETY: always sound on Windows, which locks the environment itself.
            unsafe { std::env::set_var("PATH", path) };
        }
    }

    /// The `Path` saved in `key`, with the variables in it filled in.
    fn read(root: HKEY, key: &str) -> Option<String> {
        // No variable is longer.
        let mut text = vec![0u16; 32 * 1024];
        let mut bytes = (text.len() * 2) as u32;
        // SAFETY: `bytes` is the size of `text`, which outlives the call. One with variables in it counts as this kind once they are filled in.
        let read = unsafe { RegGetValueW(root, &HSTRING::from(key), w!("Path"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut bytes)) };
        read.ok().ok()?;
        // SAFETY: the call ends what it writes with a zero.
        unsafe { PCWSTR(text.as_ptr()).to_string() }.ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::System::Registry::{REG_EXPAND_SZ, RegDeleteTreeW, RegSetKeyValueW};

        #[test]
        fn the_saved_path_is_read_with_its_variables_filled_in() {
            let key = format!(r"Software\Wings test {}", std::process::id());
            let saved: Vec<u16> = "%SystemRoot%\\made-up;C:\\tools\0".encode_utf16().collect();
            let name = HSTRING::from(&key);
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &name, w!("Path"), REG_EXPAND_SZ.0, Some(saved.as_ptr().cast()), (saved.len() * 2) as u32) }.ok().unwrap();
            let read_back = read(HKEY_CURRENT_USER, &key);
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &name) }.ok().unwrap();
            assert_eq!(read_back, Some(format!(r"{}\made-up;C:\tools", std::env::var("SystemRoot").unwrap())));
            assert_eq!(read(HKEY_CURRENT_USER, &key), None);
        }

        #[test]
        fn a_program_is_looked_for_in_the_saved_folders_too() {
            let machine = read(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment").unwrap();
            let path = crate::exec::search_path().to_lowercase();
            for folder in machine.split(';').map(|folder| folder.trim_end_matches('\\').to_lowercase()) {
                assert!(path.contains(&folder), "{folder}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::with_folders;

    #[test]
    fn a_folder_saved_since_the_start_is_added_once_after_the_others() {
        let saved = [r"C:\Windows\system32;c:\git\CMD".to_owned(), r"C:\Users\me\glab;;C:\Users\me\glab\".to_owned()];
        assert_eq!(with_folders(r"C:\Mine;C:\WINDOWS\System32\;C:\Git\cmd;", &saved), r"C:\Mine;C:\WINDOWS\System32\;C:\Git\cmd;C:\Users\me\glab");
        assert_eq!(with_folders(r"C:\Mine", &[]), r"C:\Mine");
        assert_eq!(with_folders("", &saved[1..]), r"C:\Users\me\glab");
    }
}
