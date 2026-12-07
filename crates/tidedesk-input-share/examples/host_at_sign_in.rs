#![cfg_attr(windows, windows_subsystem = "windows")]
//! The startup task of a package without the sign-in service: it only starts the host.
fn main() {
    #[cfg(windows)]
    tidedesk_input_share::login_pair::start_host_app();
}
