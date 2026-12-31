//! The host file of `att timeout` on Windows.
//!
//! Windows has no signals. The command goes into a job object, so the stop
//! reaches each process that the command starts, and the job ends them all
//! at once.

use std::ffi::OsString;
use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command, ExitStatus};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};

use super::parse::{Ended, Outcome, Signal};
use super::{Failure, Plan};

/// The time between two checks of the command.
const POLL: Duration = Duration::from_millis(10);

/// The exit code that the processes of the job get when the time runs out.
/// It is 128 and SIGTERM, as a shell on Linux reports it.
const STOPPED: u32 = 143;

struct Job(HANDLE);

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateJobObjectW and closes one time.
        #[allow(unsafe_code)]
        unsafe {
            CloseHandle(self.0);
        }
    }
}

impl Job {
    /// Set if the processes of the job end when its last handle closes.
    /// Windows closes the handle too when att itself is ended.
    fn end_with_att(&self, on: bool) -> bool {
        // SAFETY: the record holds only numbers, so all zeros is a valid
        // value. The call reads one record of the size that it gets.
        #[allow(unsafe_code)]
        unsafe {
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            if on {
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            }
            SetInformationJobObject(
                self.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) != 0
        }
    }
}

pub fn run(plan: &Plan, program: &OsString, rest: &[OsString]) -> Result<Outcome, Failure> {
    // SAFETY: both pointers may be null. The result is checked.
    #[allow(unsafe_code)]
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(Failure::Other(std::io::Error::last_os_error().into()));
    }
    let job = Job(job);
    if !job.end_with_att(true) {
        return Err(Failure::Other(std::io::Error::last_os_error().into()));
    }

    let mut child = Command::new(program).args(rest).spawn()?;
    // SAFETY: both handles are open. A process that started a child in the
    // short time before this call leaves that child outside the job.
    #[allow(unsafe_code)]
    let held = unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) } != 0;
    // A command that already ended is in no job, and that is no fault.
    if !held && child.try_wait().ok().flatten().is_none() {
        eprintln!(
            "att timeout: Windows refused the job object, so the limit stops the command only, \
             and not the processes that it starts"
        );
    }

    let status = match plan.limit {
        Some(limit) => wait_for(&mut child, limit)?,
        None => Some(child.wait().map_err(|e| Failure::Other(e.into()))?),
    };
    if let Some(status) = status {
        // The command ended in its time. A process that it left in the
        // background goes on, as on the other hosts.
        job.end_with_att(false);
        return Ok(outcome(status, false, false));
    }
    // SAFETY: the job handle is open.
    #[allow(unsafe_code)]
    unsafe {
        TerminateJobObject(job.0, STOPPED);
    }
    if !held {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| Failure::Other(e.into()))?;
    Ok(outcome(status, true, plan.signal == Signal::Kill))
}

fn wait_for(child: &mut Child, time: Duration) -> Result<Option<ExitStatus>, Failure> {
    let end = crate::time::end_of(time);
    loop {
        if let Some(status) = child.try_wait().map_err(|e| Failure::Other(e.into()))? {
            return Ok(Some(status));
        }
        if crate::time::passed(end) {
            return Ok(None);
        }
        std::thread::sleep(POLL);
    }
}

fn outcome(status: ExitStatus, timed_out: bool, killed: bool) -> Outcome {
    Outcome {
        ended: Ended::Code(status.code().unwrap_or(1)),
        timed_out,
        killed,
    }
}
