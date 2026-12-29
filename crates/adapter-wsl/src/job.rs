//! Windows Job Object helper for WSL child process lifecycle (docs/02 §8,
//! docs/05 §5.2 / §10.2).
//!
//! Mirrors `adapter-pty::job`: the spawned `wsl.exe` (and every descendant it
//! creates on the Windows side) is assigned to a job configured with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. When Core exits abnormally or is
//! forcefully killed, the OS closes the job handle and terminates all remaining
//! processes in the job, so no orphaned `wsl.exe` is left behind.

use std::io;

use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE},
    },
};

/// An owned Windows Job Object with `KILL_ON_JOB_CLOSE`.
pub struct JobObject {
    handle: HANDLE,
}

// The job handle is a kernel handle usable from any thread; ownership is
// exclusive to this wrapper and closed exactly once on drop.
unsafe impl Send for JobObject {}
unsafe impl Sync for JobObject {}

impl JobObject {
    /// Create an anonymous job object that terminates all member processes when
    /// the last handle to the job is closed (including Core crash/kill).
    pub fn new_kill_on_close() -> io::Result<Self> {
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                let err = io::Error::last_os_error();
                CloseHandle(handle);
                return Err(err);
            }
            Ok(Self { handle })
        }
    }

    /// Assign a running process (by PID) to this job. Descendants it spawns
    /// afterwards inherit the job automatically.
    pub fn assign_pid(&self, pid: u32) -> io::Result<()> {
        if pid == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot assign PID 0 to a Job Object",
            ));
        }
        unsafe {
            let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if process.is_null() {
                return Err(io::Error::last_os_error());
            }
            let ok = AssignProcessToJobObject(self.handle, process);
            let err = if ok == 0 {
                Some(io::Error::last_os_error())
            } else {
                None
            };
            CloseHandle(process);
            match err {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }

    /// Terminate every process currently in the job (used on explicit close).
    pub fn terminate(&self, exit_code: u32) -> io::Result<()> {
        unsafe {
            let ok = TerminateJobObject(self.handle, exit_code);
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }
}

impl Drop for JobObject {
    fn drop(&mut self) {
        unsafe {
            // Closing the last handle triggers KILL_ON_JOB_CLOSE.
            CloseHandle(self.handle);
        }
    }
}
