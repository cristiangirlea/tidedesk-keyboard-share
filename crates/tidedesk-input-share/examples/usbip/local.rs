use anyhow::{Context, Result, bail, ensure};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    ffi::OsString,
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER},
    NetworkManagement::IpHelper::*,
    System::{RemoteDesktop::*, Threading::*},
};

pub fn listen(port: u16) -> Result<TcpListener> {
    let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        SO_EXCLUSIVEADDRUSE, SOL_SOCKET, WSAGetLastError, setsockopt,
    };
    let enabled = 1i32.to_ne_bytes();
    if unsafe {
        setsockopt(
            s.as_raw_socket() as usize,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            enabled.as_ptr(),
            4,
        )
    } != 0
    {
        return Err(std::io::Error::from_raw_os_error(unsafe { WSAGetLastError() }).into());
    }
    s.bind(&SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into())?;
    s.listen(8)?;
    Ok(s.into())
}
// Check Windows' owner of the client half of this exact live connection.
pub fn peer_pid(s: &TcpStream) -> Result<u32> {
    let local = s.local_addr()?;
    let peer = s.peer_addr()?;
    ensure!(
        peer.ip() == Ipv4Addr::LOCALHOST && local.ip() == Ipv4Addr::LOCALHOST,
        "Local connection required"
    );
    let mut size = 0;
    for _ in 0..4 {
        let mut buf = vec![0u32; (size as usize).div_ceil(4)];
        let addr = if buf.is_empty() {
            std::ptr::null_mut()
        } else {
            buf.as_mut_ptr().cast()
        };
        let status =
            unsafe { GetExtendedTcpTable(addr, &mut size, 0, 2, TCP_TABLE_OWNER_PID_ALL, 0) };
        if status == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        ensure!(status == 0, "TCP owner lookup failed: {status}");
        let count = *buf.first().context("Empty TCP table")? as usize;
        let row_size = size_of::<MIB_TCPROW_OWNER_PID>() / 4;
        ensure!(count <= (buf.len() - 1) / row_size, "Invalid TCP table");
        for data in buf[1..].chunks_exact(row_size).take(count) {
            let row = unsafe {
                data.as_ptr()
                    .cast::<MIB_TCPROW_OWNER_PID>()
                    .read_unaligned()
            };
            if row.dwState == 5
                && row.dwLocalAddr.to_ne_bytes() == [127, 0, 0, 1]
                && row.dwRemoteAddr == row.dwLocalAddr
                && u16::from_be(row.dwLocalPort as u16) == peer.port()
                && u16::from_be(row.dwRemotePort as u16) == local.port()
            {
                return Ok(row.dwOwningPid);
            }
        }
        bail!("Local peer identity unavailable");
    }
    bail!("TCP table changed during lookup")
}
pub fn same_binary(s: &TcpStream, expected_session: u32) -> Result<()> {
    let pid = peer_pid(s)?;
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    ensure!(!handle.is_null(), "Cannot verify process");
    let mut path = [0u16; 32768];
    let mut len = path.len() as u32;
    let mut session = 0;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len) != 0
            && ProcessIdToSessionId(pid, &mut session) != 0
    };
    unsafe { CloseHandle(handle) };
    ensure!(ok && session == expected_session, "Wrong Windows session");
    let exe = PathBuf::from(OsString::from_wide(&path[..len as usize]));
    ensure!(
        exe.canonicalize()? == std::env::current_exe()?.canonicalize()?,
        "Unexpected desktop peer"
    );
    Ok(())
}

pub fn unlocked_console() -> Option<u32> {
    unsafe {
        let session = WTSGetActiveConsoleSessionId();
        let mut ptr = std::ptr::null_mut();
        let mut size = 0;
        if session == u32::MAX
            || WTSQuerySessionInformationW(
                std::ptr::null_mut(),
                session,
                WTSSessionInfoEx,
                &mut ptr,
                &mut size,
            ) == 0
        {
            return None;
        }
        let result = if !ptr.is_null() && size as usize >= size_of::<WTSINFOEXW>() {
            let info = &*ptr.cast::<WTSINFOEXW>();
            let s = info.Data.WTSInfoExLevel1;
            (info.Level == 1
                && s.SessionId == session
                && s.UserName[0] != 0
                && s.SessionState == WTSActive
                && s.SessionFlags == 1)
                .then_some(session)
        } else {
            None
        };
        WTSFreeMemory(ptr.cast());
        result
    }
}

// Pointer motion carries no keys or buttons. Keep slow WTS RPC off the motion
// path. Treat a stalled monitor as unknown; authentication and key/button
// delivery still use a fresh WTS query.
pub fn motion_console() -> Option<u32> {
    use std::{
        sync::{Arc, Mutex, OnceLock},
        time::{Duration, Instant},
    };
    type Sample = Arc<Mutex<(Option<u32>, Instant)>>;
    static MONITOR: OnceLock<Sample> = OnceLock::new();
    let sample = MONITOR.get_or_init(|| {
        let first = Arc::new(Mutex::new((unlocked_console(), Instant::now())));
        let worker = Arc::clone(&first);
        std::thread::spawn(move || {
            loop {
                let current = unlocked_console();
                *worker.lock().unwrap() = (current, Instant::now());
                std::thread::sleep(Duration::from_millis(15));
            }
        });
        first
    });
    let (session, at) = *sample.lock().unwrap();
    if at.elapsed() > Duration::from_millis(120) {
        return None;
    }
    session.filter(|id| *id == unsafe { WTSGetActiveConsoleSessionId() })
}
