//! Run a command that ships with the host, and read its machine output.
//!
//! A tool uses this only when the host has no public API for the data, or
//! when the API is very large for the job. CONTRIBUTING.md gives the rule.

use std::fs::File;
use std::io::{ErrorKind, Read, Seek, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result, anyhow, bail};

/// The error of a program that did not start.
fn not_started(program: &str, error: std::io::Error, hint: Option<&str>) -> anyhow::Error {
    match hint {
        Some(hint) if error.kind() == ErrorKind::NotFound => {
            anyhow!("this host has no `{program}`. {hint}")
        }
        None if error.kind() == ErrorKind::NotFound => anyhow!("this host has no `{program}`"),
        _ => anyhow::Error::from(error).context(format!("could not start `{program}`")),
    }
}

/// The first line with text that a program wrote on the error stream.
fn reason(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    first.trim().to_owned()
}

/// Run a program, and give what it wrote on the output stream.
///
/// A program that is missing gives an error that names it, and the `hint`
/// when there is one. A program that fails gives an error with the first
/// line that it wrote on the error stream.
pub fn output(program: &str, args: &[&str], hint: Option<&str>) -> Result<Vec<u8>> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| not_started(program, e, hint))?;
    if !out.status.success() {
        bail!(
            "`{program}` failed ({}): {}",
            out.status,
            reason(&out.stderr)
        );
    }
    Ok(out.stdout)
}

/// Run a program, and give its output as text.
pub fn text(program: &str, args: &[&str], hint: Option<&str>) -> Result<String> {
    let bytes = output(program, args, hint)?;
    String::from_utf8(bytes).with_context(|| format!("`{program}` wrote text that is not UTF-8"))
}

/// True when a program with this name is in a directory of PATH.
///
/// Windows also tries each suffix of PATHEXT, as its shell does.
pub fn on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let suffixes: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_owned())
            .split(';')
            .map(str::to_owned)
            .chain(std::iter::once(String::new()))
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path).any(|dir| {
        suffixes
            .iter()
            .any(|suffix| dir.join(format!("{program}{suffix}")).is_file())
    })
}

/// A file with no name for the error stream of a program.
fn error_file() -> std::io::Result<File> {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let name = format!("att-errors-{}-{number}", std::process::id());
    let path = std::env::temp_dir().join(name);
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    // The handle keeps the file until each program closes it.
    std::fs::remove_file(&path)?;
    Ok(file)
}

/// Run a program, give it `input` on its input stream, and wait for it.
///
/// A program such as xclip leaves a process in the background, and that
/// process keeps the error stream open. So the error stream goes to a file:
/// the end of a pipe would not come.
pub fn feed(program: &str, args: &[&str], input: &[u8], hint: Option<&str>) -> Result<()> {
    let mut errors = error_file().context("could not make a temporary file")?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(errors.try_clone()?)
        .spawn()
        .map_err(|e| not_started(program, e, hint))?;
    // The input closes at the end of this statement, so the program sees its
    // end. A program that fails can stop before it reads all of the input,
    // and then its own message is the reason.
    let written = child.stdin.take().map(|mut stdin| stdin.write_all(input));
    let status = child.wait()?;
    if !status.success() {
        let mut stderr = Vec::new();
        errors.rewind()?;
        errors.read_to_end(&mut stderr)?;
        bail!("`{program}` failed ({status}): {}", reason(&stderr));
    }
    written
        .transpose()
        .with_context(|| format!("could not write to `{program}`"))?;
    Ok(())
}

/// The exit code of a command that ended. A command that a signal ended has
/// no code, and it gives 128 and the signal number, as a shell reports it.
pub fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(1)
}

/// True when the process exists. A process of another user gives EPERM, and
/// it exists too. The number 0 is no process: the host reads it as the own
/// group.
#[cfg(unix)]
pub fn alive(pid: libc::pid_t) -> bool {
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 checks the process and sends nothing.
    #[allow(unsafe_code)]
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Run lsof on macOS. Its exit code 1 can mean that it found nothing, so the
/// tool decides what the code says.
///
/// lsof writes a character that is not ASCII as `\xc3\xa9` when the locale is
/// not UTF-8, as in cron and in a launchd job.
#[cfg(target_os = "macos")]
pub fn lsof(args: &[&str]) -> Result<std::process::Output> {
    Command::new("lsof")
        .args(args)
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .context("could not start lsof")
}

/// Run a PowerShell script on Windows, and give its output as text.
///
/// The script sets the output encoding to UTF-8 first, so a name in any
/// language arrives whole. A script asks for JSON with `ConvertTo-Json`, and
/// never for the text that PowerShell writes for a person, because that text
/// changes with the language of the host.
#[cfg(windows)]
pub fn powershell(script: &str) -> Result<String> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'; \
         [Console]::OutputEncoding = [System.Text.Encoding]::UTF8; {script}"
    );
    text(
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", &script],
        None,
    )
}

/// Run a PowerShell script on Windows with values in its environment, and give
/// its output as text. `failed` starts the error of a script that fails.
///
/// The text of a person goes into a variable and not into the script, so no
/// quote in it can end a string of the script.
#[cfg(windows)]
pub fn powershell_with(script: &str, values: &[(&str, &str)], failed: &str) -> Result<String> {
    let script = format!("$ErrorActionPreference = 'Stop'; {script}");
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .envs(values.iter().copied())
        .stdin(Stdio::null())
        .output()
        .context("could not start PowerShell")?;
    if !out.status.success() {
        bail!("{failed}: {}", reason(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::feed;
    use super::{on_path, output};

    #[test]
    fn on_path_finds_a_program_of_the_host_and_not_a_made_up_one() {
        let shell = if cfg!(windows) { "cmd" } else { "sh" };
        assert!(on_path(shell));
        assert!(!on_path("att-no-such-program"));
    }

    #[test]
    fn a_missing_program_gives_an_error_that_names_it() {
        let error = output("att-no-such-program", &[], Some("Install it.")).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("att-no-such-program"), "{text}");
        assert!(text.contains("Install it."), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn feed_does_not_wait_for_a_background_child() {
        let start = std::time::Instant::now();
        let script = "cat >/dev/null; sleep 4 >/dev/null </dev/null &";
        feed("sh", &["-c", script], b"x", None).unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn feed_gives_the_reason_of_a_program_that_reads_no_input() {
        let input = vec![b'x'; 1 << 20];
        let script = "echo no display >&2; exit 1";
        let error = feed("sh", &["-c", script], &input, None).unwrap_err();
        assert!(error.to_string().contains("no display"), "{error}");
        // A program that ends well and reads only a part is a failure too.
        let error = feed("sh", &["-c", "exit 0"], &input, None).unwrap_err();
        assert!(error.to_string().contains("could not write"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn only_a_number_of_a_process_is_alive() {
        let own = libc::pid_t::try_from(std::process::id()).unwrap();
        assert!(super::alive(own));
        // The host reads 0 and a negative number as a group of processes.
        assert!(!super::alive(0));
        assert!(!super::alive(-1));
    }
}
