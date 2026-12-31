//! A process of macOS or Linux that `att whoport` stops.

use std::io::{Error, ErrorKind, Result};
use std::time::{Duration, Instant};

/// The time between two looks at the process.
const POLL: Duration = Duration::from_millis(50);

pub struct Process(libc::pid_t);

impl Process {
    pub fn open(pid: u32) -> Result<Self> {
        let pid = libc::pid_t::try_from(pid).map_err(|_| Error::from(ErrorKind::InvalidInput))?;
        Ok(Process(pid))
    }

    /// Send SIGTERM, which lets the process close its files first.
    pub fn stop(&self) -> Result<()> {
        // SAFETY: kill has no precondition.
        #[allow(unsafe_code)]
        let result = unsafe { libc::kill(self.0, libc::SIGTERM) };
        if result == 0 {
            Ok(())
        } else {
            Err(Error::last_os_error())
        }
    }

    /// Wait until the process ends. False means that it is still there when
    /// the time runs out.
    pub fn wait(&self, time: Duration) -> bool {
        let start = Instant::now();
        while crate::host::alive(self.0) {
            if start.elapsed() >= time {
                return false;
            }
            std::thread::sleep(POLL);
        }
        true
    }
}
