#[path = "../number_badge.rs"]
mod number_badge;
use ksni::{MenuItem, ToolTip, menu::StandardItem};
use std::sync::mpsc::Sender;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Offline,
    Pairing,
    /// Dialling the saved host, or waiting to dial it again.
    Reconnecting,
    Standby,
    Active,
}

pub enum Action {
    /// Pair with a host.
    Connect,
    /// Leave the session, or stop dialling the saved host.
    Disconnect,
    /// Dial the saved host now.
    Reconnect,
    /// Remove the saved host from this computer.
    Forget,
    /// Pair for the login-screen service and turn it on.
    LoginOn,
    /// Turn the login-screen service off.
    LoginOff,
    Quit,
}

pub struct Indicator {
    pub state: State,
    pub guest: Option<usize>,
    pub detail: String,
    /// The name of the host this computer dials again on its own.
    pub saved: Option<String>,
    /// Whether the login-screen service is on; `None` without the service.
    pub login: Option<bool>,
    pub actions: Sender<Action>,
}

impl ksni::Tray for Indicator {
    fn id(&self) -> String {
        "tidedesk-keyboard-share".into()
    }

    fn title(&self) -> String {
        "TideDesk Keyboard Share".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        // The application artwork, downsampled from assets/tidedesk-256.png.
        // StatusNotifierItem uses network-order ARGB, including on little-endian hosts.
        [
            (
                32,
                include_bytes!("../../assets/keyboard-share-panel-32.argb").as_slice(),
            ),
            (
                64,
                include_bytes!("../../assets/keyboard-share-panel-64.argb").as_slice(),
            ),
        ]
        .into_iter()
        .map(|(size, art)| panel_icon(size, art, self.state, self.guest))
        .collect()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.title(),
            description: self.detail.clone(),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let item = |label: String, enabled: bool, action: fn() -> Action| -> MenuItem<Self> {
            StandardItem {
                label,
                enabled,
                activate: Box::new(move |panel: &mut Self| {
                    let _ = panel.actions.send(action());
                }),
                ..Default::default()
            }
            .into()
        };
        let busy = self.state == State::Pairing;
        let mut items = vec![
            StandardItem {
                label: self.detail.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
        ];
        match self.state {
            State::Standby | State::Active => {
                items.push(item("Disconnect".into(), true, || Action::Disconnect))
            }
            State::Reconnecting => items.push(item("Stop reconnecting".into(), true, || {
                Action::Disconnect
            })),
            State::Offline | State::Pairing => {
                if let Some(name) = &self.saved {
                    items.push(item(format!("Reconnect to {name}"), !busy, || {
                        Action::Reconnect
                    }));
                }
            }
        }
        // While the login-screen service is on, a new pairing would take its place.
        let can_pair = !busy && self.login != Some(true);
        items.push(item("Pair with a host…".into(), can_pair, || {
            Action::Connect
        }));
        if let Some(name) = &self.saved {
            items.push(item(format!("Forget {name}"), !busy, || Action::Forget));
        }
        let idle = matches!(self.state, State::Offline);
        match self.login {
            Some(false) => items.push(item("Allow at the login screen…".into(), idle, || {
                Action::LoginOn
            })),
            Some(true) => items.push(item("Turn off at the login screen".into(), !busy, || {
                Action::LoginOff
            })),
            None => {}
        }
        items.push(item("Quit Keyboard Share".into(), !busy, || Action::Quit));
        items
    }
}

fn panel_icon(size: i32, art: &[u8], state: State, guest: Option<usize>) -> ksni::Icon {
    let mut data = art.to_vec();
    let center = size as f32 * 0.81;
    let radius = size as f32 * 0.145;
    let color = match state {
        State::Offline | State::Pairing | State::Reconnecting => [255, 167, 179, 193],
        State::Standby => [255, 255, 195, 76],
        State::Active => [255, 78, 237, 158],
    };
    for (index, pixel) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (index as i32 % size) as f32 + 0.5 - center;
        let y = (index as i32 / size) as f32 + 0.5 - center;
        let d = x.hypot(y);
        if d > radius {
            continue;
        }
        let filled = match state {
            State::Offline | State::Pairing | State::Reconnecting => d >= radius * 0.49,
            State::Standby => x >= 0.0 || d >= radius * 0.52,
            State::Active => true,
        };
        pixel.copy_from_slice(if d <= radius * 0.78 && filled {
            &color
        } else {
            &[255, 12, 33, 48]
        });
    }
    // A contrasting number in the upper left leaves the state dot visible.
    if let Some(n) = guest {
        number_badge::paint(&mut data, size as usize, n);
    }
    ksni::Icon {
        width: size,
        height: size,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_guest_has_a_distinct_number_at_both_panel_sizes() {
        let (actions, _) = std::sync::mpsc::channel();
        let mut tray = Indicator {
            state: State::Active,
            detail: String::new(),
            guest: None,
            saved: None,
            login: None,
            actions,
        };
        let mut seen = [
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
        ];
        for guest in [None, Some(1), Some(2), Some(3), Some(4), Some(5), Some(12)] {
            tray.guest = guest;
            for (set, icon) in seen.iter_mut().zip(ksni::Tray::icon_pixmap(&tray)) {
                assert!(set.insert(icon.data));
            }
        }
    }
    fn labels(tray: &Indicator) -> Vec<String> {
        enabled(tray).into_iter().map(|(label, _)| label).collect()
    }
    fn enabled(tray: &Indicator) -> Vec<(String, bool)> {
        ksni::Tray::menu(tray)
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::Standard(s) => Some((s.label, s.enabled)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_saved_host_can_be_reconnected_stopped_and_forgotten() {
        let (actions, _) = std::sync::mpsc::channel();
        let mut tray = Indicator {
            state: State::Offline,
            guest: None,
            detail: "Disconnected".into(),
            saved: None,
            login: None,
            actions,
        };
        assert!(!labels(&tray).iter().any(|l| l.starts_with("Reconnect")));
        tray.saved = Some("DESK".into());
        let offline = labels(&tray);
        assert!(offline.contains(&"Reconnect to DESK".into()));
        assert!(offline.contains(&"Forget DESK".into()));
        tray.state = State::Reconnecting;
        assert!(labels(&tray).contains(&"Stop reconnecting".into()));
        tray.state = State::Active;
        let live = labels(&tray);
        assert!(live.contains(&"Disconnect".into()));
        assert!(!live.iter().any(|l| l.starts_with("Reconnect")));
        assert!(!live.iter().any(|l| l.contains("login screen")));
        tray.state = State::Offline;
        tray.login = Some(false);
        assert!(labels(&tray).contains(&"Allow at the login screen…".into()));
        tray.login = Some(true);
        let on = enabled(&tray);
        assert!(on.contains(&("Turn off at the login screen".into(), true)));
        assert!(
            on.contains(&("Pair with a host…".into(), false)),
            "would replace the service"
        );
        tray.login = Some(false);
        tray.state = State::Reconnecting;
        assert!(enabled(&tray).contains(&("Allow at the login screen…".into(), false)));
    }

    #[test]
    fn each_state_keeps_the_keyboard_and_mouse_and_changes_its_badge() {
        let (tx, _) = std::sync::mpsc::channel();
        let mut tray = Indicator {
            state: State::Offline,
            guest: None,
            detail: String::new(),
            saved: None,
            login: None,
            actions: tx,
        };
        let icons = [State::Offline, State::Standby, State::Active].map(|state| {
            tray.state = state;
            ksni::Tray::icon_pixmap(&tray)
        });
        for (index, size) in [32, 64].into_iter().enumerate() {
            let data = icons.each_ref().map(|set| &set[index].data);
            assert_eq!(data[0].len(), 4 * size * size);
            let upper_half = 4 * size * size / 2;
            assert_eq!(data[0][..upper_half], data[1][..upper_half]);
            assert_eq!(data[0][..upper_half], data[2][..upper_half]);
            assert_ne!(data[0], data[1]);
            assert_ne!(data[1], data[2]);
            assert_ne!(data[0], data[2]);
        }
    }
}
