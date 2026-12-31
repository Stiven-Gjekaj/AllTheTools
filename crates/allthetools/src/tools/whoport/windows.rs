//! The host file of `att whoport` on Windows: the extended TCP and UDP
//! tables of IP Helper, which give the process of each socket, and a
//! snapshot of the processes for their names.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Result, bail};
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, INVALID_HANDLE_VALUE, NO_ERROR, WAIT_OBJECT_0,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

use super::parse::{self, Proto, Socket};

/// Read one table into a buffer. The first call gives the size, and the
/// second fills it. A table that grows between the two calls asks again.
fn table(read: impl Fn(*mut core::ffi::c_void, *mut u32) -> u32) -> Result<Vec<u8>> {
    let mut size = 0u32;
    for _ in 0..5 {
        let mut buffer = vec![0u8; size as usize];
        let pointer = if buffer.is_empty() {
            std::ptr::null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        let status = read(pointer, &mut size);
        if status == NO_ERROR {
            return Ok(buffer);
        }
        // ERROR_INSUFFICIENT_BUFFER: size now holds the size that it needs.
        if status != 122 {
            bail!("Windows did not give the socket table (error {status})");
        }
    }
    bail!("the socket table changed size five times while att read it")
}

/// The rows of a table: a count of four bytes, then the rows, aligned to
/// four bytes.
fn rows<T: Copy>(buffer: &[u8]) -> Vec<T> {
    if buffer.len() < 4 {
        return Vec::new();
    }
    let count = u32::from_ne_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]) as usize;
    let size = std::mem::size_of::<T>();
    (0..count)
        .filter_map(|i| {
            let start = 4 + i * size;
            let bytes = buffer.get(start..start + size)?;
            // SAFETY: the slice holds size_of::<T>() bytes, and T is a plain
            // struct of integers and byte arrays, which any bytes make valid.
            #[allow(unsafe_code)]
            Some(unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<T>()) })
        })
        .collect()
}

pub fn sockets() -> Result<Vec<Socket>> {
    let names = names();
    let mut out = Vec::new();
    // `remote` is the address, the port and the state. UDP has none.
    let mut add = |proto, pid: u32, address: &[u8], port, remote: Option<(&[u8], u32, u32)>| {
        let state = remote.map(|(_, _, state)| parse::windows_state(state));
        out.push(Socket {
            proto,
            address: parse::windows_address(address),
            port: parse::windows_port(port),
            remote: remote
                .filter(|_| state != Some("LISTEN"))
                .map(|(address, port, _)| {
                    parse::join(&parse::windows_address(address), parse::windows_port(port))
                }),
            state: state.map(str::to_owned),
            pid: Some(pid),
            process: names.get(&pid).cloned(),
            free: false,
        });
    };

    // SAFETY: each call gets a buffer and its size from table().
    #[allow(unsafe_code)]
    let tcp4 = table(|p, s| unsafe {
        GetExtendedTcpTable(p, s, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0)
    })?;
    for row in rows::<MIB_TCPROW_OWNER_PID>(&tcp4) {
        let local = row.dwLocalAddr.to_ne_bytes();
        let remote = row.dwRemoteAddr.to_ne_bytes();
        let remote = Some((&remote[..], row.dwRemotePort, row.dwState));
        add(Proto::Tcp, row.dwOwningPid, &local, row.dwLocalPort, remote);
    }

    // SAFETY: as above.
    #[allow(unsafe_code)]
    let tcp6 = table(|p, s| unsafe {
        GetExtendedTcpTable(p, s, 0, AF_INET6 as u32, TCP_TABLE_OWNER_PID_ALL, 0)
    })?;
    for row in rows::<MIB_TCP6ROW_OWNER_PID>(&tcp6) {
        let local = row.ucLocalAddr;
        let remote = Some((&row.ucRemoteAddr[..], row.dwRemotePort, row.dwState));
        add(Proto::Tcp, row.dwOwningPid, &local, row.dwLocalPort, remote);
    }

    // SAFETY: as above.
    #[allow(unsafe_code)]
    let udp4 = table(|p, s| unsafe {
        GetExtendedUdpTable(p, s, 0, AF_INET as u32, UDP_TABLE_OWNER_PID, 0)
    })?;
    for row in rows::<MIB_UDPROW_OWNER_PID>(&udp4) {
        let local = row.dwLocalAddr.to_ne_bytes();
        add(Proto::Udp, row.dwOwningPid, &local, row.dwLocalPort, None);
    }

    // SAFETY: as above.
    #[allow(unsafe_code)]
    let udp6 = table(|p, s| unsafe {
        GetExtendedUdpTable(p, s, 0, AF_INET6 as u32, UDP_TABLE_OWNER_PID, 0)
    })?;
    for row in rows::<MIB_UDP6ROW_OWNER_PID>(&udp6) {
        let local = row.ucLocalAddr;
        add(Proto::Udp, row.dwOwningPid, &local, row.dwLocalPort, None);
    }
    Ok(out)
}

/// The name of each process, from a snapshot. A standard user gets the
/// names of all processes this way.
fn names() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    // SAFETY: the snapshot handle is checked and closed one time. dwSize is
    // set before the first call, as the API asks.
    #[allow(unsafe_code)]
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return map;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            map.insert(
                entry.th32ProcessID,
                crate::text::from_utf16(&entry.szExeFile),
            );
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    map
}

/// A process that `att whoport` stops. The open handle keeps the number of
/// the process, so Windows gives that number to no other process.
pub struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and closes one time.
        #[allow(unsafe_code)]
        unsafe {
            CloseHandle(self.0);
        }
    }
}

impl Process {
    pub fn open(pid: u32) -> std::io::Result<Self> {
        // SAFETY: OpenProcess has no precondition. The result is checked.
        #[allow(unsafe_code)]
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Process(handle))
    }

    pub fn stop(&self) -> std::io::Result<()> {
        // SAFETY: the handle is open.
        #[allow(unsafe_code)]
        let ok = unsafe { TerminateProcess(self.0, 1) } != 0;
        if ok {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Wait until the process ends. False means that it is still there when
    /// the time runs out.
    pub fn wait(&self, time: Duration) -> bool {
        let time = u32::try_from(time.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: the handle is open.
        #[allow(unsafe_code)]
        let state = unsafe { WaitForSingleObject(self.0, time) };
        state == WAIT_OBJECT_0
    }
}
