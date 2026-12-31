//! The scans of `att surface`. Each one works on [`Blocks`], so a test gives
//! it a drive in memory with bad sectors, and no test opens a real drive.

use std::io;
use std::ops::Range;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::Serialize;

use crate::rawdev::blocks::gone;
use crate::rawdev::{Aligned, Blocks};

/// The most bad sectors that the report names one by one. It counts the
/// others.
pub const NAMED: usize = 100;

/// When a drive refuses each write of this many bytes at its start, the scan
/// stops. A drive that became read-only would else take days.
const REFUSED: u64 = 8 << 20;

/// What a scan found.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Report {
    pub size: u64,
    pub sector: u32,
    /// The bytes that the scan read, or wrote and read back.
    pub checked: u64,
    /// The offset in bytes of each bad sector, up to [`NAMED`].
    pub bad: Vec<u64>,
    pub bad_count: u64,
    /// The offset of each chunk that took longer than the slow limit, and
    /// its time in milliseconds.
    pub slow: Vec<(u64, u64)>,
    pub seconds: f64,
}

impl Report {
    fn bad_sector(&mut self, offset: u64) {
        self.bad_count += 1;
        if self.bad.len() < NAMED {
            self.bad.push(offset);
        }
    }
}

/// The settings of a scan.
pub struct Options {
    /// The bytes of one read or write. A multiple of the sector.
    pub chunk: usize,
    /// A chunk that takes longer than this is slow.
    pub slow: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            chunk: 4 << 20,
            slow: Duration::from_secs(1),
        }
    }
}

/// The part of a drive at `offset`, as long as one chunk or the rest of the
/// drive.
fn span(size: u64, offset: u64, chunk: usize) -> usize {
    (size - offset).min(chunk as u64) as usize
}

/// True when a place that was good a moment ago fails too, so the drive is
/// gone and the sector is not bad. Linux gives the same error for the two.
fn lost(drive: &mut dyn Blocks, error: &io::Error, good: Option<u64>) -> bool {
    let mut buffer = Aligned::new(drive.sector() as usize);
    gone(error) || good.is_some_and(|place| drive.read_at(place, &mut buffer).is_err())
}

/// The error for a drive that is gone. `bad` counts the bad sectors that the
/// scan found before that.
fn went_away(offset: u64, error: &io::Error, bad: u64) -> anyhow::Error {
    let before = match bad {
        0 => String::new(),
        n => format!(". Before that, {n} sectors failed"),
    };
    anyhow!(
        "the drive went away near byte {}, so the scan is not complete: {error}{before}",
        crate::size::grouped(offset)
    )
}

/// An empty report for the whole sectors of a drive, and the bytes of one
/// chunk, also in whole sectors.
fn start(drive: &dyn Blocks, options: &Options) -> (Report, usize) {
    let sector = drive.sector();
    let report = Report {
        size: drive.size() / u64::from(sector) * u64::from(sector),
        sector,
        ..Report::default()
    };
    let sector = sector as usize;
    (report, options.chunk / sector * sector)
}

/// Read each sector of the drive one time. A chunk that fails is read again
/// sector by sector, so the report names each bad sector and not the chunk.
pub fn read(
    drive: &mut dyn Blocks,
    options: &Options,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Report> {
    let started = Instant::now();
    let (mut report, chunk) = start(drive, options);
    let size = report.size;
    let mut buffer = Aligned::new(chunk);
    let mut good = None;
    let mut offset = 0;
    while offset < size {
        let len = span(size, offset, chunk);
        let begin = Instant::now();
        if drive.read_at(offset, &mut buffer[..len]).is_ok() {
            good = Some(offset);
        } else {
            let before = report.bad_count;
            let last = sectors(drive, offset, len, &mut buffer, &mut report, &mut good);
            if let Err(e) = last
                && lost(drive, &e, good)
            {
                return Err(went_away(offset, &e, before));
            }
        }
        note_slow(&mut report, offset, begin.elapsed(), options);
        offset += len as u64;
        report.checked = offset;
        progress(offset, size);
    }
    report.seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

/// Read one chunk sector by sector. It gives the result of the last one.
fn sectors(
    drive: &mut dyn Blocks,
    offset: u64,
    len: usize,
    buffer: &mut Aligned,
    report: &mut Report,
    good: &mut Option<u64>,
) -> io::Result<()> {
    let sector = drive.sector() as usize;
    let mut last = Ok(());
    for at in (0..len).step_by(sector) {
        let place = offset + at as u64;
        last = drive.read_at(place, &mut buffer[at..at + sector]);
        match last {
            Ok(()) => *good = Some(place),
            Err(_) => report.bad_sector(place),
        }
    }
    last
}

fn note_slow(report: &mut Report, offset: u64, time: Duration, options: &Options) {
    if time > options.slow && report.slow.len() < NAMED {
        report.slow.push((offset, time.as_millis() as u64));
    }
}

/// Fill a buffer with the pattern of the bytes at `offset`. The pattern
/// comes from the seed and the offset only, so the check that reads the
/// drive back makes the same bytes again with no copy kept.
pub fn pattern(seed: u64, offset: u64, buffer: &mut [u8]) {
    for (i, word) in buffer.chunks_mut(8).enumerate() {
        // splitmix64 of the seed and the place of each word.
        let mut z = seed ^ (offset + i as u64 * 8).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let bytes = z.to_le_bytes();
        word.copy_from_slice(&bytes[..word.len()]);
    }
}

/// Write a pattern to each sector of the drive, then read each sector back
/// and compare it. This erases the drive. A sector that fails the write, the
/// read or the compare is bad.
pub fn write(
    drive: &mut dyn Blocks,
    options: &Options,
    seed: u64,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Report> {
    let started = Instant::now();
    let (mut report, chunk) = start(drive, options);
    let refused = write_pass(drive, options, seed, chunk, &mut report, progress)?;
    drive.sync()?;
    read_back(drive, options, seed, chunk, refused, &mut report, progress)?;
    report.seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

/// Write the pattern to each sector. It gives the parts that refused it.
fn write_pass(
    drive: &mut dyn Blocks,
    options: &Options,
    seed: u64,
    chunk: usize,
    report: &mut Report,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<Range<u64>>> {
    let size = report.size;
    let sector = report.sector as usize;
    let mut buffer = Aligned::new(chunk);
    // The parts that refused the write, in order, from start to end. A part
    // and not each sector, because a drive can refuse millions of them.
    let mut refused: Vec<Range<u64>> = Vec::new();
    // The last place that took a write, or that read.
    let mut good = None;
    // The total is twice the size: one pass to write and one to read.
    let mut offset = 0;
    while offset < size {
        let len = span(size, offset, chunk);
        pattern(seed, offset, &mut buffer[..len]);
        let begin = Instant::now();
        if drive.write_at(offset, &buffer[..len]).is_ok() {
            good = Some(offset);
        } else {
            let mut last = Ok(());
            for at in (0..len).step_by(sector) {
                let place = offset + at as u64;
                last = drive.write_at(place, &buffer[at..at + sector]);
                if last.is_ok() {
                    good = Some(place);
                } else {
                    let end = place + sector as u64;
                    match refused.last_mut() {
                        Some(last) if last.end == place => last.end = end,
                        _ => refused.push(place..end),
                    }
                }
            }
            // A drive that became read-only still reads, and a place that
            // does not read back can still take a write.
            if let Err(e) = last
                && lost(drive, &e, good)
                && (gone(&e) || {
                    let place = good.unwrap_or(offset);
                    pattern(seed, place, &mut buffer[..sector]);
                    drive.write_at(place, &buffer[..sector]).is_err()
                })
            {
                return Err(went_away(offset, &e, 0));
            }
        }
        note_slow(report, offset, begin.elapsed(), options);
        offset += len as u64;
        progress(offset, size * 2);
        if offset >= REFUSED && refused.first() == Some(&(0..offset)) {
            bail!(
                "the drive refused each write to its first {} bytes. It is read-only or broken",
                crate::size::grouped(offset)
            );
        }
    }
    Ok(refused)
}

/// Read each sector back and compare it with the pattern.
fn read_back(
    drive: &mut dyn Blocks,
    options: &Options,
    seed: u64,
    chunk: usize,
    refused: Vec<Range<u64>>,
    report: &mut Report,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let size = report.size;
    let sector = report.sector as usize;
    let mut buffer = Aligned::new(chunk);
    let mut back = Aligned::new(chunk);
    let mut refused = refused.into_iter().peekable();
    let mut good = None;
    let mut offset = 0;
    while offset < size {
        let len = span(size, offset, chunk);
        pattern(seed, offset, &mut buffer[..len]);
        let begin = Instant::now();
        let whole = drive.read_at(offset, &mut back[..len]).is_ok();
        let before = report.bad_count;
        let mut last = Ok(());
        for at in (0..len).step_by(sector) {
            let place = offset + at as u64;
            if !whole {
                last = drive.read_at(place, &mut back[at..at + sector]);
            }
            if last.is_ok() {
                good = Some(place);
            }
            let ok = last.is_ok() && back[at..at + sector] == buffer[at..at + sector];
            while refused.next_if(|part| part.end <= place).is_some() {}
            let wrote = refused.peek().is_none_or(|part| place < part.start);
            if !ok || !wrote {
                report.bad_sector(place);
            }
        }
        if let Err(e) = last
            && lost(drive, &e, good)
        {
            return Err(went_away(offset, &e, before));
        }
        note_slow(report, offset, begin.elapsed(), options);
        offset += len as u64;
        report.checked = offset;
        progress(size + offset, size * 2);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rawdev::blocks::Memory;

    fn small() -> Options {
        Options {
            chunk: 4096,
            slow: Duration::from_secs(60),
        }
    }

    #[test]
    fn a_good_drive_has_no_bad_sector() {
        let mut drive = Memory::honest(64 * 1024);
        let mut calls = 0;
        let report = read(&mut drive, &small(), &mut |_, _| calls += 1).unwrap();
        assert_eq!(report.checked, 64 * 1024);
        assert_eq!(report.bad_count, 0);
        assert_eq!(calls, 16, "one progress call for each chunk");
    }

    #[test]
    fn a_read_names_each_bad_sector_and_not_the_chunk() {
        let mut drive = Memory::honest(64 * 1024);
        drive.bad = vec![9, 10, 100];
        let report = read(&mut drive, &small(), &mut |_, _| {}).unwrap();
        assert_eq!(report.bad, [9 * 512, 10 * 512, 100 * 512]);
        assert_eq!(report.bad_count, 3);
        assert_eq!(
            report.checked,
            64 * 1024,
            "the scan goes on after a bad sector"
        );
    }

    #[test]
    fn the_last_chunk_can_be_short() {
        let mut drive = Memory::honest(4096 * 3 + 512);
        let report = read(&mut drive, &small(), &mut |_, _| {}).unwrap();
        assert_eq!(report.checked, 4096 * 3 + 512);
    }

    #[test]
    fn a_write_scan_finds_the_sectors_that_a_fake_drive_drops() {
        // The drive says 64 KiB and keeps 48 KiB, so the last 32 sectors
        // read back as zeros.
        let mut drive = Memory::fake(48 * 1024, 64 * 1024, false);
        let report = write(&mut drive, &small(), 7, &mut |_, _| {}).unwrap();
        assert_eq!(report.bad_count, 32);
        assert_eq!(report.bad[0], 48 * 1024);
    }

    #[test]
    fn a_write_scan_finds_a_drive_that_wraps() {
        // The writes past 32 KiB land on the first 32 KiB, so the first
        // half reads back the pattern of the second half.
        let mut drive = Memory::fake(32 * 1024, 64 * 1024, true);
        let report = write(&mut drive, &small(), 7, &mut |_, _| {}).unwrap();
        assert_eq!(
            report.bad_count, 64,
            "each sector of the first half is wrong"
        );
    }

    #[test]
    fn a_write_scan_of_a_good_drive_passes() {
        let mut drive = Memory::honest(64 * 1024);
        let report = write(&mut drive, &small(), 7, &mut |_, _| {}).unwrap();
        assert_eq!(report.bad_count, 0);
        assert_eq!(report.checked, 64 * 1024);
    }

    /// A drive of any size that keeps no data. Each read gives the pattern,
    /// as if an earlier run wrote it, and it refuses the writes to one part.
    struct Echo {
        size: u64,
        refused: std::ops::Range<u64>,
        writes: u64,
    }

    impl Blocks for Echo {
        fn size(&self) -> u64 {
            self.size
        }
        fn sector(&self) -> u32 {
            512
        }
        fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
            pattern(7, offset, buffer);
            Ok(())
        }
        fn write_at(&mut self, offset: u64, buffer: &[u8]) -> io::Result<()> {
            self.writes += 1;
            let end = offset + buffer.len() as u64;
            if offset < self.refused.end && end > self.refused.start {
                return Err(io::Error::other("refused"));
            }
            Ok(())
        }
        fn sync(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_sector_that_refuses_the_write_is_bad_when_it_reads_back_right() {
        let mut drive = Echo {
            size: 64 * 1024,
            refused: 3 * 512..20 * 512,
            writes: 0,
        };
        let report = write(&mut drive, &small(), 7, &mut |_, _| {}).unwrap();
        let expected: Vec<u64> = (3..20).map(|n| n * 512).collect();
        assert_eq!(report.bad, expected);
        assert_eq!(report.bad_count, 17);
    }

    #[test]
    fn a_drive_that_refuses_each_write_stops_the_scan_early() {
        let size = 1 << 40;
        let mut drive = Echo {
            size,
            refused: 0..size,
            writes: 0,
        };
        let error = write(&mut drive, &small(), 7, &mut |offset, _| {
            assert!(offset <= 2 * REFUSED, "the scan goes on");
        })
        .unwrap_err();
        assert!(error.to_string().contains("read-only"), "{error}");
        assert!(drive.writes <= REFUSED / 512 * 2);
    }

    /// A drive that goes away after some reads and writes. Then each call
    /// gives the same error code.
    struct Pulled {
        drive: Memory,
        calls: u32,
        code: i32,
    }

    impl Pulled {
        fn new(calls: u32, code: i32) -> Self {
            Pulled {
                drive: Memory::honest(64 * 1024),
                calls,
                code,
            }
        }

        fn call(&mut self) -> io::Result<()> {
            if self.calls == 0 {
                return Err(io::Error::from_raw_os_error(self.code));
            }
            self.calls -= 1;
            Ok(())
        }
    }

    impl Blocks for Pulled {
        fn size(&self) -> u64 {
            self.drive.size()
        }
        fn sector(&self) -> u32 {
            512
        }
        fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
            self.call()?;
            self.drive.read_at(offset, buffer)
        }
        fn write_at(&mut self, offset: u64, buffer: &[u8]) -> io::Result<()> {
            self.call()?;
            self.drive.write_at(offset, buffer)
        }
        fn sync(&mut self) -> io::Result<()> {
            self.call()
        }
    }

    /// The code for a drive that is gone, and the code of a bad sector,
    /// which Linux also gives for a drive that is gone.
    const CODES: [i32; 2] = if cfg!(windows) { [1167, 23] } else { [6, 5] };

    #[test]
    fn a_drive_that_goes_away_during_a_read_is_not_a_drive_with_bad_sectors() {
        for code in CODES {
            let error = read(&mut Pulled::new(3, code), &small(), &mut |_, _| {}).unwrap_err();
            assert!(error.to_string().contains("12,288"), "{error}");
        }
    }

    #[test]
    fn a_drive_that_goes_away_during_a_write_scan_is_not_a_drive_with_bad_sectors() {
        // 16 writes, one sync, then 16 reads.
        for code in CODES {
            for calls in [3, 16, 20] {
                let mut drive = Pulled::new(calls, code);
                let result = write(&mut drive, &small(), 7, &mut |_, _| {});
                assert!(result.is_err(), "{calls} calls gave {result:?}");
            }
        }
    }

    #[test]
    fn a_large_bad_part_does_not_say_that_the_drive_went_away() {
        let mut drive = Memory::honest(64 * 1024);
        drive.bad = (16..128).collect();
        let report = read(&mut drive, &small(), &mut |_, _| {}).unwrap();
        assert_eq!(report.bad_count, 112);
    }

    #[test]
    fn the_pattern_depends_on_the_offset_and_the_seed() {
        let mut a = [0u8; 64];
        let mut b = [0u8; 64];
        pattern(1, 0, &mut a);
        pattern(1, 512, &mut b);
        assert_ne!(a, b);
        pattern(2, 0, &mut b);
        assert_ne!(a, b);
        pattern(1, 0, &mut b);
        assert_eq!(a, b);
    }
}
