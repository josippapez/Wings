//! Keeps Wings' open files out of the programs it starts. Chromium opens its profile, its cookies and its debug socket without
//! close-on-exec, so every program started after it held them: a helper had 624 of its files open, the browser profile's
//! among them. Rust's standard library starts a program with `posix_spawnp`, or forks when that can't do what was asked
//! (a search in a `PATH` of the child's own, a `pre_exec`), so both are covered here, whoever starts the program. What is
//! meant for the child, its stdin, stdout and stderr, stays.

use std::sync::{Once, OnceLock};

use libc::{c_char, c_int, pid_t, posix_spawn_file_actions_t, posix_spawnattr_t};

type Spawn = unsafe extern "C" fn(*mut pid_t, *const c_char, *const posix_spawn_file_actions_t, *const posix_spawnattr_t, *const *mut c_char, *const *mut c_char) -> c_int;

unsafe extern "C" {
    fn posix_spawn_file_actions_addinherit_np(actions: *mut posix_spawn_file_actions_t, fd: c_int) -> c_int;
}

/// Opens only the files named for it in the child, which the kernel does as it starts: none opened meanwhile slips through.
const CLOEXEC_DEFAULT: libc::c_short = 0x4000;

/// The most files looked at in a forked child.
const FILES_MAX: c_int = 16_384;

/// Covers the programs started with a fork. Call it once as the app starts.
pub fn keep() {
    static ONCE: Once = Once::new();
    // SAFETY: the handler only calls `fcntl`, which may be called between a fork and an exec.
    ONCE.call_once(|| unsafe {
        libc::pthread_atfork(None, None, Some(close_on_exec));
    });
}

unsafe extern "C" fn close_on_exec() {
    // SAFETY: `fcntl` on a number that isn't an open file only fails.
    unsafe {
        for fd in 3..libc::getdtablesize().min(FILES_MAX) {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags != -1 {
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }
}

fn real() -> Spawn {
    static REAL: OnceLock<usize> = OnceLock::new();
    let at = *REAL.get_or_init(|| unsafe { libc::dlsym(libc::RTLD_NEXT, c"posix_spawnp".as_ptr()) } as usize);
    assert!(at != 0, "the system has posix_spawnp");
    // SAFETY: it is the system's own function of this name.
    unsafe { std::mem::transmute::<usize, Spawn>(at) }
}

/// The system's `posix_spawnp`, for the standard library in this program, with only the standard streams left open in the
/// child beside what the caller set up. Chromium's framework starts its processes with the system's own.
///
/// # Safety
/// As `posix_spawnp`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnp(pid: *mut pid_t, file: *const c_char, actions: *const posix_spawn_file_actions_t, attrs: *const posix_spawnattr_t, argv: *const *mut c_char, envp: *const *mut c_char) -> c_int {
    // SAFETY: the standard library always gives both, its own and not shared; without them nothing is changed.
    unsafe {
        if !actions.is_null() && !attrs.is_null() {
            let mut flags: libc::c_short = 0;
            if libc::posix_spawnattr_getflags(attrs, &mut flags) == 0 {
                libc::posix_spawnattr_setflags(attrs.cast_mut(), flags | CLOEXEC_DEFAULT);
                for fd in (0..3).filter(|fd| libc::fcntl(*fd, libc::F_GETFD) != -1) {
                    posix_spawn_file_actions_addinherit_np(actions.cast_mut(), fd);
                }
            }
        }
        real()(pid, file, actions, attrs, argv, envp)
    }
}

#[cfg(test)]
mod tests {
    use std::{os::unix::process::CommandExt, process::{Command, Stdio}};

    /// A file this program has open without close-on-exec, as Chromium has its own.
    fn leaky() -> std::os::fd::RawFd {
        // SAFETY: a plain open, never closed.
        let fd = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY) };
        assert!(fd > 2);
        unsafe { libc::fcntl(fd, libc::F_SETFD, 0) };
        fd
    }

    fn sees(command: &mut Command, fd: i32) -> String {
        let out = command.args(["-c", &format!("test -e /dev/fd/{fd} && echo open || echo closed; cat; echo to-stderr >&2")]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().and_then(|mut child| {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(b"in")?;
            child.wait_with_output()
        }).unwrap();
        format!("{}|{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    #[test]
    fn a_program_started_holds_none_of_the_apps_files_and_keeps_its_streams() {
        super::keep();
        let fd = leaky();
        let expected = "closed\nin|to-stderr\n";
        assert_eq!(sees(&mut Command::new("/bin/sh"), fd), expected, "spawned");
        assert_eq!(sees(Command::new("sh").env("PATH", "/bin:/usr/bin"), fd), expected, "found in its own PATH");
        let mut forks = Command::new("/bin/sh");
        // SAFETY: it does nothing.
        unsafe { forks.pre_exec(|| Ok(())) };
        assert_eq!(sees(&mut forks, fd), expected, "forked");
        let inherits = Command::new("/bin/sh").args(["-c", "true"]).status().unwrap();
        assert!(inherits.success(), "streams of the app's own");
    }
}
