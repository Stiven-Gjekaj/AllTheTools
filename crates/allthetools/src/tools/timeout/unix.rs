//! The host file of `att timeout` on Linux and on macOS.
//!
//! The command starts in a process group of its own, so the signal reaches
//! each process that the command starts. When the command runs in a
//! terminal, its group gets the terminal, as a shell gives it to a job.
//!
//! The command is not in the group of att, so a signal to att does not reach
//! it. att catches the signal and sends it on.

use std::ffi::OsString;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use super::parse::{Ended, Outcome, Signal};
use super::{Failure, Plan};

/// The time between two checks of the command.
const POLL: Duration = Duration::from_millis(10);

pub fn run(plan: &Plan, program: &OsString, rest: &[OsString]) -> Result<Outcome, Failure> {
    let mut command = Command::new(program);
    command.args(rest);
    let terminal = !plan.foreground && owns_terminal();
    if !plan.foreground {
        command.process_group(0);
    }
    if terminal {
        // SAFETY: the closure runs in the child between fork and exec. It
        // calls only functions that are safe there: signal, tcsetpgrp and
        // getpid.
        #[allow(unsafe_code)]
        unsafe {
            command.pre_exec(|| {
                take_terminal(libc::getpid());
                Ok(())
            });
        }
    }

    // A signal that comes before the command runs waits in CAUGHT.
    catch_signals();
    let mut child = command.spawn()?;
    let target = child.id() as libc::pid_t;
    if terminal {
        // The parent sets it too, so the order of the two does not matter.
        take_terminal(target);
    }

    let result = watch(plan, &mut child, target);
    if terminal {
        // SAFETY: getpgrp has no precondition.
        #[allow(unsafe_code)]
        take_terminal(unsafe { libc::getpgrp() });
    }
    result
}

/// The last signal that came to att, or 0.
static CAUGHT: AtomicI32 = AtomicI32::new(0);

/// Write down the signal. A handler can do little more in safety.
extern "C" fn catch(signal: libc::c_int) {
    CAUGHT.store(signal, Ordering::Relaxed);
}

/// Catch each signal that would end att and leave the command behind. A
/// signal that att has to ignore, as under nohup, stays ignored, and the
/// command ignores it too.
fn catch_signals() {
    for signal in [
        libc::SIGHUP,
        libc::SIGINT,
        libc::SIGQUIT,
        libc::SIGTERM,
        libc::SIGALRM,
        libc::SIGUSR1,
        libc::SIGUSR2,
    ] {
        let handler = catch as extern "C" fn(libc::c_int);
        // SAFETY: the handler only stores a number in an atomic. exec gives
        // the command the default action again.
        #[allow(unsafe_code)]
        unsafe {
            if libc::signal(signal, handler as libc::sighandler_t) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
}

/// Wait for the command. Send it the signal when its time runs out, the kill
/// signal when the time after that runs out, and each signal that comes to
/// att itself.
fn watch(plan: &Plan, child: &mut Child, target: libc::pid_t) -> Result<Outcome, Failure> {
    let group = !plan.foreground;
    let mut timed_out = false;
    let mut killed = false;
    let mut limit = plan.limit.and_then(crate::time::end_of);
    // The time before the kill signal starts one time, with the first signal.
    let mut grace = plan.kill_after;
    let mut kill_at = None;

    loop {
        if let Some(status) = child.try_wait().map_err(|e| Failure::Other(e.into()))? {
            return Ok(outcome(status, timed_out, killed));
        }
        let caught = CAUGHT.swap(0, Ordering::Relaxed);
        let mut signal = (caught != 0).then_some(caught);
        if crate::time::passed(limit) {
            limit = None;
            timed_out = true;
            signal = Some(number(plan.signal));
        }
        if crate::time::passed(kill_at) {
            kill_at = None;
            signal = Some(libc::SIGKILL);
        }
        if let Some(signal) = signal {
            send(target, group, signal);
            killed |= signal == libc::SIGKILL;
            if let Some(grace) = grace.take().filter(|_| !killed) {
                kill_at = crate::time::end_of(grace);
            }
        }
        std::thread::sleep(POLL);
    }
}

fn outcome(status: ExitStatus, timed_out: bool, killed: bool) -> Outcome {
    let ended = match (status.code(), status.signal()) {
        (Some(code), _) => Ended::Code(code),
        (None, Some(signal)) => Ended::Signal(signal),
        (None, None) => Ended::Code(1),
    };
    Outcome {
        ended,
        timed_out,
        killed,
    }
}

fn number(signal: Signal) -> libc::c_int {
    match signal {
        Signal::Hup => libc::SIGHUP,
        Signal::Int => libc::SIGINT,
        Signal::Quit => libc::SIGQUIT,
        Signal::Kill => libc::SIGKILL,
        Signal::Usr1 => libc::SIGUSR1,
        Signal::Usr2 => libc::SIGUSR2,
        Signal::Alrm => libc::SIGALRM,
        Signal::Term => libc::SIGTERM,
    }
}

/// Send a signal to the group of the command, or to the command alone.
fn send(target: libc::pid_t, group: bool, signal: libc::c_int) {
    let pid = if group { -target } else { target };
    // SAFETY: kill has no precondition. A process that already ended gives
    // ESRCH, and the wait that comes next reads its status.
    #[allow(unsafe_code)]
    unsafe {
        libc::kill(pid, signal);
        // A stopped process gets the signal only when it goes on. The kill
        // signal needs no help.
        if signal != libc::SIGKILL {
            libc::kill(pid, libc::SIGCONT);
        }
    }
}

/// True when the input is a terminal and this process is in the foreground
/// of it.
fn owns_terminal() -> bool {
    // SAFETY: isatty, tcgetpgrp and getpgrp only read.
    #[allow(unsafe_code)]
    unsafe {
        libc::isatty(libc::STDIN_FILENO) == 1
            && libc::tcgetpgrp(libc::STDIN_FILENO) == libc::getpgrp()
    }
}

/// Give the terminal to a process group.
///
/// A process that is not in the foreground gets SIGTTOU when it does this,
/// and that signal stops it. So SIGTTOU is ignored for the call.
fn take_terminal(group: libc::pid_t) {
    // SAFETY: signal and tcsetpgrp have no precondition. The old handler goes
    // back at once.
    #[allow(unsafe_code)]
    unsafe {
        let old = libc::signal(libc::SIGTTOU, libc::SIG_IGN);
        libc::tcsetpgrp(libc::STDIN_FILENO, group);
        libc::signal(libc::SIGTTOU, old);
    }
}
