use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
};

use anyhow::Context;
#[cfg(unix)]
use portable_pty::Child;
#[cfg(windows)]
use portable_pty::ChildKiller;
use portable_pty::{native_pty_system, CommandBuilder, ExitStatus, MasterPty, PtySize};

use crate::shell::{pane_command, pane_env};

/// Owns a PTY and its child. The host owns the only output read loop.
pub struct PtyProcess {
    writer: Mutex<Box<dyn Write + Send>>,
    /// Only Windows takes it out, to close the pseudoconsole (`windows::Console`).
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    #[cfg(unix)]
    child: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    #[cfg(windows)]
    console: windows::Console,
    pid: Option<u32>,
    exit: Arc<Mutex<Option<std::io::Result<ExitStatus>>>>,
}

impl PtyProcess {
    /// `claude_config_dir` is the Claude Code account folder the pane's project uses, or `None` for the default one.
    pub fn spawn(
        cwd: &Path,
        pane_id: &str,
        cols: u16,
        rows: u16,
        claude_config_dir: Option<&Path>,
    ) -> anyhow::Result<Self> {
        Self::spawn_command(
            pane_command(cwd, pane_env(claude_config_dir), pane_id),
            PtySize {
                rows,
                cols,
                ..PtySize::default()
            },
        )
    }

    pub fn spawn_command(command: CommandBuilder, size: PtySize) -> anyhow::Result<Self> {
        #[cfg(windows)]
        windows::keep_dlls_out_of_the_current_folder();
        let pair = native_pty_system().openpty(size)?;
        // Take the writer before spawning so a handle failure cannot orphan a child.
        let writer = pair.master.take_writer()?;
        let child = pair.slave.spawn_command(command)?;
        drop(pair.slave);
        let pid = child.process_id();
        let exit = Arc::new(Mutex::new(None));
        #[cfg(windows)]
        let (console, master) = windows::Console::watch(pair.master, child, exit.clone())?;
        #[cfg(unix)]
        let master = Arc::new(Mutex::new(Some(pair.master)));
        Ok(Self {
            pid,
            writer: Mutex::new(writer),
            master,
            #[cfg(unix)]
            child: Arc::new(Mutex::new(Some(child))),
            #[cfg(windows)]
            console,
            exit,
        })
    }

    pub fn process_id(&self) -> Option<u32> {
        self.pid
    }

    /// The folder the shell is in now, which follows its `cd`. `None` once it has exited, and on
    /// platforms other than macOS and Linux.
    pub fn cwd(&self) -> Option<PathBuf> {
        cwd_of(self.pid?)
    }

    pub fn reader(&self) -> anyhow::Result<Box<dyn Read + Send>> {
        #[cfg(windows)]
        if let Some(reader) = self.console.reader() {
            return Ok(reader);
        }
        let master = self.master.lock().unwrap();
        master
            .as_ref()
            .context("the terminal has closed")?
            .try_clone_reader()
    }

    pub fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        let mut writer = self.writer.lock().unwrap();
        writer.write_all(data)?;
        writer.flush()?;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        // No master: Windows closed it, as the shell has ended and there is nothing left to resize.
        let Some(master) = &*self.master.lock().unwrap() else {
            return Ok(());
        };
        master.resize(PtySize {
            rows,
            cols,
            ..PtySize::default()
        })
    }

    #[cfg(unix)]
    pub fn foreground_pid(&self) -> Option<u32> {
        self.master
            .lock()
            .unwrap()
            .as_ref()?
            .process_group_leader()
            .map(|pid| pid as u32)
    }

    #[cfg(not(unix))]
    pub fn foreground_pid(&self) -> Option<u32> {
        None
    }

    /// Ends the pane and reaps its child off the calling thread.
    #[cfg(unix)]
    pub fn kill(&self) {
        self.finish(true);
    }

    /// Ends the pane and what runs in it, without waiting for either.
    #[cfg(windows)]
    pub fn kill(&self) {
        self.console.kill(&self.master);
    }

    /// Call at reader EOF to reap a natural exit without changing its exit status.
    #[cfg(unix)]
    pub fn reap(&self) {
        let Some(pid) = self.pid else { return };
        let (child, exit) = (self.child.clone(), self.exit.clone());
        thread::spawn(move || {
            // A child can close the PTY and keep running, so wait for the exit without reaping it.
            // The handle stays here until then, so kill and drop can still end the child.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            while unsafe {
                libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT,
                )
            } == -1
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
            }
            // None when kill took the child first. It reaps the child itself.
            let Some(mut child) = child.lock().unwrap().take() else {
                return;
            };
            *exit.lock().unwrap() = Some(child.wait());
        });
    }

    /// Windows reaps the child as it exits, which is also what ends the reader.
    #[cfg(windows)]
    pub fn reap(&self) {}

    #[cfg(unix)]
    fn finish(&self, terminate: bool) {
        let Some(mut child) = self.child.lock().unwrap().take() else {
            return;
        };
        let exit = self.exit.clone();
        thread::spawn(move || {
            // portable-pty's kill can include a grace period. Neither it nor wait runs on the UI.
            let result = if terminate {
                match child.try_wait() {
                    Ok(Some(status)) => Ok(status),
                    _ => {
                        let _ = child.kill();
                        child.wait()
                    }
                }
            } else {
                child.wait()
            };
            *exit.lock().unwrap() = Some(result);
        });
    }

    /// None until kill/EOF cleanup has reaped the child. Never waits for a running process.
    pub fn exit_status(&self) -> std::io::Result<Option<ExitStatus>> {
        match self.exit.lock().unwrap().as_ref() {
            Some(Ok(status)) => Ok(Some(status.clone())),
            Some(Err(error)) => Err(std::io::Error::new(error.kind(), error.to_string())),
            None => Ok(None),
        }
    }
}

/// The folder process `pid` is in now. `None` once it has exited, and on platforms other than macOS and Linux.
pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStringExt;
        let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        let read = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDVNODEPATHINFO,
                0,
                (&mut info as *mut libc::proc_vnodepathinfo).cast(),
                size,
            )
        };
        if read != size {
            return None;
        }
        let path: Vec<u8> = info
            .pvi_cdir
            .vip_path
            .iter()
            .flatten()
            .take_while(|c| **c != 0)
            .map(|c| *c as u8)
            .collect();
        (!path.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(path)))
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

impl Drop for PtyProcess {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    type Master = Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>;

    /// What ConPTY needs that a Unix PTY doesn't. Its output doesn't end when the shell exits: the pseudoconsole keeps
    /// it open until it is closed, so a thread waits for the shell and closes it. Closing can wait until the output is
    /// read (before Windows 11 24H2), so it never happens on the caller's thread or the reader's.
    pub(super) struct Console {
        killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
        /// Made at spawn, so a shell that exits at once can still be read after its console is closed.
        reader: Mutex<Option<Box<dyn Read + Send>>>,
        /// Reads what is left of a killed pane, so closing never waits for a reader that stopped or never started.
        drain: Mutex<Option<Box<dyn Read + Send>>>,
    }

    impl Console {
        pub(super) fn watch(
            master: Box<dyn MasterPty + Send>,
            mut child: Box<dyn portable_pty::Child + Send + Sync>,
            exit: Arc<Mutex<Option<std::io::Result<ExitStatus>>>>,
        ) -> anyhow::Result<(Self, Master)> {
            let console = Self {
                killer: Mutex::new(child.clone_killer()),
                reader: Mutex::new(Some(master.try_clone_reader()?)),
                drain: Mutex::new(Some(master.try_clone_reader()?)),
            };
            let master: Master = Arc::new(Mutex::new(Some(master)));
            let closing = master.clone();
            thread::spawn(move || {
                let status = child.wait();
                // Before the close, so whoever sees the output end finds the status.
                *exit.lock().unwrap() = Some(status);
                // Its own statement, so the lock is free while the close runs.
                let master = closing.lock().unwrap().take();
                drop(master);
            });
            Ok((console, master))
        }

        pub(super) fn reader(&self) -> Option<Box<dyn Read + Send>> {
            self.reader.lock().unwrap().take()
        }

        /// Ends the shell, then closes the console, which sends `CTRL_CLOSE_EVENT` to all still attached to it and
        /// ends those that stay, so no job object is needed. As in any Windows terminal, what left the console (a
        /// window of its own, a detached process) goes on.
        pub(super) fn kill(&self, master: &Master) {
            let Some(mut drain) = self.drain.lock().unwrap().take() else {
                return;
            };
            // portable-pty 0.9 reports a successful kill as an error, and a shell that already ended needs none.
            let _ = self.killer.lock().unwrap().kill();
            thread::spawn(move || std::io::copy(&mut drain, &mut std::io::sink()));
            let master = master.lock().unwrap().take();
            thread::spawn(move || drop(master));
        }
    }

    /// portable-pty loads `conpty.dll` by its bare name, the one next to the program before Windows' own. Without one
    /// there, Windows would go on to the current folder, which can be a project's.
    pub(super) fn keep_dlls_out_of_the_current_folder() {
        #[link(name = "kernel32")]
        extern "system" {
            fn SetDllDirectoryW(path: *const u16) -> i32;
        }
        // An empty path takes the current folder out of the search (`SetDllDirectoryW`'s documentation).
        unsafe { SetDllDirectoryW([0].as_ptr()) };
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::{
        sync::mpsc::{self, Receiver},
        time::{Duration, Instant},
    };

    // PowerShell starts slowly on a busy build machine.
    const TIMEOUT: Duration = Duration::from_secs(60);

    struct Session {
        process: PtyProcess,
        output: Receiver<Vec<u8>>,
        done: Receiver<()>,
        seen: Vec<u8>,
        answered: [bool; 2],
    }

    /// The text without its escape sequences, which ConPTY puts between words as it likes.
    fn text(bytes: &[u8]) -> String {
        let all = String::from_utf8_lossy(bytes);
        let mut chars = all.chars();
        let mut text = String::new();
        while let Some(c) = chars.next() {
            if c != '\x1b' {
                text.push(c);
                continue;
            }
            match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                // Ends with a bell, or with `ESC \\`: a title's path has backslashes of its own.
                Some(']') => {
                    if chars.by_ref().find(|&c| c == '\x07' || c == '\x1b') == Some('\x1b') {
                        chars.next();
                    }
                }
                _ => {}
            }
        }
        text
    }

    impl Session {
        fn new(process: PtyProcess) -> Self {
            let mut reader = process.reader().unwrap();
            let (tx, output) = mpsc::channel();
            let (finished, done) = mpsc::channel();
            thread::spawn(move || {
                let mut buf = [0; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                let _ = finished.send(());
            });
            Self {
                process,
                output,
                done,
                seen: Vec::new(),
                answered: [false; 2],
            }
        }

        /// ConPTY asks where the cursor is and what the terminal is, and takes no input until it hears.
        fn answer(&mut self) {
            let queries = [("\x1b[6n", "\x1b[1;1R"), ("\x1b[c", "\x1b[?62c")];
            for ((query, reply), answered) in queries.into_iter().zip(&mut self.answered) {
                if !*answered
                    && self
                        .seen
                        .windows(query.len())
                        .any(|w| w == query.as_bytes())
                {
                    *answered = true;
                    self.process.write(reply.as_bytes()).unwrap();
                }
            }
        }

        fn until(&mut self, found: impl Fn(&str) -> bool) -> String {
            let deadline = Instant::now() + TIMEOUT;
            while !found(&text(&self.seen)) {
                let left = deadline.saturating_duration_since(Instant::now());
                let bytes = self.output.recv_timeout(left).unwrap_or_else(|_| {
                    panic!("PTY output timed out after {:?}", text(&self.seen))
                });
                self.seen.extend(bytes);
                self.answer();
            }
            text(&std::mem::take(&mut self.seen))
        }

        /// Everything left, once the reader has reached the end.
        fn rest(&mut self) -> String {
            self.done
                .recv_timeout(TIMEOUT)
                .expect("PTY reader did not end");
            self.seen.extend(self.output.try_iter().flatten());
            text(&self.seen)
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            self.process.kill();
        }
    }

    fn reaped(exit: &Mutex<Option<std::io::Result<ExitStatus>>>) -> ExitStatus {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = exit.lock().unwrap().as_ref() {
                return status.as_ref().unwrap().clone();
            }
            assert!(Instant::now() < deadline, "the child was not reaped");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_real_shell_takes_input_sees_a_resize_and_its_exit_ends_the_reader() {
        let process =
            PtyProcess::spawn(&std::env::temp_dir(), "shared-test", 80, 24, None).unwrap();
        let mut session = Session::new(process);
        assert!(session.process.process_id().is_some());
        session.until(|text| text.contains('>'));
        // Put together by the shell, so the echo of what was typed doesn't match.
        session
            .process
            .write(b"'env:' + $env:WINGS_PANE_ID + ':' + $env:TERM_PROGRAM\r")
            .unwrap();
        session.until(|text| text.contains("env:shared-test:Wings"));
        session.process.resize(92, 31).unwrap();
        session
            .process
            .write(b"while ([Console]::WindowWidth -ne 92) { sleep -m 50 }; 'size:' + [Console]::WindowWidth + 'x' + [Console]::WindowHeight\r")
            .unwrap();
        session.until(|text| text.contains("size:92x31"));
        session
            .process
            .write(b"1..200; 'last-' + 'words'; exit 7\r")
            .unwrap();
        let rest = session.rest();
        assert!(
            rest.contains("last-words"),
            "the last output is kept: {rest:?}"
        );
        assert_eq!(reaped(&session.process.exit).exit_code(), 7);
        // Nothing is left to resize, which is not an error.
        session.process.resize(80, 24).unwrap();
    }

    fn running(pid: u32) -> bool {
        let list = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&list.stdout)
            .split_whitespace()
            .any(|word| word == pid.to_string())
    }

    #[test]
    fn kill_ends_a_running_shell_and_what_it_started_without_waiting() {
        let mut command = CommandBuilder::new("powershell.exe");
        command.args([
            "-NoLogo",
            "-NoProfile",
            "-Command",
            "$p = Start-Process ping.exe -ArgumentList '-n','300','127.0.0.1' -NoNewWindow -PassThru; 'child=' + $p.Id + ';'; Start-Sleep 300",
        ]);
        let mut session =
            Session::new(PtyProcess::spawn_command(command, PtySize::default()).unwrap());
        let pid = |text: &str| -> Option<u32> {
            text.split_once("child=")?.1.split_once(';')?.0.parse().ok()
        };
        let child = pid(&session.until(|text| pid(text).is_some())).unwrap();
        assert!(running(child));
        let start = Instant::now();
        session.process.kill();
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "kill blocked the caller"
        );
        assert!(!reaped(&session.process.exit).success());
        session.rest();
        let deadline = Instant::now() + TIMEOUT;
        while running(child) {
            assert!(
                Instant::now() < deadline,
                "what the shell started is still running"
            );
            thread::sleep(Duration::from_millis(100));
        }
        // Cleanup is idempotent.
        session.process.kill();
    }

    #[test]
    fn dropping_a_pane_nobody_reads_does_not_hang() {
        let mut command = CommandBuilder::new("cmd.exe");
        command.args([
            "/d",
            "/c",
            "for",
            "/L",
            "%i",
            "in",
            "(1,1,1000000)",
            "do",
            "@echo",
            "%i",
        ]);
        let process = PtyProcess::spawn_command(command, PtySize::default()).unwrap();
        let exit = process.exit.clone();
        // Long enough to fill the pipe nobody empties.
        thread::sleep(Duration::from_secs(2));
        let start = Instant::now();
        drop(process);
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "drop blocked the caller"
        );
        reaped(&exit);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        sync::mpsc::{self, Receiver},
        time::{Duration, Instant},
    };

    const TIMEOUT: Duration = Duration::from_secs(10);

    struct Session {
        process: PtyProcess,
        output: Receiver<Vec<u8>>,
        done: Receiver<()>,
        reader: Option<thread::JoinHandle<()>>,
    }

    impl Session {
        fn new(process: PtyProcess) -> Self {
            let mut reader = process.reader().unwrap();
            let (tx, output) = mpsc::channel();
            let (finished, done) = mpsc::channel();
            let reader = thread::spawn(move || {
                let mut buf = [0; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                let _ = finished.send(());
            });
            Self {
                process,
                output,
                done,
                reader: Some(reader),
            }
        }

        fn until(&self, marker: &str) -> Vec<u8> {
            let deadline = Instant::now() + TIMEOUT;
            let mut bytes = Vec::new();
            while !String::from_utf8_lossy(&bytes).contains(marker) {
                bytes.extend(
                    self.output
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .expect("PTY output timed out"),
                );
            }
            bytes
        }

        fn reaped(&self) -> ExitStatus {
            let deadline = Instant::now() + TIMEOUT;
            loop {
                if let Some(status) = self.process.exit_status().unwrap() {
                    return status;
                }
                assert!(
                    Instant::now() < deadline,
                    "child {:?} was not reaped",
                    self.process.process_id()
                );
                thread::sleep(Duration::from_millis(10));
            }
        }

        fn join_reader(&mut self) {
            if self.reader.is_some() && self.done.recv_timeout(TIMEOUT).is_ok() {
                self.reader.take().unwrap().join().unwrap();
            }
            assert!(
                self.reader.is_none(),
                "PTY reader did not exit for {:?}",
                self.process.process_id()
            );
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            self.process.kill();
            if self.reader.is_some() {
                if self.done.recv_timeout(TIMEOUT).is_ok() {
                    let _ = self.reader.take().unwrap().join();
                } else {
                    eprintln!(
                        "PTY reader cleanup timed out for {:?}",
                        self.process.process_id()
                    );
                }
            }
        }
    }

    #[test]
    fn real_shell_preserves_environment_input_resize_and_exit_status() {
        let process =
            PtyProcess::spawn(&std::env::temp_dir(), "shared-test", 80, 24, None).unwrap();
        let mut session = Session::new(process);
        assert!(session.process.process_id().is_some());
        session.process.write(b"printf '\\nshared-''env:%s:%s:%s:%s:%s\\n' \"$TERM\" \"$COLORTERM\" \"$TERM_PROGRAM\" \"$WINGS_ENV\" \"$WINGS_PANE_ID\"; stty size\r").unwrap();
        let output = session.until("24 80");
        assert!(String::from_utf8_lossy(&output)
            .contains("shared-env:xterm-256color:truecolor:Wings:1:shared-test"));
        assert!(session.process.foreground_pid().is_some());
        session.process.resize(92, 31).unwrap();
        session
            .process
            .write(b"printf '\\nresized-''size:'; stty size\r")
            .unwrap();
        session.until("resized-size:31 92");
        session
            .process
            .write(b"read -r value; printf '\\nshared-''input:%s\\n' \"$value\"\rhello-world\r")
            .unwrap();
        session.until("shared-input:hello-world");
        session.process.write(b"exit 7\r").unwrap();
        session.join_reader();
        session.process.reap();
        assert_eq!(session.reaped().exit_code(), 7);
    }

    #[test]
    fn kill_returns_without_waiting_for_a_shell_which_ignores_hangup_and_reaps_it() {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "trap '' HUP; printf READY; read value"]);
        let mut session =
            Session::new(PtyProcess::spawn_command(command, PtySize::default()).unwrap());
        session.until("READY");
        let start = Instant::now();
        session.process.kill();
        assert!(
            start.elapsed() < Duration::from_millis(150),
            "kill blocked the caller"
        );
        assert!(!session.reaped().success());
        session.join_reader();
        // Cleanup is idempotent even after a child was reaped.
        session.process.kill();
    }

    #[test]
    fn dropping_the_process_kills_and_reaps_the_child() {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "read value"]);
        let process = PtyProcess::spawn_command(command, PtySize::default()).unwrap();
        let exit = process.exit.clone();
        let pid = process.process_id();
        drop(process);
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = exit.lock().unwrap().as_ref() {
                assert!(status.is_ok(), "reaping dropped child {pid:?} failed");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "dropped child {pid:?} was not reaped"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    struct EofCleanup {
        pid: u32,
        exit: Arc<Mutex<Option<std::io::Result<ExitStatus>>>>,
        armed: bool,
    }

    impl Drop for EofCleanup {
        fn drop(&mut self) {
            if !self.armed {
                return;
            }
            let mut kill = std::process::Command::new("/bin/kill")
                .args(["-KILL", &self.pid.to_string()])
                .spawn()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(2);
            while kill.try_wait().unwrap().is_none() {
                if Instant::now() >= deadline {
                    let _ = std::process::Child::kill(&mut kill);
                    let _ = kill.wait();
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            let deadline = Instant::now() + Duration::from_secs(2);
            while self.exit.lock().unwrap().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            if self.exit.lock().unwrap().is_none() {
                eprintln!("test child {} still needs cleanup", self.pid);
            }
        }
    }

    // On Linux a child that closes its terminal and ignores HUP gives the reader EOF while it keeps
    // running. macOS keeps the terminal open for the session leader, so call reap directly.
    fn eof_before_exit() -> (Session, EofCleanup) {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args([
            "-c",
            "trap '' HUP; printf EOF_READY; while :; do sleep 1; done",
        ]);
        let session = Session::new(PtyProcess::spawn_command(command, PtySize::default()).unwrap());
        let cleanup = EofCleanup {
            pid: session.process.process_id().unwrap(),
            exit: session.process.exit.clone(),
            armed: true,
        };
        session.until("EOF_READY");
        session.process.reap();
        (session, cleanup)
    }

    fn assert_eof_child_reaped(cleanup: &mut EofCleanup) {
        let deadline = Instant::now() + TIMEOUT;
        while cleanup.exit.lock().unwrap().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            cleanup.exit.lock().unwrap().is_some(),
            "HUP-ignoring child {} survived EOF and termination",
            cleanup.pid
        );
        cleanup.armed = false;
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn cwd_follows_the_shell_into_the_folder_it_changed_to() {
        let start = std::env::temp_dir().canonicalize().unwrap();
        let target = start.join(format!("wings-terminal-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&target).unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.cwd(&start);
        command.args([
            "-c",
            "printf START; read go; cd \"$0\" && printf MOVED; sleep 30",
            target.to_str().unwrap(),
        ]);
        let session = Session::new(PtyProcess::spawn_command(command, PtySize::default()).unwrap());
        session.until("START");
        assert_eq!(
            session.process.cwd().unwrap().canonicalize().unwrap(),
            start
        );
        session.process.write(b"go\r").unwrap();
        session.until("MOVED");
        assert_eq!(
            session.process.cwd().unwrap().canonicalize().unwrap(),
            target
        );
        drop(session);
        std::fs::remove_dir(&target).unwrap();
    }

    #[test]
    fn kill_after_eof_reaps_a_hup_ignoring_child() {
        let (session, mut cleanup) = eof_before_exit();
        let start = Instant::now();
        session.process.kill();
        assert!(
            start.elapsed() < Duration::from_millis(150),
            "kill blocked the caller"
        );
        assert_eof_child_reaped(&mut cleanup);
    }

    #[test]
    fn drop_after_eof_reaps_a_hup_ignoring_child() {
        let (session, mut cleanup) = eof_before_exit();
        drop(session);
        assert_eof_child_reaped(&mut cleanup);
    }
}
