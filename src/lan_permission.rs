//! User-initiated Windows firewall permission for this executable and one LAN.
use anyhow::{Context, Result, bail, ensure};
use if_addrs::IfAddr;
use std::{
    net::{Ipv4Addr, UdpSocket},
    os::windows::process::CommandExt,
    path::PathBuf,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::{SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW},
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
pub fn request(window: HWND) -> Result<Outcome> {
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
    let mut dir = [0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    ensure!(
        n > 0 && n < dir.len(),
        "Windows system directory unavailable"
    );
    let netsh = PathBuf::from(String::from_utf16(&dir[..n])?).join("netsh.exe");
    let path = std::env::current_exe()?;
    let name = format!("TideDesk Keyboard Share LAN {subnet}/{prefix}");
    // Reading rules needs no administrator; an update or a new address leaves the
    // rule naming an old executable or address, which only needs changing.
    let shown = std::process::Command::new(&netsh)
        .args(["advfirewall", "firewall", "show", "rule"])
        .arg(format!("name={name}"))
        .arg("verbose")
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    let found = shown.status.success();
    let text = String::from_utf8_lossy(&shown.stdout);
    if found && allows(&text, &path.display().to_string(), addr.ip) {
        return Ok(Outcome::AlreadyAllowed);
    }
    let message = if found {
        format!(
            "Keyboard Share was allowed on {subnet}/{prefix} for an earlier version or address. Update the rule for this version at {}?\n\nWindows will ask for administrator permission.",
            addr.ip
        )
    } else {
        format!(
            "Allow Keyboard Share to receive UDP on ports 48371 through 48375 at {} from {subnet}/{prefix}?\n\nWindows will ask for administrator permission. The rule applies on this subnet, including when Windows labels it Public. It remains until removed in Windows Defender Firewall.",
            addr.ip
        )
    };
    if unsafe {
        MessageBoxW(
            window,
            wide(&message).as_ptr(),
            wide("Allow this LAN").as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    } != IDYES
    {
        return Ok(Outcome::Declined);
    }
    let args = if found {
        format!(
            "advfirewall firewall set rule name=\"{name}\" new localip={} program=\"{}\"",
            addr.ip,
            path.display()
        )
    } else {
        format!(
            "advfirewall firewall add rule name=\"{name}\" dir=in action=allow protocol=UDP localport=48371-48375 localip={} remoteip={subnet}/{prefix} profile=any program=\"{}\"",
            addr.ip,
            path.display()
        )
    };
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
    Ok(Outcome::Requested)
}
pub enum Outcome {
    AlreadyAllowed,
    Declined,
    Requested,
}
/// Whether `netsh … show rule verbose` output has a rule for this executable and
/// address. Labels are localized, so only the values are matched.
fn allows(netsh: &str, exe: &str, ip: Ipv4Addr) -> bool {
    let text = netsh.to_lowercase();
    text.lines()
        .any(|l| l.trim_end().ends_with(&exe.to_lowercase()))
        && text
            .lines()
            .any(|l| l.trim_end().ends_with(&format!(" {ip}/32")))
}
#[cfg(test)]
mod tests {
    use super::*;
    const SHOWN: &str = "Rule Name:   TideDesk Keyboard Share LAN 10.20.30.0/24\r\n\
        LocalIP:                              10.20.30.52/32\r\n\
        Program:                              C:\\Program Files\\WindowsApps\\App_1.3.26.0\\App.exe\r\n";
    #[test]
    fn existing_rule_matches_only_this_version_and_address() {
        let ip = Ipv4Addr::new(10, 20, 30, 52);
        let old = "C:\\Program Files\\WindowsApps\\App_1.3.26.0\\App.exe";
        let new = "C:\\Program Files\\WindowsApps\\App_1.3.27.0\\App.exe";
        assert!(allows(SHOWN, old, ip));
        assert!(allows(&SHOWN.to_uppercase(), old, ip), "case differs");
        assert!(!allows(SHOWN, new, ip), "an update moved the executable");
        assert!(
            !allows(SHOWN, old, Ipv4Addr::new(10, 20, 30, 5)),
            "the address changed"
        );
        assert!(
            !allows(SHOWN, old, Ipv4Addr::new(10, 20, 30, 2)),
            "a shorter address"
        );
    }
}
