//! The signals of `att probe` on Linux and on macOS.
//!
//! The copies of the blocks are only in the memory of the process, so a
//! signal that ends the process also ends the data. The handler only sets a
//! flag, and the test reads the flag and writes the copies back.

use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// Take each signal that a person, a terminal or the host sends to stop a
/// program. A second signal changes nothing, so it cannot stop the restore.
pub fn guard() {
    let handler: extern "C" fn(libc::c_int) = on_signal;
    // SAFETY: the record holds only numbers, so all zeros is a valid value.
    // The handler only stores into an atomic, which a handler can do. Each
    // call takes a record that lives for the call.
    #[allow(unsafe_code)]
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handler as usize;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
            let mut old: libc::sigaction = std::mem::zeroed();
            // A signal that the parent ignores, as nohup does, stays ignored.
            if libc::sigaction(signal, std::ptr::null(), &mut old) == 0
                && old.sa_sigaction != libc::SIG_IGN
            {
                libc::sigaction(signal, &action, std::ptr::null_mut());
            }
        }
        // Ctrl-Z would leave the test data on the drive, and a closed pipe
        // would end the process.
        libc::signal(libc::SIGTSTP, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

/// True after a signal that asks the program to stop.
pub fn stopped() -> bool {
    STOP.load(Ordering::SeqCst)
}
