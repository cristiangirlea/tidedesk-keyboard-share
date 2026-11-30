#[path = "../number_badge.rs"]
mod number_badge;
use ksni::{MenuItem, ToolTip, menu::StandardItem};
use std::sync::mpsc::Sender;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Offline,
    Pairing,
    Standby,
    Active,
}

pub enum Action {
    Connect,
    Disconnect,
    Quit,
}

pub struct Indicator {
    pub state: State,
    pub guest: Option<usize>,
    pub detail: String,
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
        let connected = matches!(self.state, State::Standby | State::Active);
        vec![
            StandardItem {
                label: self.detail.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if connected {
                    "Disconnect"
                } else {
                    "Connect to a host…"
                }
                .into(),
                enabled: self.state != State::Pairing,
                activate: Box::new(move |panel: &mut Self| {
                    let _ = panel.actions.send(if connected {
                        Action::Disconnect
                    } else {
                        Action::Connect
                    });
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit Keyboard Share".into(),
                enabled: self.state != State::Pairing,
                activate: Box::new(|panel: &mut Self| {
                    let _ = panel.actions.send(Action::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn panel_icon(size: i32, art: &[u8], state: State, guest: Option<usize>) -> ksni::Icon {
    let mut data = art.to_vec();
    let center = size as f32 * 0.81;
    let radius = size as f32 * 0.145;
    let color = match state {
        State::Offline | State::Pairing => [255, 167, 179, 193],
        State::Standby => [255, 255, 195, 76],
        State::Active => [255, 78, 237, 158],
    };
    for (index, pixel) in data.chunks_exact_mut(4).enumerate() {
        let x = (index as i32 % size) as f32 + 0.5 - center;
        let y = (index as i32 / size) as f32 + 0.5 - center;
        let d = x.hypot(y);
        if d > radius {
            continue;
        }
        let filled = match state {
            State::Offline | State::Pairing => d >= radius * 0.49,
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
    #[test]
    fn each_state_keeps_the_keyboard_and_mouse_and_changes_its_badge() {
        let (tx, _) = std::sync::mpsc::channel();
        let mut tray = Indicator {
            state: State::Offline,
            guest: None,
            detail: String::new(),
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
