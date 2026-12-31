//! The tools that start, find or stop a process, run as a person runs them.
//!
//! Each test starts its own processes, and stops only those.

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

const ATT: &str = env!("CARGO_BIN_EXE_att");

fn att(args: &[&str]) -> Output {
    Command::new(ATT)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("att starts")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A process that this test started. It ends with the test.
struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Start this test binary again as a server, and read the port that it
/// writes.
fn server(mut command: Command) -> Server {
    let mut child = command
        .env("ATT_TEST_SERVER", "1")
        .stdout(Stdio::piped())
        .spawn()
        .expect("the server starts");
    let out = child.stdout.take().expect("the output of the server");
    let port = BufReader::new(out)
        .lines()
        .map_while(Result::ok)
        .find_map(|line| line.split("port=").nth(1)?.trim().parse().ok())
        .expect("the server writes its port");
    Server { child, port }
}

/// The arguments that run only `the_server` of this test binary.
const SERVER: [&str; 4] = ["--exact", "the_server", "--ignored", "--nocapture"];

fn this_binary() -> std::path::PathBuf {
    std::env::current_exe().expect("the test binary")
}

/// Not a test. The tests start it as a process of their own.
#[test]
#[ignore = "the other tests start this as a server"]
fn the_server() {
    if std::env::var_os("ATT_TEST_SERVER").is_none() {
        return;
    }
    // With an address, the process is a client and does not listen.
    if let Ok(address) = std::env::var("ATT_TEST_CONNECT") {
        let stream = std::net::TcpStream::connect(address).expect("a connection");
        println!("port={}", stream.local_addr().expect("an address").port());
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    println!("port={}", listener.local_addr().expect("an address").port());
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn whoport_stops_a_server() {
    let mut command = Command::new(this_binary());
    command.args(SERVER);
    let mut server = server(command);
    let port = server.port.to_string();
    // The parent must read the end of the process, as a shell does.
    let pid = server.child.id();
    let run = std::thread::spawn(move || att(&["whoport", &port, "--kill", "--yes"]));
    server.child.wait().expect("the server ends");
    let out = run.join().expect("att ends");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains(&format!("Stopped process {pid} ")),
        "{}",
        text(&out.stdout)
    );
}

#[cfg(unix)]
#[test]
fn whoport_says_when_a_server_did_not_stop() {
    // The shell ignores SIGTERM, and the server keeps that after the exec.
    let mut command = Command::new("sh");
    command
        .args(["-c", "trap '' TERM; exec \"$0\" \"$@\""])
        .arg(this_binary())
        .args(SERVER);
    let mut server = server(command);
    let out = att(&["whoport", &server.port.to_string(), "--kill", "--yes"]);
    assert!(server.child.try_wait().expect("a state").is_none());
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert!(!text(&out.stdout).contains("Stopped"));
    assert!(text(&out.stderr).contains("did not stop"));
}

#[test]
fn whoport_does_not_stop_a_client() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let address = listener.local_addr().expect("an address").to_string();
    let mut command = Command::new(this_binary());
    command.args(SERVER).env("ATT_TEST_CONNECT", address);
    let mut client = server(command);
    let port = client.port.to_string();
    let out = att(&["whoport", &port, "--all", "--kill", "--yes"]);
    assert!(client.child.try_wait().expect("a state").is_none());
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    // A client uses its port, and it does not listen there.
    let out = att(&["whoport", &port]);
    assert!(text(&out.stdout).contains(&format!("listens on port {port}")));
}

#[test]
fn whoport_writes_only_json_with_json() {
    let mut command = Command::new(this_binary());
    command.args(SERVER);
    let mut server = server(command);
    let port = server.port.to_string();
    let run = std::thread::spawn(move || att(&["whoport", &port, "--json", "--kill", "--yes"]));
    server.child.wait().expect("the server ends");
    let out = run.join().expect("att ends");
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON only");
    assert_eq!(list[0]["port"], server.port);
    assert!(text(&out.stderr).contains("Stopped process"));
}

#[cfg(target_os = "macos")]
#[test]
fn whoport_gives_a_name_that_is_not_ascii_with_no_locale() {
    let folder = std::env::temp_dir().join(format!("att-name-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let program = folder.join("srv \u{e9}");
    std::fs::copy(this_binary(), &program).expect("a copy");
    let mut command = Command::new(&program);
    command.args(SERVER);
    let server = server(command);
    let out = Command::new(ATT)
        .args(["whoport", "--json", &server.port.to_string()])
        .env_remove("LANG")
        .env_remove("LC_CTYPE")
        .env("LC_ALL", "C")
        .output()
        .expect("att starts");
    drop(server);
    std::fs::remove_dir_all(&folder).expect("the folder goes away");
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(list[0]["process"], "srv \u{e9}");
}

#[cfg(target_os = "macos")]
#[test]
fn whoholds_gives_a_path_that_is_not_ascii_with_no_locale() {
    let folder = std::env::temp_dir().join(format!("att-hold-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let path = folder.join("caf\u{e9}.txt");
    let file = std::fs::File::create(&path).expect("a file");
    let mut command = Command::new(this_binary());
    command.args(SERVER).stdin(file);
    let holder = server(command);
    let out = Command::new(ATT)
        .args(["whoholds", "--json"])
        .arg(&path)
        .env_remove("LANG")
        .env_remove("LC_CTYPE")
        .env("LC_ALL", "C")
        .output()
        .expect("att starts");
    let pid = holder.child.id();
    drop(holder);
    std::fs::remove_dir_all(&folder).expect("the folder goes away");
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(list[0]["pid"], pid);
    let given = list[0]["path"].as_str().expect("a path");
    assert!(given.ends_with("caf\u{e9}.txt"), "{given}");
}

#[test]
fn timeout_takes_a_time_that_the_clock_cannot_hold() {
    let out = att(&["timeout", "18000000000000000000", ATT, "--version"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
}

/// Start att timeout with a server as its command.
#[cfg(unix)]
fn timed_server(options: &[&str]) -> Server {
    let mut command = Command::new(ATT);
    command
        .args(options)
        .arg(this_binary())
        .args(SERVER)
        .stdin(Stdio::null());
    server(command)
}

/// True when nothing listens on the port in the next two seconds or before.
#[cfg(unix)]
fn becomes_free(port: u16) -> bool {
    (0..40).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err()
    })
}

#[cfg(unix)]
fn send(signal: &str, pid: u32) {
    let status = Command::new("kill")
        .args(["-s", signal, &pid.to_string()])
        .status()
        .expect("kill starts");
    assert!(status.success());
}

#[cfg(unix)]
#[test]
fn a_signal_to_timeout_reaches_the_command() {
    // A shell can start the tests with INT or HUP ignored, so they are not
    // in this list.
    for (signal, code) in [("TERM", 143), ("ALRM", 142)] {
        let mut server = timed_server(&["timeout", "30"]);
        send(signal, server.child.id());
        let status = server.child.wait().expect("att ends");
        assert_eq!(status.code(), Some(code), "{signal}");
        assert!(becomes_free(server.port), "{signal} left the command");
    }
}

#[cfg(unix)]
#[test]
fn a_timeout_that_stops_a_timeout_leaves_no_command() {
    let mut server = timed_server(&["timeout", "1", ATT, "timeout", "30"]);
    let status = server.child.wait().expect("att ends");
    assert_eq!(status.code(), Some(124));
    assert!(becomes_free(server.port));
}

#[cfg(unix)]
#[test]
fn the_kill_time_starts_with_a_signal_from_outside() {
    let mut command = Command::new(ATT);
    command
        .args(["timeout", "-k", "0.2", "30"])
        .args(["sh", "-c", "trap '' TERM; exec \"$0\" \"$@\""])
        .arg(this_binary())
        .args(SERVER);
    let mut server = server(command);
    send("TERM", server.child.id());
    let status = server.child.wait().expect("att ends");
    assert_eq!(status.code(), Some(137));
    assert!(becomes_free(server.port));
}

#[cfg(unix)]
#[test]
fn timeout_ends_a_command_that_is_stopped() {
    // The trap is a handler, so the signal waits until the shell goes on.
    let start = std::time::Instant::now();
    let out = att(&[
        "timeout",
        "-k",
        "10",
        "0.5",
        "sh",
        "-c",
        "trap 'exit 0' TERM; kill -s STOP $$; sleep 1",
    ]);
    assert_eq!(out.status.code(), Some(124));
    assert!(start.elapsed() < Duration::from_secs(8));
}

#[cfg(unix)]
#[test]
fn a_kill_time_of_zero_sends_no_kill() {
    let script = "trap 'sleep 0.3; echo cleaned; exit 3' TERM; while :; do sleep 0.1; done";
    let out = att(&["timeout", "-k", "0", "0.5", "sh", "-c", script]);
    assert_eq!(out.status.code(), Some(124));
    assert_eq!(text(&out.stdout), "cleaned\n");
}

#[cfg(unix)]
#[test]
fn a_path_through_a_file_gives_126() {
    let path = format!("{ATT}/no");
    assert_eq!(att(&["timeout", "1", &path]).status.code(), Some(126));
    assert_eq!(att(&["timeout", "1", "/no/such"]).status.code(), Some(127));
}

#[test]
fn the_signal_kill_gives_137_on_each_host() {
    let mut command = Command::new(ATT);
    command
        .args(["timeout", "-s", "KILL", "1"])
        .arg(this_binary())
        .args(SERVER);
    let status = server(command).child.wait().expect("att ends");
    assert_eq!(status.code(), Some(137));
}

#[test]
fn whoport_stops_each_server_when_its_reader_is_gone() {
    let start = || {
        let mut command = Command::new(this_binary());
        command.args(SERVER);
        server(command)
    };
    let (mut one, mut two) = (start(), start());
    let ports = [one.port.to_string(), two.port.to_string()];
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    let mut run = Command::new(ATT)
        .args(["whoport", &ports[0], &ports[1], "--kill", "--yes"])
        .stdout(writer)
        .spawn()
        .expect("att starts");
    one.child.wait().expect("the first server ends");
    two.child.wait().expect("the second server ends");
    assert_eq!(run.wait().expect("att ends").code(), Some(0));
}

#[cfg(unix)]
#[test]
fn watch_gives_the_code_of_a_signal_as_a_shell_does() {
    let out = att(&["watch", "-e", "kill -TERM $$"]);
    assert_eq!(out.status.code(), Some(128 + 15), "{}", text(&out.stderr));
    let out = att(&["watch", "-e", "exit 3"]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
}
