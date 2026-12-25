//! A program Wings started for a plugin, and how it is ended with what it started in turn.

use std::process::Child;

/// A running program. On Windows it is in a job object with everything it starts, since a program there is often a
/// script (`claude.cmd`) that runs the real one: killing only the script would leave that running, with its end of the
/// pipes open.
pub(crate) struct Started {
    pub child: Child,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}

impl Started {
    pub fn new(child: Child) -> Self {
        Self {
            #[cfg(windows)]
            job: job_of(&child).ok(),
            child,
        }
    }

    /// Ends the program, and on Windows everything it started. A program that ends by itself leaves what it started
    /// running, like a sign-in's helper: only this ends that.
    pub fn kill(&mut self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: the job's handle is open for as long as `self` is.
            let ended = unsafe { windows::Win32::System::JobObjects::TerminateJobObject(windows::Win32::Foundation::HANDLE(job.as_raw_handle()), 1) };
            if ended.is_ok() {
                return;
            }
        }
        let _ = self.child.kill();
    }
}

/// A new job with `child` in it. What the program starts from then on is in it too.
#[cfg(windows)]
fn job_of(child: &Child) -> windows::core::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW},
    };
    // SAFETY: the new job's handle is owned here and nowhere else, and the child's is open while `child` is borrowed.
    unsafe {
        let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0);
        AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))?;
        Ok(job)
    }
}
