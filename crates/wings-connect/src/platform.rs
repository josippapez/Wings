//! What macOS and Windows each have their own of: the socket the app and the `wings` commands talk over, and the
//! process that started this one.

#[cfg(unix)]
pub use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
pub use uds_windows::{UnixListener, UnixStream};

/// The process that started this one, 0 when it can't be told.
#[cfg(unix)]
pub fn parent_id() -> u32 {
    std::os::unix::process::parent_id()
}

/// The process that started this one, 0 when it can't be told.
#[cfg(not(unix))]
pub fn parent_id() -> u32 {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let me = Pid::from_u32(std::process::id());
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), false, ProcessRefreshKind::nothing());
    system.process(me).and_then(|p| p.parent()).map_or(0, |p| p.as_u32())
}
