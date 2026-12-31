//! The control events of `att probe` on Windows.
//!
//! The copies of the blocks are only in the memory of the process, so an
//! event that ends the process also ends the data. The handler only sets a
//! flag, and the test reads the flag and writes the copies back.

use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};

static STOP: AtomicBool = AtomicBool::new(false);

#[allow(unsafe_code)]
unsafe extern "system" fn on_event(event: u32) -> i32 {
    STOP.store(true, Ordering::SeqCst);
    if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
        // Windows ends the process when the handler of a closed window
        // returns. Windows calls it on a thread of its own, so it waits here
        // while the main thread writes the data back and exits. Windows
        // gives it a few seconds.
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
    1
}

/// Take each event that a person or the host sends to stop a program. A
/// second event changes nothing, so it cannot stop the restore.
pub fn guard() {
    // SAFETY: the handler is a function that lives as long as the program.
    #[allow(unsafe_code)]
    unsafe {
        SetConsoleCtrlHandler(Some(on_event), 1);
    }
}

/// True after an event that asks the program to stop.
pub fn stopped() -> bool {
    STOP.load(Ordering::SeqCst)
}
