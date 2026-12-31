//! What the tools write for a person or a script.
//!
//! `println!` of the standard library stops the program with a panic when
//! the reader of a pipe is gone, as after `att df | head -1`. The macros here
//! have the same names, and lib.rs declares this module first, so each tool
//! uses them with no import.
//!
//! A reader that is gone is no fault, and it does not stop a tool. A tool can
//! be in the middle of its work on a drive or on a list of processes, and it
//! must do the rest. Its exit code also stays the same. A tool that only
//! reads can ask [`closed`], and stop early.
//!
//! The signal SIGPIPE stays ignored, as Rust sets it. Its default action
//! would end att in the middle of the same work, and also when a program that
//! att starts does not read all of its input. Rust gives each child the
//! default action again.

use std::fmt::Arguments;
use std::io::{Error, ErrorKind, IsTerminal, Result, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

macro_rules! print {
    ($($text:tt)*) => { $crate::out::output(format_args!($($text)*)) };
}

macro_rules! println {
    () => { $crate::out::output(format_args!("\n")) };
    ($($text:tt)*) => {
        $crate::out::output(format_args!("{}\n", format_args!($($text)*)))
    };
}

macro_rules! eprint {
    ($($text:tt)*) => { $crate::out::error(format_args!($($text)*)) };
}

macro_rules! eprintln {
    () => { $crate::out::error(format_args!("\n")) };
    ($($text:tt)*) => {
        $crate::out::error(format_args!("{}\n", format_args!($($text)*)))
    };
}

/// True after a write found no reader.
static CLOSED: AtomicBool = AtomicBool::new(false);

/// The first other failure of a write, such as a full disk.
static FAILURE: Mutex<Option<Error>> = Mutex::new(None);

fn note(result: Result<()>) {
    match result {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::BrokenPipe => CLOSED.store(true, Ordering::Relaxed),
        Err(e) => {
            if let Ok(mut failure) = FAILURE.lock() {
                failure.get_or_insert(e);
            }
        }
    }
}

/// Write text on a stream. A terminal gets no control character from a name
/// inside the text. A pipe and a file get the text as it is.
fn write(mut stream: impl Write + IsTerminal, text: Arguments<'_>) -> Result<()> {
    if stream.is_terminal() {
        stream.write_all(crate::text::clean_lines(&text.to_string()).as_bytes())
    } else {
        stream.write_fmt(text)
    }
}

/// Write text on the output stream.
pub fn output(text: Arguments<'_>) {
    note(write(std::io::stdout(), text));
}

/// Write text on the error stream. No place is left to report a failure.
pub fn error(text: Arguments<'_>) {
    let _ = write(std::io::stderr(), text);
}

/// Write bytes on the output stream as they are, and at once.
pub fn bytes(bytes: &[u8]) {
    let mut out = std::io::stdout().lock();
    note(out.write_all(bytes).and_then(|()| out.flush()));
}

/// True when the reader of the output stream is gone.
pub fn closed() -> bool {
    CLOSED.load(Ordering::Relaxed)
}

/// Write what is left, and give the failure of the output stream if one
/// occurred.
pub fn finish() -> Option<Error> {
    note(std::io::stdout().flush());
    FAILURE.lock().ok()?.take()
}
