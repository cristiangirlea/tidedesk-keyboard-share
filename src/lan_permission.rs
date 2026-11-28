//! User-initiated Windows firewall permission for this executable and one LAN.
use anyhow::{Context, Result, bail, ensure};
use if_addrs::IfAddr;
use std::{
    net::{Ipv4Addr, UdpSocket},
    path::PathBuf,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::SystemInformation::GetSystemDirectoryW,
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{
            IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, MessageBoxW, SW_SHOWNORMAL,
        },
    },
};

fn wide(v: &str) -> Vec<u16> {
    v.encode_utf16().chain(Some(0)).collect()
}
pub fn request(window: HWND) -> Result<()> {
    // Selecting a route does not send a datagram.
    let s = UdpSocket::bind("0.0.0.0:0")?;
    s.connect("192.0.2.1:9")?;
    let ip = s.local_addr()?.ip();
    let addr = if_addrs::get_if_addrs()?
        .into_iter()
        .find_map(|i| match i.addr {
            IfAddr::V4(v) if ip == v.ip && (v.ip.is_private() || v.ip.is_link_local()) => Some(v),
            _ => None,
        })
        .context("No default local IPv4 network. Check your Wi-Fi or Ethernet connection.")?;
    let mask = u32::from(addr.netmask);
    let prefix = mask.count_ones();
    ensure!(
        prefix > 0 && mask.leading_ones() == prefix,
        "Invalid LAN mask"
    );
    let subnet = Ipv4Addr::from(u32::from(addr.ip) & mask);
    let message = format!(
        "Allow Keyboard Share to receive UDP on ports 48371 through 48375 at {} from {subnet}/{prefix}?\n\nWindows will ask for administrator permission. The rule applies on this subnet, including when Windows labels it Public. It remains until removed in Windows Defender Firewall.",
        addr.ip
    );
    if unsafe {
        MessageBoxW(
            window,
            wide(&message).as_ptr(),
            wide("Allow this LAN").as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    } != IDYES
    {
        return Ok(());
    }
    let mut dir = [0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    ensure!(
        n > 0 && n < dir.len(),
        "Windows system directory unavailable"
    );
    let netsh = PathBuf::from(String::from_utf16(&dir[..n])?).join("netsh.exe");
    let path = std::env::current_exe()?;
    let args = format!(
        "advfirewall firewall add rule name=\"TideDesk Keyboard Share LAN {subnet}/{prefix}\" dir=in action=allow protocol=UDP localport=48371-48375 localip={} remoteip={subnet}/{prefix} profile=any program=\"{}\"",
        addr.ip,
        path.display()
    );
    let result = unsafe {
        ShellExecuteW(
            window,
            wide("runas").as_ptr(),
            wide(netsh.to_str().context("Invalid system path")?).as_ptr(),
            wide(&args).as_ptr(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) <= 32 {
        bail!("Windows did not start the firewall permission request")
    }
    Ok(())
}
