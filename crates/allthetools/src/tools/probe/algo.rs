//! The test of `att probe`: find how much of a drive keeps its data.
//!
//! A fake drive reports a size that it does not have. Its controller takes a
//! write past the real size and either drops it, or wraps it onto a lower
//! address, over data that the drive already holds. Most fakes wrap at a
//! power of two, because the controller ignores the high bits of the
//! address. This test finds both kinds, as f3probe of Linux does:
//!
//! 1. It reads the samples: 256 to 512 blocks across the drive, at a step
//!    that is a power of two, and each power of two below the step. It keeps
//!    a copy of each one. Each place that a sample can wrap to is a sample
//!    too, so a drive that wraps at a power of two puts each marker on a
//!    block that has a copy.
//! 2. It writes a marker to each sample, from the highest to the lowest,
//!    and reads each one back. A sample that does not give its own marker
//!    is past the real size. A drive that wraps puts the high markers onto
//!    low blocks, and the low markers come last, so the high reads give
//!    the low markers.
//! 3. It tests the last block of the drive by itself, as step 3 below tests
//!    a block, because the last block is not on the step.
//! 4. It searches between the last good sample and the first bad one. Each
//!    test writes a marker to one block, and then a marker to each place
//!    that the block can wrap to: the block modulo each power of two. The
//!    block is good only when its own marker is still there.
//! 5. It writes each copy back, from the highest block to the lowest, so
//!    the real blocks get the last write. It does this also when a step
//!    before it fails, because the copies are only in memory.
//!
//! A drive that wraps at a size that is no power of two can put a marker on
//! a block that is not a sample. That block loses its data. The test can
//! then miss the fake, or give a size that is too large: the real size is
//! at most the size that it gives. A drive with a large cache can hide a
//! part of the fake. f3probe has the same two limits. `att surface --write`
//! reads back each sector, and it has neither of them.
//!
//! The test works on [`Blocks`], so a test of this file gives it fake
//! drives in memory, and no test opens a real drive.

use std::collections::BTreeMap;
use std::fmt;
use std::io;

use serde::Serialize;

use crate::rawdev::{Aligned, Blocks};

/// The size of one block of the test. A sector of 4096 bytes is the largest
/// common one, so each block is whole sectors on each drive.
pub const BLOCK: u64 = 4096;

/// What the test found.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    /// The size that the drive reports.
    pub announced: u64,
    /// The bytes from the start of the drive that keep their data. It is
    /// equal to `announced` for a drive that passed.
    pub usable: u64,
    /// The blocks that the test wrote and wrote back.
    pub blocks_written: usize,
    /// The blocks that did not read back their copy after the restore. Each
    /// one is past the usable size, or it is a block that a read refused.
    pub not_restored: usize,
}

impl Outcome {
    pub fn fake(&self) -> bool {
        self.usable < self.announced
    }
}

/// A test that did not come to its end. The copies went back before this
/// error comes out.
#[derive(Debug)]
pub struct Failure {
    /// What stopped the test.
    pub cause: io::Error,
    /// The blocks that got their copy back.
    pub restored: usize,
    /// The offset in bytes of each block that did not get its copy back.
    pub lost: Vec<u64>,
    /// The error of the last flush. The drive then did not say that the
    /// copies are on the medium.
    pub flush: Option<io::Error>,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the test did not end: {}. ", self.cause)?;
        if !self.lost.is_empty() {
            write!(f, "{}", describe_lost(&self.lost))?;
        } else if let Some(e) = &self.flush {
            write!(
                f,
                "The old data went back, but the drive did not confirm it: {e}"
            )?;
        } else if self.restored == 0 {
            write!(f, "It wrote nothing to the drive")?;
        } else {
            write!(
                f,
                "Each of the {} blocks has its old data again",
                self.restored
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for Failure {}

/// The blocks that lost their data, for a person. It names each one,
/// because the person needs them to know which files are damaged.
pub fn describe_lost(lost: &[u64]) -> String {
    let offsets: Vec<String> = lost.iter().map(u64::to_string).collect();
    format!(
        "DATA IS LOST. {} of {BLOCK} bytes did not get the old data back, at byte {}",
        if lost.len() == 1 {
            "1 block".to_owned()
        } else {
            format!("{} blocks", lost.len())
        },
        offsets.join(", ")
    )
}

/// What the restore did.
struct Restored {
    blocks: usize,
    /// The offset in bytes of each block that does not hold its copy.
    lost: Vec<u64>,
    flush: io::Result<()>,
}

fn marker(nonce: u64, block: u64, buffer: &mut [u8]) {
    for (i, word) in buffer.chunks_mut(8).enumerate() {
        let value = match i {
            0 => u64::from_le_bytes(*b"ATTPROBE"),
            1 => nonce,
            2 => block,
            _ => {
                let mut z = nonce ^ block.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (i as u64);
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            }
        };
        word.copy_from_slice(&value.to_le_bytes()[..word.len()]);
    }
}

/// The blocks that the first pass writes: each multiple of a step that is a
/// power of two, with about 256 steps across the drive, and each power of
/// two below the step.
///
/// A block modulo a power of two is then a sample again: a multiple of the
/// step stays a multiple of the step, or it becomes 0.
pub fn samples(blocks: u64) -> Vec<u64> {
    let mut step = 1;
    while step * 2 <= (blocks / 256).max(1) {
        step *= 2;
    }
    let mut out: Vec<u64> = (0..blocks).step_by(step as usize).collect();
    let mut power = 1;
    while power < step {
        out.push(power);
        power *= 2;
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The places where a block can wrap to: the block modulo each power of two
/// below it.
pub fn wrap_places(block: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut power = 1;
    while power <= block {
        let place = block % power;
        if place != block {
            out.push(place);
        }
        power *= 2;
    }
    out.sort_unstable();
    out.dedup();
    out
}

struct Run<'a> {
    drive: &'a mut dyn Blocks,
    nonce: u64,
    stop: &'a dyn Fn() -> bool,
    /// The copy of each block that the test wrote, from before its first
    /// write.
    copies: BTreeMap<u64, Vec<u8>>,
    /// True after the first write. Before it, the drive needs no restore.
    wrote: bool,
    buffer: Aligned,
}

impl Run<'_> {
    fn offset(block: u64) -> u64 {
        block * BLOCK
    }

    fn go_on(&self) -> io::Result<()> {
        if (self.stop)() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "a signal stopped it",
            ));
        }
        Ok(())
    }

    /// Keep a copy of the block, the first time only. A block that a read
    /// refuses has no copy, and the test does not write it.
    fn keep(&mut self, block: u64) -> bool {
        if self.copies.contains_key(&block) {
            return true;
        }
        if self
            .drive
            .read_at(Self::offset(block), &mut self.buffer)
            .is_err()
        {
            return false;
        }
        self.copies.insert(block, self.buffer.to_vec());
        true
    }

    fn write_marker(&mut self, block: u64) -> io::Result<()> {
        marker(self.nonce, block, &mut self.buffer);
        self.wrote = true;
        self.drive.write_at(Self::offset(block), &self.buffer)
    }

    fn holds_marker(&mut self, block: u64) -> bool {
        let mut expected = vec![0u8; BLOCK as usize];
        marker(self.nonce, block, &mut expected);
        self.drive
            .read_at(Self::offset(block), &mut self.buffer)
            .is_ok()
            && self.buffer[..] == expected[..]
    }

    /// True when the block keeps its own data, with each place that it can
    /// wrap to written after it.
    fn good(&mut self, block: u64) -> io::Result<bool> {
        self.go_on()?;
        let places = wrap_places(block);
        if !self.keep(block) || !places.iter().all(|p| self.keep(*p)) {
            return Ok(false);
        }
        self.write_marker(block)?;
        for place in &places {
            self.write_marker(*place)?;
        }
        self.drive.sync()?;
        Ok(self.holds_marker(block))
    }

    /// Write one copy back. When the drive refuses the block, write it sector
    /// by sector, so one bad sector does not cost the others.
    fn put_back(&mut self, block: u64, copy: &[u8]) {
        self.buffer.copy_from_slice(copy);
        if self
            .drive
            .write_at(Self::offset(block), &self.buffer)
            .is_ok()
        {
            return;
        }
        let sector = (self.drive.sector() as usize).clamp(512, BLOCK as usize);
        for at in (0..BLOCK as usize).step_by(sector) {
            // The check that reads the block back finds a sector that fails.
            let _ = self.drive.write_at(
                Self::offset(block) + at as u64,
                &self.buffer[at..at + sector],
            );
        }
    }

    fn holds(&mut self, block: u64, bytes: &[u8]) -> bool {
        self.drive
            .read_at(Self::offset(block), &mut self.buffer)
            .is_ok()
            && self.buffer[..] == bytes[..]
    }

    /// Write each copy back, from the highest block to the lowest, and find
    /// the blocks under `limit` that do not read back their copy. No error
    /// stops it, because each block that it can write back is data of the
    /// person.
    fn restore(&mut self, limit: u64) -> Restored {
        if !self.wrote {
            return Restored {
                blocks: 0,
                lost: Vec::new(),
                flush: Ok(()),
            };
        }
        let copies = std::mem::take(&mut self.copies);
        let mut result = Restored {
            blocks: copies.len(),
            lost: Vec::new(),
            flush: Ok(()),
        };
        // A second pass gets the blocks that failed only one time. It writes
        // each block again, because a high block of a fake drive can land on
        // a low one.
        for _ in 0..2 {
            for (block, copy) in copies.iter().rev() {
                self.put_back(*block, copy);
            }
            result.flush = self.drive.sync();
            result.lost = copies
                .iter()
                .filter(|(block, copy)| **block < limit && !self.holds(**block, copy))
                .map(|(block, _)| Self::offset(*block))
                .collect();
            if result.lost.is_empty() && result.flush.is_ok() {
                break;
            }
        }
        self.copies = copies;
        result
    }
}

/// Run the test. `nonce` makes the markers of this run differ from any
/// marker that an earlier run left on the drive. The test asks `stop` before
/// each block. When it says true, the test writes the copies back and gives
/// an error. Nothing stops the restore.
pub fn probe(
    drive: &mut dyn Blocks,
    nonce: u64,
    stop: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str),
) -> Result<Outcome, Failure> {
    let announced = drive.size() / BLOCK * BLOCK;
    let blocks = announced / BLOCK;
    if blocks == 0 {
        return Err(Failure {
            cause: io::Error::other("the drive is smaller than one block of 4096 bytes"),
            restored: 0,
            lost: Vec::new(),
            flush: None,
        });
    }
    let mut run = Run {
        drive,
        nonce,
        stop,
        copies: BTreeMap::new(),
        wrote: false,
        buffer: Aligned::new(BLOCK as usize),
    };
    let found = search(&mut run, blocks, progress);

    // The copies go back after a failure too. They are only in the memory of
    // this process.
    if run.wrote {
        progress("write back the data");
    }
    let restored = run.restore(*found.as_ref().unwrap_or(&blocks));
    match (found, restored.flush) {
        (Ok(usable_blocks), Ok(())) => Ok(Outcome {
            announced,
            usable: usable_blocks * BLOCK,
            blocks_written: restored.blocks,
            not_restored: restored.lost.len(),
        }),
        (found, flush) => {
            let (cause, flush) = match (found, flush) {
                (Err(cause), flush) => (cause, flush.err()),
                (Ok(_), Err(flush)) => {
                    let cause = io::Error::new(flush.kind(), "the last flush failed");
                    (cause, Some(flush))
                }
                (Ok(_), Ok(())) => unreachable!("the arm above takes a full success"),
            };
            Err(Failure {
                cause,
                restored: restored.blocks - restored.lost.len(),
                lost: restored.lost,
                flush,
            })
        }
    }
}

/// Find the first block that does not keep its data, or the count of the
/// blocks when each one does. The caller writes the copies back.
fn search(run: &mut Run<'_>, blocks: u64, progress: &mut dyn FnMut(&str)) -> io::Result<u64> {
    progress("read the samples");
    let samples = samples(blocks);
    let mut usable: Vec<u64> = Vec::new();
    for block in &samples {
        run.go_on()?;
        if run.keep(*block) {
            usable.push(*block);
        }
    }

    progress("write a marker to each sample");
    for block in usable.iter().rev() {
        run.go_on()?;
        run.write_marker(*block)?;
    }
    run.drive.sync()?;

    progress("read each marker back");
    let mut first_bad = None;
    for block in &samples {
        run.go_on()?;
        let good = usable.contains(block) && run.holds_marker(*block);
        if !good {
            first_bad = Some(*block);
            break;
        }
    }

    // The last block is not on the step. It gets the test of one block,
    // which writes each place that it can wrap to after it.
    let last = blocks - 1;
    if first_bad.is_none() && !samples.contains(&last) && !run.good(last)? {
        first_bad = Some(last);
    }

    match first_bad {
        None => Ok(blocks),
        Some(bad) => {
            progress("search for the edge");
            let mut low = samples
                .iter()
                .copied()
                .filter(|b| *b < bad)
                .max()
                .map_or(0, |b| b + 1);
            let mut high = bad;
            // The first bad block is in [low, high]. Each step halves the
            // range.
            while low < high {
                let middle = low + (high - low) / 2;
                if run.good(middle)? {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            Ok(low)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rawdev::blocks::Memory;

    const MIB: u64 = 1 << 20;

    fn run(drive: &mut Memory) -> Outcome {
        probe(drive, 0x1234, &|| false, &mut |_| {}).unwrap()
    }

    #[test]
    fn an_honest_drive_passes_and_keeps_each_byte() {
        let mut drive = Memory::honest(8 * MIB);
        let before = drive.data.clone();
        let outcome = run(&mut drive);
        assert_eq!(outcome.usable, 8 * MIB);
        assert!(!outcome.fake());
        assert_eq!(outcome.not_restored, 0);
        assert!(drive.data == before, "the drive holds what it held before");
    }

    #[test]
    fn a_drive_that_drops_writes_shows_its_real_size() {
        let mut drive = Memory::fake(3 * MIB, 8 * MIB, false);
        let before = drive.data.clone();
        let outcome = run(&mut drive);
        assert_eq!(outcome.usable, 3 * MIB);
        assert!(outcome.fake());
        assert!(
            drive.data == before,
            "the real part holds what it held before"
        );
    }

    #[test]
    fn a_drive_that_wraps_at_a_power_of_two_shows_its_real_size() {
        let mut drive = Memory::fake(2 * MIB, 16 * MIB, true);
        let before = drive.data.clone();
        let outcome = run(&mut drive);
        assert_eq!(outcome.usable, 2 * MIB);
        assert_eq!(outcome.not_restored, 0);
        assert!(
            drive.data == before,
            "each block that a marker hit was a sample"
        );
    }

    #[test]
    fn a_fake_that_drops_or_wraps_at_a_power_of_two_shows_its_real_size() {
        for announced in [8 * MIB, 16 * MIB] {
            for real in [
                MIB + 3 * BLOCK,
                4 * MIB - BLOCK,
                5 * MIB,
                7 * MIB + 9 * BLOCK,
            ] {
                let mut drive = Memory::fake(real, announced, false);
                assert_eq!(run(&mut drive).usable, real, "drops: {real} of {announced}");
            }
            for real in [MIB, 2 * MIB, 4 * MIB] {
                let mut drive = Memory::fake(real, announced, true);
                assert_eq!(run(&mut drive).usable, real, "wraps: {real} of {announced}");
            }
        }
    }

    // A drive that wraps at a size that is no power of two can put each
    // marker on a block that is no sample, and then the test does not see
    // the fake. f3probe has the same limit. What the test promises for such
    // a drive: when it says fake, the real size is at most the size that it
    // gives. att surface --write reads back each sector, and finds each one.
    #[test]
    fn a_fake_that_wraps_at_another_size_is_never_larger_than_it_says() {
        let mut found = 0;
        for real in [MIB + 3 * BLOCK, 3 * MIB, 5 * MIB, 7 * MIB + 9 * BLOCK] {
            let mut drive = Memory::fake(real, 16 * MIB, true);
            let outcome = run(&mut drive);
            if outcome.fake() {
                found += 1;
                assert!(
                    outcome.usable >= real,
                    "wraps at {real}: {}",
                    outcome.usable
                );
            }
        }
        assert!(found >= 3, "the test found {found} of the four fakes");
    }

    #[test]
    fn the_edge_is_found_to_the_block() {
        // A real size that is no sample and no power of two.
        let real = 5 * MIB + 7 * BLOCK;
        let mut drive = Memory::fake(real, 8 * MIB, false);
        assert_eq!(run(&mut drive).usable, real);
    }

    #[test]
    fn each_place_that_a_sample_wraps_to_is_a_sample() {
        for blocks in [100, 1000, 4096, 1 << 20, 15_625_000] {
            let samples = samples(blocks);
            assert_eq!(samples[0], 0);
            // A small drive gets each block as a sample.
            let least = blocks.min(128) as usize;
            assert!(
                samples.len() >= least && samples.len() <= 600,
                "{}",
                samples.len()
            );
            assert!(
                samples.windows(2).all(|w| w[0] < w[1]),
                "sorted, with no repeat"
            );
            for sample in &samples {
                for place in wrap_places(*sample) {
                    assert!(samples.contains(&place), "{sample} wraps to {place}");
                }
            }
        }
    }

    #[test]
    fn wrap_places_are_the_block_modulo_each_power_of_two() {
        assert_eq!(wrap_places(5), [0, 1]);
        assert_eq!(wrap_places(12), [0, 4]);
        assert!(wrap_places(0).is_empty());
    }

    #[test]
    fn a_marker_names_its_block_and_its_run() {
        let mut a = vec![0u8; BLOCK as usize];
        let mut b = vec![0u8; BLOCK as usize];
        marker(1, 7, &mut a);
        marker(1, 8, &mut b);
        assert_eq!(&a[..8], b"ATTPROBE");
        assert_ne!(a, b);
        marker(2, 7, &mut b);
        assert_ne!(a, b);
    }

    /// What a faulty drive does with one write or one read.
    #[derive(PartialEq)]
    enum Act {
        Obey,
        Refuse,
    }

    /// A drive in memory that fails as the test says. Each function gets
    /// the count of the calls before this one, and the bytes of the call.
    struct Faulty {
        inner: Memory,
        writes: u64,
        reads: u64,
        no_flush: bool,
        on_write: Box<dyn Fn(u64, std::ops::Range<u64>) -> Act>,
        on_read: Box<dyn Fn(u64, std::ops::Range<u64>) -> Act>,
    }

    impl Faulty {
        fn new(size: u64) -> Self {
            Faulty {
                inner: Memory::honest(size),
                writes: 0,
                reads: 0,
                no_flush: false,
                on_write: Box::new(|_, _| Act::Obey),
                on_read: Box::new(|_, _| Act::Obey),
            }
        }
    }

    impl Blocks for Faulty {
        fn size(&self) -> u64 {
            self.inner.size()
        }
        fn sector(&self) -> u32 {
            self.inner.sector()
        }
        fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
            self.reads += 1;
            match (self.on_read)(self.reads - 1, offset..offset + buffer.len() as u64) {
                Act::Refuse => Err(io::Error::other("the read failed")),
                _ => self.inner.read_at(offset, buffer),
            }
        }
        fn write_at(&mut self, offset: u64, buffer: &[u8]) -> io::Result<()> {
            self.writes += 1;
            match (self.on_write)(self.writes - 1, offset..offset + buffer.len() as u64) {
                Act::Obey => self.inner.write_at(offset, buffer),
                Act::Refuse => Err(io::Error::other("the write failed")),
            }
        }
        fn sync(&mut self) -> io::Result<()> {
            if self.no_flush {
                return Err(io::Error::other("the flush failed"));
            }
            Ok(())
        }
    }

    /// The offset of each block that does not hold its old data.
    fn changed(before: &[u8], drive: &Faulty) -> Vec<u64> {
        before
            .chunks(BLOCK as usize)
            .zip(drive.inner.data.chunks(BLOCK as usize))
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i as u64 * BLOCK)
            .collect()
    }

    #[test]
    fn a_marker_that_the_drive_refuses_leaves_each_block_with_its_data() {
        let mut drive = Faulty::new(8 * MIB);
        drive.on_write = Box::new(|_, at| {
            if at.contains(&(4 * MIB)) {
                Act::Refuse
            } else {
                Act::Obey
            }
        });
        let before = drive.inner.data.clone();
        let _ = probe(&mut drive, 1, &|| false, &mut |_| {});
        assert!(drive.writes > 0, "the test wrote to the drive");
        assert_eq!(changed(&before, &drive), [0u64; 0]);
    }

    #[test]
    fn a_block_that_cannot_go_back_does_not_stop_the_other_blocks() {
        // The drive takes the 256 markers, and then block 4 MiB goes bad.
        let mut drive = Faulty::new(8 * MIB);
        drive.on_write = Box::new(|n, at| {
            if n >= 256 && at.start < 4 * MIB + BLOCK && at.end > 4 * MIB {
                Act::Refuse
            } else {
                Act::Obey
            }
        });
        let before = drive.inner.data.clone();
        let _ = probe(&mut drive, 1, &|| false, &mut |_| {});
        assert_eq!(changed(&before, &drive), [4 * MIB]);
    }

    #[test]
    fn a_bad_sector_costs_only_its_own_sector() {
        let mut drive = Faulty::new(8 * MIB);
        drive.on_write = Box::new(|n, at| {
            if n >= 256 && at.contains(&(4 * MIB + 512)) {
                Act::Refuse
            } else {
                Act::Obey
            }
        });
        let before = drive.inner.data.clone();
        let _ = probe(&mut drive, 1, &|| false, &mut |_| {});
        let wrong: Vec<usize> = before
            .chunks(512)
            .zip(drive.inner.data.chunks(512))
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i * 512)
            .collect();
        assert_eq!(wrong, [4 * MIB as usize + 512]);
    }

    #[test]
    fn the_error_names_each_block_that_did_not_get_its_data_back() {
        // Marker 200 fails, and block 8 MiB minus 4096, which got the first
        // marker, takes no more writes.
        let mut drive = Faulty::new(8 * MIB);
        drive.on_write = Box::new(|n, at| {
            if n == 200 || (n > 200 && at.end > 8 * MIB - 32 * 1024) {
                Act::Refuse
            } else {
                Act::Obey
            }
        });
        let before = drive.inner.data.clone();
        let error = probe(&mut drive, 1, &|| false, &mut |_| {})
            .unwrap_err()
            .to_string();
        let lost = changed(&before, &drive);
        assert_eq!(lost, [8 * MIB - 32 * 1024]);
        assert!(error.contains("the write failed"), "{error}");
        assert!(error.contains("1 block"), "{error}");
        assert!(error.contains(&lost[0].to_string()), "{error}");
    }

    #[test]
    fn a_failed_flush_puts_the_data_back_and_says_that_it_is_not_confirmed() {
        let mut drive = Faulty::new(8 * MIB);
        drive.no_flush = true;
        let before = drive.inner.data.clone();
        let error = probe(&mut drive, 1, &|| false, &mut |_| {})
            .unwrap_err()
            .to_string();
        assert_eq!(changed(&before, &drive), [0u64; 0]);
        assert!(error.contains("did not confirm"), "{error}");
    }

    #[test]
    fn a_stop_at_any_step_puts_the_data_back() {
        // The last block of this size is not on the step, so the test gets
        // to its search too.
        let size = 2 * MIB + 5 * BLOCK;
        for real in [size, MIB + 3 * BLOCK] {
            let mut stopped = 0;
            for after in (0..1200).step_by(37) {
                let mut drive = Memory::fake(real, size, false);
                let before = drive.data.clone();
                let asked = std::cell::Cell::new(0);
                let stop = || {
                    asked.set(asked.get() + 1);
                    asked.get() > after
                };
                if let Err(failure) = probe(&mut drive, 1, &stop, &mut |_| {}) {
                    stopped += 1;
                    assert!(failure.lost.is_empty(), "{failure}");
                }
                assert!(drive.data == before, "a stop after {after} steps");
            }
            assert!(stopped > 10, "{stopped} runs stopped");
        }
    }

    #[test]
    fn a_stop_before_the_first_marker_writes_nothing() {
        let mut drive = Faulty::new(8 * MIB);
        let failure = probe(&mut drive, 1, &|| true, &mut |_| {}).unwrap_err();
        assert_eq!(drive.writes, 0);
        assert!(failure.to_string().contains("wrote nothing"), "{failure}");
    }
}
