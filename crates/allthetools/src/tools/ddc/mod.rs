//! `att ddc`: read and set the brightness and the other features of a
//! monitor.
//!
//! Linux has `ddcutil`. macOS has no command for it, and Apple silicon needs
//! m1ddc or BetterDisplay. Windows has no command either. This tool sends the
//! DDC/CI messages of MCCS on each host, to an external monitor.

use anyhow::{Result, bail};
use serde::Serialize;

pub mod parse;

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

/// Read and set the brightness, the contrast, the volume and the input of
/// an external monitor.
#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Debug, clap::Subcommand)]
pub enum Action {
    /// List the monitors that att ddc can reach.
    List {
        /// Print JSON for a script, and not text for a person.
        #[arg(long)]
        json: bool,
    },
    /// Read a feature: brightness, contrast, volume, input, or a VCP code
    /// such as 0x10.
    Get {
        feature: String,
        /// The monitor, by its number in `att ddc list`.
        #[arg(short, long, default_value_t = 1)]
        monitor: usize,
        /// Print JSON for a script, and not text for a person.
        #[arg(long)]
        json: bool,
    },
    /// Set a feature to a value, or change it by +N or -N. The input takes
    /// a name too: dp, dp2, hdmi, hdmi2, usbc, dvi or vga.
    Set {
        feature: String,
        #[arg(allow_negative_numbers = true)]
        value: String,
        /// The monitor, by its number in `att ddc list`.
        #[arg(short, long, default_value_t = 1)]
        monitor: usize,
    },
}

/// One monitor of the list.
#[derive(Debug, Default, Serialize)]
pub(crate) struct Listed {
    /// The number that `--monitor` takes.
    pub(crate) monitor: usize,
    pub(crate) name: String,
}

/// The value of one feature of one monitor.
#[derive(Debug, Default, Serialize)]
pub(crate) struct Value {
    pub(crate) monitor: usize,
    pub(crate) feature: String,
    pub(crate) code: u8,
    pub(crate) current: u16,
    pub(crate) max: u16,
}

pub fn run(args: Args) -> Result<i32> {
    let monitors = host::monitors()?;
    if let Action::List { json } = args.action {
        if json {
            let list: Vec<Listed> = monitors
                .iter()
                .enumerate()
                .map(|(i, monitor)| Listed {
                    monitor: i + 1,
                    name: monitor.name.clone(),
                })
                .collect();
            println!("{}", serde_json::to_string(&list)?);
            return Ok(0);
        }
        if monitors.is_empty() {
            println!("No external monitor answers on this computer.");
        }
        for (i, monitor) in monitors.iter().enumerate() {
            println!("{}  {}", i + 1, monitor.name);
        }
        return Ok(0);
    }
    let pick = |index: usize| -> Result<&host::Monitor> {
        if monitors.is_empty() {
            bail!("no external monitor answers on this computer");
        }
        match monitors.get(index.wrapping_sub(1)) {
            Some(monitor) => Ok(monitor),
            None => bail!("there is no monitor {index}. `att ddc list` lists them"),
        }
    };
    match args.action {
        Action::List { .. } => unreachable!("handled above"),
        Action::Get {
            feature,
            monitor,
            json,
        } => {
            let code = parse::feature(&feature)?;
            let reply = host::get(pick(monitor)?, code)?;
            if json {
                let value = Value {
                    monitor,
                    feature: parse::feature_name(code),
                    code,
                    current: reply.current,
                    max: reply.max,
                };
                println!("{}", serde_json::to_string(&value)?);
                return Ok(0);
            }
            println!(
                "{}: {} of {}",
                parse::feature_name(code),
                reply.current,
                reply.max
            );
        }
        Action::Set {
            feature,
            value,
            monitor,
        } => {
            let code = parse::feature(&feature)?;
            let target = pick(monitor)?;
            let relative = value.starts_with(['+', '-']);
            let current = if relative {
                let reply = host::get(target, code)?;
                Some((reply.current, reply.max))
            } else {
                None
            };
            let new = parse::value(&value, code, current)?;
            host::set(target, code, new)?;
            println!("{}: set to {new}", parse::feature_name(code));
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command};
    use clap::Parser;

    fn action(words: &[&str]) -> Action {
        let words = ["att", "ddc"].iter().chain(words);
        let Command::Ddc(args) = Cli::try_parse_from(words).unwrap().command else {
            panic!("not ddc");
        };
        args.action
    }

    #[test]
    fn set_takes_a_negative_change() {
        let Action::Set { value, monitor, .. } = action(&["set", "brightness", "-10", "-m", "2"])
        else {
            panic!("not set");
        };
        assert_eq!((value.as_str(), monitor), ("-10", 2));
    }

    #[test]
    fn list_and_get_take_json() {
        assert!(matches!(
            action(&["list", "--json"]),
            Action::List { json: true }
        ));
        assert!(matches!(
            action(&["get", "0x10", "--json"]),
            Action::Get { json: true, .. }
        ));
    }
}
