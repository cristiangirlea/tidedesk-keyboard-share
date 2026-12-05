//! Wayland receiver using the desktop's interactive RemoteDesktop portal.
use super::{Input, Mode, Output};
use anyhow::{Result, ensure};
use ashpd::desktop::{
    PersistMode, Session,
    remote_desktop::{Axis, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions},
};
use tokio::runtime::{Builder, Runtime};

pub mod uinput;

pub struct LinuxOutput {
    portal: RemoteDesktop,
    session: Session<RemoteDesktop>,
    runtime: Runtime,
    wheel_remainder: i32,
    restore_token: Option<String>,
}

impl LinuxOutput {
    /// Opens the system chooser for exactly the device types selected by the user.
    pub fn open(mode: Mode) -> Result<Self> {
        Self::open_restoring(mode, None)
    }
    /// Like [open], but asks the desktop to remember the choice. A desktop that
    /// honours `token` from an earlier grant starts without asking again.
    pub fn open_restoring(mode: Mode, token: Option<&str>) -> Result<Self> {
        ensure!((1..=3).contains(&mode.0), "Select a keyboard or mouse");
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let (portal, session, restore_token) = runtime.block_on(async {
            let portal = RemoteDesktop::new().await?;
            let session = portal.create_session(Default::default()).await?;
            let mut devices = DeviceType::empty();
            if mode.keys() {
                devices |= DeviceType::KEYBOARD;
            }
            if mode.mouse() {
                devices |= DeviceType::POINTER;
            }
            portal
                .select_devices(
                    &session,
                    SelectDevicesOptions::default()
                        .set_devices(devices)
                        .set_persist_mode(PersistMode::ExplicitlyRevoked)
                        .set_restore_token(token),
                )
                .await?
                .response()?;
            let grant = portal
                .start(&session, None, Default::default())
                .await?
                .response()?;
            ensure!(
                grant.devices().contains(devices),
                "Desktop did not grant the selected devices"
            );
            let restore = grant.restore_token().map(str::to_owned);
            Ok::<_, anyhow::Error>((portal, session, restore))
        })?;
        Ok(Self {
            portal,
            session,
            runtime,
            wheel_remainder: 0,
            restore_token,
        })
    }
}

/// Whether opening failed because the person declined the desktop's question.
pub fn declined(e: &anyhow::Error) -> bool {
    use ashpd::desktop::ResponseError;
    e.chain().any(|c| {
        matches!(
            c.downcast_ref::<ashpd::Error>(),
            Some(ashpd::Error::Response(ResponseError::Cancelled))
        )
    })
}

impl LinuxOutput {
    /// The token that lets the next [open_restoring] skip the desktop's question.
    pub fn restore_token(&self) -> Option<&str> {
        self.restore_token.as_deref()
    }
}

impl Drop for LinuxOutput {
    fn drop(&mut self) {
        let _ = self.runtime.block_on(self.session.close());
    }
}

// PC/AT set 1 make codes on the wire, Linux evdev codes at the portal.
fn keycode(scan: u16) -> Option<i32> {
    Some(match scan {
        1..=83 | 86..=88 => i32::from(scan),
        0x11c => 96,
        0x11d => 97,
        0x135 => 98,
        0x137 => 99,
        0x138 => 100,
        0x147 => 102,
        0x148 => 103,
        0x149 => 104,
        0x14b => 105,
        0x14d => 106,
        0x14f => 107,
        0x150 => 108,
        0x151 => 109,
        0x152 => 110,
        0x153 => 111,
        0x15b => 125,
        0x15c => 126,
        0x15d => 127,
        _ => return None,
    })
}

impl Output for LinuxOutput {
    fn apply(&mut self, input: Input) -> Result<()> {
        let state = |down| {
            if down {
                KeyState::Pressed
            } else {
                KeyState::Released
            }
        };
        let p = &self.portal;
        let s = &self.session;
        self.runtime.block_on(async {
            match input {
                Input::Key(scan, down) => {
                    if let Some(key) = keycode(scan) {
                        p.notify_keyboard_keycode(s, key, state(down), Default::default())
                            .await?;
                    }
                }
                Input::Button(button, down) => {
                    ensure!(button < 3, "Unknown mouse button");
                    p.notify_pointer_button(
                        s,
                        0x110 + i32::from(button),
                        state(down),
                        Default::default(),
                    )
                    .await?;
                }
                Input::Move(x, y) => {
                    p.notify_pointer_motion(s, x.into(), y.into(), Default::default())
                        .await?
                }
                Input::Wheel(delta) => {
                    self.wheel_remainder -= i32::from(delta);
                    let steps = self.wheel_remainder / 120;
                    self.wheel_remainder %= 120;
                    if steps != 0 {
                        p.notify_pointer_axis_discrete(
                            s,
                            Axis::Vertical,
                            steps,
                            Default::default(),
                        )
                        .await?;
                    }
                }
                Input::Idle | Input::Release | Input::Activate => {}
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_shift_from_the_wire_is_right_shift() {
        let wire = Input::Key(0x136, true).encode();
        let Input::Key(scan, _) = Input::decode(wire, Mode(1)).unwrap() else {
            panic!("not a key")
        };
        assert_eq!(keycode(scan), Some(54));
        assert_eq!(keycode(0x2a), Some(42));
    }

    #[test]
    fn only_a_cancelled_question_counts_as_declined() {
        use ashpd::desktop::ResponseError;
        let cancelled = anyhow::Error::from(ashpd::Error::Response(ResponseError::Cancelled));
        assert!(declined(&cancelled.context("Opening")));
        let other = anyhow::Error::from(ashpd::Error::Response(ResponseError::Other));
        assert!(!declined(&other));
        assert!(!declined(&anyhow::anyhow!(
            "Desktop did not grant the selected devices"
        )));
    }
}
