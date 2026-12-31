<div align="center">
  <a href="README.md"><img src="assets/logo.svg" alt="AllTheTools" height="44"></a>
</div>

# Changelog

Every release is written here, newest first. A version is `MAJOR.MINOR.PATCH`.

## Unreleased

Nothing yet.

## 1.1.0 (2026-12-31)

A release that corrects faults in most of the tools. The tools that write to a
drive are safer. No tool and no option went away.

### Added

- `att ddc list` and `att ddc get` take `--json`.
- `att lsblk` on Linux shows the file system, the label and the mount point of
  a drive with no partition table. The JSON has the new fields `filesystem`,
  `label` and `mount` for a drive.
- `att probe --json` has the fields `bad` and `lost`, with the offset of each
  bad block and of each block that did not get its data back.
- `att du` says how many entries it does not show, and its JSON has the field
  `hidden`.
- `att hash -c` reads a list in UTF-16, which Windows PowerShell writes.
- The JSON of `att ldd` has `optional`, of `att edid` `interlaced`, and of
  `att lscpu` `base_mhz`.
- A time can be in milliseconds, such as `500ms`.

### Changed

- `att lscpu` on Windows gives the speed in `base_mhz`, and `max_mhz` is null.
  Windows gives only the base speed, and the old name was wrong. A script that
  reads `max_mhz` on Windows must read `base_mhz`.
- `att watch -e` and `att awake` give 128 and the signal number when a signal
  ended the command. Before, they gave 1.
- `att hash -c` gives 2 when a file does not match, also when it cannot open
  another list. Before, that case gave 1.
- `att watch` shows its output with no color, as `watch` does without `-c`.
- `att whoport --kill` stops only a process that listens on the port, and not
  a client that is connected to it.
- `att eject`, `att flash`, `att probe` and `att surface --write` refuse each
  drive when `att` cannot tell which drive holds the running system, for
  example on a live system. They also refuse a drive that an open encrypted
  volume, a RAID or a ZFS pool uses.

### Fixed

Drives:

- On Linux, the system drive is marked and refused also when `/` is on btrfs,
  bcachefs or ZFS, or in a file on a loop device. A drive with `/boot`,
  `/boot/firmware`, `/usr`, `/var`, `/home`, `/nix` or an active swap is a
  system drive too.
- `att flash`, `att probe` and `att surface --write` look at the drive again
  after your answer, and stop when it is another drive.
- `att probe` puts the data of the drive back also after an error, and after
  Ctrl-C. Before, it could lose up to 256 blocks. It names each block that it
  could not put back, and gives exit code 2.
- `att probe` no longer calls a drive with bad blocks a fake. It names the bad
  blocks.
- `att flash` stops with an error when the length of the image changes. It
  gives the two sizes when an image does not fit in a file.
- `att flash` names the system drive as the reason when it refuses it. Before,
  it said that the image is on the target.
- `att flash` takes the name of a file that ends with a space as the answer.
- `att flash` and `att surface --write` on macOS give an error when the drive
  does not empty its cache.
- `att surface` stops with an error when the drive goes away or refuses the
  writes. It refuses a file with no whole sector, and warns about the bytes at
  the end that it does not read.
- `att eject` on Linux stops when a volume of the drive is still mounted. On
  Windows, it does not eject the second drive of a card reader.
- A mount point selects the drive with exactly that name when two differ only
  in upper and lower case. On macOS, the mount point of an APFS stick selects
  the stick, and not its container.
- `att mount` on Linux says why a volume was not mounted. `--detach` says
  "Detached" only when the image is free, and it takes no real drive.
- `att mount` on Windows takes an image with a curly quote in its name.
- `att lsblk` on macOS lists the other disks when one disk goes away.
- `att lsblk` on Linux shows labels, mount points and drive paths with special
  characters correctly, and an NVMe drive with more than one path as a real
  drive.
- `att lsblk` shows `1.0M` and not `1024.0K`.
- `att df PATH` finds the volume of a folder in a btrfs subvolume on Linux,
  and gives an error for a path that does not exist on Windows.

Files:

- `att hash -c` no longer skips the first line of a list with a byte order
  mark. It warns about each list with lines that it cannot read, and continues
  after a file or a list that it cannot read.
- `att hash` reads and writes the escaped names of `sha256sum`.
- `att hexdump -c` works up to 65,536 bytes on a line, and gives an error
  above that. Before, it crashed from 26,215.
- `att hexdump -r` reads a line that a person changed as `xxd -r` does, and
  warns about a line with no byte. `att hexdump` uses `-c` with `-i`, and says
  when `-s` is past the end.
- `att trash` refuses `.`, `..` and the root. On Linux, it works with a link
  to another volume in the path, with a long file name and with a relative
  `XDG_DATA_HOME`. It uses the trash of a volume only when it is a folder of
  the user.
- `att whoholds` on macOS shows the holders of a folder, and a path that is
  not ASCII in each locale.
- `att unquarantine -r` continues after a folder that it cannot read, and
  leaves files outside the folder alone. `--check` on Linux reads an address
  of any length.
- `att link` puts the names beside the `att` on PATH, also after an install
  with Homebrew. It repairs and removes the names of an old version. On
  Windows, `--remove` no longer deletes a script that a person wrote.

Programs and time:

- `att whoport --kill` reads the ports again before it stops a process, waits
  until the process ends, and gives exit code 1 when it does not end. With
  `--json`, it writes JSON only.
- `att whoport` on Linux shows each process that holds a socket. On macOS, it
  shows a link-local address in its usual form, and a process name in any
  language. It says "run as root" only when root helps.
- `att timeout` sends a signal that it gets on to the command, and ends a
  command that is stopped, such as with Ctrl-Z.
- `att timeout --kill-after 0` sends no kill signal, as GNU `timeout` does. A
  path that goes through a file gives 126.
- `att timeout` on Windows gives 137 for `--signal KILL`, and ends the command
  when `att` itself is ended.
- A time that is too long gives an error and no crash.
- `att watch` keeps its title when the output fills the screen, cuts wide text
  at the correct column, and starts the error stream on its own line. On
  Windows, it shows letters with accents from `cmd`.
- `att awake` on Linux lets the computer sleep again when a signal ends `att`.
  `--wait 0` gives an error, and on Windows `--wait` takes a process that
  gives no access.
- `att clip` and `att say` give the reason when the program of the host fails.
- `att clip` on Linux returns at once with `xclip` and `wl-copy`. On macOS, it
  keeps each character when `LC_ALL` is set. On Windows, it refuses a text
  with a NUL character.
- `att notify` on macOS shows a message that starts with a hyphen.

Hardware and network:

- `att ldd` finds a library through the rpaths of each binary that loads it,
  and does not count a missing weak library as a fault. It says when a static
  program needs no library.
- `att ldd` on macOS says `not found` for a system library that this macOS
  does not have. For a Windows program, it looks for a DLL beside the program,
  and skips a DLL for another machine.
- `att netquality` gives no upload speed when the server refuses the upload,
  and tries each address of the server.
- `att ddc set` takes a change such as `-10`, and a large change stops at the
  end of the range.
- `att wifi` on macOS names WPA Enterprise by its own name. On Linux, the
  signal in dBm is correct.
- `att edid` shows rates above 255 Hz, and does not show an aspect ratio as a
  size.
- `att battery` on Windows does not say "full" when it does not know, and does
  not mix the data of two batteries. On Linux, it skips an empty bay, and
  calculates a percentage that the driver does not give.
- `att sensors` on Linux shows zero and negative values, in the order of their
  numbers.
- `att lscpu` on Linux shows the highest speed of all processors.

All tools:

- A tool ends with no error message when the reader of its output stops, such
  as `att hash * | head -1`.
- A control character in a file name or a device name is shown as `?` in a
  terminal.
- A table with Chinese, Japanese or Korean names or with emoji has straight
  columns.
- A size just below the next unit is shown as `1.0 MB`, and not as
  `1000.0 kB`.

## 1.0.0 (2026-10-17)

The first stable version, with thirty-five tools in one binary. From this
version, each 1.x release keeps the tools, their options, the exit codes and
the fields of the JSON output the same, as
[docs/stability.md](docs/stability.md) gives the rules.

## 0.9.0 (2026-10-17)

The release candidate of 1.0. No new tool and no new option comes until 1.0.

- [docs/stability.md](docs/stability.md) says what each 1.x release keeps the
  same: the tools, their options, the exit codes and the JSON fields.
- [docs/limits.md](docs/limits.md) lists the known limits of each tool on each
  host.

## 0.5.0 (2026-10-17)

- `lsusb` and `lspci` on Windows read the devices through SetupAPI, and do
  not start PowerShell. The output is the same, and CI checks it against the
  list of WMI.

## 0.4.0 (2026-10-17)

- [docs/json.md](docs/json.md) names each field of the JSON output of each
  tool, and a test holds each name.
- A test gives each parser input at random. It found a panic of `lscpu` on
  Windows on a short record, which is fixed.

## 0.3.0 (2026-10-17)

Eight new tools:

- `df` shows the size and the free space of each mounted volume.
- `du` lists the largest files and folders under a path.
- `hash` gives SHA-256, SHA-1, SHA-512 and MD5 checksums, and `-c` checks a
  list such as `SHA256SUMS`.
- `lscpu` shows the cores, the threads, the kinds of cores and the caches of
  the processor.
- `ip` lists the network interfaces with their state and their addresses.
- `flushdns` empties the DNS cache.
- `say` reads text aloud, or writes it to a WAV file.
- `uptime` shows the time since the start, and the load.

`att link` makes more names: `lscpu`, `uptime`, `md5sum`, `sha1sum`,
`sha256sum` and `sha512sum`.

## 0.2.0 (2026-10-16)

Seven new tools:

- `flash` writes a disk image to a USB drive, and reads it back to check it.
- `edid` shows the maker, the model, the serial number and the native mode of
  each connected display.
- `free` shows the memory and the swap.
- `watch` runs a command again and again, and marks what changed.
- `notify` shows a notification on the desktop.
- `trash` moves files to the trash of the host, where a person can get them
  back.
- `hexdump` shows the bytes of a file with the options of `xxd`, and turns the
  dump back into bytes.

`att link` makes four more names: `watch`, `xxd`, `free` and `trash`.

## 0.1.0 (2026-10-10)

The first version, with twenty tools in one binary, `att`:

- Drives: `probe`, `surface`, `lsblk`, `eject`, `mount` and `whoholds`.
- Hardware: `lsusb`, `lspci`, `sensors`, `battery` and `ddc`.
- Network: `netquality`, `wifi`, `whoport` and `wol`.
- Shell: `timeout`, `awake`, `clip`, `unquarantine` and `ldd`.
- `att link`, which makes the familiar names, such as `lsusb` and `f3probe`,
  run `att`.
- Binaries for Linux, macOS and Windows on x86_64 and arm64, a `.deb` and a
  `.rpm`, and the files of Homebrew, Scoop and winget.
