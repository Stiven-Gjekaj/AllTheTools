//! What each tool does with its output stream, run as a person runs it.

use std::process::{Command, Output, Stdio};

const ATT: &str = env!("CARGO_BIN_EXE_att");

/// Run att with an output stream whose reader is gone, as after `| head`.
fn with_no_reader(args: &[&str]) -> Output {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    Command::new(ATT)
        .args(args)
        .stdin(Stdio::null())
        .stdout(writer)
        .output()
        .expect("att starts")
}

#[test]
fn a_reader_that_is_gone_gives_no_message() {
    for args in [&["uptime"][..], &["uptime", "--json"], &["df"], &["--help"]] {
        let out = with_no_reader(args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{args:?}");
    }
}

#[test]
fn watch_ends_when_its_reader_is_gone() {
    let out = with_no_reader(&["watch", "-n", "0.1", "-x", ATT, "--version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn the_exit_code_stays_when_the_reader_is_gone() {
    let folder = std::env::temp_dir().join(format!("att-output-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    std::fs::write(folder.join("a"), "a").expect("a file");
    let list = folder.join("SHA256SUMS");
    // The digest of an empty file, two times, for a file that is not empty.
    let line = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  a\n";
    std::fs::write(&list, line.repeat(2)).expect("a list");
    let out = with_no_reader(&["hash", "-c", list.to_str().expect("a UTF-8 path")]);
    std::fs::remove_dir_all(&folder).expect("the folder goes away");
    assert_eq!(out.status.code(), Some(2));
}
