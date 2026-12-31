//! `att whoport`: show which process uses a port, and stop it when asked.
//!
//! Each host has its own command and its own output: `lsof -i` on macOS,
//! `ss -p` on Linux, and `netstat -ano` on Windows, which gives a number and
//! no name. This tool gives the same table on each host.

use std::io::{BufRead, IsTerminal, Write};
use std::time::Duration;

use anyhow::{Result, bail};

pub mod parse;

#[cfg(unix)]
mod unix;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as host;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as host;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as host;

use parse::{Proto, Socket, Target};

/// Show which process listens on a port, or on each port.
#[derive(Debug, clap::Args)]
pub struct Args {
    /// The ports. With no port, show each port that a process listens on.
    pub ports: Vec<u16>,

    /// Show connected sockets too, and not only the ones that listen.
    #[arg(short, long)]
    pub all: bool,

    /// Show TCP only.
    #[arg(long, conflicts_with = "udp")]
    pub tcp: bool,

    /// Show UDP only.
    #[arg(long)]
    pub udp: bool,

    /// Stop each process that listens on the ports. att asks first.
    #[arg(long, requires = "ports")]
    pub kill: bool,

    /// Stop the processes and do not ask. Use this in a script.
    #[arg(long, requires = "kill")]
    pub yes: bool,

    /// Print JSON for a script, and not a table for a person.
    #[arg(long)]
    pub json: bool,
}

/// The time that a process gets to end after the stop.
const GRACE: Duration = Duration::from_secs(3);

/// The sockets that the options of the person name.
fn read(args: &Args) -> Result<Vec<Socket>> {
    let mut sockets = host::sockets()?;
    sockets.retain(|s| {
        (args.all || s.listens())
            && (args.ports.is_empty() || args.ports.contains(&s.port))
            && (!args.tcp || s.proto == Proto::Tcp)
            && (!args.udp || s.proto == Proto::Udp)
    });
    Ok(sockets)
}

pub fn run(args: Args) -> Result<i32> {
    let mut sockets = read(&args)?;
    sockets.sort_by(|a, b| {
        (a.port, a.proto as u8, &a.address).cmp(&(b.port, b.proto as u8, &b.address))
    });
    sockets.dedup();

    if args.json {
        println!("{}", serde_json::to_string(&sockets)?);
    } else if sockets.is_empty() {
        match args.ports.as_slice() {
            [] => println!("No process that this user can see listens on a port."),
            ports => println!(
                "No process that this user can see {} port {}.",
                if args.all { "uses" } else { "listens on" },
                list(ports)
            ),
        }
    } else {
        print(&sockets, args.all);
    }

    let hidden = parse::hidden(&sockets);
    if hidden > 0 && !args.json {
        eprintln!(
            "att whoport: {hidden} sockets belong to processes of another user. \
             Run as root or as Administrator to see them."
        );
    }

    if args.kill {
        return kill(&sockets, &args);
    }
    Ok(if !args.ports.is_empty() && sockets.is_empty() {
        1
    } else {
        0
    })
}

fn list(ports: &[u16]) -> String {
    ports
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn print(sockets: &[Socket], all: bool) {
    let dash = || "-".to_owned();
    let rows: Vec<Vec<String>> = sockets
        .iter()
        .map(|s| {
            let mut row = vec![
                match s.proto {
                    Proto::Tcp => "tcp".to_owned(),
                    Proto::Udp => "udp".to_owned(),
                },
                s.local(),
            ];
            if all {
                row.push(s.remote.clone().unwrap_or_else(dash));
                row.push(s.state.clone().unwrap_or_else(dash));
            }
            row.push(s.pid.map_or_else(dash, |p| p.to_string()));
            row.push(s.process.clone().unwrap_or_else(dash));
            row
        })
        .collect();
    if all {
        crate::table::print(
            &["PROTO", "LOCAL", "REMOTE", "STATE", "PID", "PROCESS"],
            &rows,
        );
    } else {
        crate::table::print(&["PROTO", "LOCAL", "PID", "PROCESS"], &rows);
    }
}

/// Stop each process of the sockets one time, after the person says yes.
fn kill(sockets: &[Socket], args: &Args) -> Result<i32> {
    let targets = parse::targets(sockets);
    if targets.is_empty() {
        bail!("att can stop no process that listens there and that this user can see");
    }
    if !args.yes && !std::io::stdin().is_terminal() {
        bail!("the input is not a terminal, so att cannot ask. Add --yes to stop the processes");
    }

    // With --json, the output stream holds the JSON and nothing else.
    let say = |line: String| {
        if args.json {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    };
    let mut failed = false;
    for target in targets {
        let Target { pid, name, local } = &target;
        if !args.yes {
            eprint!("Stop process {pid} ({name}), which uses {local}? Type yes to stop it: ");
            std::io::stderr().flush()?;
            let mut answer = String::new();
            std::io::stdin().lock().read_line(&mut answer)?;
            if answer.trim() != "yes" {
                eprintln!("Process {pid} still runs.");
                continue;
            }
        }
        match stop(&target, args) {
            Ok(After::Ended) => say(format!("Stopped process {pid} ({name}).")),
            Ok(After::Changed) => {
                eprintln!("Process {pid} ({name}) listens no more, so att did not stop it.");
            }
            Ok(After::PortFree) => {
                say(format!(
                    "Process {pid} ({name}) listens no more, and it did not end yet."
                ));
            }
            Ok(After::Listens) => {
                eprintln!(
                    "att whoport: process {pid} ({name}) did not stop. It got the request and still runs."
                );
                failed = true;
            }
            Err(e) => {
                eprintln!("att whoport: could not stop process {pid} ({name}): {e}");
                failed = true;
            }
        }
    }
    Ok(if failed { 1 } else { 0 })
}

/// What happened to a process that att had to stop.
enum After {
    Ended,
    /// The process is still there, and it listens on none of the ports.
    PortFree,
    Listens,
    /// The process listened no more before att stopped it.
    Changed,
}

/// Stop one process, and look at what it does then. A process can refuse the
/// request, or need more time than it gets here.
///
/// The person can take a long time to answer, and the number can go to
/// another process in that time. So this reads the sockets again first.
fn stop(target: &Target, args: &Args) -> Result<After> {
    let process = host::Process::open(target.pid);
    if !parse::still_listens(target, &read(args)?) {
        return Ok(After::Changed);
    }
    let process = process?;
    process.stop()?;
    if process.wait(GRACE) {
        return Ok(After::Ended);
    }
    Ok(if parse::still_listens(target, &read(args)?) {
        After::Listens
    } else {
        After::PortFree
    })
}
