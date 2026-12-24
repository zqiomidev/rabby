//! Windows Job Object helper for child process lifecycle (docs/02 §8,
//! docs/07 §10.2, docs/11 §6).
//!
//! Every spawned PTY child (and every descendant it creates) is assigned to a
//! job configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. When the Core
//! process exits abnormally or is forcefully killed, the OS closes the job
//! handle and terminates all remaining processes in the job, so no shell /
//! ConPTY helper / `wsl.exe` children are left behind.

use std::io;

use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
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
            let ok = windows_sys::Win32::System::JobObjects::TerminateJobObject(
                self.handle,
                exit_code,
            );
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::Command,
        time::{Duration, Instant},
    };

    fn process_exists(pid: u32) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle as Close;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess as Open, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        const STILL_ACTIVE: u32 = 259;
        unsafe {
            let h = Open(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(h, &mut code);
            Close(h);
            ok != 0 && code == STILL_ACTIVE
        }
    }

    fn wait_gone(pid: u32, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !process_exists(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        !process_exists(pid)
    }

    #[test]
    fn job_object_assigns_and_validates_pid() {
        let job = JobObject::new_kill_on_close().unwrap();
        assert!(job.assign_pid(0).is_err());
        assert!(job.assign_pid(u32::MAX).is_err());
    }

    #[test]
    fn drop_job_kills_member_process_tree() {
        // Start a hidden `cmd.exe` (which spawns a `ping` child) and report its PID.
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$p = Start-Process -FilePath cmd.exe -ArgumentList '/C','ping -n 60 127.0.0.77 > NUL' -PassThru -WindowStyle Hidden; Write-Output $p.Id",
            ])
            .output()
            .expect("failed to start powershell");
        let pid: u32 = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .expect("could not parse spawned cmd.exe pid");
        assert!(process_exists(pid), "spawned process {pid} should be alive");

        let job = JobObject::new_kill_on_close().unwrap();
        job.assign_pid(pid).unwrap();
        assert!(process_exists(pid));
        drop(job);
        assert!(
            wait_gone(pid, Duration::from_secs(5)),
            "process {pid} (and its descendants) should be killed when the job closes"
        );
    }

    #[test]
    fn explicit_terminate_kills_job_processes() {
        let mut child = Command::new("cmd.exe")
            .args(["/C", "ping -n 60 127.0.0.77 > NUL"])
            .spawn()
            .unwrap();
        let pid = child.id();
        let job = JobObject::new_kill_on_close().unwrap();
        job.assign_pid(pid).unwrap();
        job.terminate(1).unwrap();
        assert!(wait_gone(pid, Duration::from_secs(5)));
        let _ = child.wait();
    }
}
