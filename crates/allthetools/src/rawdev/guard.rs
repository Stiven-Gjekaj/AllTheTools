//! The checks before a tool writes to a drive, and the question that the
//! person answers.
//!
//! The rules come from Burnout:
//!
//! - Nothing allows a write to the drive that the system starts from.
//! - When no drive is known to hold the system, nothing allows a write.
//! - A drive that the host does not mark as removable needs `--force`.
//! - The person types the name of the drive, and not one key. A question
//!   that takes one key is one that people learn to answer without reading.

use std::io::BufRead;

use anyhow::{Result, bail};

use super::Target;
use crate::disks::Disk;

/// Refuse the system drive always, and a fixed drive with no `force`.
pub fn check(target: &Target, force: bool) -> Result<()> {
    let Target::Drive(disk) = target else {
        return Ok(());
    };
    if disk.system {
        bail!(
            "{} holds the running system. Nothing allows a write to it",
            disk.id
        );
    }
    if disk.root_unknown {
        bail!(
            "att cannot tell which drive holds the running system, so it does not write to {}",
            disk.id
        );
    }
    if let Some(by) = disk.held.first() {
        bail!(
            "{} is in use by {by}. Close it first, and try again",
            disk.id
        );
    }
    if let Some(store) = disk.stores.first() {
        bail!(
            "{} is an APFS container on {store}, and not a drive. Give the drive that holds {store}",
            disk.id
        );
    }
    if disk.read_only {
        bail!(
            "{} is read only. A lock switch or the host stops each write",
            disk.id
        );
    }
    if !disk.removable && !force {
        bail!(
            "{} is not a removable drive. Add --force when you are sure that it is the right drive",
            disk.id
        );
    }
    Ok(())
}

/// Check that a name still means the drive that the person chose. A question
/// can stay open for a long time, and another drive can get the name.
pub fn same(chosen: &Disk, now: &Disk) -> Result<()> {
    let parts = |disk: &Disk| -> Vec<(String, u64)> {
        disk.partitions
            .iter()
            .map(|p| (p.id.clone(), p.size))
            .collect()
    };
    if chosen.id != now.id
        || chosen.raw_path != now.raw_path
        || chosen.size != now.size
        || chosen.model != now.model
        || chosen.serial != now.serial
        || chosen.bus != now.bus
        || chosen.removable != now.removable
        || chosen.sequence != now.sequence
        || parts(chosen) != parts(now)
    {
        bail!(
            "{} is not the same drive as before, so att stops. Run the command again",
            chosen.id
        );
    }
    Ok(())
}

/// Find the chosen drive in a new list, and do each check again. `--force`
/// was given or was not necessary, and [`same`] sees a drive that is no
/// longer removable.
pub fn again(chosen: &Disk, list: &[Disk]) -> Result<Disk> {
    let Some(now) = list.iter().find(|d| d.id == chosen.id) else {
        bail!("{} is gone, so nothing changed", chosen.id);
    };
    same(chosen, now)?;
    check(&Target::Drive(Box::new(now.clone())), true)?;
    Ok(now.clone())
}

/// The answer that the person types: the name of the drive, or the name of
/// the file.
pub fn answer(target: &Target) -> String {
    match target {
        Target::Drive(disk) => disk.id.clone(),
        Target::File(path) => path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

/// Say what the write does, and wait for the person to type the answer. The
/// answer can come from a pipe, so a script can give it.
pub fn ask(target: &Target, effect: &str) -> Result<()> {
    let expected = answer(target);
    eprintln!("{effect}");
    eprintln!();
    eprintln!("    target  {}", target.describe());
    if let Target::Drive(disk) = target {
        eprintln!(
            "    size    {} ({} bytes)",
            crate::size::decimal(disk.size),
            crate::size::grouped(disk.size)
        );
        if let Some(bus) = &disk.bus {
            eprintln!(
                "    bus     {bus}{}",
                if disk.removable { ", removable" } else { "" }
            );
        }
    }
    eprintln!();
    eprint!("Type {expected} to go on: ");
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    // An answer from a pipe shows nothing, so the next text needs its own
    // line.
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        eprintln!();
    }
    if !confirms(&line, &expected) {
        bail!("the answer was not {expected}, so nothing changed");
    }
    Ok(())
}

/// True when the line is the expected name. A space around the name does not
/// matter, but a file name can itself end with a space.
fn confirms(line: &str, expected: &str) -> bool {
    line.trim() == expected || line.trim_end_matches(['\r', '\n']) == expected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disks::Partition;

    fn drive(system: bool, removable: bool) -> Target {
        Target::Drive(Box::new(Disk {
            id: "sdb".to_owned(),
            system,
            removable,
            ..Disk::default()
        }))
    }

    #[test]
    fn the_system_drive_is_refused_even_with_force() {
        assert!(check(&drive(true, true), true).is_err());
    }

    #[test]
    fn a_drive_is_refused_when_the_system_drive_is_not_known() {
        let Target::Drive(mut disk) = drive(false, true) else {
            unreachable!()
        };
        disk.root_unknown = true;
        let error = check(&Target::Drive(disk), true).unwrap_err().to_string();
        assert!(error.contains("cannot tell which drive"), "{error}");
    }

    #[test]
    fn an_apfs_container_is_refused_and_names_its_partition() {
        let Target::Drive(mut disk) = drive(false, true) else {
            unreachable!()
        };
        disk.stores = vec!["disk4s2".to_owned()];
        let error = check(&Target::Drive(disk), true).unwrap_err().to_string();
        assert!(error.contains("disk4s2"), "{error}");
    }

    #[test]
    fn a_name_that_means_another_drive_is_refused() {
        let chosen = Disk {
            id: "sdb".to_owned(),
            size: 64_000,
            model: Some("Ultra Fit".to_owned()),
            removable: true,
            sequence: Some("12".to_owned()),
            partitions: vec![Partition {
                id: "sdb1".to_owned(),
                size: 63_000,
                ..Partition::default()
            }],
            ..Disk::default()
        };
        // The same drive can get or lose a mount while the question is open.
        let mut mounted = chosen.clone();
        mounted.partitions[0].mount = Some("/media/x".to_owned());
        assert_eq!(again(&chosen, &[mounted.clone()]).unwrap(), mounted);

        assert!(again(&chosen, &[]).is_err(), "the drive is gone");
        let changes: [fn(&mut Disk); 10] = [
            |d| d.size = 128_000,
            |d| d.model = None,
            |d| d.serial = Some("4C53".to_owned()),
            |d| d.bus = Some("SATA".to_owned()),
            |d| d.removable = false,
            |d| d.sequence = Some("13".to_owned()),
            |d| d.partitions.clear(),
            |d| d.system = true,
            |d| d.held = vec!["dm-0".to_owned()],
            |d| d.read_only = true,
        ];
        for (at, change) in changes.iter().enumerate() {
            let mut now = chosen.clone();
            change(&mut now);
            assert!(again(&chosen, &[now]).is_err(), "change {at}");
        }
    }

    #[test]
    fn a_fixed_drive_needs_force() {
        assert!(check(&drive(false, false), false).is_err());
        assert!(check(&drive(false, false), true).is_ok());
        assert!(check(&drive(false, true), false).is_ok());
    }

    #[test]
    fn a_read_only_drive_is_refused() {
        let Target::Drive(mut disk) = drive(false, true) else {
            unreachable!()
        };
        disk.read_only = true;
        assert!(check(&Target::Drive(disk), true).is_err());
    }

    #[test]
    fn the_answer_is_the_name_of_the_drive_or_of_the_file() {
        assert_eq!(answer(&drive(false, true)), "sdb");
        let file = Target::File(std::path::PathBuf::from("/tmp/stick.img"));
        assert_eq!(answer(&file), "stick.img");
        assert!(check(&file, false).is_ok());
    }

    #[test]
    fn the_name_of_a_file_can_end_with_a_space() {
        assert!(confirms("a.img \r\n", "a.img "));
        assert!(confirms(" sdb \n", "sdb"));
        assert!(!confirms("a.img\n", "a.img "));
        assert!(!confirms("\n", "sdb"));
    }
}
