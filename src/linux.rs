//! Native Ubuntu receiver. Zenity supplies GTK dialogs for the desktop session.
use anyhow::{Context, Result, ensure};
use std::{
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use tidedesk_input_share::{self as share, Mode, Notice, linux::LinuxOutput};

fn dialog() -> Command {
    let mut cmd = Command::new("zenity");
    cmd.arg("--title=TideDesk Keyboard Share");
    cmd
}
fn choose(args: &[&str]) -> Result<Option<String>> {
    let out = dialog()
        .args(args)
        .output()
        .context("Opening the Ubuntu dialog requires Zenity")?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    ensure!(
        out.status.success(),
        "Ubuntu dialog failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(Some(String::from_utf8(out.stdout)?.trim().to_owned()))
}
pub fn run() -> Result<()> {
    let Some(mode) = choose(&[
        "--list",
        "--radiolist",
        "--text=Which devices should the host share with this computer?",
        "--column=Select",
        "--column=Devices",
        "TRUE",
        "Keyboard and mouse",
        "FALSE",
        "Keyboard",
        "FALSE",
        "Mouse",
        "--ok-label=Search hosts",
        "--width=440",
        "--height=300",
    ])?
    else {
        return Ok(());
    };
    let mode = match mode.as_str() {
        "Keyboard" => Mode(1),
        "Mouse" => Mode(2),
        "Keyboard and mouse" => Mode(3),
        _ => anyhow::bail!("Unknown selection"),
    };
    let mut output = LinuxOutput::open(mode)?;
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    if share::search(&tx, &cancel).is_err() {
        let Some(address) = choose(&[
            "--entry",
            "--text=Search found no hosts. Make the host visible and enter its LAN IPv4 address.",
            "--ok-label=Find host",
        ])?
        else {
            return Ok(());
        };
        share::search_address(
            address.trim().parse().context("Enter an IPv4 address")?,
            &tx,
            &cancel,
        )?;
    }
    let peers: Vec<_> = rx
        .try_iter()
        .filter_map(|n| {
            if let Notice::Found(p) = n {
                Some(p)
            } else {
                None
            }
        })
        .collect();
    let mut args = vec![
        "--list",
        "--text=Choose the computer with the physical keyboard or mouse.",
        "--column=Address",
        "--column=Host",
        "--ok-label=Pair",
        "--width=460",
        "--height=300",
    ];
    let addresses: Vec<_> = peers.iter().map(|p| p.addr.to_string()).collect();
    for (p, addr) in peers.iter().zip(&addresses) {
        args.extend([addr.as_str(), p.name.as_str()]);
    }
    let Some(addr) = choose(&args)? else {
        return Ok(());
    };
    let peer = peers
        .into_iter()
        .find(|p| p.addr.to_string() == addr)
        .context("Select a host")?;
    thread::scope(|scope| -> Result<()> {
        let worker = scope.spawn(|| share::connect(&peer, mode, &tx, &cancel, &mut output));
        let mut status = None;
        let mut stopped = false;
        let result = (|| -> Result<()> {
            while !worker.is_finished() {
                if let Ok(notice) = rx.recv_timeout(Duration::from_millis(100)) {
                    match notice {
                        Notice::Compare(code, _, choice) => {
                            let prompt = format!(
                                "Does the host show {code}?\n\nAllow it to share its {} with this computer.",
                                mode.label()
                            );
                            let accept = choose(&[
                                "--question",
                                "--no-markup",
                                "--text",
                                &prompt,
                                "--ok-label=Codes match",
                                "--cancel-label=Decline",
                            ])?
                            .is_some();
                            choice.send(accept)?;
                            if !accept {
                                stopped = true;
                                break;
                            }
                        }
                        Notice::Live(_) => {
                            let text = format!(
                                "Receiving {} from {}. Choose Disconnect to end sharing.",
                                mode.label(),
                                peer.addr.ip()
                            );
                            status = Some(
                                dialog()
                                    .args([
                                        "--info",
                                        "--no-markup",
                                        "--text",
                                        &text,
                                        "--ok-label=Disconnect",
                                    ])
                                    .stdin(Stdio::null())
                                    .spawn()?,
                            );
                        }
                        _ => {}
                    }
                }
                if let Some(child) = status.as_mut()
                    && child.try_wait()?.is_some()
                {
                    stopped = true;
                    break;
                }
            }
            Ok(())
        })();
        cancel.store(true, Ordering::Release);
        if let Some(mut child) = status {
            let _ = child.kill();
            let _ = child.wait();
        }
        let connection = worker
            .join()
            .map_err(|_| anyhow::anyhow!("Connection worker stopped"))?;
        result?;
        if stopped { Ok(()) } else { connection }
    })
}
pub fn show_error(error: &anyhow::Error) {
    let _ = dialog()
        .args(["--error", "--no-markup", "--text", &format!("{error:#}")])
        .status();
}
