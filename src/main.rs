#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
fn main() {
    desktop::run();
}
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(result) = linux::login::command(&args) {
        if let Err(error) = result {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = linux::run() {
        eprintln!("{error:#}");
        linux::show_error(&error);
        std::process::exit(1);
    }
}
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
fn main() {
    macos::main()
}
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn main() {
    eprintln!("This native preview currently supports Windows.");
}

#[cfg(windows)]
mod lan_permission;
